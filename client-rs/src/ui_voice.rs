//! Голосовые и кружки в интерфейсе: полоса записи, окошко камеры и плееры внутри сообщений.
use crate::{
    app::{App, Pend},
    circle,
    net::Cmd,
    state::{int, text},
    theme,
    ui_kit::{self, Icon, Look},
    voice_note::{Clip, Player, Recorder},
};
use eframe::egui::{self, RichText};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::mpsc::{channel, Receiver, Sender},
};

pub struct Voices {
    /// Идущая запись и чат, в который она уйдёт.
    recorder: Option<(i64, Recorder)>,
    /// Играет одно сообщение за раз: (id файла, плеер).
    player: Option<(String, Player)>,
    /// Разобранные записи по id файла; None — ещё загружается.
    clips: HashMap<String, Option<Result<Clip, String>>>,
    /// Какой запрос скачивания к какому файлу относится.
    tags: HashMap<u64, String>,
    done: (Sender<(String, Result<Clip, String>)>, Receiver<(String, Result<Clip, String>)>),
    /// Почему запись не получилась (в браузере ответ приходит позже).
    failed: (Sender<String>, Receiver<String>),
    /// Идущая запись кружка и кадр с камеры.
    camera: Option<(i64, circle::Recorder)>,
    viewfinder: Option<(u64, egui::TextureHandle)>,
    /// Кружки по id файла; None — ещё загружается.
    movies: HashMap<String, Option<Result<circle::Movie, String>>>,
    movie_tags: HashMap<u64, String>,
    movie_done: (Sender<(String, Result<circle::Movie, String>)>, Receiver<(String, Result<circle::Movie, String>)>),
    screen: Option<(String, circle::Player)>,
    /// Текстура кадра каждого показанного кружка: (версия кадра, текстура).
    pictures: HashMap<String, (u64, egui::TextureHandle)>,
}

impl Default for Voices {
    fn default() -> Self {
        Self { recorder: None, player: None, clips: HashMap::new(), tags: HashMap::new(), done: channel(), failed: channel(), camera: None, viewfinder: None, movies: HashMap::new(), movie_tags: HashMap::new(), movie_done: channel(), screen: None, pictures: HashMap::new() }
    }
}

impl Voices {
    pub fn recording(&self, chat: i64) -> bool {
        self.recorder.as_ref().map_or(false, |(c, _)| *c == chat) || self.camera.as_ref().map_or(false, |(c, _)| *c == chat)
    }
}

fn clock(seconds: f32) -> String {
    let s = seconds.max(0.0) as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

impl App {
    pub fn start_voice(&mut self, chat: i64) {
        if self.call.is_some() {
            self.toast("Во время звонка записать голосовое нельзя");
            return;
        }
        self.voices.player = None;
        match Recorder::start() {
            Ok(recorder) => self.voices.recorder = Some((chat, recorder)),
            Err(error) => self.toast(error),
        }
    }

    /// Куда отдать готовую запись: (файл, тип, имя, секунды) или причина отказа.
    fn recording_sink(&mut self, chat: i64, media: &str) -> Option<impl FnOnce(Result<(Vec<u8>, &'static str, &'static str, u32), String>)> {
        let mut extra = json!({ "media": media });
        if let Some(reply) = self.reply_to.take() {
            extra["replyTo"] = reply["id"].clone();
        }
        self.send_options(chat, &mut extra);
        let tag = self.next_tag();
        self.pend.insert(tag, Pend::Send);
        self.stick = true;
        let cmd = self.cmd.clone()?;
        let failed = self.voices.failed.0.clone();
        let ctx = self.ctx.clone();
        Some(move |note: Result<(Vec<u8>, &'static str, &'static str, u32), String>| {
            match note {
                Ok((bytes, mime, name, duration)) => {
                    extra["duration"] = json!(duration);
                    let _ = cmd.send(Cmd::Upload { tag, channel_id: chat, name: name.into(), mime: mime.into(), bytes, text: String::new(), extra });
                }
                Err(error) => {
                    let _ = failed.send(error);
                }
            }
            ctx.request_repaint();
        })
    }

    fn finish_voice(&mut self) {
        let Some((chat, recorder)) = self.voices.recorder.take() else { return };
        if let Some(done) = self.recording_sink(chat, "voice") {
            recorder.finish(move |note| done(note.map(|n| (n.bytes, n.mime, n.name, n.duration))));
        }
    }

    pub fn start_circle(&mut self, chat: i64) {
        if self.call.is_some() {
            self.toast("Во время звонка записать кружок нельзя: камера занята");
            return;
        }
        self.voices.player = None;
        self.voices.screen = None;
        self.voices.camera = Some((chat, circle::Recorder::start()));
    }

    fn finish_circle(&mut self) {
        let Some((chat, recorder)) = self.voices.camera.take() else { return };
        self.voices.viewfinder = None;
        if let Some(done) = self.recording_sink(chat, "circle") {
            recorder.finish(move |note| done(note.map(|n| (n.bytes, n.mime, n.name, n.duration))));
        }
    }

    /// Круглое окошко камеры поверх переписки, пока идёт запись кружка.
    fn viewfinder(&mut self, ctx: &egui::Context) {
        let Some((_, recorder)) = &self.voices.camera else { return };
        if let Some(image) = recorder.preview() {
            upload(ctx, "viewfinder", &mut self.voices.viewfinder, &image);
        }
        egui::Area::new(egui::Id::new("viewfinder")).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_CENTER, [0.0, -40.0]).show(ctx, |ui| {
            let side = (ctx.screen_rect().width() - 40.0).min(300.0);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
            ui.painter().circle_filled(rect.center(), side / 2.0 + 4.0, theme::RAISED);
            match &self.voices.viewfinder {
                // себя человек привык видеть как в зеркале
                Some((_, texture)) => disc(ui.painter(), rect, texture, true),
                None => {
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "Открываем камеру…", egui::FontId::proportional(theme::BODY), theme::MUTED);
                }
            }
        });
    }

    pub fn voice_errors(&mut self) {
        while let Ok(error) = self.voices.failed.1.try_recv() {
            self.toast(error);
        }
        if let Some(error) = self.voices.camera.as_ref().and_then(|(_, recorder)| recorder.take_error()) {
            self.voices.camera = None;
            self.voices.viewfinder = None;
            self.toast(error);
        }
    }

    pub fn record_bar(&mut self, ui: &mut egui::Ui) {
        self.viewfinder(ui.ctx());
        let round = self.voices.camera.is_some();
        let (seconds, level, full) = match (&self.voices.recorder, &self.voices.camera) {
            (_, Some((_, camera))) => (camera.seconds(), 0.3, camera.full()),
            (Some((_, voice)), None) => (voice.seconds(), voice.level(), voice.full()),
            (None, None) => return,
        };
        let (mut send, mut cancel) = (full, false);
        ui.horizontal(|ui| {
            if ui_kit::icon_button(ui, Icon::Trash, 48.0, Look::Ghost).on_hover_text("Удалить запись").clicked() {
                cancel = true;
            }
            let (dot, _) = ui.allocate_exact_size(egui::vec2(24.0, 48.0), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 5.0 + level * 6.0, theme::DANGER);
            ui.label(RichText::new(clock(seconds)).size(theme::BODY));
            ui.label(RichText::new(if round { "Кружок" } else { "Идёт запись" }).color(theme::MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui_kit::icon_button(ui, Icon::Send, 48.0, Look::Solid).on_hover_text("Отправить").clicked() {
                    send = true;
                }
            });
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
        if cancel {
            self.voices.recorder = None;
            self.voices.camera = None;
            self.voices.viewfinder = None;
        } else if send && round {
            self.finish_circle();
        } else if send {
            self.finish_voice();
        }
    }

    /// Скачанные байты голосового разбираются в стороне: длинная запись не должна подвешивать окно.
    pub fn voice_bytes(&mut self, tag: u64, result: &Result<Vec<u8>, String>) -> bool {
        if let Some(id) = self.voices.movie_tags.remove(&tag) {
            let tx = self.voices.movie_done.0.clone();
            let ctx = self.ctx.clone();
            let result = result.clone();
            let decode = move || {
                let _ = tx.send((id, result.and_then(|bytes| circle::Movie::decode(&bytes))));
                ctx.request_repaint();
            };
            #[cfg(not(target_arch = "wasm32"))]
            std::thread::spawn(decode);
            #[cfg(target_arch = "wasm32")]
            decode();
            return true;
        }
        let Some(id) = self.voices.tags.remove(&tag) else { return false };
        let tx = self.voices.done.0.clone();
        let ctx = self.ctx.clone();
        let result = result.clone();
        let decode = move || {
            let _ = tx.send((id, result.and_then(|bytes| Clip::decode(&bytes))));
            ctx.request_repaint();
        };
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(decode);
        #[cfg(target_arch = "wasm32")]
        decode();
        true
    }

    /// Плеер внутри облачка; `ink` — цвет текста этого облачка.
    pub fn voice_view(&mut self, ui: &mut egui::Ui, message: &Value, ink: egui::Color32, faint: egui::Color32) {
        while let Ok((id, clip)) = self.voices.done.1.try_recv() {
            self.voices.clips.insert(id, Some(clip));
        }
        let file = &message["file"];
        let id = text(file, "id").to_string();
        if !self.voices.clips.contains_key(&id) {
            let tag = self.next_tag();
            self.voices.tags.insert(tag, id.clone());
            self.voices.clips.insert(id.clone(), None);
            if let Some(cmd) = &self.cmd {
                let _ = cmd.send(Cmd::Download { tag, file: file.clone() });
            }
        }
        let clip = self.voices.clips.get(&id).cloned().flatten();
        let playing = self.voices.player.as_ref().map_or(false, |(p, player)| *p == id && player.playing());
        let position = self.voices.player.as_ref().filter(|(p, _)| *p == id).map_or(0.0, |(_, player)| player.position());
        let duration = match &clip {
            Some(Ok(c)) if c.seconds() > 0.0 => c.seconds(),
            _ => int(message, "duration") as f32,
        };
        ui.horizontal(|ui| {
            let (button, response) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::click());
            ui.painter().circle_filled(button.center(), 20.0, ink);
            let paper = if ink == theme::ACCENT_INK { theme::OWN } else { theme::RAISED };
            let c = button.center();
            if playing {
                for x in [-5.0, 2.0] {
                    ui.painter().rect_filled(egui::Rect::from_min_size(c + egui::vec2(x, -7.0), egui::vec2(3.5, 14.0)), 1.0, paper);
                }
            } else {
                ui.painter().add(egui::Shape::convex_polygon(vec![c + egui::vec2(-4.0, -8.0), c + egui::vec2(8.0, 0.0), c + egui::vec2(-4.0, 8.0)], paper, egui::Stroke::NONE));
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let bars: Vec<u8> = match &clip {
                    Some(Ok(c)) => c.waveform(),
                    _ => vec![20; crate::voice_note::BARS],
                };
                let (wave, seek) = ui.allocate_exact_size(egui::vec2(190.0, 24.0), egui::Sense::click());
                let step = wave.width() / bars.len().max(1) as f32;
                let top = bars.iter().copied().max().unwrap_or(1).max(1) as f32;
                let done = if duration > 0.0 { position / duration } else { 0.0 };
                for (i, bar) in bars.iter().enumerate() {
                    let h = (*bar as f32 / top * 22.0).max(2.0);
                    let x = wave.left() + i as f32 * step;
                    let color = if (i as f32) < done * bars.len() as f32 { ink } else { faint };
                    ui.painter().rect_filled(egui::Rect::from_min_size(egui::pos2(x, wave.center().y - h / 2.0), egui::vec2((step - 1.0).max(1.0), h)), 1.0, color);
                }
                let note = match &clip {
                    Some(Err(error)) => error.clone(),
                    _ if position > 0.0 => format!("{} / {}", clock(position), clock(duration)),
                    _ => clock(duration),
                };
                ui.label(RichText::new(note).size(12.5).color(faint));
                if let (Some(at), Some(Ok(_))) = (seek.interact_pointer_pos().filter(|_| seek.clicked()), &clip) {
                    let to = (at.x - wave.left()) / wave.width() * duration;
                    if let Some((_, player)) = self.voices.player.as_mut().filter(|(p, _)| *p == id) {
                        player.seek(to);
                    }
                }
            });
            if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                if let Some(Ok(clip)) = &clip {
                    match self.voices.player.as_mut().filter(|(p, _)| *p == id) {
                        Some((_, player)) if player.playing() => player.pause(),
                        Some((_, player)) => player.play(),
                        None => {
                            self.voices.screen = None;
                            let mut player = Player::new(clip.clone());
                            player.play();
                            self.voices.player = Some((id.clone(), player));
                        }
                    }
                }
            }
        });
        if let Some(error) = self.voices.player.as_mut().and_then(|(_, player)| player.take_error()) {
            self.voices.player = None;
            self.toast(error);
        }
        if playing {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
        }
    }

    /// Кружок в переписке: круг с кадром, по нажатию играет.
    pub fn circle_view(&mut self, ui: &mut egui::Ui, message: &Value, faint: egui::Color32) {
        while let Ok((id, movie)) = self.voices.movie_done.1.try_recv() {
            self.voices.movies.insert(id, Some(movie));
        }
        let file = &message["file"];
        let id = text(file, "id").to_string();
        if !self.voices.movies.contains_key(&id) {
            let tag = self.next_tag();
            self.voices.movie_tags.insert(tag, id.clone());
            self.voices.movies.insert(id.clone(), None);
            if let Some(cmd) = &self.cmd {
                let _ = cmd.send(Cmd::Download { tag, file: file.clone() });
            }
        }
        let movie = self.voices.movies.get(&id).cloned().flatten();
        let (rect, response) = ui.allocate_exact_size(egui::vec2(220.0, 220.0), egui::Sense::click());
        let (mut playing, mut position) = (false, 0.0);
        let mut frame = None;
        if let Some((_, player)) = self.voices.screen.as_mut().filter(|(p, _)| *p == id) {
            playing = player.playing();
            position = player.position();
            frame = player.frame();
        } else if !self.voices.pictures.contains_key(&id) {
            if let Some(Ok(movie)) = &movie {
                frame = movie.first_frame();
            }
        }
        if let Some(image) = frame {
            let mut slot = self.voices.pictures.remove(&id);
            upload(ui.ctx(), &id, &mut slot, &image);
            self.voices.pictures.extend(slot.map(|s| (id.clone(), s)));
        }
        match self.voices.pictures.get(&id) {
            Some((_, texture)) => disc(ui.painter(), rect, texture, false),
            None => {
                ui.painter().circle_filled(rect.center(), rect.width() / 2.0, theme::HOVER);
            }
        }
        if !playing {
            let c = rect.center();
            ui.painter().circle_filled(c, 24.0, egui::Color32::from_black_alpha(150));
            ui.painter().add(egui::Shape::convex_polygon(vec![c + egui::vec2(-6.0, -10.0), c + egui::vec2(11.0, 0.0), c + egui::vec2(-6.0, 10.0)], egui::Color32::WHITE, egui::Stroke::NONE));
        }
        let duration = match &movie {
            Some(Ok(m)) if m.seconds() > 0.0 => m.seconds(),
            _ => int(message, "duration") as f32,
        };
        let note = match &movie {
            Some(Err(error)) => error.clone(),
            _ if position > 0.0 => format!("{} / {}", clock(position), clock(duration)),
            _ => clock(duration),
        };
        ui.label(RichText::new(note).size(12.5).color(faint));
        if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            if let Some(Ok(movie)) = &movie {
                match self.voices.screen.as_mut().filter(|(p, _)| *p == id) {
                    Some((_, player)) => {
                        if player.playing() {
                            player.pause()
                        } else {
                            player.play()
                        }
                    }
                    None => {
                        self.voices.player = None;
                        let mut player = circle::Player::new(movie.clone());
                        player.play();
                        self.voices.screen = Some((id.clone(), player));
                    }
                }
            }
            ui.ctx().request_repaint();
        }
        if let Some(error) = self.voices.screen.as_mut().and_then(|(_, player)| player.take_error()) {
            self.voices.screen = None;
            self.toast(error);
        }
        if playing {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
        }
    }
}

/// Кадр в текстуру, только когда он сменился.
fn upload(ctx: &egui::Context, name: &str, slot: &mut Option<(u64, egui::TextureHandle)>, image: &circle::Image) {
    if slot.as_ref().map_or(false, |(version, _)| *version == image.version) {
        return;
    }
    let pixels = egui::ColorImage::from_rgba_unmultiplied([image.size, image.size], &image.rgba);
    match slot {
        Some((version, texture)) => {
            texture.set(pixels, egui::TextureOptions::LINEAR);
            *version = image.version;
        }
        None => *slot = Some((image.version, ctx.load_texture(name, pixels, egui::TextureOptions::LINEAR))),
    }
}

/// Картинка, обрезанная по кругу.
fn disc(painter: &egui::Painter, rect: egui::Rect, texture: &egui::TextureHandle, mirror: bool) {
    const STEPS: u32 = 72;
    let (center, radius) = (rect.center(), rect.width() / 2.0);
    let mut mesh = egui::Mesh::with_texture(texture.id());
    let mut point = |x: f32, y: f32| {
        let u = if mirror { 0.5 - x / 2.0 } else { 0.5 + x / 2.0 };
        mesh.vertices.push(egui::epaint::Vertex { pos: center + egui::vec2(x, y) * radius, uv: egui::pos2(u, 0.5 + y / 2.0), color: egui::Color32::WHITE });
    };
    point(0.0, 0.0);
    for i in 0..STEPS {
        let angle = i as f32 / STEPS as f32 * std::f32::consts::TAU;
        point(angle.cos(), angle.sin());
    }
    for i in 0..STEPS {
        mesh.indices.extend([0, 1 + i, 1 + (i + 1) % STEPS]);
    }
    painter.add(mesh);
}

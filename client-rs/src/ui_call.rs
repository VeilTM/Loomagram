//! Звонок как в Telegram: экран на всё окно с круглыми кнопками внизу, входящий в том же виде,
//! свёрнутый звонок — зелёная полоска сверху.
use crate::{
    app::{App, Pend},
    call::{self, Call},
    state::{flag, int, text},
    theme,
    ui_kit::{self, Icon},
    ui_side::avatar,
};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, TextureHandle, Vec2};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::{atomic::{AtomicBool, Ordering}, Arc},
    time::Duration,
};


#[derive(Default)]
pub struct CallUi {
    /// Сервер подтвердил вход в комнату.
    pub joined: bool,
    pub sources: Vec<call::Source>,
    textures: HashMap<(u32, u8), (u64, egui::TextureHandle)>,
    pub dismissed: HashSet<i64>,
    ring: Option<Arc<AtomicBool>>,
    notified: HashSet<i64>,
    /// Экран звонка убран, человек читает переписку.
    pub minimized: bool,
    /// Когда в звонке появился собеседник: отсюда идёт время разговора.
    since: Option<crate::rt::Instant>,
    last_count: usize,
    silent_share: bool,
    sent_camera: bool,
    sent_screen: bool,
    #[cfg(debug_assertions)]
    debug_ring: Option<crate::rt::Instant>,
}

impl App {
    pub fn in_call(&self, channel_id: i64) -> bool {
        self.call.as_ref().map_or(false, |c| c.channel_id == channel_id)
    }

    pub fn start_call(&mut self, channel_id: i64) {
        if self.in_call(channel_id) {
            return;
        }
        self.end_call();
        let Some(cmd) = self.cmd.clone() else {
            self.toast("Нет связи с сервером");
            return;
        };
        if !self.ready {
            self.toast("Подождите, пока приложение подключится");
            return;
        }
        let dismissed = std::mem::take(&mut self.callui.dismissed);
        self.callui = CallUi { dismissed, ..CallUi::default() };
        self.call = Some(Call::start(channel_id, self.data.me_id(), cmd));
        self.request("voice_join", json!({ "channelId": channel_id }), Pend::VoiceJoin(channel_id));
    }

    /// Выходит из звонка и освобождает микрофон, динамики и экран.
    pub fn end_call(&mut self) {
        if let Some(call) = self.call.take() {
            // собеседник мог остаться в комнате: сами положенный звонок не должен тут же «звонить» снова
            self.callui.dismissed.insert(call.channel_id);
            if self.callui.joined {
                self.quiet("voice_leave", json!({}));
            }
            drop(call);
        }
        let dismissed = std::mem::take(&mut self.callui.dismissed);
        self.callui = CallUi { dismissed, ..CallUi::default() };
    }

    pub fn voice_joined(&mut self, channel_id: i64, ok: &Value) {
        if !self.in_call(channel_id) {
            // человек уже передумал: сервер всё ещё считает его в комнате
            self.quiet("voice_leave", json!({}));
            return;
        }
        self.callui.joined = true;
        self.data.set_room(channel_id, ok["participants"].clone());
        self.callui.last_count = self.data.rooms.get(&channel_id).map_or(0, Vec::len);
        self.send_voice_state();
    }

    pub fn send_voice_state(&mut self) {
        let Some(call) = &self.call else { return };
        let data = json!({ "muted": call.muted(), "deafened": call.deafened(), "screen": call.sharing(), "camera": call.camera() });
        self.callui.sent_screen = call.sharing();
        self.callui.sent_camera = call.camera();
        self.quiet("voice_update", data);
    }

    /// Пришло новое состояние комнаты.
    pub fn voice_changed(&mut self, channel_id: i64) {
        let Some(call) = &self.call else { return };
        if call.channel_id != channel_id {
            return;
        }
        let ids: Vec<i64> = self.data.rooms.get(&channel_id).map(|l| l.iter().map(|p| int(p, "userId")).collect()).unwrap_or_default();
        if self.callui.joined && !ids.contains(&self.data.me_id()) {
            self.end_call();
            self.toast("Вы вышли из звонка");
            return;
        }
        if ids.len() > self.callui.last_count {
            call.request_key(); // вошедшему нужен ключевой кадр экрана
        }
        self.callui.last_count = ids.len();
        call.forget(&ids);
    }

    /// После переподключения сервер забыл о нашем участии: входим заново.
    pub fn call_reconnected(&mut self) {
        let Some(call) = &self.call else { return };
        let id = call.channel_id;
        call.reattach();
        self.callui.joined = false;
        self.request("voice_join", json!({ "channelId": id }), Pend::VoiceJoin(id));
    }

    fn ringing(&self) -> Vec<i64> {
        if self.call.is_some() {
            return vec![];
        }
        let me = self.data.me_id();
        self.data
            .channels
            .iter()
            .filter(|c| text(c, "kind") == "dm" && self.data.peer(c) != me)
            .map(|c| int(c, "id"))
            .filter(|id| {
                !self.callui.dismissed.contains(id)
                    && self.data.rooms.get(id).map_or(false, |room| !room.is_empty() && !room.iter().any(|p| int(p, "userId") == me))
            })
            .collect()
    }

    /// Раз в кадр: ошибки устройств, гудок и уведомление о входящем, перерисовка для индикаторов.
    pub fn call_tick(&mut self, ctx: &egui::Context) {
        let open: Vec<i64> = self.data.rooms.keys().copied().collect();
        self.callui.dismissed.retain(|id| open.contains(id));
        if let Some((error, sharing, camera)) = self.call.as_ref().map(|c| (c.take_error(), c.sharing(), c.camera())) {
            if let Some(error) = error {
                self.toast(error);
            }
            if (sharing != self.callui.sent_screen || camera != self.callui.sent_camera) && self.callui.joined {
                self.send_voice_state(); // показ закончился сам (окно закрыто и т. п.)
            }
            ctx.request_repaint_after(Duration::from_millis(60));
        }
        if let Some(call) = &self.call {
            call.set_denoise(self.settings.denoise);
            // «говорить по нажатию»: клавиша работает и когда открыта игра
            if self.settings.ptt && cfg!(windows) {
                call.set_muted(call.deafened() || !crate::platform::talk_key_down());
                ctx.request_repaint_after(Duration::from_millis(30));
            }
        }
        let ringing = self.ringing();
        self.callui.notified.retain(|id| ringing.contains(id));
        match (ringing.first(), self.callui.ring.is_some()) {
            (Some(_), false) => self.callui.ring = Some(call::ring()),
            (None, true) => {
                if let Some(flag) = self.callui.ring.take() {
                    flag.store(true, Ordering::Relaxed);
                }
            }
            _ => {}
        }
        // только в отладочной сборке: принять звонок самому через несколько секунд (для снимков экрана)
        #[cfg(debug_assertions)]
        if let (Some(&id), Ok(wait)) = (ringing.first(), std::env::var("LOOMAGRAM_DEBUG_ACCEPT")) {
            let wait: u64 = wait.parse().unwrap_or(4);
            let since = *self.callui.debug_ring.get_or_insert_with(crate::rt::Instant::now);
            if since.elapsed().as_secs() >= wait {
                self.select(id);
                self.start_call(id);
                return;
            }
        }
        if let Some(&id) = ringing.first() {
            if self.callui.notified.insert(id) && !self.focused {
                let who = self.data.channel(id).map(|c| self.data.user_name(self.data.peer(c))).unwrap_or_default();
                std::thread::spawn(move || {
                    crate::platform::notify("Входящий звонок", &who);
                });
            }
            ctx.request_repaint_after(Duration::from_millis(400));
        }
    }

    /// Рисует входящий или идущий звонок на всё окно. `true` — остальное в этом кадре не нужно.
    pub fn show_call_screen(&mut self, ctx: &egui::Context) -> bool {
        let incoming = self.ringing().first().copied();
        if incoming.is_none() && (self.call.is_none() || self.callui.minimized) {
            return false;
        }
        egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| match incoming {
            Some(id) => self.incoming_screen(ui, id),
            None => self.active_screen(ui),
        });
        true
    }

    /// Кнопка «Назад» на телефоне: входящий прячется, идущий звонок сворачивается.
    #[cfg(target_os = "android")]
    pub fn hide_call_screen(&mut self) -> bool {
        if let Some(&id) = self.ringing().first() {
            self.callui.dismissed.insert(id);
            true
        } else if self.call.is_some() && !self.callui.minimized {
            self.callui.minimized = true;
            true
        } else {
            false
        }
    }

    /// Имя, цвет и картинка человека.
    fn person(&mut self, id: i64) -> (String, Color32, Option<String>) {
        let name = self.data.user_name(id);
        let color = theme::color(self.data.users.get(&id).and_then(|u| u.get("color")).and_then(Value::as_str));
        (name, color, self.avatar_file(id))
    }

    fn incoming_screen(&mut self, ui: &mut egui::Ui, id: i64) {
        let Some(channel) = self.data.channel(id).cloned() else { return };
        let (name, color, image) = self.person(self.data.peer(&channel));
        let screen = ui.max_rect();
        backdrop(ui, screen, RINGING);
        let middle = screen.center().x;
        let top = screen.top() + screen.height() * 0.2;
        face(ui, pos2(middle, top + 64.0), 128.0, &name, color, image);
        label(ui, pos2(middle, top + 164.0), 26.0, &name, Color32::WHITE, true);
        label(ui, pos2(middle, top + 196.0), 15.0, "Входящий звонок", faded(190), false);
        let y = screen.bottom() - 110.0;
        let shift = (screen.width() * 0.22).min(110.0);
        let decline = round_button(ui, pos2(middle - shift, y), 34.0, Icon::PhoneDown, DECLINE, Color32::WHITE, "Отклонить");
        let accept = round_button(ui, pos2(middle + shift, y), 34.0, Icon::Phone, ACCEPT, Color32::WHITE, "Принять");
        if accept {
            self.select(id);
            self.start_call(id);
        } else if decline {
            self.callui.dismissed.insert(id);
        }
    }

    /// Свёрнутый звонок: полоска сверху, нажатие возвращает на экран звонка.
    pub fn show_call_bar(&mut self, ui: &mut egui::Ui) {
        let Some(call) = &self.call else { return };
        let title = self.data.channel(call.channel_id).map(|c| self.data.title(c)).unwrap_or_default();
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
        ui.painter().rect_filled(rect, 0.0, BAR);
        let time = self.callui.since.map(|t| format!("  {}", clock(t.elapsed().as_secs()))).unwrap_or_default();
        let short: String = title.chars().take(18).collect();
        label(ui, rect.center(), 14.0, &format!("{short}{time} · вернуться"), Color32::WHITE, true);
        if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.callui.minimized = false;
        }
    }

    fn active_screen(&mut self, ui: &mut egui::Ui) {
        let Some(call) = &self.call else { return };
        let channel_id = call.channel_id;
        let me = self.data.me_id();
        let room: Vec<Value> = self.data.rooms.get(&channel_id).cloned().unwrap_or_default();
        let (muted, deafened, sharing, camera) = (call.muted(), call.deafened(), call.sharing(), call.camera());
        let speaking: HashMap<i64, bool> = room.iter().map(|p| int(p, "userId")).map(|id| (id, call.speaking(id))).collect();
        let videos = call.videos();
        let channel = self.data.channel(channel_id).cloned();
        let direct = channel.as_ref().map_or(false, |c| text(c, "kind") == "dm");
        let title = channel.as_ref().map(|c| self.data.title(c)).unwrap_or_default();
        let joined = self.callui.joined;
        if room.len() >= 2 && self.callui.since.is_none() {
            self.callui.since = Some(crate::rt::Instant::now());
        }

        // чужие экраны и камеры, своя камера — чтобы видеть, что уходит собеседникам
        let shown: Vec<_> = videos.into_iter().filter(|(u, kind, _)| (*u as i64 != me || *kind == call::CAMERA) && room.iter().any(|p| int(p, "userId") == *u as i64)).collect();
        let ctx = ui.ctx().clone();
        self.callui.textures.retain(|k, _| shown.iter().any(|(u, kind, _)| (*u, *kind) == *k));
        let mut remote: Vec<(i64, u8, TextureHandle)> = vec![];
        let mut own: Option<TextureHandle> = None;
        for (user, kind, picture) in &shown {
            let (w, h, version) = {
                let p = picture.lock().unwrap();
                (p.width, p.height, p.version)
            };
            if w == 0 || h == 0 {
                continue;
            }
            let stale = self.callui.textures.get(&(*user, *kind)).map_or(true, |(v, _)| *v != version);
            if stale {
                let p = picture.lock().unwrap();
                let image = egui::ColorImage::from_rgba_unmultiplied([p.width, p.height], &p.rgba);
                let texture = ctx.load_texture(format!("video-{user}-{kind}"), image, egui::TextureOptions::LINEAR);
                self.callui.textures.insert((*user, *kind), (p.version, texture));
            }
            let Some((_, texture)) = self.callui.textures.get(&(*user, *kind)) else { continue };
            if *user as i64 == me {
                own = Some(texture.clone());
            } else {
                remote.push((*user as i64, *kind, texture.clone()));
            }
        }

        let screen = ui.max_rect();
        backdrop(ui, screen, if room.len() >= 2 { TALKING } else { RINGING });
        let middle = screen.center().x;

        let status = if !joined {
            "Подключаемся…".to_string()
        } else if let (Some(since), true) = (self.callui.since, room.len() >= 2) {
            let time = clock(since.elapsed().as_secs());
            if direct { time } else { format!("участников: {} · {time}", room.len()) }
        } else if direct {
            "Вызов…".to_string()
        } else {
            "Ждём участников…".to_string()
        };
        // в личном звонке состояние собеседника пишется под временем
        let peer_note = room.iter().filter(|p| direct && int(p, "userId") != me).find_map(|p| {
            if flag(p, "outdated") {
                Some("у собеседника старая версия")
            } else if flag(p, "deafened") {
                Some("собеседник отключил звук")
            } else if flag(p, "muted") {
                Some("у собеседника выключен микрофон")
            } else {
                None
            }
        });

        // середина: видео, а без него — аватар собеседника или всех участников
        let stage = Rect::from_min_max(pos2(screen.left() + 8.0, screen.top() + 84.0), pos2(screen.right() - 8.0, screen.bottom() - 124.0));
        if !remote.is_empty() {
            let count = remote.len();
            let columns = if count == 1 || stage.width() < stage.height() { 1 } else { 2 };
            let rows = (count + columns - 1) / columns;
            let cell = vec2(stage.width() / columns as f32, stage.height() / rows as f32);
            for (i, (user, kind, texture)) in remote.iter().enumerate() {
                let place = Rect::from_min_size(stage.min + vec2((i % columns) as f32 * cell.x, (i / columns) as f32 * cell.y), cell).shrink(4.0);
                let fitted = picture_in(ui, place, texture);
                if count > 1 || *kind == call::SCREEN {
                    let what = if *kind == call::SCREEN { ": экран" } else { "" };
                    let tag = format!("{}{what}", self.data.user_name(*user));
                    let galley = ui.painter().layout_no_wrap(tag, FontId::proportional(13.0), Color32::WHITE);
                    let back = Rect::from_min_size(fitted.left_bottom() + vec2(8.0, -30.0), galley.size() + vec2(16.0, 6.0));
                    ui.painter().rect_filled(back, 9.0, Color32::from_black_alpha(140));
                    ui.painter().galley(back.min + vec2(8.0, 3.0), galley, Color32::WHITE);
                }
            }
        } else {
            let others: Vec<&Value> = room.iter().filter(|p| !direct || int(p, "userId") != me).collect();
            if direct || others.is_empty() {
                let peer = channel.as_ref().map(|c| self.data.peer(c)).unwrap_or(me);
                let (name, color, image) = if direct { self.person(peer) } else { (title.clone(), theme::color(None), None) };
                let at = pos2(middle, stage.top() + stage.height() * 0.38);
                if speaking.get(&peer).copied().unwrap_or(false) {
                    ui.painter().circle_filled(at, 80.0, faded(45));
                }
                face(ui, at, 140.0, &name, color, image);
            } else {
                let columns = ((stage.width() / 128.0) as usize).clamp(1, 4).min(others.len());
                let rows = (others.len() + columns - 1) / columns;
                let mut y = stage.center().y - rows as f32 * 66.0;
                for line in others.chunks(columns) {
                    let mut x = middle - line.len() as f32 * 64.0;
                    for p in line {
                        let id = int(p, "userId");
                        let (name, color, image) = self.person(id);
                        let at = pos2(x + 64.0, y + 48.0);
                        if speaking.get(&id).copied().unwrap_or(false) && !(id == me && muted) {
                            ui.painter().circle_stroke(at, 44.0, Stroke::new(3.0, Color32::WHITE));
                        }
                        face(ui, at, 80.0, &name, color, image);
                        let who: String = if id == me { "Вы".into() } else { name.chars().take(14).collect() };
                        label(ui, at + vec2(0.0, 56.0), 14.0, &who, Color32::WHITE, true);
                        if flag(p, "muted") {
                            label(ui, at + vec2(0.0, 74.0), 11.5, "без звука", faded(180), false);
                        }
                        x += 128.0;
                    }
                    y += 132.0;
                }
            }
        }
        // своя камера в углу
        if let Some(texture) = &own {
            let max = vec2((screen.width() * 0.3).min(220.0), 170.0);
            let size = fit(texture.size_vec2(), max);
            let place = Rect::from_min_size(stage.right_bottom() - size - vec2(8.0, 8.0), size);
            picture_in(ui, place, texture);
            ui.painter().rect_stroke(place, 12.0, Stroke::new(1.0, faded(90)));
        }

        label(ui, pos2(middle, screen.top() + 34.0), 21.0, &title.chars().take(24).collect::<String>(), Color32::WHITE, true);
        label(ui, pos2(middle, screen.top() + 60.0), 14.0, &status, faded(200), false);
        if let Some(note) = peer_note {
            label(ui, pos2(middle, stage.bottom() - 6.0), 13.0, note, faded(200), false);
        }
        let back = Rect::from_center_size(screen.left_top() + vec2(30.0, 34.0), vec2(44.0, 44.0));
        let back_response = ui.interact(back, egui::Id::new("call-back"), Sense::click());
        ui_kit::paint(ui, back.center(), 30.0, Icon::Back, Color32::WHITE);
        let minimize = back_response.on_hover_text("Свернуть").clicked();

        // кнопки внизу
        let (mut toggle_camera, mut toggle_sound) = (false, false);
        let sound = !self.callui.silent_share;
        let (mut toggle_mute, mut toggle_deaf, mut leave, mut stop_share, mut chosen) = (false, false, false, false, None::<usize>);
        let desktop = cfg!(not(target_os = "android"));
        let count = if desktop { 5 } else { 4 };
        let step = (screen.width() / count as f32).min(104.0);
        let y = screen.bottom() - 76.0;
        let mut x = middle - step * (count as f32 - 1.0) / 2.0;
        let mut next = || {
            let at = pos2(x, y);
            x += step;
            at
        };
        // включённое — белый круг с тёмным значком, как в Telegram
        let look = |on: bool| if on { (Color32::WHITE, Color32::from_rgb(0x1c, 0x1c, 0x1e)) } else { (faded(46), Color32::WHITE) };
        let (fill, ink) = look(camera);
        if round_button(ui, next(), 30.0, Icon::Camera, fill, ink, "Видео") {
            toggle_camera = true;
        }
        let (fill, ink) = look(muted);
        if round_button(ui, next(), 30.0, if muted { Icon::MicOff } else { Icon::Mic }, fill, ink, "Микрофон") {
            toggle_mute = true;
        }
        let (fill, ink) = look(deafened);
        if round_button(ui, next(), 30.0, if deafened { Icon::HeadphonesOff } else { Icon::Headphones }, fill, ink, "Звук") {
            toggle_deaf = true;
        }
        if desktop {
            let at = next();
            let (fill, ink) = look(sharing);
            let share = round_button_response(ui, at, 30.0, Icon::Screen, fill, ink, "Экран");
            if sharing {
                stop_share = share.clicked();
            } else {
                if share.clicked() {
                    self.callui.sources = call::sources();
                }
                let sources: Vec<String> = self.callui.sources.iter().map(|s| s.label.clone()).collect();
                let id = egui::Id::new("share-menu");
                if share.clicked() {
                    ui.memory_mut(|m| m.toggle_popup(id));
                }
                egui::popup::popup_above_or_below_widget(ui, id, &share, egui::AboveOrBelow::Above, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                    ui.set_min_width(340.0);
                    if call::SYSTEM_AUDIO && ui_kit::item(ui, if sound { "✔ Со звуком компьютера" } else { "Без звука компьютера" }) {
                        toggle_sound = true;
                    }
                    if sources.is_empty() {
                        ui.add(egui::Label::new(egui::RichText::new(call::NO_SOURCES).color(theme::MUTED)).wrap());
                    }
                    for (i, label) in sources.iter().enumerate() {
                        if ui_kit::item(ui, label) {
                            chosen = Some(i);
                        }
                    }
                });
            }
        }
        if round_button(ui, next(), 30.0, Icon::PhoneDown, DECLINE, Color32::WHITE, "Завершить") {
            leave = true;
        }

        let corner = egui::Rect::from_min_size(screen.right_top() + vec2(-52.0, 12.0), vec2(40.0, 40.0));
        let mut top = ui.new_child(egui::UiBuilder::new().max_rect(corner));
        if joined && ui_kit::icon_button(&mut top, Icon::Headphones, 40.0, ui_kit::Look::Ghost).on_hover_text("Громкость участников").clicked() {
            self.dialogs.extra = Some(crate::ui_extra::Extra::Volumes);
        }
        if minimize {
            self.callui.minimized = true;
            // в свёрнутом виде открываем чат, из которого идёт звонок
            if self.selected != Some(channel_id) && !self.narrow {
                self.select(channel_id);
            }
        }
        if toggle_mute {
            if let Some(call) = &self.call {
                let now = !call.muted();
                call.set_muted(now);
                if !now && call.deafened() {
                    call.set_deafened(false);
                }
            }
            self.send_voice_state();
        }
        if toggle_deaf {
            if let Some(call) = &self.call {
                let now = !call.deafened();
                call.set_deafened(now);
                call.set_muted(now); // без звука микрофон тоже выключается
            }
            self.send_voice_state();
        }
        if stop_share {
            if let Some(call) = &self.call {
                call.stop_screen();
            }
            self.send_voice_state();
        }
        if let Some(i) = chosen {
            if let (Some(call), Some(source)) = (&self.call, self.callui.sources.get(i).cloned()) {
                call.start_screen(source, call::SYSTEM_AUDIO && sound);
            }
            self.callui.sent_screen = false; // ниже tick отправит состояние, когда показ реально начнётся
            self.send_voice_state();
        }
        if toggle_sound {
            self.callui.silent_share = sound;
        }
        if toggle_camera {
            if let Some(call) = &self.call {
                if call.camera() {
                    call.stop_camera();
                } else {
                    #[cfg(target_os = "android")]
                    crate::platform::android::ask_permissions(true);
                    call.start_camera();
                }
            }
            self.send_voice_state();
        }
        if leave {
            self.end_call();
        }
    }
}

/// Цвета фона сверху и снизу: пока звоним и когда разговариваем.
const RINGING: [Color32; 2] = [Color32::from_rgb(0x4a, 0x4e, 0x9e), Color32::from_rgb(0x2a, 0x22, 0x4f)];
const TALKING: [Color32; 2] = [Color32::from_rgb(0x1f, 0x7a, 0x72), Color32::from_rgb(0x16, 0x2f, 0x45)];
const ACCEPT: Color32 = Color32::from_rgb(0x34, 0xc7, 0x59);
const DECLINE: Color32 = Color32::from_rgb(0xff, 0x45, 0x3a);
const BAR: Color32 = Color32::from_rgb(0x1f, 0x9d, 0x4c);

fn faded(alpha: u8) -> Color32 {
    Color32::from_white_alpha(alpha)
}

/// Время разговора: 00:42, 12:05, 1:02:03.
fn clock(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn backdrop(ui: &egui::Ui, rect: Rect, [top, bottom]: [Color32; 2]) {
    let mut mesh = egui::Mesh::default();
    for (at, color) in [(rect.left_top(), top), (rect.right_top(), top), (rect.right_bottom(), bottom), (rect.left_bottom(), bottom)] {
        mesh.colored_vertex(at, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(Shape::mesh(mesh));
}

fn label(ui: &egui::Ui, at: Pos2, size: f32, text: &str, color: Color32, strong: bool) {
    let family = if strong { theme::bold() } else { egui::FontFamily::Proportional };
    ui.painter().text(at, Align2::CENTER_CENTER, text, FontId::new(size, family), color);
}

fn face(ui: &mut egui::Ui, center: Pos2, size: f32, name: &str, color: Color32, image: Option<String>) {
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(Rect::from_center_size(center, vec2(size, size))), |ui| {
        avatar(ui, size, name, color, image, false);
    });
}

fn round_button_response(ui: &mut egui::Ui, center: Pos2, radius: f32, icon: Icon, fill: Color32, ink: Color32, caption: &str) -> egui::Response {
    let area = Rect::from_center_size(center, Vec2::splat(radius * 2.0));
    let response = ui.interact(area, egui::Id::new(("call-button", caption)), Sense::click());
    let grow = if response.hovered() { 2.0 } else { 0.0 };
    ui.painter().circle_filled(center, radius + grow, fill);
    ui_kit::paint(ui, center, radius * 0.95, icon, ink);
    label(ui, center + vec2(0.0, radius + 16.0), 12.5, caption, faded(225), false);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn round_button(ui: &mut egui::Ui, center: Pos2, radius: f32, icon: Icon, fill: Color32, ink: Color32, caption: &str) -> bool {
    round_button_response(ui, center, radius, icon, fill, ink, caption).clicked()
}

/// Размер картинки, целиком помещающейся в `max`.
fn fit(size: Vec2, max: Vec2) -> Vec2 {
    size * (max.x / size.x).min(max.y / size.y)
}

/// Рисует видео по центру `place` без обрезки и возвращает занятый прямоугольник.
fn picture_in(ui: &egui::Ui, place: Rect, texture: &TextureHandle) -> Rect {
    let area = Rect::from_center_size(place.center(), fit(texture.size_vec2(), place.size()));
    egui::Image::new(egui::load::SizedTexture::new(texture.id(), area.size())).rounding(12.0).paint_at(ui, area);
    area
}

#[cfg(test)]
mod tests {
    #[test]
    fn call_clock() {
        for (seconds, want) in [(0, "00:00"), (42, "00:42"), (725, "12:05"), (3723, "1:02:03")] {
            assert_eq!(super::clock(seconds), want);
        }
    }
}

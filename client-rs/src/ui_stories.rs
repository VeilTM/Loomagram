//! Истории: кружки над списком чатов, просмотр на всё окно, публикация.
use crate::{
    app::{App, Pend},
    net::Cmd,
    state::{flag, int, text},
    theme,
    ui_kit::{self, Icon, Look},
    ui_side::{avatar, fmt_time},
};
use eframe::egui::{self, Align2, Color32, FontId, RichText, Rounding, Sense, Stroke};
use serde_json::{json, Value};

/// Реакции с рисунками: шрифт программы одноцветный, лица в нём выглядят пятнами.
const REACTIONS: [(&str, &str); 6] = [
    ("❤", r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><path d="M24 42C10 32 4 25 4 16.500A10.500 10.500 0 0 1 24 12a10.500 10.500 0 0 1 20 4.500C44 25 38 32 24 42Z" fill="#ee4a55"/><ellipse cx="13.500" cy="14" rx="4" ry="2.800" fill="#ff8f93" transform="rotate(-35 13.500 14)"/></svg>"##),
    ("🔥", r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><path d="M25 3c2 8 14 13 14 26a15 15 0 0 1-30 0c0-7 4-10 6-15 2 2 3 4 3.500 7C23 17 25 10 25 3Z" fill="#f4792b"/><path d="M25 22c1 5 7 7 7 13a8 8 0 0 1-16 0c0-4 3-6 4-8 1 1 1.500 2 2 3 2-2 3-5 3-8Z" fill="#ffd24a"/></svg>"##),
    ("😂", r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><circle cx="24" cy="24" r="21" fill="#ffcf4a"/><path d="M12 20q4-5 8 0M28 20q4-5 8 0" fill="none" stroke="#5a3a12" stroke-width="2.600" stroke-linecap="round"/><path d="M12.500 27h23a11.500 11.500 0 0 1-23 0Z" fill="#5a3a12"/><path d="M17 36a9 9 0 0 1 14 0 11.500 11.500 0 0 1-14 0Z" fill="#ee5a5f"/><path d="M8 21c-6 4-7 8-5 10s6 1 6-3ZM40 21c6 4 7 8 5 10s-6 1-6-3Z" fill="#55b4f0"/></svg>"##),
    ("😮", r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><circle cx="24" cy="24" r="21" fill="#ffcf4a"/><ellipse cx="16.500" cy="19.500" rx="2.800" ry="3.800" fill="#5a3a12"/><ellipse cx="31.500" cy="19.500" rx="2.800" ry="3.800" fill="#5a3a12"/><path d="M12.500 12q4-3 7-1.500M35.500 12q-4-3-7-1.500" fill="none" stroke="#5a3a12" stroke-width="2.200" stroke-linecap="round"/><ellipse cx="24" cy="33" rx="5.500" ry="7" fill="#5a3a12"/></svg>"##),
    ("😢", r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><circle cx="24" cy="24" r="21" fill="#ffcf4a"/><ellipse cx="16.500" cy="22" rx="2.800" ry="3.600" fill="#5a3a12"/><ellipse cx="31.500" cy="22" rx="2.800" ry="3.600" fill="#5a3a12"/><path d="M11.500 15.500q4-.500 7-3.500M36.500 15.500q-4-.500-7-3.500" fill="none" stroke="#5a3a12" stroke-width="2.200" stroke-linecap="round"/><path d="M17 36q7-6 14 0" fill="none" stroke="#5a3a12" stroke-width="2.600" stroke-linecap="round"/><path d="M34 27c4 6 5 8 5 11a5 5 0 0 1-10 0c0-3 1-5 5-11Z" fill="#55b4f0"/></svg>"##),
    ("🎉", r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><path d="M15 17 31 33 5 43Z" fill="#ffcf4a"/><path d="m12 25 11 11-6 2.500-8-8ZM8 35l5 5-8 3Z" fill="#ee4a55"/><ellipse cx="23" cy="25" rx="4.500" ry="11.500" fill="#d9a62e" transform="rotate(-45 23 25)"/><path d="M26 19q-1-7 5-13M30 24q8-2 13 3" fill="none" stroke="#7d6be0" stroke-width="2.800" stroke-linecap="round"/><path d="M28 21q5-1 6-6 1-4 7-4" fill="none" stroke="#3fae5a" stroke-width="2.800" stroke-linecap="round"/><circle cx="20" cy="8" r="2.400" fill="#55b4f0"/><circle cx="42" cy="19" r="2.400" fill="#ee4a55"/><circle cx="39" cy="35" r="2.400" fill="#ffcf4a"/><circle cx="12" cy="12" r="2" fill="#ee4a55"/></svg>"##),
];
const STILL_SECONDS: f64 = 6.0; // сколько показывать фото и текст
const MAX_SIDE: u32 = 1920;
const MAX_BYTES: usize = 50 * 1024 * 1024;
/// Фоны историй: номер хранит сервер, порядок и цвета одинаковы во всех программах.
const BACKGROUNDS: [Color32; 6] = [
    Color32::from_rgb(0x2b, 0x52, 0x78),
    Color32::from_rgb(0x1f, 0x6f, 0x54),
    Color32::from_rgb(0x8a, 0x3b, 0x52),
    Color32::from_rgb(0x5b, 0x4a, 0x9c),
    Color32::from_rgb(0xa3, 0x54, 0x1f),
    Color32::from_rgb(0x20, 0x26, 0x2d),
];
#[cfg(windows)]
const DRAFT_VIDEO: &str = "story-draft";

#[derive(Default)]
pub struct Stories {
    list: Vec<Value>,
    /// Сервер прежней версии историй не знает: тогда полосы нет.
    known: bool,
    view: Option<View>,
    pub draft: Option<Draft>,
    viewers: Option<Vec<Value>>,
    deleting: Option<i64>,
}

#[derive(Default)]
struct View {
    order: Vec<i64>,
    person: usize,
    index: usize,
    id: i64,
    spent: f64,
    /// Когда нажали на историю: короткое нажатие листает, долгое держит паузу.
    pressed: Option<f64>,
    typing: bool,
    started: bool,
    reply: String,
}

pub struct Draft {
    id: u64,
    text: String,
    bg: usize,
    media: Option<Media>,
    busy: bool,
}

pub struct Media {
    pub name: String,
    pub mime: String,
    pub bytes: Vec<u8>,
    /// Превью фото; у видео его даёт проигрыватель.
    pub uri: Option<String>,
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

impl Stories {
    pub fn load(&mut self, list: Vec<Value>) {
        self.list = list;
        self.known = true;
    }

    pub fn put(&mut self, story: Value) {
        match self.list.iter_mut().find(|s| int(s, "id") == int(&story, "id")) {
            Some(old) => *old = story,
            None => self.list.push(story),
        }
    }

    pub fn drop(&mut self, id: i64) {
        self.list.retain(|s| int(s, "id") != id);
    }

    fn of(&self, user: i64, now: i64) -> Vec<&Value> {
        self.list.iter().filter(|s| int(s, "userId") == user && int(s, "expiresAt") > now).collect()
    }

    /// Чужие истории: (человек, есть ли новые). Сначала с новыми, внутри — у кого свежее.
    fn groups(&self, me: i64, now: i64) -> Vec<(i64, bool)> {
        let mut by: Vec<(i64, bool, i64)> = vec![];
        for s in self.list.iter().filter(|s| int(s, "userId") != me && int(s, "expiresAt") > now) {
            let (user, fresh, id) = (int(s, "userId"), !flag(s, "seen"), int(s, "id"));
            match by.iter_mut().find(|g| g.0 == user) {
                Some(g) => *g = (user, g.1 || fresh, g.2.max(id)),
                None => by.push((user, fresh, id)),
            }
        }
        by.sort_by_key(|g| std::cmp::Reverse((g.1, g.2)));
        by.into_iter().map(|g| (g.0, g.1)).collect()
    }

    /// Соседняя история: место человека в очереди и номер. Дальше последней — `None`.
    fn next(&self, view: &View, delta: i64, now: i64) -> Option<(usize, usize)> {
        let count = self.of(view.order[view.person], now).len() as i64;
        let index = view.index as i64 + delta;
        if (0..count).contains(&index) {
            return Some((view.person, index as usize));
        }
        let mut person = view.person as i64 + delta;
        while let Some(user) = usize::try_from(person).ok().and_then(|p| view.order.get(p)) {
            let list = self.of(*user, now);
            if !list.is_empty() {
                let index = if delta < 0 { list.len() - 1 } else { first_new(&list) };
                return Some((person as usize, index));
            }
            person += delta;
        }
        None
    }

    #[cfg(target_os = "android")]
    pub fn close(&mut self) -> bool {
        self.viewers.take().is_some() || self.deleting.take().is_some() || self.draft.take().is_some() || self.view.take().is_some()
    }
}

fn first_new(list: &[&Value]) -> usize {
    list.iter().position(|s| !flag(s, "seen")).unwrap_or(0)
}

/// Фото уменьшаем: грузится быстрее, а координаты съёмки из файла пропадают.
fn shrink(bytes: &[u8]) -> Option<Vec<u8>> {
    use image::ImageDecoder;
    let mut decoder = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_decoder().ok()?;
    let turn = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut picture = image::DynamicImage::from_decoder(decoder).ok()?;
    if picture.width().max(picture.height()) > MAX_SIDE {
        picture = picture.thumbnail(MAX_SIDE, MAX_SIDE);
    }
    picture.apply_orientation(turn);
    // у JPEG нет прозрачности: кладём на белое
    let mut flat = image::RgbaImage::from_pixel(picture.width(), picture.height(), image::Rgba([255; 4]));
    image::imageops::overlay(&mut flat, &picture.to_rgba8(), 0, 0);
    let mut out = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88);
    image::DynamicImage::ImageRgba8(flat).to_rgb8().write_with_encoder(encoder).ok()?;
    Some(out)
}

/// Вписывает размер в область, не растягивая.
pub fn fit(area: egui::Rect, size: egui::Vec2) -> egui::Rect {
    egui::Rect::from_center_size(area.center(), size * (area.width() / size.x.max(1.0)).min(area.height() / size.y.max(1.0)))
}

/// Текст по центру, самым крупным шрифтом, при котором помещается.
fn centered_text(ui: &egui::Ui, area: egui::Rect, body: &str) {
    for size in [28.0, 22.0, 18.0, 15.0, 12.0] {
        let mut job = egui::text::LayoutJob::simple(body.to_string(), FontId::new(size, theme::bold()), Color32::WHITE, area.width());
        job.halign = egui::Align::Center;
        let galley = ui.fonts(|f| f.layout_job(job));
        if galley.size().y <= area.height() || size == 12.0 {
            let top = area.center().y - (galley.size().y / 2.0).min(area.height() / 2.0);
            ui.painter().with_clip_rect(area.expand(4.0)).galley(egui::pos2(area.center().x, top), galley, Color32::WHITE);
            return;
        }
    }
}

/// Рисует реакцию; незнакомую — буквой шрифта.
pub fn reaction(ui: &egui::Ui, center: egui::Pos2, size: f32, emoji: &str) {
    match REACTIONS.iter().position(|(e, _)| *e == emoji) {
        Some(i) => egui::Image::from_bytes(format!("bytes://reaction-{i}.svg"), REACTIONS[i].1.as_bytes()).paint_at(ui, egui::Rect::from_center_size(center, egui::Vec2::splat(size))),
        None => {
            ui.painter().text(center, Align2::CENTER_CENTER, emoji, FontId::proportional(size * 0.9), Color32::WHITE);
        }
    }
}

pub fn is_video(file: &Value) -> bool {
    text(file, "mime").starts_with("video/")
}

impl App {
    /* ---------- кружки ---------- */

    pub fn stories_bar(&mut self, ui: &mut egui::Ui) {
        if !self.stories.known {
            return;
        }
        let (me, now) = (self.data.me_id(), now_ms());
        let own = !self.stories.of(me, now).is_empty();
        let groups = self.stories.groups(me, now);
        let mut open = None;
        egui::ScrollArea::horizontal().id_salt("stories").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if self.story_circle(ui, me, "Добавить", None, true) {
                    let id = self.next_tag();
                    self.stories.draft = Some(Draft { id, text: String::new(), bg: 0, media: None, busy: false });
                }
                if own && self.story_circle(ui, me, "Вы", Some(false), false) {
                    open = Some(me);
                }
                for (user, fresh) in groups {
                    let name = self.data.user_name(user);
                    if self.story_circle(ui, user, &name, Some(fresh), false) {
                        open = Some(user);
                    }
                }
            });
        });
        if let Some(user) = open {
            self.open_stories(user);
        }
    }

    fn story_circle(&mut self, ui: &mut egui::Ui, user: i64, label: &str, ring: Option<bool>, plus: bool) -> bool {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(64.0, 76.0), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return false;
        }
        if ui.rect_contains_pointer(rect) {
            ui.painter().rect_filled(rect, theme::ROUND_ROW, theme::c().raised);
        }
        let center = egui::pos2(rect.center().x, rect.top() + 28.0);
        let (name, color) = (self.data.user_name(user), theme::color(self.data.users.get(&user).and_then(|u| u["color"].as_str())));
        let image = self.avatar_file(user);
        let mut face = ui_kit::inside(ui, egui::Rect::from_center_size(center, egui::Vec2::splat(44.0)), egui::Layout::left_to_right(egui::Align::Min));
        avatar(&mut face, 44.0, &name, color, image);
        let p = ui.painter();
        if let Some(fresh) = ring {
            p.circle_stroke(center, 25.0, Stroke::new(2.0_f32, if fresh { theme::c().accent_text } else { theme::c().line_strong }));
        }
        if plus {
            let at = center + egui::vec2(16.0, 16.0);
            p.circle(at, 9.0, theme::c().accent, Stroke::new(2.0_f32, theme::c().side));
            ui_kit::paint(ui, at, 12.0, Icon::Plus, theme::c().accent_ink);
        }
        let mut job = egui::text::LayoutJob::simple_singleline(label.to_string(), FontId::proportional(12.0), if ring == Some(true) { theme::c().text } else { theme::c().soft });
        job.wrap = egui::text::TextWrapping::truncate_at_width(60.0);
        let galley = ui.fonts(|f| f.layout_job(job));
        let at = egui::pos2(rect.center().x - galley.size().x / 2.0, rect.top() + 56.0);
        ui.painter().galley(at, galley, theme::c().soft);
        // нажатие ловим поверх аватарки, иначе она забрала бы его себе
        let response = ui.interact(rect, ui.id().with(("story", user, plus)), Sense::click());
        response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(label).clicked()
    }

    /* ---------- просмотр ---------- */

    pub fn open_stories(&mut self, user: i64) {
        let (me, now) = (self.data.me_id(), now_ms());
        let order: Vec<i64> = if user == me { vec![me] } else { self.stories.groups(me, now).into_iter().map(|g| g.0).collect() };
        let Some(person) = order.iter().position(|u| *u == user) else { return };
        let index = first_new(&self.stories.of(user, now));
        let mut view = View { order, ..View::default() };
        self.turn_to(&mut view, person, index);
        self.stories.view = Some(view);
    }

    fn turn_to(&mut self, view: &mut View, person: usize, index: usize) {
        let Some(id) = self.stories.of(view.order[person], now_ms()).get(index).map(|s| int(s, "id")) else { return };
        if view.person != person {
            view.reply.clear();
        }
        (view.person, view.index, view.id) = (person, index, id);
        (view.spent, view.started, view.pressed) = (0.0, false, None);
        if let Some(s) = self.stories.list.iter_mut().find(|s| int(s, "id") == id && !flag(s, "seen")) {
            s["seen"] = json!(true);
            self.request("story_view", json!({ "id": id }), Pend::StorySeen);
        }
    }

    /// Просмотр занимает всё окно. -> открыт ли он.
    pub fn show_story(&mut self, ctx: &egui::Context) -> bool {
        let Some(mut view) = self.stories.view.take() else { return false };
        let now = now_ms();
        let list = self.stories.of(view.order[view.person], now);
        let story = match list.iter().position(|s| int(s, "id") == view.id) {
            Some(index) => {
                view.index = index;
                list[index].clone()
            }
            // эту удалили или она отжила: на её место встаёт следующая
            None => {
                let next = if view.index < list.len() {
                    Some((view.person, view.index))
                } else {
                    view.index = list.len().saturating_sub(1);
                    self.stories.next(&view, 1, now)
                };
                if let Some((person, index)) = next {
                    self.turn_to(&mut view, person, index);
                    self.stories.view = Some(view);
                    ctx.request_repaint();
                }
                return next.is_some();
            }
        };
        let count = list.len();
        let mut turn = 0;
        let mut close = false;
        let dialog = self.staff.report.is_some() || self.stories.viewers.is_some() || self.stories.deleting.is_some();
        if !dialog && !view.typing {
            ctx.input(|i| {
                close = i.key_pressed(egui::Key::Escape);
                turn = i.key_pressed(egui::Key::ArrowRight) as i64 - i.key_pressed(egui::Key::ArrowLeft) as i64;
            });
        }
        egui::CentralPanel::default().frame(egui::Frame::none().fill(theme::c().canvas)).show(ctx, |ui| {
            let full = ui.max_rect().shrink2(egui::vec2(0.0, 8.0));
            let own = int(&story, "userId") == self.data.me_id();
            let width = full.width().min((full.height() * 0.56).max(340.0));
            let card = egui::Rect::from_center_size(full.center(), egui::vec2(width, full.height()));
            let stage = egui::Rect::from_min_max(card.min, card.max - egui::vec2(0.0, if own { 64.0 } else { 112.0 }));
            let paused = dialog || view.typing || view.pressed.is_some() || crate::desktop::hidden();
            let part = self.story_stage(ui, stage, &story, &mut view, paused);
            if part >= 1.0 {
                turn = 1;
            }

            let touch = ui.interact(stage, egui::Id::new("story-stage"), Sense::click_and_drag()); // одно лишь нажатие egui забывает через 0,8 с
            let time = ui.input(|i| i.time);
            if touch.is_pointer_button_down_on() {
                view.pressed.get_or_insert(time);
            } else {
                let held = view.pressed.take().map_or(0.0, |at| time - at);
                // clicked, а не просто отпускание: нажатия на кнопки поверх истории листать не должны
                if touch.clicked() && held < 0.25 {
                    let left = touch.interact_pointer_pos().map_or(false, |p| p.x < stage.left() + stage.width() / 3.0);
                    turn = if left { -1 } else { 1 };
                }
            }
            self.story_head(ui, stage, &story, own, (view.index, count, part as f32), &mut close);
            let foot = egui::Rect::from_min_max(egui::pos2(card.left() + 12.0, stage.bottom() + 8.0), card.max - egui::vec2(12.0, 8.0));
            let mut foot = ui_kit::inside(ui, foot, egui::Layout::top_down(if own { egui::Align::Center } else { egui::Align::Min }));
            if own {
                self.story_views_button(&mut foot, &story);
            } else {
                self.story_reply(&mut foot, &story, &mut view);
            }
        });
        if turn != 0 && !close {
            match self.stories.next(&view, turn, now) {
                Some((person, index)) => self.turn_to(&mut view, person, index),
                None if turn < 0 => (view.spent, view.started) = (0.0, false),
                None => close = true,
            }
        }
        if close {
            ctx.request_repaint();
        } else {
            self.stories.view = Some(view);
        }
        true
    }

    /// Картинка, видео или текст. -> какая доля показа прошла.
    fn story_stage(&mut self, ui: &mut egui::Ui, stage: egui::Rect, story: &Value, view: &mut View, paused: bool) -> f64 {
        let body = crate::ui_chat::plain(text(story, "text")).into_owned();
        let file = &story["file"];
        let (mut ready, mut failed) = (true, false);
        let mut clip = None;
        if !file.is_object() {
            let bg = BACKGROUNDS.get(int(story, "bg") as usize).copied().unwrap_or(BACKGROUNDS[0]);
            ui.painter().rect_filled(stage, theme::ROUND_ROW, bg);
            centered_text(ui, egui::Rect::from_min_max(stage.min + egui::vec2(28.0, 84.0), stage.max - egui::vec2(28.0, 28.0)), &body);
        } else {
            ui.painter().rect_filled(stage, theme::ROUND_ROW, Color32::BLACK);
            if is_video(file) {
                (ready, failed, clip) = self.story_video(ui, stage, file, view, paused);
            } else {
                match self.image(file) {
                    Some(uri) => match egui::Image::new(uri).load_for_size(ui.ctx(), stage.size()) {
                        Ok(egui::load::TexturePoll::Ready { texture }) => egui::Image::from_texture(texture).rounding(Rounding::same(theme::ROUND_ROW)).paint_at(ui, fit(stage, texture.size)),
                        Ok(_) => ready = false,
                        Err(_) => failed = true,
                    },
                    None if matches!(self.images.get(text(file, "id")), Some(crate::app::Img::Failed)) => failed = true,
                    None => ready = false,
                }
            }
            if failed {
                ui.painter().text(stage.center(), Align2::CENTER_CENTER, "Не удалось показать", FontId::proportional(theme::BODY), theme::c().soft);
            } else if !ready {
                ui.put(egui::Rect::from_center_size(stage.center(), egui::Vec2::splat(28.0)), egui::Spinner::new());
            }
            if !body.is_empty() {
                let galley = ui.painter().layout(body, FontId::proportional(16.0), Color32::WHITE, stage.width() - 36.0);
                let height = (galley.size().y + 28.0).min(stage.height() * 0.45);
                let strip = egui::Rect::from_min_max(egui::pos2(stage.left(), stage.bottom() - height), stage.max);
                ui.painter().rect_filled(strip, Rounding { sw: theme::ROUND_ROW, se: theme::ROUND_ROW, ..Rounding::ZERO }, Color32::from_black_alpha(155));
                ui.painter().with_clip_rect(strip).galley(strip.min + egui::vec2(18.0, 14.0), galley, Color32::WHITE);
            }
        }
        if let Some(part) = clip {
            return part;
        }
        if ready && !paused {
            view.spent += ui.input(|i| i.stable_dt).min(0.1) as f64;
            ui.ctx().request_repaint();
        }
        view.spent / STILL_SECONDS
    }

    /// -> (готово, не вышло, доля показа).
    #[cfg(windows)]
    fn story_video(&mut self, ui: &mut egui::Ui, stage: egui::Rect, file: &Value, view: &mut View, paused: bool) -> (bool, bool, Option<f64>) {
        use crate::app::Video;
        let id = text(file, "id").to_string();
        if !self.videos.contains_key(&id) {
            let known = crate::video::kind(text(file, "name"), text(file, "mime")).is_some();
            self.videos.insert(id.clone(), if known { Video::Loading } else { Video::Failed });
            self.play_file(file.clone());
        }
        self.video_frame(ui.ctx(), &id);
        match self.videos.get(&id) {
            Some(Video::Ready { player, texture, .. }) => {
                if let Some(t) = texture {
                    egui::Image::from_texture((t.id(), t.size_vec2())).rounding(Rounding::same(theme::ROUND_ROW)).paint_at(ui, fit(stage, t.size_vec2()));
                }
                let mut state = player.state();
                if state.error {
                    return (true, true, None);
                }
                if !view.started {
                    view.started = true;
                    player.restart();
                    state = player.state();
                }
                let ended = !state.playing && state.duration > 0.0 && state.position >= state.duration - 0.05;
                if !ended && state.playing == paused {
                    player.toggle();
                }
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
                let part = if state.duration > 0.0 { (state.position / state.duration) as f64 } else { 0.0 };
                (true, false, Some(if ended { 1.0 } else { part.min(0.999) }))
            }
            Some(Video::Failed) => (true, true, None),
            _ => (false, false, Some(0.0)),
        }
    }

    /// В самом окне показать ролик нечем: на телефоне открывается свой проигрыватель, на Linux — браузер. Показ ждёт.
    #[cfg(not(windows))]
    fn story_video(&mut self, ui: &mut egui::Ui, stage: egui::Rect, file: &Value, view: &mut View, _paused: bool) -> (bool, bool, Option<f64>) {
        let button = egui::Rect::from_center_size(stage.center(), egui::vec2(160.0, 40.0));
        view.started = true;
        if ui.put(button, egui::Button::new(RichText::new("Смотреть видео").size(theme::BODY))).clicked() {
            self.browse_file(text(file, "id"));
        }
        (true, false, Some(0.0))
    }

    fn story_head(&mut self, ui: &mut egui::Ui, stage: egui::Rect, story: &Value, own: bool, (index, count, part): (usize, usize, f32), close: &mut bool) {
        let area = stage.shrink2(egui::vec2(12.0, 10.0));
        let step = (area.width() + 4.0) / count.max(1) as f32;
        for i in 0..count {
            let bar = egui::Rect::from_min_size(egui::pos2(area.left() + step * i as f32, area.top()), egui::vec2(step - 4.0, 3.0));
            ui.painter().rect_filled(bar, 2.0, Color32::from_white_alpha(90));
            let done = if i < index { 1.0 } else if i == index { part.clamp(0.0, 1.0) } else { 0.0 };
            ui.painter().rect_filled(egui::Rect::from_min_size(bar.min, egui::vec2(bar.width() * done, 3.0)), 2.0, Color32::WHITE);
        }
        let row = egui::Rect::from_min_size(area.min + egui::vec2(0.0, 13.0), egui::vec2(area.width(), 48.0));
        ui.painter().rect_filled(row, theme::ROUND_ROW, Color32::from_black_alpha(150));
        let user = int(story, "userId");
        let name = self.data.user_name(user);
        let color = theme::color(self.data.users.get(&user).and_then(|u| u["color"].as_str()));
        let image = self.avatar_file(user);
        let face = egui::Rect::from_min_size(row.min + egui::vec2(6.0, 6.0), egui::Vec2::splat(36.0));
        avatar(&mut ui_kit::inside(ui, face, egui::Layout::left_to_right(egui::Align::Min)), 36.0, &name, color, image);
        let names = ui.painter().with_clip_rect(egui::Rect::from_min_max(row.min, row.max - egui::vec2(92.0, 0.0)));
        names.text(row.min + egui::vec2(52.0, 6.0), Align2::LEFT_TOP, if own { "Моя история" } else { &name }, FontId::new(theme::BODY, theme::bold()), Color32::WHITE);
        names.text(row.min + egui::vec2(52.0, 26.0), Align2::LEFT_TOP, fmt_time(int(story, "createdAt")), FontId::proportional(12.0), theme::c().soft);
        let mut tools = ui_kit::inside(ui, row.shrink2(egui::vec2(4.0, 4.0)), egui::Layout::right_to_left(egui::Align::Center));
        tools.spacing_mut().item_spacing.x = 2.0;
        *close |= ui_kit::icon_button(&mut tools, Icon::Close, theme::TAP, Look::Ghost).on_hover_text("Закрыть").clicked();
        if own {
            if ui_kit::icon_button(&mut tools, Icon::Trash, theme::TAP, Look::Ghost).on_hover_text("Удалить историю").clicked() {
                self.stories.deleting = Some(int(story, "id"));
            }
        } else if ui_kit::icon_button(&mut tools, Icon::Flag, theme::TAP, Look::Ghost).on_hover_text("Пожаловаться").clicked() {
            self.open_story_report(story);
        }
    }

    fn story_views_button(&mut self, ui: &mut egui::Ui, story: &Value) {
        let views = int(story, "views");
        let label = if views > 0 { format!("Просмотров: {views}") } else { "Пока никто не посмотрел".into() };
        let button = egui::Button::new(RichText::new(label)).min_size(egui::vec2(ui.available_width(), 44.0));
        if ui.add(button).clicked() && views > 0 {
            self.request("story_views", json!({ "id": story["id"] }), Pend::StoryViews);
        }
    }

    fn story_reply(&mut self, ui: &mut egui::Ui, story: &Value, view: &mut View) {
        let id = int(story, "id");
        let current = crate::ui_chat::plain(text(story, "emoji")).into_owned();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let width = ui.available_width() / REACTIONS.len() as f32;
            for (emoji, _) in REACTIONS {
                let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 40.0), Sense::click());
                if response.hovered() || current == emoji {
                    ui.painter().rect_filled(egui::Rect::from_center_size(rect.center(), egui::vec2(44.0, 40.0)), theme::ROUND, theme::c().hover);
                }
                reaction(ui, rect.center(), 24.0, emoji);
                if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    // веб-версия шлёт сердце с невидимым знаком: одинаковый вид — одинаковая реакция
                    let sent = if emoji == "❤" { "❤\u{fe0f}" } else { emoji };
                    if let Some(s) = self.stories.list.iter_mut().find(|s| int(s, "id") == id) {
                        s["emoji"] = json!(sent);
                    }
                    self.quiet("story_view", json!({ "id": id, "emoji": sent }));
                }
            }
        });
        ui.add_space(4.0);
        let mut send = false;
        ui.horizontal(|ui| {
            let width = ui.available_width() - theme::TAP - ui.spacing().item_spacing.x;
            let field = ui.allocate_ui(egui::vec2(width, theme::TAP), |ui| ui_kit::field(ui, &mut view.reply, "Ответить лично…")).inner;
            view.typing = field.has_focus();
            send = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            send |= ui_kit::icon_button(ui, Icon::Send, theme::TAP, Look::Solid).on_hover_text("Отправить").clicked();
        });
        let body = view.reply.trim().chars().take(1000).collect::<String>();
        if !send || body.is_empty() {
            return;
        }
        let user = int(story, "userId");
        // историю видно только из переписки, так что личный чат уже есть
        let Some(channel) = self.data.channels.iter().find(|c| text(c, "kind") == "dm" && self.data.peer(c) == user).map(|c| int(c, "id")) else {
            self.toast("Личный чат не найден");
            return;
        };
        let caption = text(story, "text").split_whitespace().collect::<Vec<_>>().join(" ");
        let about = if !caption.is_empty() {
            format!("«{}»", caption.chars().take(60).collect::<String>())
        } else if is_video(&story["file"]) {
            "видео".into()
        } else {
            "фото".into()
        };
        let mut data = json!({ "channelId": channel, "text": format!("Ответ на историю ({about}):\n{body}") });
        if let Some(ttl) = self.ttl.get(&channel) {
            data["ttl"] = json!(ttl);
        }
        self.request("send", data, Pend::Send);
        view.reply.clear();
        self.toast("Ответ отправлен в личный чат");
    }

    /* ---------- окна ---------- */

    pub fn story_dialogs(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.stories.deleting {
            let (mut open, mut sure) = (true, false);
            crate::ui_dialogs::modal_small(ctx, "Удалить историю?", &mut open, |ui| {
                ui.label("Она исчезнет у всех.");
                sure = ui_kit::danger(ui, "Удалить");
            });
            if sure {
                self.quiet("story_delete", json!({ "id": id }));
            }
            if sure || !open {
                self.stories.deleting = None;
            }
        }
        if let Some(list) = self.stories.viewers.take() {
            let mut open = true;
            crate::ui_dialogs::modal_small(ctx, "Кто посмотрел", &mut open, |ui| {
                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    for v in &list {
                        let user = int(v, "userId");
                        let name = self.data.user_name(user);
                        let color = theme::color(self.data.users.get(&user).and_then(|u| u["color"].as_str()));
                        let image = self.avatar_file(user);
                        ui.horizontal(|ui| {
                            avatar(ui, 36.0, &name, color, image);
                            ui.label(&name);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(26.0), Sense::hover());
                                reaction(ui, rect.center(), 24.0, &crate::ui_chat::plain(text(v, "emoji")));
                            });
                        });
                    }
                });
            });
            if open {
                self.stories.viewers = Some(list);
            }
        }
        self.dialog_story_draft(ctx);
    }

    fn dialog_story_draft(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.stories.draft.take() else { return };
        let (mut open, mut post, mut pick, mut clear) = (true, false, false, false);
        #[cfg(windows)]
        let frame = if draft.media.as_ref().map_or(false, |m| m.uri.is_none()) {
            self.video_frame(ctx, DRAFT_VIDEO);
            match self.videos.get(DRAFT_VIDEO) {
                Some(crate::app::Video::Ready { texture: Some(t), .. }) => Some((t.id(), t.size_vec2())),
                _ => None,
            }
        } else {
            None
        };
        #[cfg(not(windows))]
        let frame: Option<(egui::TextureId, egui::Vec2)> = None;
        crate::ui_dialogs::modal_small(ctx, "Новая история", &mut open, |ui| {
            let (area, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 250.0), Sense::hover());
            ui.painter().rect_filled(area, theme::ROUND_ROW, if draft.media.is_some() { Color32::BLACK } else { BACKGROUNDS[draft.bg] });
            let typed = draft.text.chars().count();
            let (field, size, align) = match &draft.media {
                None => (area.shrink(16.0), if typed < 100 { 24.0 } else if typed < 250 { 18.0 } else { 14.0 }, egui::Align::Center),
                Some(m) => {
                    if let Some(uri) = &m.uri {
                        if let Ok(egui::load::TexturePoll::Ready { texture }) = egui::Image::new(uri.clone()).load_for_size(ui.ctx(), area.size()) {
                            egui::Image::from_texture(texture).paint_at(ui, fit(area, texture.size));
                        }
                    } else if let Some((id, size)) = frame {
                        egui::Image::from_texture((id, size)).paint_at(ui, fit(area, size));
                    } else {
                        ui.painter().text(area.center() - egui::vec2(0.0, 30.0), Align2::CENTER_CENTER, &m.name, FontId::proportional(theme::BODY), theme::c().soft);
                    }
                    let strip = egui::Rect::from_min_max(egui::pos2(area.left(), area.bottom() - 64.0), area.max);
                    ui.painter().rect_filled(strip, Rounding { sw: theme::ROUND_ROW, se: theme::ROUND_ROW, ..Rounding::ZERO }, Color32::from_black_alpha(155));
                    (strip.shrink2(egui::vec2(14.0, 8.0)), 15.0, egui::Align::Min)
                }
            };
            let mut inside = ui_kit::inside(ui, field, egui::Layout::top_down(egui::Align::Min));
            egui::ScrollArea::vertical().id_salt("story-text").max_height(field.height()).show(&mut inside, |ui| {
                ui.add_enabled(
                    !draft.busy,
                    egui::TextEdit::multiline(&mut draft.text)
                        .frame(false)
                        .char_limit(500)
                        .desired_rows(1)
                        .desired_width(field.width())
                        .min_size(field.size())
                        .margin(egui::Margin::ZERO)
                        .horizontal_align(align)
                        .vertical_align(align)
                        .font(FontId::new(size, if align == egui::Align::Center { theme::bold() } else { egui::FontFamily::Proportional }))
                        .text_color(Color32::WHITE)
                        .hint_text(RichText::new("Напишите что-нибудь…").color(Color32::from_white_alpha(190))),
                );
            });
            if draft.media.is_none() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    for (i, color) in BACKGROUNDS.iter().enumerate() {
                        let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(36.0), Sense::click());
                        ui.painter().rect_filled(rect.shrink(4.0), theme::ROUND, *color);
                        if i == draft.bg {
                            ui.painter().rect_stroke(rect.shrink(1.0), theme::ROUND_ROW, Stroke::new(1.5_f32, theme::c().accent_text));
                        }
                        if response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("Фон {}", i + 1)).clicked() {
                            draft.bg = i;
                        }
                    }
                });
            }
            ui.add_enabled_ui(!draft.busy, |ui| {
                if draft.media.is_some() {
                    clear = ui_kit::soft(ui, "Убрать файл").clicked();
                } else {
                    pick = ui_kit::soft(ui, "Фото или видео").clicked();
                }
            });
            let hint = "Увидят люди, которым вы писали в личных чатах, 24 часа. Истории не зашифрованы, в отличие от личных чатов.";
            ui.add(egui::Label::new(RichText::new(hint).size(12.0).color(theme::c().muted)).wrap());
            let full = draft.media.is_some() || !draft.text.trim().is_empty();
            post = ui_kit::primary(ui, if draft.busy { "Публикуем…" } else { "Опубликовать" }, full && !draft.busy);
        });
        if clear || !open {
            self.forget_media(&mut draft);
        }
        if pick {
            (self.picking, self.feed.picking) = (None, false); // файл из окна выбора уйдёт в историю, а не в чат
            crate::platform::pick_file();
        }
        if post {
            draft.busy = true;
            let tag = self.next_tag();
            match (&draft.media, &self.cmd) {
                (Some(m), Some(cmd)) => {
                    self.pend.insert(tag, Pend::StoryFile(draft.id));
                    let _ = cmd.send(Cmd::UploadPlain { tag, name: m.name.clone(), mime: m.mime.clone(), bytes: m.bytes.clone() });
                }
                _ => self.post_story(&draft, Value::Null),
            }
        }
        if open {
            self.stories.draft = Some(draft);
        }
    }

    fn forget_media(&mut self, draft: &mut Draft) {
        if let Some(uri) = draft.media.take().and_then(|m| m.uri) {
            self.ctx.forget_image(&uri);
        }
        #[cfg(windows)]
        self.videos.remove(DRAFT_VIDEO);
    }

    fn post_story(&mut self, draft: &Draft, file: Value) {
        self.request("story_post", json!({ "fileId": file, "text": draft.text, "bg": draft.bg }), Pend::StoryPosted(draft.id));
    }

    /// Фото или видео для публикации: фото уменьшается, лишнее отсеивается.
    pub fn read_media(&mut self, name: String, bytes: Vec<u8>) -> Result<Media, &'static str> {
        let mime = crate::app::guess_mime(&name);
        if bytes.len() > MAX_BYTES {
            Err("Файл больше 50 МБ")
        } else if mime.starts_with("video/") {
            Ok(Media { name, mime, bytes, uri: None })
        } else if mime.starts_with("image/") {
            let ready = if mime == "image/gif" { Some((name, mime, bytes)) } else { shrink(&bytes).map(|b| ("photo.jpg".into(), "image/jpeg".into(), b)) };
            ready.ok_or("Это фото не открывается, выберите другое").map(|(name, mime, bytes)| {
                let uri = format!("bytes://media-{}", self.next_tag());
                self.ctx.include_bytes(uri.clone(), bytes.clone());
                Media { name, mime, bytes, uri: Some(uri) }
            })
        } else {
            Err("Добавить можно только фото или видео")
        }
    }

    /// Файл, выбранный в окне новой истории.
    pub fn story_media(&mut self, name: String, bytes: Vec<u8>, _path: Option<&std::path::Path>) {
        let Some(mut draft) = self.stories.draft.take() else { return };
        self.forget_media(&mut draft);
        let media = self.read_media(name, bytes);
        #[cfg(windows)]
        if let (Ok(Media { uri: None, .. }), Some(path)) = (&media, _path) {
            let player = crate::video_player::Player::open(path.to_path_buf(), self.ctx.clone());
            self.videos.insert(DRAFT_VIDEO.into(), crate::app::Video::Ready { player, texture: None, seen: 0 });
        }
        match media {
            Ok(m) => draft.media = Some(m),
            Err(error) => self.toast(error),
        }
        self.stories.draft = Some(draft);
    }

    /// Файл истории или жалобы не зашифрован: его можно открыть в браузере.
    pub fn browse_file(&self, id: &str) {
        if let Some(session) = &self.session {
            let url = format!("{}/files/{id}", crate::api::base(&session.url));
            #[cfg(target_os = "android")]
            crate::platform::android::play(&[(url, String::new())], 0);
            #[cfg(not(target_os = "android"))]
            self.browse(&url);
        }
    }

    /// Только в отладочной сборке: сразу открыть истории (для снимков экрана).
    #[cfg(debug_assertions)]
    pub fn debug_story(&mut self) {
        match std::env::var("LOOMAGRAM_DEBUG_STORY").as_deref() {
            Ok("new") => self.stories.draft = Some(Draft { id: 1, text: "Сегодня в 21:00 сюрприз".into(), bg: 2, media: None, busy: false }),
            Ok("mine") => self.open_stories(self.data.me_id()),
            Ok("view") => {
                if let Some((user, _)) = self.stories.groups(self.data.me_id(), now_ms()).first().copied() {
                    self.open_stories(user);
                }
            }
            Ok(path) => {
                self.stories.draft = Some(Draft { id: 1, text: "Я на даче".into(), bg: 0, media: None, busy: false });
                if let Ok(bytes) = std::fs::read(path) {
                    self.story_media(path.into(), bytes, Some(std::path::Path::new(path)));
                }
            }
            Err(_) => {}
        }
    }

    /* ---------- ответы сервера ---------- */

    pub fn story_push(&mut self, msg: &Value) {
        match text(msg, "t") {
            "story" => self.stories.put(msg["story"].clone()),
            "story_deleted" => self.stories.drop(int(msg, "id")),
            _ => {}
        }
    }

    pub fn story_uploaded(&mut self, id: u64, file: &Value) {
        // окно могли закрыть, пока файл загружался: тогда не публикуем
        let Some(draft) = self.stories.draft.take() else { return };
        if draft.id == id {
            self.post_story(&draft, file["id"].clone());
        }
        self.stories.draft = Some(draft);
    }

    pub fn story_posted(&mut self, id: u64, story: Value) {
        self.stories.put(story);
        if let Some(mut draft) = self.stories.draft.take() {
            if draft.id == id {
                self.forget_media(&mut draft);
            } else {
                self.stories.draft = Some(draft);
            }
        }
        self.toast("История опубликована на 24 часа");
    }

    pub fn story_failed(&mut self, id: u64) {
        if let Some(draft) = self.stories.draft.as_mut().filter(|d| d.id == id) {
            draft.busy = false;
        }
    }

    pub fn story_viewers(&mut self, list: Vec<Value>) {
        if !list.is_empty() {
            self.stories.viewers = Some(list);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn story(id: i64, user: i64, seen: bool, expires: i64) -> Value {
        json!({ "id": id, "userId": user, "seen": seen, "expiresAt": expires })
    }

    #[test]
    fn order_and_steps() {
        let mut s = Stories::default();
        // я — 1; у 2 всё просмотрено, у 3 одна новая, у 4 история отжила
        s.load(vec![story(1, 1, true, 100), story(2, 3, true, 100), story(3, 3, false, 100), story(4, 2, true, 100), story(5, 4, false, 10)]);
        assert_eq!(s.groups(1, 50), vec![(3, true), (2, false)]);
        let mut v = View { order: vec![3, 2], ..View::default() };
        assert_eq!(s.next(&v, -1, 50), None, "перед первой ничего нет");
        assert_eq!(s.next(&v, 1, 50), Some((0, 1)));
        v.index = 1;
        assert_eq!(s.next(&v, 1, 50), Some((1, 0)), "дальше — следующий человек");
        (v.person, v.index) = (1, 0);
        assert_eq!(s.next(&v, -1, 50), Some((0, 1)), "назад — на последнюю историю предыдущего");
        assert_eq!(s.next(&v, 1, 50), None);
        s.drop(3);
        assert_eq!(s.groups(1, 50), vec![(2, false), (3, false)]);
    }

    #[test]
    fn photo_gets_smaller_and_loses_transparency() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(2400, 1200, image::Rgba([0, 0, 0, 0])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let out = image::load_from_memory(&shrink(png.get_ref()).unwrap()).unwrap().to_rgb8();
        assert_eq!(out.dimensions(), (1920, 960));
        assert!(out.get_pixel(5, 5).0.iter().all(|c| *c > 250), "прозрачное стало белым");
        assert!(shrink(b"not a picture").is_none());
    }
}

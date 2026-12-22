//! Переписка: шапка, облачка сообщений, поле ввода.
use crate::{
    app::{App, Pend},
    net::Cmd,
    state::{flag, int, text},
    theme,
    ui_kit::{self, Icon, Look},
    ui_side::{avatar, fmt_time},
};
use chrono::{Local, TimeZone};
use eframe::egui::{self, Align, Key, Layout, Modifiers, RichText, Rounding};
use serde_json::{json, Value};

pub enum Act {
    Reply(Value),
    Edit(i64, String),
    Delete(i64),
    /// id сообщения и было ли оно в зашифрованном чате.
    Forward(i64, bool),
    React(i64, String),
    Copy(String),
    Save(Value),
    Play(Value),
    Pin(i64),
    Vote(i64, usize),
    OpenDm(i64),
    Older(i64),
    Report(Value),
    Comments(Value),
}

const REACTIONS: [&str; 6] = ["👍", "❤", "😂", "😮", "😢", "🔥"];

fn size_text(bytes: i64) -> String {
    match bytes {
        b if b < 1024 => format!("{b} Б"),
        b if b < 1024 * 1024 => format!("{:.0} КБ", b as f64 / 1024.0),
        b => format!("{:.1} МБ", b as f64 / 1048576.0),
    }
}

/// «5 участников», у канала «5 подписчиков».
pub fn people(chat: &Value) -> String {
    let n = int(chat, "count");
    let forms = if text(chat, "kind") == "channel" { ["подписчик", "подписчика", "подписчиков"] } else { ["участник", "участника", "участников"] };
    format!("{n} {}", plural(n, forms))
}

fn content_width(ui: &egui::Ui, m: &Value, kind: &str, own: bool, video: f32, max: f32) -> f32 {
    let measure = |text: &str, size: f32, wrap: f32| ui.fonts(|f| f.layout(text.to_string(), egui::FontId::proportional(size), theme::c().text, wrap).size().x);
    let mut w: f32 = 96.0; // время и отметки
    let body = text(m, "text");
    if !body.is_empty() {
        w = w.max(measure(body, theme::BODY, max));
    }
    if !own && kind != "dm" {
        w = w.max(measure(&format!("{}", text(m, "author")), 13.0, max)).max(90.0);
    }
    if let Some(file) = m.get("file").filter(|f| f.is_object()) {
        // ширина облачка должна вмещать плитку видео, иначе своё сообщение уезжает за правый край
        w = w.max(if is_image(file) { 300.0 } else if is_video(file) { video } else { 260.0 });
    }
    if let Some(reply) = m.get("replyTo").filter(|r| r.is_object()) {
        w = w.max(measure(&text(reply, "text").chars().take(90).collect::<String>(), 13.0, max) + 18.0).max(150.0);
    }
    if let Some(poll) = m.get("poll").filter(|p| p.is_object()) {
        w = w.max(240.0).max(measure(text(poll, "question"), theme::BODY, max));
    }
    if let Some(preview) = m.get("preview").filter(|p| p.is_object()) {
        w = w.max(measure(text(preview, "title"), 13.0, max));
    }
    if m["sticker"].is_string() {
        w = w.max(128.0);
    }
    if m["forwardedFrom"].is_object() || m["comments"].is_i64() {
        w = w.max(200.0);
    }
    if let Some(list) = m["reactions"].as_array() {
        w = w.max(list.len() as f32 * 52.0);
    }
    w.min(max)
}

/// Ширина облачка, если текст и время помещаются в одну строку; иначе время уходит вниз.
fn inline_width(ui: &egui::Ui, m: &Value, ticks: bool, max: f32) -> Option<f32> {
    let body = text(m, "text");
    let extra = ["file", "poll", "preview", "replyTo"].iter().any(|k| m[*k].is_object()) || m["forwardedFrom"].is_object() || m["sticker"].is_string() || m["comments"].is_i64() || m["reactions"].as_array().map_or(false, |a| !a.is_empty());
    if extra || body.is_empty() || body.contains('\n') || body.contains("http") || flag(m, "broken") || flag(m, "plain") || !m["editedAt"].is_null() || !m["expiresAt"].is_null() {
        return None;
    }
    let text_width = ui.fonts(|f| f.layout_no_wrap(body.to_string(), egui::FontId::proportional(theme::BODY), theme::c().text).size().x);
    let meta = 36.0 + if ticks { 23.0 } else { 0.0 } + if flag(m, "sealed") { 16.0 } else { 0.0 };
    let width = text_width + meta + 12.0;
    (width <= max).then_some(width.ceil())
}

fn day_of(ms: i64) -> String {
    Local.timestamp_millis_opt(ms).single().map(|d| d.format("%d.%m.%Y").to_string()).unwrap_or_default()
}

/// Строка файла: имя, размер и «Сохранить». Длинное имя обрезается многоточием — иначе строка шире облачка
/// и растягивает всю ленту за правый край. Возвращает, нажали ли кнопку.
fn file_row(ui: &mut egui::Ui, name: &str, size: &str) -> bool {
    const BUTTON: f32 = theme::TAP + 8.0;
    ui.horizontal(|ui| {
        let room = (ui.available_width() - BUTTON).max(60.0);
        ui.vertical(|ui| {
            ui.set_width(room);
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add(egui::Label::new(RichText::new(name).family(theme::bold()).size(theme::BODY)).truncate()).on_hover_text(name);
            ui.label(RichText::new(size).size(12.0).color(theme::c().muted));
        });
        ui_kit::icon_button(ui, Icon::Download, theme::TAP, Look::Ghost).on_hover_text("Сохранить").clicked()
    })
    .inner
}

/// Значок «на весь экран»: четыре уголка.
#[cfg(windows)]
fn expand_mark(p: &egui::Painter, rect: egui::Rect, hovered: bool) {
    p.rect_filled(rect, theme::ROUND, egui::Color32::from_black_alpha(if hovered { 210 } else { 140 }));
    let stroke = egui::Stroke::new(2.0_f32, egui::Color32::WHITE);
    let c = rect.center();
    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let tip = c + egui::vec2(7.0 * x, 7.0 * y);
        p.line_segment([tip, tip - egui::vec2(5.0 * x, 0.0)], stroke);
        p.line_segment([tip, tip - egui::vec2(0.0, 5.0 * y)], stroke);
    }
}

/// Кадр, кнопка пуска, полоска и время — одинаково в облачке и на весь экран.
/// `clicks` выключают, когда нажали на значок в углу.
#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn video_screen(ui: &mut egui::Ui, rect: egui::Rect, rounding: f32, player: &crate::video_player::Player, texture: Option<&egui::TextureHandle>, response: &egui::Response, clicks: bool) {
    let painter = ui.painter_at(rect);
    let state = player.state();
    if let Some(t) = texture {
        // вписываем кадр целиком, не растягивая
        let size = t.size_vec2();
        let scale = (rect.width() / size.x).min(rect.height() / size.y);
        let image = egui::Rect::from_center_size(rect.center(), size * scale);
        egui::Image::from_texture((t.id(), size)).rounding(Rounding::same(rounding)).paint_at(ui, image);
    }
    if state.error {
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, "Не получилось воспроизвести.\nСохраните файл.", egui::FontId::proportional(theme::BODY), egui::Color32::WHITE);
        return;
    }
    if !state.playing {
        play_mark(&painter, rect.center(), response.hovered());
    }
    let bar = egui::Rect::from_min_max(egui::pos2(rect.left() + 10.0, rect.bottom() - 12.0), egui::pos2(rect.right() - 10.0, rect.bottom() - 8.0));
    let part = if state.duration > 0.0 { (state.position / state.duration).clamp(0.0, 1.0) } else { 0.0 };
    painter.rect_filled(bar, 2.0, egui::Color32::from_white_alpha(60));
    painter.rect_filled(egui::Rect::from_min_size(bar.min, egui::vec2(bar.width() * part, bar.height())), 2.0, egui::Color32::WHITE);
    let clock = |s: f32| format!("{}:{:02}", s as u32 / 60, s as u32 % 60);
    let label = format!("{} / {}", clock(state.position), clock(state.duration));
    let at = egui::pos2(rect.left() + 10.0, bar.top() - 6.0);
    let back = painter.layout_no_wrap(label, egui::FontId::proportional(12.0), egui::Color32::WHITE);
    painter.rect_filled(egui::Rect::from_min_size(at - egui::vec2(4.0, back.size().y + 2.0), back.size() + egui::vec2(8.0, 4.0)), 6.0, egui::Color32::from_black_alpha(150));
    painter.galley(at - egui::vec2(0.0, back.size().y), back, egui::Color32::WHITE);
    if clicks && response.clicked() {
        match response.interact_pointer_pos() {
            Some(p) if p.y > rect.bottom() - 26.0 => player.seek((p.x - bar.left()) / bar.width()),
            _ => player.toggle(),
        }
    }
}

pub fn play_mark(painter: &egui::Painter, center: egui::Pos2, hovered: bool) {
    painter.rect_filled(egui::Rect::from_center_size(center, egui::vec2(48.0, 48.0)), theme::ROUND_BUBBLE, egui::Color32::from_black_alpha(if hovered { 200 } else { 150 }));
    painter.add(egui::Shape::convex_polygon(vec![center + egui::vec2(-7.0, -11.0), center + egui::vec2(13.0, 0.0), center + egui::vec2(-7.0, 11.0)], egui::Color32::WHITE, egui::Stroke::NONE));
}

fn is_video(file: &Value) -> bool {
    #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
    return crate::video::kind(text(file, "name"), text(file, "mime")).is_some();
    #[cfg(any(target_os = "android", target_arch = "wasm32"))]
    {
        let _ = file;
        false
    }
}

pub fn is_image(file: &Value) -> bool {
    matches!(text(file, "mime"), "image/png" | "image/jpeg" | "image/gif" | "image/webp") && int(file, "size") < 25 * 1024 * 1024
}

/// Невидимый знак «показать как картинку» после эмодзи рисуется квадратиком: шрифту он неизвестен.
pub(crate) fn plain(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains('\u{fe0f}') {
        text.replace('\u{fe0f}', "").into()
    } else {
        text.into()
    }
}

/// Текст с рабочими ссылками.
pub fn rich_text(ui: &mut egui::Ui, body: &str) {
    let body = &*plain(body);
    if !body.contains("http://") && !body.contains("https://") && !body.contains('#') {
        ui.add(egui::Label::new(RichText::new(body).size(theme::BODY)).wrap());
        return;
    }
    for line in body.split('\n') {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (i, word) in line.split(' ').enumerate() {
                if i > 0 {
                    ui.label(" ");
                }
                if word.starts_with("http://") || word.starts_with("https://") {
                    ui.hyperlink_to(word, word);
                } else if let Some((tag, rest)) = crate::ui_alerts::split_tag(word) {
                    if ui.link(RichText::new(tag).size(theme::BODY).color(theme::c().accent_text)).clicked() {
                        crate::ui_alerts::open_tag(ui.ctx(), tag);
                    }
                    ui.label(RichText::new(rest).size(theme::BODY));
                } else {
                    ui.label(RichText::new(word).size(theme::BODY));
                }
            }
        });
    }
}

impl App {
    pub fn can_post(&self, channel: &Value) -> bool {
        if text(channel, "kind") != "channel" {
            return true;
        }
        let me = self.data.me_id();
        int(channel, "createdBy") == me || channel["admins"].as_array().map_or(false, |a| a.iter().any(|x| x.as_i64() == Some(me)))
    }

    pub fn can_manage(&self, channel: &Value) -> bool {
        let me = self.data.me_id();
        text(channel, "kind") != "dm"
            && (int(channel, "createdBy") == me || flag(&self.data.me, "isOwner") || channel["admins"].as_array().map_or(false, |a| a.iter().any(|x| x.as_i64() == Some(me))))
    }

    pub fn show_chat_header(&mut self, ui: &mut egui::Ui, id: i64) {
        let Some(channel) = self.data.channel(id).cloned() else { return };
        let kind = text(&channel, "kind").to_string();
        let title = self.data.title(&channel);
        let typing = self.data.typing_in(id);
        let sub = if !typing.is_empty() {
            format!("{} печатает…", typing.join(", "))
        } else if kind == "dm" {
            let peer = self.data.peer(&channel);
            match self.data.users.get(&peer) {
                _ if peer == self.data.me_id() => "Сообщения для себя".to_string(),
                Some(u) if flag(u, "online") => "в сети".into(),
                Some(u) if int(u, "lastSeen") > 0 => format!("был(а) в сети {}", fmt_time(int(u, "lastSeen"))),
                _ => String::new(),
            }
        } else {
            people(&channel)
        };
        let voice = self.data.voice.get(&id).copied().unwrap_or(0);
        ui.horizontal(|ui| {
            if self.narrow {
                if ui_kit::icon_button(ui, Icon::Back, theme::TAP, Look::Ghost).clicked() {
                    self.selected = None;
                }
            } else {
                ui.add_space(4.0);
            }
            // у страницы человека, как и у личного чата, за кружком стоит профиль
            let peer = if kind == "dm" { Some(self.data.peer(&channel)) } else { channel["pageOf"].as_i64() };
            let (color, image) = self.face_of(&channel);
            let face = avatar(ui, 36.0, &title, color, image);
            if let Some(p) = peer {
                if face.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Открыть страницу").clicked() {
                    self.open_profile(p);
                }
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.spacing_mut().interact_size.y = 0.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(RichText::new(&title).family(theme::bold()));
                    if peer.map_or(false, |p| self.data.users.get(&p).map_or(false, |u| flag(u, "badge"))) {
                        crate::ui_extra::badge(ui, 16.0);
                    }
                });
                let mut line = sub.clone();
                if voice > 0 {
                    line = format!("{line} · в звонке: {voice}");
                }
                let sealed = kind == "dm" && peer.map_or(false, |p| p != self.data.me_id() && !self.data.users.get(&p).map_or(false, |u| flag(u, "isBot")));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if !line.is_empty() {
                        ui.label(RichText::new(line).size(12.0).color(theme::c().muted));
                    }
                    if sealed {
                        ui.label(RichText::new("· зашифровано").size(12.0).color(theme::c().muted)).on_hover_text("Сообщения в этом чате шифруются на устройствах. Сервер их прочитать не может.");
                    }
                });
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let more = ui_kit::icon_button(ui, Icon::More, theme::TAP, Look::Ghost);
                ui_kit::menu(ui, "chat-menu", &more, |ui| {
                    if ui_kit::row(ui, Icon::Camera, "Медиа и файлы", theme::c().text) {
                        self.open_media(id);
                    }
                    self.chat_extra_menu(ui, &channel);
                    let muted = flag(&channel, "muted");
                    if ui_kit::row(ui, if muted { Icon::Bell } else { Icon::BellOff }, if muted { "Включить уведомления" } else { "Без уведомлений" }, theme::c().text) {
                        self.quiet("set_prefs", json!({ "channelId": id, "muted": !muted }));
                    }
                    if kind == "dm" && self.data.peer(&channel) != self.data.me_id() && ui_kit::row(ui, Icon::Shield, "Код безопасности", theme::c().text) {
                        self.dialogs.security = Some((id, String::new()));
                        let tag = self.next_tag();
                        self.pend.insert(tag, Pend::Fingerprint);
                        if let Some(cmd) = &self.cmd {
                            let _ = cmd.send(Cmd::Fingerprint { tag, channel_id: id });
                        }
                    }
                    if kind == "dm" && ui_kit::row(ui, Icon::Key, "Доверять новому ключу", theme::c().text) {
                        if let Some(cmd) = &self.cmd {
                            let _ = cmd.send(Cmd::Trust { channel_id: id });
                        }
                    }
                    if kind != "dm" && ui_kit::row(ui, Icon::Logout, "Выйти из чата", theme::c().danger) {
                        self.quiet("leave_chat", json!({ "channelId": id }));
                        self.selected = None;
                    }
                    if self.can_manage(&channel) && ui_kit::row(ui, Icon::Trash, "Удалить чат", theme::c().danger) {
                        self.dialogs.confirm_delete = Some(id);
                    }
                });
                if ui_kit::icon_button(ui, Icon::Search, theme::TAP, Look::Ghost).on_hover_text("Поиск в этом чате").clicked() {
                    self.dialogs.search = Some((String::new(), vec![]));
                    self.dialogs.search_scope = Some(id);
                }
                let peer = self.data.peer(&channel);
                let with_bot = kind == "dm" && self.data.users.get(&peer).map_or(false, |u| flag(u, "isBot"));
                // боту позвонить нельзя: он отвечает только сообщениями
                let callable = kind == "group" || (kind == "dm" && peer != self.data.me_id() && !with_bot);
                if callable && !self.in_call(id) {
                    let clicked = if voice > 0 && !self.narrow {
                        ui_kit::primary_short(ui, "Присоединиться", true)
                    } else {
                        ui_kit::icon_button(ui, Icon::Phone, theme::TAP, if voice > 0 { Look::Solid } else { Look::Ghost }).on_hover_text("Позвонить").clicked()
                    };
                    if clicked {
                        self.start_call(id);
                    }
                }
            });
        });
    }

    pub fn show_feed(&mut self, ui: &mut egui::Ui, id: i64) {
        let Some(channel) = self.data.channel(id).cloned() else { return };
        let kind = text(&channel, "kind").to_string();
        let peer_read = int(&channel, "peerReadId");
        let list = self.data.messages.remove(&id).unwrap_or_default();
        let more = self.data.more.get(&id).copied().unwrap_or(false);
        let mut acts: Vec<Act> = vec![];
        let now = ui.input(|i| i.time);
        let newest = list.iter().map(|m| int(m, "id")).max().unwrap_or(0);
        let born = ui.data_mut(|d| {
            let key = egui::Id::new(("born", id));
            let (seen, mut born) = d.get_temp::<(i64, Vec<(i64, f64)>)>(key).unwrap_or_default();
            born.retain(|(_, at)| now - at < theme::FAST as f64);
            if seen > 0 {
                born.extend(list.iter().map(|m| int(m, "id")).filter(|m| *m > seen).map(|m| (m, now)));
            }
            d.insert_temp(key, (seen.max(newest), born.clone()));
            born
        });
        let shown = ui_kit::appear(ui.ctx(), ("feed", id));
        let bot = if kind == "dm" { self.data.users.get(&self.data.peer(&channel)).filter(|u| flag(u, "isBot")).cloned() } else { None };
        let mut start_bot = false;
        egui::ScrollArea::vertical().id_salt(("feed", id)).auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
            ui.multiply_opacity(shown);
            ui.add_space(8.0);
            if more {
                ui.vertical_centered(|ui| {
                    if ui_kit::soft(ui, "Показать более ранние").clicked() {
                        if let Some(first) = list.first() {
                            acts.push(Act::Older(int(first, "id")));
                        }
                    }
                });
            }
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut day = String::new();
            for message in &list {
                let this_day = day_of(int(message, "createdAt"));
                if this_day != day {
                    day = this_day.clone();
                    ui.add_space(8.0);
                    ui_kit::day_pill(ui, &this_day);
                    ui.add_space(4.0);
                }
                // только что пришедшее сообщение проявляется
                let age = born.iter().find(|(m, _)| *m == int(message, "id")).map(|(_, at)| ((now - at) / theme::FAST as f64).clamp(0.0, 1.0) as f32);
                let t = age.unwrap_or(1.0);
                ui.scope(|ui| {
                    ui.multiply_opacity(t);
                    self.bubble(ui, message, &kind, peer_read, &channel, &mut acts);
                });
                ui.add_space(if kind == "channel" { 8.0 } else { 4.0 });
                if t < 1.0 {
                    ui.ctx().request_repaint();
                }
            }
            if list.is_empty() && self.ready {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    if let Some(bot) = &bot {
                        ui.label(RichText::new(text(bot, "displayName")).size(16.0).family(theme::bold()));
                        if !text(bot, "about").is_empty() {
                            ui.add(egui::Label::new(RichText::new(text(bot, "about")).color(theme::c().soft)).wrap());
                        }
                        ui.add_space(8.0);
                        if ui_kit::primary(ui, "Запустить", true) {
                            start_bot = true;
                        }
                    } else {
                        ui_kit::empty(ui, "Сообщений пока нет", "");
                    }
                });
            }
            ui.add_space(8.0);
        });
        self.data.messages.entry(id).or_default().splice(0..0, list);
        if start_bot {
            self.send_text(id, "/start".into());
        }
        for act in acts {
            self.apply(act, id);
        }
    }

    fn bubble(&mut self, ui: &mut egui::Ui, m: &Value, kind: &str, peer_read: i64, channel: &Value, acts: &mut Vec<Act>) {
        let me = self.data.me_id();
        let own = int(m, "userId") == me;
        // кружок рисуется без облачка
        let bare = text(m, "media") == "circle" && m.get("file").map_or(false, |f| f.is_object());
        let max = (ui.available_width() * 0.76).clamp(180.0, 560.0);
        let layout = if own { Layout::right_to_left(Align::Min) } else { Layout::left_to_right(Align::Min) };
        ui.with_layout(layout, |ui| {
            ui.add_space(0.0);
            let (fill, line) = if bare { (egui::Color32::TRANSPARENT, egui::Color32::TRANSPARENT) } else if own { (theme::c().own, theme::c().own_line) } else { (theme::c().raised, theme::c().line) };
            let frame = egui::Frame::none().fill(fill).stroke(egui::Stroke::new(1.0_f32, line)).rounding(theme::ROUND_BUBBLE).inner_margin(egui::Margin::symmetric(12.0, 8.0));
            let backdrop = with_backdrop(ui, egui::Id::new(("bubble", int(m, "id"))), |ui| frame
                .show(ui, |ui| {
                    // ширину облачка считаем по содержимому: разворачивающиеся строки иначе растягивают его на весь экран
                    let video = self.video_tile(text(&m["file"], "id"), 320.0).x;
                    let mut inner = content_width(ui, m, kind, own, video, max - 24.0);
                    let inline = inline_width(ui, m, own && kind == "dm", max - 24.0);
                    if let Some(line) = inline {
                        inner = if !own && kind != "dm" {
                            let name = self.data.user_name(int(m, "userId"));
                            line.max(ui.fonts(|f| f.layout_no_wrap(name, egui::FontId::proportional(13.0), theme::c().text).size().x + 4.0))
                        } else {
                            line
                        };
                    }
                    let faint = if own && !bare { theme::c().own_meta } else { theme::c().muted };
                    ui.set_width(inner);
                    // внутри выравнивания по правому краю egui разворачивает строки: возвращаем обычный порядок
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.spacing_mut().interact_size.y = 0.0;
                    if !own && kind != "dm" {
                        let author = int(m, "userId");
                        let name = self.data.user_name(author);
                        let color = theme::color(self.data.users.get(&author).and_then(|u| u.get("color")).and_then(Value::as_str));
                        let lighter = if theme::light() { egui::Color32::from_rgb(color.r().min(140), color.g().min(110), color.b().min(140)) } else { egui::Color32::from_rgb(color.r().max(120), color.g().max(120), color.b().max(120)) };
                        if ui.add(egui::Label::new(RichText::new(name).family(theme::bold()).size(13.0).color(lighter)).sense(egui::Sense::click())).clicked() {
                            acts.push(Act::OpenDm(author));
                        }
                    }
                    if let Some(from) = m.get("repost").filter(|r| r.is_object()) {
                        ui.label(RichText::new(self.repost_source(from)).size(12.0).color(faint));
                    } else if let Some(from) = m.get("forwardedFrom").filter(|f| !f.is_null()) {
                        let who = from.get("userId").and_then(Value::as_i64).map(|u| self.data.user_name(u)).unwrap_or_else(|| text(from, "name").to_string());
                        ui.label(RichText::new(format!("↪ Переслано от {who}")).size(12.0).color(faint));
                    }
                    if let Some(reply) = m.get("replyTo").filter(|r| r.is_object()) {
                        let quote = egui::Frame::none().inner_margin(egui::Margin { left: 10.0, right: 0.0, top: 0.0, bottom: 0.0 }).show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.label(RichText::new(self.data.user_name(int(reply, "userId"))).size(13.0).family(theme::bold()).color(theme::c().soft));
                            let quoted: String = text(reply, "text").chars().take(90).collect();
                            ui.label(RichText::new(if quoted.is_empty() { "Вложение".to_string() } else { quoted }).size(13.0).color(faint));
                        });
                        let bar = quote.response.rect;
                        ui.painter().rect_filled(bar.with_max_x(bar.min.x + 2.0), 1.0, theme::c().accent_text);
                    }
                    self.attachments(ui, m, faint, false, acts);
                    let body = text(m, "text");
                    if inline.is_none() && !body.is_empty() {
                        if flag(m, "broken") {
                            ui.label(RichText::new(body).color(faint));
                        } else {
                            rich_text(ui, body);
                        }
                    }
                    link_card(ui, m, faint);
                    let mut chips: Vec<(String, usize, bool)> = vec![];
                    for r in m["reactions"].as_array().into_iter().flatten() {
                        let users = r["userIds"].as_array().cloned().unwrap_or_default();
                        if !users.is_empty() {
                            chips.push((text(r, "emoji").to_string(), users.len(), users.iter().any(|u| u.as_i64() == Some(me))));
                        }
                    }
                    if !chips.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for (emoji, n, mine) in chips {
                                let line = if mine { theme::c().accent_text } else if own { theme::c().own_line } else { theme::c().line_strong };
                                let ink = if mine { theme::c().accent_text } else { theme::c().text };
                                let count = ui.painter().layout_no_wrap(n.to_string(), egui::FontId::proportional(13.0), ink);
                                let (rect, response) = ui.allocate_exact_size(egui::vec2(count.size().x + 38.0, 28.0), egui::Sense::click());
                                let fill = if response.hovered() { theme::c().hover } else { egui::Color32::TRANSPARENT };
                                ui.painter().rect(rect, theme::ROUND, fill, egui::Stroke::new(1.0_f32, line));
                                crate::ui_stories::reaction(ui, rect.left_center() + egui::vec2(16.0, 0.0), 16.0, &plain(&emoji));
                                ui.painter().galley(egui::pos2(rect.left() + 30.0, rect.center().y - count.size().y / 2.0), count, ink);
                                if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                    acts.push(Act::React(int(m, "id"), emoji));
                                }
                            }
                        });
                    }
                    // время и отметки — в правом нижнем углу; у короткого сообщения в той же строке, что и текст
                    let marks = |ui: &mut egui::Ui| {
                        use crate::ui_kit::paint;
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if own && kind == "dm" {
                            let read = peer_read >= int(m, "id");
                            let color = if read { theme::c().accent_text } else { faint };
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 13.0), egui::Sense::hover());
                            paint(ui, rect.center() - egui::vec2(3.0, 0.0), 14.0, Icon::Check, color);
                            if read {
                                paint(ui, rect.center() + egui::vec2(3.0, 0.0), 14.0, Icon::Check, color);
                            }
                        }
                        let mut meta = fmt_clock(int(m, "createdAt"));
                        if !m["editedAt"].is_null() {
                            meta = format!("изм. {meta}");
                        }
                        if !m["expiresAt"].is_null() {
                            meta = format!("исчезнет · {meta}");
                        }
                        ui.label(RichText::new(meta).size(12.0).color(faint));
                        if let Some(views) = m["views"].as_i64().filter(|n| *n > 0) {
                            ui.label(RichText::new(views.to_string()).size(12.0).color(faint));
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 13.0), egui::Sense::hover());
                            paint(ui, rect.center(), 14.0, Icon::Eye, faint);
                        }
                        if flag(m, "sealed") {
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(11.0, 13.0), egui::Sense::hover());
                            paint(ui, rect.center(), 12.0, Icon::Lock, faint);
                        } else if flag(m, "plain") {
                            ui.label(RichText::new("не зашифровано").size(12.0).color(theme::c().danger));
                        }
                    };
                    if inline.is_some() {
                        ui.horizontal(|ui| {
                            ui.add(egui::Label::new(RichText::new(body).size(theme::BODY)).extend());
                            let rest = egui::vec2(ui.available_width(), 18.0);
                            ui.allocate_ui_with_layout(rest, Layout::right_to_left(Align::Max), marks);
                        });
                    } else {
                        ui.allocate_ui_with_layout(egui::vec2(inner, 16.0), Layout::right_to_left(Align::Center), marks);
                    }
                    if let Some(n) = m["comments"].as_i64() {
                        if comments_line(ui, n) {
                            acts.push(Act::Comments(m.clone()));
                        }
                    }
                    });
                })
                .response
                .rect);
            backdrop.context_menu(|ui| {
                ui.set_min_width(252.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for emoji in REACTIONS {
                        let (rect, response) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::click());
                        if response.hovered() {
                            ui.painter().rect_filled(rect, theme::ROUND, theme::c().hover);
                        }
                        crate::ui_stories::reaction(ui, rect.center(), 24.0, emoji);
                        if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            acts.push(Act::React(int(m, "id"), emoji.to_string()));
                            ui.close_menu();
                        }
                    }
                });
                ui.separator();
                let mut done = false;
                if ui_kit::row(ui, Icon::Reply, "Ответить", theme::c().text) {
                    acts.push(Act::Reply(m.clone()));
                    done = true;
                }
                if !text(m, "text").is_empty() && ui_kit::row(ui, Icon::Copy, "Копировать текст", theme::c().text) {
                    acts.push(Act::Copy(text(m, "text").to_string()));
                    done = true;
                }
                if own && !text(m, "text").is_empty() && m.get("poll").map_or(true, Value::is_null) && ui_kit::row(ui, Icon::Pencil, "Изменить", theme::c().text) {
                    acts.push(Act::Edit(int(m, "id"), text(m, "text").to_string()));
                    done = true;
                }
                if m.get("poll").map_or(true, Value::is_null) && m["expiresAt"].is_null() && ui_kit::row(ui, Icon::Send, "Переслать", theme::c().text) {
                    acts.push(Act::Forward(int(m, "id"), flag(m, "sealed")));
                    done = true;
                }
                if kind != "dm" && self.can_manage(channel) && ui_kit::row(ui, Icon::Pin, "Закрепить", theme::c().text) {
                    acts.push(Act::Pin(int(m, "id")));
                    done = true;
                }
                if !own && ui_kit::row(ui, Icon::Flag, "Пожаловаться", theme::c().text) {
                    acts.push(Act::Report(m.clone()));
                    done = true;
                }
                if (own || self.can_manage(channel)) && ui_kit::row(ui, Icon::Trash, "Удалить", theme::c().danger) {
                    acts.push(Act::Delete(int(m, "id")));
                    done = true;
                }
                if done {
                    ui.close_menu();
                }
            });
        });
    }

    /// Файл, стикер и опрос сообщения: одинаково в облачке и в ленте (`post`).
    pub fn attachments(&mut self, ui: &mut egui::Ui, m: &Value, faint: egui::Color32, post: bool, acts: &mut Vec<Act>) {
        if let Some(file) = m.get("file").filter(|f| f.is_object()) {
            match text(m, "media") {
                "circle" => self.circle_view(ui, m, faint),
                "voice" => self.voice_view(ui, m, faint),
                _ => self.file_view(ui, file, post, acts),
            }
        }
        if let Some(sticker) = m.get("sticker").and_then(Value::as_str) {
            self.show_sticker(ui, sticker);
        }
        if let Some(poll) = m.get("poll").filter(|p| p.is_object()) {
            if let Some(option) = poll_view(ui, poll, self.data.me_id()) {
                acts.push(Act::Vote(int(m, "id"), option));
            }
        }
    }

    fn file_view(&mut self, ui: &mut egui::Ui, file: &Value, post: bool, acts: &mut Vec<Act>) {
        if is_image(file) {
            match self.image(file) {
                Some(uri) => {
                    let response = ui.add(egui::Image::new(uri).fit_to_original_size(1.0).max_width(ui.available_width().min(560.0)).max_height(400.0).rounding(Rounding::same(theme::ROUND_ROW)).sense(egui::Sense::click()));
                    if response.clicked() {
                        acts.push(Act::Save(file.clone()));
                    }
                    response.on_hover_text("Нажмите, чтобы сохранить");
                }
                None => {
                    if matches!(self.images.get(text(file, "id")), Some(crate::app::Img::Failed)) {
                        ui.label(RichText::new("Не удалось загрузить картинку").color(theme::c().muted));
                    } else {
                        ui.spinner();
                    }
                }
            }
            return;
        }
        if is_video(file) {
            self.video_view(ui, file, acts);
            if post {
                return; // в ленте «Сохранить» стоит в меню поста
            }
        }
        if file_row(ui, text(file, "name"), &size_text(int(file, "size"))) {
            acts.push(Act::Save(file.clone()));
        }
    }

    /// Видео в облачке: на Windows играет на месте, на Linux открывается в системном проигрывателе.
    fn video_view(&mut self, ui: &mut egui::Ui, file: &Value, acts: &mut Vec<Act>) {
        let width = ui.available_width().min(560.0);
        #[cfg(not(windows))]
        {
            let (rect, response) = ui.allocate_exact_size(egui::vec2(width, width * 0.56), egui::Sense::click());
            ui.painter().rect_filled(rect, Rounding::same(theme::ROUND_ROW), egui::Color32::BLACK);
            play_mark(ui.painter(), rect.center(), response.hovered());
            if response.on_hover_text("Смотреть в проигрывателе").clicked() {
                acts.push(Act::Play(file.clone()));
            }
        }
        #[cfg(windows)]
        {
            use crate::app::Video;
            let id = text(file, "id").to_string();
            // превью нужно само: скачиваем, как только плитка показалась (файлы не больше 50 МБ)
            if !self.videos.contains_key(&id) && ui.is_rect_visible(egui::Rect::from_min_size(ui.cursor().min, egui::vec2(width, 180.0))) {
                self.videos.insert(id.clone(), Video::Loading);
                acts.push(Act::Play(file.clone()));
            }
            self.video_frame(ui.ctx(), &id);
            let (rect, response) = ui.allocate_exact_size(self.video_tile(&id, width), egui::Sense::click());
            ui.painter_at(rect).rect_filled(rect, Rounding::same(theme::ROUND_ROW), egui::Color32::BLACK);
            match self.videos.get(&id) {
                Some(Video::Ready { player, texture, .. }) => {
                    let corner = egui::Rect::from_min_size(egui::pos2(rect.right() - 38.0, rect.top() + 8.0), egui::vec2(30.0, 30.0));
                    let expand = response.clicked() && response.interact_pointer_pos().map_or(false, |p| corner.contains(p));
                    let open = expand || response.double_clicked();
                    video_screen(ui, rect, theme::ROUND_ROW, player, texture.as_ref(), &response, !expand);
                    expand_mark(&ui.painter_at(rect), corner, response.hover_pos().map_or(false, |p| corner.contains(p)));
                    if open {
                        self.open_theater(ui.ctx(), id);
                    }
                }
                Some(Video::Failed) => {
                    ui.painter_at(rect).text(rect.center(), egui::Align2::CENTER_CENTER, "Не удалось загрузить.\nНажмите, чтобы повторить", egui::FontId::proportional(theme::BODY), egui::Color32::WHITE);
                    if response.clicked() {
                        self.videos.remove(&id);
                    }
                }
                _ => {
                    ui.put(egui::Rect::from_center_size(rect.center(), egui::vec2(28.0, 28.0)), egui::Spinner::new());
                }
            }
        }
    }

    /// Размер плитки ролика не шире `width`: по кадру, а пока его нет — обычный широкий.
    fn video_tile(&self, _id: &str, width: f32) -> egui::Vec2 {
        #[cfg(windows)]
        if let Some(crate::app::Video::Ready { texture: Some(t), .. }) = self.videos.get(_id) {
            let size = t.size_vec2();
            return (size * (width / size.x.max(1.0)).min(400.0 / size.y.max(1.0))).max(egui::vec2(160.0, 120.0));
        }
        egui::vec2(width, width * 0.56)
    }

    /// Забирает свежий кадр в текстуру и отмечает, что ролик на экране. Возвращает размер кадра.
    #[cfg(windows)]
    pub fn video_frame(&mut self, ctx: &egui::Context, id: &str) -> Option<egui::Vec2> {
        let Some(crate::app::Video::Ready { player, texture, seen }) = self.videos.get_mut(id) else { return None };
        *seen = ctx.cumulative_pass_nr();
        if let Some(frame) = player.take_frame() {
            match texture {
                Some(t) => t.set(frame, egui::TextureOptions::LINEAR),
                None => *texture = Some(ctx.load_texture(format!("video-{id}"), frame, egui::TextureOptions::LINEAR)),
            }
        }
        texture.as_ref().map(|t| t.size_vec2())
    }

    #[cfg(windows)]
    fn open_theater(&mut self, ctx: &egui::Context, id: String) {
        self.theater = Some(id);
        // пробел должен управлять роликом, а не печататься в поле сообщения
        ctx.memory_mut(|m| {
            if let Some(focused) = m.focused() {
                m.surrender_focus(focused);
            }
        });
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
    }

    /// Ролик на весь экран: Esc или крестик — назад, пробел — пауза.
    #[cfg(windows)]
    pub fn show_theater(&mut self, ctx: &egui::Context) {
        let Some(id) = self.theater.clone() else { return };
        self.video_frame(ctx, &id);
        let (escape, space) = ctx.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, egui::Key::Escape), i.consume_key(egui::Modifiers::NONE, egui::Key::Space)));
        let mut close = escape;
        match self.videos.get(&id) {
            Some(crate::app::Video::Ready { player, texture, .. }) => {
                if space {
                    player.toggle();
                }
                egui::Area::new(egui::Id::new("theater")).fixed_pos(ctx.screen_rect().min).order(egui::Order::Foreground).show(ctx, |ui| {
                    let screen = ctx.screen_rect();
                    let response = ui.allocate_response(screen.size(), egui::Sense::click());
                    ui.painter().rect_filled(screen, 0.0, egui::Color32::BLACK);
                    let corner = egui::Rect::from_min_size(egui::pos2(screen.right() - 52.0, screen.top() + 12.0), egui::vec2(40.0, 40.0));
                    let on_cross = |p: egui::Pos2| corner.contains(p);
                    let cross = response.clicked() && response.interact_pointer_pos().map_or(false, on_cross);
                    close |= cross || response.double_clicked();
                    video_screen(ui, screen, 0.0, player, texture.as_ref(), &response, !cross);
                    let p = ui.painter();
                    p.circle_filled(corner.center(), 20.0, egui::Color32::from_black_alpha(if response.hover_pos().map_or(false, on_cross) { 220 } else { 150 }));
                    let (c, stroke) = (corner.center(), egui::Stroke::new(2.0_f32, egui::Color32::WHITE));
                    p.line_segment([c + egui::vec2(-7.0, -7.0), c + egui::vec2(7.0, 7.0)], stroke);
                    p.line_segment([c + egui::vec2(-7.0, 7.0), c + egui::vec2(7.0, -7.0)], stroke);
                });
            }
            _ => close = true,
        }
        if close {
            self.theater = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
    }

    /// Скачивает ролик и открывает его: на Windows в своём проигрывателе, на Linux в системном.
    pub fn play_file(&mut self, file: Value) {
        #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
        if let Some(ext) = crate::video::kind(text(&file, "name"), text(&file, "mime")) {
            let tag = self.next_tag();
            self.plays.insert(tag, (text(&file, "id").to_string(), ext));
            #[cfg(not(windows))]
            self.toast("Загружаем видео…");
            if let Some(cmd) = &self.cmd {
                let _ = cmd.send(Cmd::Download { tag, file });
            }
        }
        #[cfg(any(target_os = "android", target_arch = "wasm32"))]
        let _ = file;
    }

    pub fn apply(&mut self, act: Act, channel: i64) {
        match act {
            Act::Reply(m) => self.reply_to = Some(m),
            Act::Edit(id, body) => {
                self.editing = Some(id);
                self.reply_to = None;
                self.drafts.insert(channel, body);
            }
            Act::Forward(id, sealed) => self.dialogs.extra = Some(crate::ui_extra::Extra::Forward(id, sealed)),
            Act::Delete(id) => self.quiet("delete", json!({ "messageId": id })),
            Act::React(id, emoji) => self.quiet("react", json!({ "messageId": id, "emoji": emoji })),
            Act::Pin(id) => self.quiet("pin", json!({ "channelId": channel, "messageId": id })),
            Act::Vote(id, option) => self.quiet("vote", json!({ "messageId": id, "option": option })),
            Act::OpenDm(user) => self.request("open_dm", json!({ "userId": user }), Pend::Open),
            Act::Older(before) => self.load_history(channel, Some(before)),
            Act::Report(m) => self.open_report(&m),
            Act::Comments(m) => self.open_comments(m),
            Act::Copy(body) => {
                crate::platform::copy(&body);
            }
            Act::Play(file) => self.play_file(file),
            Act::Save(file) => {
                let tag = self.next_tag();
                self.saves.insert(tag, text(&file, "name").to_string());
                if let Some(cmd) = &self.cmd {
                    let _ = cmd.send(Cmd::Download { tag, file });
                }
            }
        }
    }

    /// Команды всех ботов этого чата: (команда, описание).
    fn bot_commands(&self, id: i64) -> Vec<(String, String)> {
        let Some(channel) = self.data.channel(id) else { return vec![] };
        let mut out: Vec<(String, String)> = vec![];
        for member in channel["members"].as_array().into_iter().flatten().filter_map(Value::as_i64) {
            let Some(bot) = self.data.users.get(&member).filter(|u| flag(u, "isBot")) else { continue };
            for item in bot["commands"].as_array().into_iter().flatten() {
                let command = text(item, "command").to_string();
                if !command.is_empty() && !out.iter().any(|(c, _)| *c == command) {
                    out.push((command, text(item, "description").to_string()));
                }
            }
        }
        out
    }

    pub fn show_composer(&mut self, ui: &mut egui::Ui, id: i64) {
        let Some(channel) = self.data.channel(id).cloned() else { return };
        if !self.can_post(&channel) {
            ui.add_space(12.0);
            ui.vertical_centered(|ui| ui.label(RichText::new("В этом канале пишет только его автор").color(theme::c().muted)));
            ui.add_space(12.0);
            return;
        }
        ui.add_space(12.0);
        let peer = self.data.peer(&channel);
        if text(&channel, "kind") == "dm" && self.data.blocked.contains(&peer) {
            if ui_kit::primary(ui, "Разблокировать", true) {
                self.quiet("set_block", json!({ "userId": peer, "value": false }));
            }
            ui.add_space(12.0);
            return;
        }
        let mut close_reply = false;
        let mut close_edit = false;
        if let Some(reply) = self.reply_to.clone() {
            let who = self.data.user_name(int(&reply, "userId"));
            let quoted: String = text(&reply, "text").chars().take(70).collect();
            bar(ui, &format!("Ответ для {who}"), &quoted, &mut close_reply);
        }
        if let Some(ttl) = self.ttl.get(&id).copied() {
            let mut off = false;
            bar(ui, "Исчезающие сообщения", crate::ui_extra::ttl_label(ttl), &mut off);
            if off {
                self.ttl.remove(&id);
            }
        }
        if let Some((_, at)) = self.send_at.filter(|(channel, _)| *channel == id) {
            let mut off = false;
            bar(ui, "Отложенная отправка", &crate::ui_extra::fmt_full(at), &mut off);
            if off {
                self.send_at = None;
            }
        }
        if self.editing.is_some() {
            bar(ui, "Изменение сообщения", "", &mut close_edit);
        }
        if close_reply {
            self.reply_to = None;
        }
        if close_edit {
            self.editing = None;
            self.drafts.remove(&id);
        }
        if self.voices.recording(id) {
            self.record_bar(ui);
            ui.add_space(12.0);
            return;
        }
        let mut draft = self.drafts.remove(&id).unwrap_or_default();
        let field = egui::Id::new(("composer", id));
        let commands = self.bot_commands(id);
        if draft.starts_with('/') && !draft.contains(' ') && self.editing.is_none() {
            let typed = draft[1..].to_lowercase();
            let shown: Vec<&(String, String)> = commands.iter().filter(|(command, _)| command.starts_with(&typed)).collect();
            if !shown.is_empty() {
                egui::Frame::none().fill(theme::c().side).stroke(egui::Stroke::new(1.0_f32, theme::c().line)).rounding(theme::ROUND_ROW).inner_margin(egui::Margin::same(8.0)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (command, description) in shown.into_iter().take(8) {
                        let label = egui::Button::new(RichText::new(format!("/{command}")).family(theme::bold()).size(theme::BODY)).frame(false);
                        let row = ui.horizontal(|ui| {
                            let clicked = ui.add(label).clicked();
                            ui.label(RichText::new(description).color(theme::c().muted).size(13.0));
                            clicked
                        });
                        if row.inner {
                            draft = format!("/{command} ");
                            ui.memory_mut(|m| m.request_focus(field));
                        }
                    }
                });
                ui.add_space(4.0);
            }
        }
        let focused = ui.memory(|m| m.has_focus(field));
        let enter = focused && ui.input_mut(|i| !i.modifiers.shift && i.consume_key(Modifiers::NONE, Key::Enter));
        let mut attach = false;
        let mut send = false;
        let mut poll = false;
        let mut sticker = None;
        let recordable = draft.trim().is_empty() && self.editing.is_none();
        let line = if focused { theme::c().line_strong } else { theme::c().line };
        egui::Frame::none().fill(theme::c().deep).stroke(egui::Stroke::new(1.0_f32, line)).rounding(theme::ROUND_ROW).inner_margin(egui::Margin::same(4.0)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            // кнопки прижаты к низу поля: его высоту знаем с прошлого кадра
            let tall = egui::Id::new(("composer-height", id));
            let height = ui.data(|d| d.get_temp::<f32>(tall)).unwrap_or(theme::TAP);
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), height), Layout::left_to_right(Align::Max), |ui| {
                ui.set_min_height(height);
                let clip = ui_kit::icon_button(ui, Icon::Clip, theme::TAP, Look::Ghost).on_hover_text("Прикрепить");
                ui_kit::menu_above(ui, "attach-menu", &clip, |ui| {
                    if ui_kit::row(ui, Icon::File, "Фото или файл", theme::c().text) {
                        attach = true;
                    }
                    if ui_kit::row(ui, Icon::Check, "Опрос", theme::c().text) {
                        poll = true;
                    }
                    if ui_kit::row(ui, Icon::Send, "Отправить позже", theme::c().text) {
                        let when = (Local::now() + chrono::Duration::hours(1)).format("%d.%m.%Y %H:%M").to_string();
                        self.dialogs.extra = Some(crate::ui_extra::Extra::Schedule { channel: id, when });
                    }
                    if ui_kit::row(ui, Icon::Trash, "Исчезающие сообщения", theme::c().text) {
                        self.dialogs.extra = Some(crate::ui_extra::Extra::Ttl(id));
                    }
                    if ui_kit::row(ui, Icon::File, "Отложенные", theme::c().text) {
                        self.open_scheduled(id);
                    }
                });
                let slash = !commands.is_empty() && draft.is_empty();
                // справа от ввода: стикеры, затем запись (две кнопки) или отправка; поля самого ввода (по 4) в ширину не входят
                let buttons = 2.0 + recordable as u8 as f32 + slash as u8 as f32;
                let width = ui.available_width() - (theme::TAP + ui.spacing().item_spacing.x) * buttons - 8.0;
                let edit = egui::TextEdit::multiline(&mut draft)
                    .id(field)
                    .hint_text(RichText::new("Сообщение").color(theme::c().muted))
                    .frame(false)
                    .desired_rows(1)
                    .desired_width(width)
                    .margin(egui::vec2(4.0, 8.0))
                    .font(egui::FontId::proportional(theme::BODY))
                    .lock_focus(true);
                let response = ui.add(edit);
                ui.data_mut(|d| d.insert_temp(tall, (response.rect.height() + 16.0).max(theme::TAP)));
                if response.changed() && self.last_typing.elapsed().as_secs() >= 3 && !draft.is_empty() {
                    self.last_typing = crate::rt::Instant::now();
                    self.quiet("typing", json!({ "channelId": id }));
                }
                if slash {
                    let slash = egui::Button::new(RichText::new("/").size(20.0).color(theme::c().soft)).frame(false).min_size(egui::vec2(theme::TAP, theme::TAP));
                    if ui.add(slash).on_hover_text("Команды бота").clicked() {
                        draft = "/".into();
                        ui.memory_mut(|m| m.request_focus(field));
                    }
                }
                let smile = ui_kit::icon_button(ui, Icon::Smile, theme::TAP, Look::Ghost).on_hover_text("Стикеры");
                let popup = egui::Id::new("sticker-popup");
                if smile.clicked() {
                    ui.memory_mut(|m| m.toggle_popup(popup));
                }
                egui::popup::popup_above_or_below_widget(ui, popup, &smile, egui::AboveOrBelow::Above, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                    ui.set_min_width(310.0);
                    egui::ScrollArea::vertical().max_height(380.0).min_scrolled_height(380.0).show(ui, |ui| {
                        sticker = crate::stickers::picker(ui).map(String::from);
                        if let Some(own) = self.pick_own_sticker(ui) {
                            sticker = Some(own);
                        }
                    });
                });
                if recordable {
                    if ui_kit::icon_button(ui, Icon::Camera, theme::TAP, Look::Ghost).on_hover_text("Записать кружок").clicked() {
                        self.start_circle(id);
                    }
                    if ui_kit::icon_button(ui, Icon::Mic, theme::TAP, Look::Ghost).on_hover_text("Записать голосовое").clicked() {
                        self.start_voice(id);
                    }
                } else if ui_kit::icon_button(ui, Icon::Send, theme::TAP, Look::Solid).on_hover_text("Отправить").clicked() {
                    send = true;
                }
            });
        });
        if poll {
            self.dialogs.poll = Some((id, String::new(), vec![String::new(), String::new()], false));
        }
        if let Some(name) = sticker {
            self.send_sticker(id, &name);
        }
        if enter && !draft.trim().is_empty() {
            send = true;
        }
        if send {
            let body = draft.trim().to_string();
            draft.clear();
            self.send_text(id, body);
            ui.memory_mut(|m| m.request_focus(field));
        }
        if draft.is_empty() {
            self.drafts.remove(&id);
        } else {
            self.drafts.insert(id, draft);
        }
        if attach {
            self.picking = Some(id);
            self.feed.picking = false;
            crate::platform::pick_file();
        }
        ui.add_space(12.0);
    }
}

/// Рисует облачко поверх области, которая ловит правую кнопку и долгое нажатие. Область заявляется
/// раньше содержимого (по прошлому размеру), иначе она легла бы сверху и забирала нажатия у кнопок.
fn with_backdrop(ui: &mut egui::Ui, id: egui::Id, body: impl FnOnce(&mut egui::Ui) -> egui::Rect) -> egui::Response {
    let last = ui.data(|d| d.get_temp::<egui::Rect>(id)).unwrap_or(egui::Rect::NOTHING);
    let backdrop = ui.interact(last, id, egui::Sense::click());
    // выделяемый текст перехватил бы нажатие, и меню над ним не открывалось бы
    let selectable = std::mem::replace(&mut ui.style_mut().interaction.selectable_labels, false);
    let rect = body(ui);
    ui.style_mut().interaction.selectable_labels = selectable;
    ui.data_mut(|d| d.insert_temp(id, rect));
    backdrop
}

/// Нужная форма слова после числа: 1 участник, 2 участника, 5 участников.
pub fn plural(n: i64, forms: [&'static str; 3]) -> &'static str {
    match (n % 10, n % 100) {
        (1, rest) if rest != 11 => forms[0],
        (2..=4, rest) if !(12..=14).contains(&rest) => forms[1],
        _ => forms[2],
    }
}

/// Опрос: доля голосов видна заливкой строки. -> выбранный вариант.
fn poll_view(ui: &mut egui::Ui, poll: &Value, me: i64) -> Option<usize> {
    ui.add(egui::Label::new(RichText::new(text(poll, "question")).family(theme::bold())).wrap());
    let options = poll["options"].as_array().map(Vec::as_slice).unwrap_or_default();
    let votes = |o: &Value| o["userIds"].as_array().map_or(0, Vec::len);
    let total: usize = options.iter().map(votes).sum();
    let mut picked = None;
    for (i, option) in options.iter().enumerate() {
        let mine = option["userIds"].as_array().map_or(false, |a| a.iter().any(|x| x.as_i64() == Some(me)));
        let width = ui.available_width();
        let label = ui.painter().layout(text(option, "text").to_string(), egui::FontId::proportional(theme::BODY), theme::c().text, width - 84.0);
        let (rect, response) = ui.allocate_exact_size(egui::vec2(width, (label.size().y + 16.0).max(theme::TAP)), egui::Sense::click());
        let line = if mine { theme::c().accent_text } else if response.hovered() { theme::c().line_strong } else { theme::c().line };
        ui.painter().rect_filled(rect, theme::ROUND, theme::c().deep);
        if total > 0 {
            let part = rect.width() * votes(option) as f32 / total as f32;
            ui.painter().with_clip_rect(rect.with_max_x(rect.min.x + part).intersect(ui.clip_rect())).rect_filled(rect, theme::ROUND, if mine { theme::c().own_line } else { theme::c().hover });
        }
        ui.painter().rect_stroke(rect, theme::ROUND, egui::Stroke::new(1.0_f32, line));
        if mine {
            ui_kit::paint(ui, rect.left_center() + egui::vec2(16.0, 0.0), 14.0, Icon::Check, theme::c().accent_text);
        }
        ui.painter().galley(egui::pos2(rect.left() + 32.0, rect.center().y - label.size().y / 2.0), label, theme::c().text);
        ui.painter().text(rect.right_center() - egui::vec2(12.0, 0.0), egui::Align2::RIGHT_CENTER, votes(option).to_string(), egui::FontId::proportional(13.0), theme::c().muted);
        if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            picked = Some(i);
        }
    }
    picked
}

/// Заголовок и описание страницы по ссылке из текста.
pub fn link_card(ui: &mut egui::Ui, m: &Value, faint: egui::Color32) {
    let Some(preview) = m.get("preview").filter(|p| p.is_object()) else { return };
    ui.add(egui::Label::new(RichText::new(text(preview, "title")).family(theme::bold()).size(13.0)).wrap());
    let about = text(preview, "description");
    if !about.is_empty() {
        ui.add(egui::Label::new(RichText::new(about).size(13.0).color(faint)).wrap());
    }
}

/// Подпись к комментариям: «3 комментария» или приглашение написать первый.
pub fn comments_label(n: i64) -> String {
    if n > 0 { format!("{n} {}", plural(n, ["комментарий", "комментария", "комментариев"])) } else { "Комментировать".into() }
}

/// Строка под постом канала. -> нажали ли.
fn comments_line(ui: &mut egui::Ui, n: i64) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), egui::Sense::click());
    ui.painter().hline(rect.x_range(), rect.top(), egui::Stroke::new(1.0_f32, theme::c().line_strong));
    let ink = if response.hovered() { theme::c().text } else { theme::c().accent_text };
    ui_kit::paint(ui, egui::pos2(rect.left() + 8.0, rect.center().y + 2.0), 16.0, Icon::Comment, ink);
    ui.painter().text(egui::pos2(rect.left() + 24.0, rect.center().y + 2.0), egui::Align2::LEFT_CENTER, comments_label(n), egui::FontId::proportional(13.0), ink);
    response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Полоска над полем ввода: на что отвечаем или что правим.
fn bar(ui: &mut egui::Ui, title: &str, quote: &str, close: &mut bool) {
    egui::Frame::none().fill(theme::c().raised).stroke(egui::Stroke::new(1.0_f32, theme::c().line)).rounding(theme::ROUND_ROW).inner_margin(egui::Margin::symmetric(12.0, 4.0)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(RichText::new(title).size(12.0).family(theme::bold()).color(theme::c().soft));
                if !quote.is_empty() {
                    ui.label(RichText::new(quote).size(12.0).color(theme::c().muted));
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui_kit::icon_button(ui, Icon::Close, 28.0, Look::Ghost).clicked() {
                    *close = true;
                }
            });
        });
    });
    ui.add_space(4.0);
}

fn fmt_clock(ms: i64) -> String {
    Local.timestamp_millis_opt(ms).single().map(|d| d.format("%H:%M").to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Кнопка внутри облачка получает нажатие, а правая кнопка по тексту открывает меню облачка.
    #[test]
    fn button_inside_bubble_is_clickable() {
        let ctx = egui::Context::default();
        let (mut button_at, mut text_at, mut clicked, mut menu) = (egui::Pos2::ZERO, egui::Pos2::ZERO, false, false);
        let mut frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))), events, ..Default::default() };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let backdrop = with_backdrop(ui, egui::Id::new("test-bubble"), |ui| {
                        egui::Frame::none().show(ui, |ui| {
                            text_at = ui.label("Текст сообщения").rect.center();
                            let button = ui.button("Сохранить");
                            button_at = button.rect.center();
                            clicked |= button.clicked();
                        }).response.rect
                    });
                    backdrop.context_menu(|_| menu = true);
                });
            });
            (button_at, text_at, clicked, menu)
        };
        let press = |pos, button, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
        let (button, text, ..) = frame(vec![]);
        for (pos, which) in [(button, egui::PointerButton::Primary), (text, egui::PointerButton::Secondary)] {
            frame(vec![egui::Event::PointerMoved(pos)]);
            frame(vec![press(pos, which, true)]);
            frame(vec![press(pos, which, false)]);
        }
        let (.., clicked, menu) = frame(vec![]);
        assert!(clicked, "нажатие не дошло до кнопки");
        assert!(menu, "меню облачка не открылось");
    }

    #[test]
    fn plural_forms() {
        let forms = ["участник", "участника", "участников"];
        for (n, want) in [(0, 2), (1, 0), (2, 1), (4, 1), (5, 2), (11, 2), (12, 2), (21, 0), (22, 1), (111, 2)] {
            assert_eq!(super::plural(n, forms), forms[want], "{n}");
        }
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    /// Длинное имя файла не должно делать строку шире облачка.
    #[test]
    fn long_file_name_stays_inside_the_bubble() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        for width in [180.0_f32, 290.0, 320.0] {
            let mut used = 0.0;
            for _ in 0..3 {
                let _ = ctx.run(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))), ..Default::default() }, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        ui.allocate_ui(egui::vec2(width, 200.0), |ui| {
                            ui.set_width(width);
                            file_row(ui, "Desktop 2026.12.19 - 17.41.11.01 — очень длинное имя ролика.mp4", "32.6 МБ");
                            used = ui.min_rect().width();
                        });
                    });
                });
            }
            assert!(used <= width + 0.5, "строка {used} шире облачка {width}");
        }
    }
}

//! Левая колонка: профиль и меню, поиск, папки, список чатов.
use crate::{
    app::{App, Folder, Pend},
    net::Conn,
    state::{flag, int, text},
    theme,
    ui_kit::{self, Icon, Look},
};
use chrono::{Local, TimeZone};
use eframe::egui::{self, Align2, Color32, FontId, Rounding, Sense, Stroke};
use serde_json::{json, Value};

pub fn fmt_time(ms: i64) -> String {
    let Some(at) = Local.timestamp_millis_opt(ms).single() else { return String::new() };
    let now = Local::now();
    if at.date_naive() == now.date_naive() { at.format("%H:%M").to_string() } else { at.format("%d.%m").to_string() }
}

/// Круглая аватарка: картинка, если есть, иначе первая буква на цвете человека.
pub fn avatar(ui: &mut egui::Ui, size: f32, name: &str, color: Color32, image: Option<String>) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), Sense::click());
    paint_avatar(ui, rect, name, color, image);
    response
}

/// Аватарка без своих нажатий: их ловит строка, в которой она стоит.
pub fn paint_avatar(ui: &egui::Ui, rect: egui::Rect, name: &str, color: Color32, image: Option<String>) {
    let size = rect.width();
    match image {
        Some(uri) => egui::Image::new(uri).rounding(Rounding::same(size / 2.0)).fit_to_exact_size(rect.size()).paint_at(ui, rect),
        None => {
            ui.painter().circle_filled(rect.center(), size / 2.0, color);
            let initial = name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into());
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, initial, FontId::proportional(size * 0.42), theme::ink_on(color));
        }
    }
}

/// Заголовок группы найденного.
fn section(ui: &mut egui::Ui, label: &str) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.label(egui::RichText::new(label).size(12.0).color(theme::c().muted));
    });
}

/// Строка, обрезанная многоточием по ширине.
fn cut(painter: &egui::Painter, body: String, font: FontId, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(body, font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    painter.layout_job(job)
}

/// Строка списка: имя, пояснение и кружок слева, если он нужен.
pub fn entry(ui: &mut egui::Ui, title: &str, line: &str, face: Option<(Color32, Option<String>)>) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 52.0), Sense::click());
    let hover = ui.ctx().animate_bool_with_time(response.id, response.hovered() || response.has_focus(), theme::FAST);
    ui.painter().rect_filled(rect, theme::ROUND_ROW, theme::c().hover.gamma_multiply(hover));
    let mut left = rect.min.x + 8.0;
    if let Some((color, image)) = face {
        let at = egui::Rect::from_min_size(rect.min + egui::vec2(8.0, 8.0), egui::Vec2::splat(36.0));
        paint_avatar(ui, at, title, color, image);
        left += 48.0;
    }
    let room = rect.max.x - 8.0 - left;
    let middle = rect.center().y;
    let top = if line.is_empty() { middle } else { middle - 9.0 };
    for (body, y, font, color) in [(title, top, FontId::new(theme::BODY, theme::bold()), theme::c().text), (line, middle + 10.0, FontId::proportional(12.0), theme::c().muted)] {
        let galley = cut(ui.painter(), body.to_string(), font, color, room);
        ui.painter().galley(egui::pos2(left, y - galley.size().y / 2.0), galley, color);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn last_line(app: &App, channel: &Value) -> String {
    let Some(last) = channel.get("last").filter(|l| l.is_object()) else { return "Нет сообщений".into() };
    let body = match text(last, "text") {
        "" => match last.get("fileName").and_then(Value::as_str) {
            Some("voice.webm") => "Голосовое сообщение".into(),
            Some("circle.webm") => "Кружок".into(),
            Some(n) => match crate::app::guess_mime(n) {
                m if m.starts_with("image/") => "Фото".into(),
                m if m.starts_with("video/") => "Видео".into(),
                _ => format!("Файл: {n}"),
            },
            None => "Сообщение".into(),
        },
        t => t.replace('\n', " "),
    };
    let sender = int(last, "userId");
    if text(channel, "kind") == "channel" {
        body
    } else if sender == app.data.me_id() {
        format!("Вы: {body}")
    } else if text(channel, "kind") == "group" {
        format!("{}: {body}", app.data.user_name(sender).split_whitespace().next().unwrap_or(""))
    } else {
        body
    }
}

impl App {
    pub fn show_side(&mut self, ui: &mut egui::Ui) {
        match &self.conn {
            Conn::Online => {}
            Conn::Connecting => {
                ui.label(egui::RichText::new("Подключаемся…").size(12.0).color(theme::c().muted));
            }
            Conn::Offline(why) => {
                ui.add(egui::Label::new(egui::RichText::new(format!("Нет связи. {why}")).color(theme::c().danger).size(12.0)).wrap());
            }
        }
        let search = ui
            .horizontal(|ui| {
                if ui_kit::icon_button(ui, Icon::Menu, theme::TAP, Look::Ghost).on_hover_text("Меню").clicked() {
                    self.drawer = true;
                }
                let width = ui.available_width() - theme::TAP - ui.spacing().item_spacing.x;
                let field = ui.allocate_ui(egui::vec2(width, theme::TAP), |ui| ui_kit::search_field(ui, &mut self.filter, "Поиск")).inner;
                self.compose_button(ui);
                field
            })
            .inner;
        if !self.filter.is_empty() {
            let at = egui::Rect::from_center_size(search.rect.right_center() - egui::vec2(4.0, 0.0), egui::Vec2::splat(24.0));
            let clear = ui.interact(at, egui::Id::new("search-clear"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            ui_kit::paint(ui, at.center(), 16.0, Icon::Close, if clear.hovered() { theme::c().text } else { theme::c().muted });
            if clear.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.filter.clear();
            }
        }
        let needle = self.filter.trim().to_lowercase();
        if !needle.is_empty() {
            self.search_results(ui, &needle);
            return;
        }
        self.lookup = Default::default();
        self.feed_entry(ui);
        self.stories_bar(ui);
        self.folder_tabs(ui);
        let rows: Vec<Value> = self
            .data
            .channels
            .iter()
            .filter(|c| match (self.folder, text(c, "kind")) {
                (Folder::All, _) => true,
                (Folder::Direct, k) => k == "dm",
                (Folder::Groups, k) => k == "group",
                (Folder::Channels, k) => k == "channel",
            })
            .cloned()
            .collect();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if rows.is_empty() {
                ui_kit::empty(ui, if self.ready { "Чатов пока нет" } else { "Загрузка…" }, "");
                if self.ready && self.data.channels.is_empty() {
                    ui.add_space(12.0);
                    if ui.vertical_centered(|ui| ui_kit::soft(ui, "Найти группы и каналы").clicked()).inner {
                        self.request("find_chats", json!({}), Pend::Find);
                    }
                }
            }
            for channel in &rows {
                self.chat_row(ui, channel);
            }
            ui.add_space(8.0);
        });
    }

    /// Всё найденное прямо в списке: свои чаты, люди, открытые группы и сообщения.
    fn search_results(&mut self, ui: &mut egui::Ui, needle: &str) {
        let now = ui.input(|i| i.time);
        if self.lookup.typed.is_empty() {
            self.request("find_chats", json!({}), Pend::Browse);
        }
        if self.lookup.typed != needle {
            self.lookup.typed = needle.to_string();
            self.lookup.since = now;
            self.lookup.messages.clear();
        }
        // сервер спрашиваем, когда печатать перестали
        if needle.chars().count() >= 2 && self.lookup.asked != needle {
            if now - self.lookup.since >= 0.35 {
                self.lookup.asked = needle.to_string();
                let query = self.filter.trim().to_string();
                self.request("search", json!({ "query": query }), Pend::Lookup(needle.to_string()));
            } else {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        let has = |s: &str| s.to_lowercase().contains(needle);
        let name = needle.trim_start_matches('@');
        let chats: Vec<Value> = self.data.channels.iter().filter(|c| has(&self.data.title(c))).cloned().collect();
        let talking: Vec<i64> = self.data.channels.iter().filter(|c| text(c, "kind") == "dm").map(|c| self.data.peer(c)).collect();
        let me = self.data.me_id();
        let mut people: Vec<Value> = self
            .data
            .users
            .values()
            .filter(|u| !flag(u, "banned") && int(u, "id") != me && !talking.contains(&int(u, "id")))
            .filter(|u| !name.is_empty() && (text(u, "username").to_lowercase().contains(name) || text(u, "displayName").to_lowercase().contains(name)))
            .cloned()
            .collect();
        people.sort_by_key(|u| text(u, "username").to_lowercase());
        let open: Vec<Value> = self.lookup.open_chats.iter().filter(|c| !flag(c, "joined") && has(&self.data.title(c))).cloned().collect();
        let messages = self.lookup.messages.clone();
        let waiting = needle.chars().count() >= 2 && self.lookup.asked != needle;
        let mut done = false;
        egui::ScrollArea::vertical().id_salt("search-results").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if !chats.is_empty() {
                section(ui, "Чаты");
                for channel in &chats {
                    let before = self.selected;
                    self.chat_row(ui, channel);
                    done |= self.selected != before;
                }
            }
            if !people.is_empty() {
                section(ui, "Люди");
                for user in people.iter().take(30) {
                    let username = text(user, "username");
                    let title = if text(user, "displayName").is_empty() { username } else { text(user, "displayName") };
                    let color = theme::color(user.get("color").and_then(Value::as_str));
                    let image = self.avatar_file(int(user, "id"));
                    if entry(ui, title, &format!("@{username}"), Some((color, image))).clicked() {
                        self.request("open_dm", json!({ "userId": int(user, "id") }), Pend::Open);
                        done = true;
                    }
                }
            }
            if !open.is_empty() {
                section(ui, "Открытые группы и каналы");
                for chat in &open {
                    let kind = if text(chat, "kind") == "channel" { "Канал" } else { "Группа" };
                    let line = format!("{kind} · {}", crate::ui_chat::people(chat));
                    let face = self.face_of(chat);
                    if entry(ui, &self.data.title(chat), &line, Some(face)).on_hover_text("Вступить").clicked() {
                        self.request("join_chat", json!({ "channelId": int(chat, "id") }), Pend::Open);
                        done = true;
                    }
                }
            }
            if !messages.is_empty() {
                section(ui, "Сообщения");
                for message in &messages {
                    let channel = int(message, "channelId");
                    let title = self.data.channel(channel).map(|c| self.data.title(c)).unwrap_or_default();
                    let snippet: String = text(message, "text").chars().take(80).collect();
                    let line = format!("{}: {}", self.data.user_name(int(message, "userId")), snippet.replace('\n', " "));
                    if entry(ui, &title, &line, None).clicked() {
                        self.select(channel);
                        done = true;
                    }
                }
            }
            if chats.is_empty() && people.is_empty() && open.is_empty() && messages.is_empty() {
                ui_kit::empty(ui, if waiting { "Ищем…" } else { "Ничего не найдено" }, "");
            }
        });
        if done {
            self.filter.clear();
        }
    }

    /// Папки вкладками с числом чатов, где есть непрочитанное.
    fn folder_tabs(&mut self, ui: &mut egui::Ui) {
        let line = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 20.0;
                ui.add_space(8.0);
                for (folder, label, kind) in [(Folder::All, "Все", ""), (Folder::Direct, "Личные", "dm"), (Folder::Groups, "Группы", "group"), (Folder::Channels, "Каналы", "channel")] {
                    let unread = self.data.channels.iter().filter(|c| (kind.is_empty() || text(c, "kind") == kind) && int(c, "unread") > 0 && !flag(c, "muted")).count();
                    if ui_kit::tab(ui, label, unread, self.folder == folder) {
                        self.folder = folder;
                    }
                }
            })
            .response
            .rect;
        ui.painter().hline(ui.max_rect().x_range(), line.bottom(), Stroke::new(1.0_f32, theme::c().line));
    }

    fn compose_button(&mut self, ui: &mut egui::Ui) {
        let anchor = ui_kit::icon_button(ui, Icon::Pencil, theme::TAP, Look::Ghost).on_hover_text("Написать");
        ui_kit::menu(ui, "compose-menu", &anchor, |ui| {
            if ui_kit::row(ui, Icon::UserPlus, "Написать человеку", theme::c().text) {
                self.dialogs.direct = Some(String::new());
            }
            if ui_kit::row(ui, Icon::Users, "Новая группа", theme::c().text) {
                self.dialogs.new_chat = Some((false, String::new()));
            }
            if ui_kit::row(ui, Icon::Megaphone, "Новый канал", theme::c().text) {
                self.dialogs.new_chat = Some((true, String::new()));
            }
        });
    }

    /// Цвет и картинка чата: в личном это собеседник, на странице человека — её хозяин.
    pub fn face_of(&mut self, channel: &Value) -> (Color32, Option<String>) {
        let user = if text(channel, "kind") == "dm" { self.data.peer(channel) } else { int(channel, "pageOf") };
        (theme::color(self.data.users.get(&user).and_then(|u| u.get("color")).and_then(Value::as_str)), self.avatar_file(user))
    }

    /// Выезжающее слева меню: профиль и всё, что не относится к конкретному чату.
    pub fn show_drawer(&mut self, ctx: &egui::Context) {
        let t = ctx.animate_bool_with_time(egui::Id::new("drawer-open"), self.drawer, theme::FAST);
        if !self.drawer && t <= 0.0 {
            // следующее открытие начинается с главного списка
            ctx.data_mut(|d| d.remove::<u8>(egui::Id::new("drawer-group")));
            return;
        }
        let screen = ctx.screen_rect();
        let width = 300f32.min(screen.width() - 56.0);
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        egui::Area::new(egui::Id::new("drawer-shade")).fixed_pos(screen.min).order(egui::Order::Middle).show(ctx, |ui| {
            let response = ui.allocate_response(screen.size(), Sense::click());
            ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha((150.0 * t) as u8));
            close |= response.clicked();
        });
        egui::Area::new(egui::Id::new("drawer")).fixed_pos(screen.min).fade_in(false).order(egui::Order::Foreground).show(ctx, |ui| {
            ui.multiply_opacity(t);
            egui::Frame::none().fill(theme::c().side).stroke(Stroke::new(1.0_f32, theme::c().line)).inner_margin(egui::Margin::symmetric(8.0, 16.0)).show(ui, |ui| {
                ui.set_width(width - 16.0);
                ui.set_min_height(screen.height() - 32.0);
                let me = self.data.me_id();
                let name = self.data.user_name(me);
                let color = theme::color(self.data.me.get("color").and_then(Value::as_str));
                let image = self.avatar_file(me);
                let email = text(&self.data.me, "email").to_string();
                let mut picked = entry(ui, &name, &email, Some((color, image))).on_hover_text("Моя страница").clicked();
                if picked {
                    self.open_profile(me);
                }
                ui.add_space(4.0);
                ui.separator();
                // на маленьком экране пункты не помещаются: прокручиваем их, шапка с аватаркой остаётся
                let room = screen.bottom() - ui.cursor().top() - 16.0;
                egui::ScrollArea::vertical().max_height(room).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                // пункты разложены по разделам: внутри раздела только его кнопки и «Назад»
                let group_id = egui::Id::new("drawer-group");
                let group: u8 = ui.data(|d| d.get_temp(group_id)).unwrap_or(0);
                let mut next = group;
                if group != 0 {
                    let title = ["Профиль", "Чаты", "Настройки"][usize::from(group - 1).min(2)];
                    if ui_kit::row(ui, Icon::Back, title, theme::c().muted) {
                        next = 0;
                    }
                    ui.separator();
                }
                let mut item = |ui: &mut egui::Ui, icon, label: &str| {
                    let clicked = ui_kit::row(ui, icon, label, theme::c().text);
                    picked |= clicked;
                    clicked
                };
                // раздел меню не закрывает, поэтому мимо `item`
                let mut section = |ui: &mut egui::Ui, icon, label: &str, to: u8| {
                    let top = ui.cursor().top();
                    if ui_kit::row(ui, icon, label, theme::c().text) {
                        next = to;
                    }
                    let spot = egui::pos2(ui.max_rect().right() - 14.0, (top + ui.min_rect().bottom()) / 2.0);
                    ui.painter().text(spot, egui::Align2::CENTER_CENTER, "›", egui::FontId::proportional(18.0), theme::c().muted);
                };
                match group {
                    1 => {
                        if item(ui, Icon::Bookmark, "Моя страница") {
                            self.open_profile(me);
                        }
                        if item(ui, Icon::Pencil, "Имя и статус") {
                            self.dialogs.profile = Some((text(&self.data.me, "displayName").to_string(), text(&self.data.me, "status").to_string()));
                        }
                        if item(ui, Icon::Gift, "Подарки и галочка") {
                            self.open_shop(None);
                        }
                        if item(ui, Icon::UserPlus, "Пригласить друга") {
                            self.open_referral();
                        }
                    }
                    2 => {
                        if item(ui, Icon::UserPlus, "Написать человеку") {
                            self.dialogs.direct = Some(String::new());
                        }
                        if item(ui, Icon::Users, "Новая группа") {
                            self.dialogs.new_chat = Some((false, String::new()));
                        }
                        if item(ui, Icon::Megaphone, "Новый канал") {
                            self.dialogs.new_chat = Some((true, String::new()));
                        }
                        if item(ui, Icon::Search, "Найти группы и каналы") {
                            self.request("find_chats", json!({}), Pend::Find);
                        }
                        if item(ui, Icon::Bookmark, "Избранное") {
                            self.request("open_dm", json!({ "userId": me }), Pend::Open);
                        }
                    }
                    3 => {
                        if item(ui, Icon::Sound, "Оформление и звук") {
                            self.dialogs.extra = Some(crate::ui_extra::Extra::Look);
                        }
                        if item(ui, Icon::Screen, "Мои устройства") {
                            self.open_devices();
                        }
                        if item(ui, Icon::Key, "Код восстановления") {
                            let tag = self.next_tag();
                            self.pend.insert(tag, Pend::Fingerprint);
                            if let Some(cmd) = &self.cmd {
                                let _ = cmd.send(crate::net::Cmd::ShowCode { tag });
                            }
                        }
                        if item(ui, Icon::Smile, "Мои боты") {
                            self.open_bots();
                        }
                        if cfg!(not(any(target_os = "android", target_arch = "wasm32"))) {
                            let autostart = crate::desktop::autostart();
                            let label = if autostart { format!("{}: включено", crate::desktop::AUTOSTART_LABEL) } else { crate::desktop::AUTOSTART_LABEL.to_string() };
                            if item(ui, Icon::Power, &label) && !crate::desktop::set_autostart(!autostart) {
                                self.toast("Не получилось изменить автозапуск");
                            }
                        }
                    }
                    _ => {
                        if item(ui, Icon::Feed, "Лента") {
                            self.open_feed();
                        }
                        section(ui, Icon::Smile, "Профиль", 1);
                        section(ui, Icon::Users, "Чаты", 2);
                        section(ui, Icon::Screen, "Настройки", 3);
                        if item(ui, Icon::Help, "Поддержка") {
                            self.open_support();
                        }
                        if crate::ui_staff::is_staff(&self.data.me) && item(ui, Icon::Shield, "Панель команды") {
                            self.open_panel();
                        }
                        ui.separator();
                        if ui_kit::row(ui, Icon::Logout, "Выйти из аккаунта", theme::c().danger) {
                            picked = true;
                            self.dialogs.confirm_logout = true;
                        }
                    }
                }
                ui.data_mut(|d| d.insert_temp(group_id, next));
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(egui::RichText::new(format!("Loomagram {} · личные чаты зашифрованы", env!("CARGO_PKG_VERSION"))).color(theme::c().muted).size(12.0));
                    });
                });
                });
                close |= picked;
            });
        });
        if close {
            self.drawer = false;
        }
    }

    fn chat_row(&mut self, ui: &mut egui::Ui, channel: &Value) {
        let id = int(channel, "id");
        let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 60.0), Sense::click());
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        let selected = self.in_chat() == Some(id);
        let hover = ui.ctx().animate_bool_with_time(response.id, response.hovered() || response.has_focus(), theme::FAST);
        ui.painter().rect_filled(rect, theme::ROUND_ROW, if selected { theme::c().hover } else { theme::c().raised.gamma_multiply(hover) });
        let title = self.data.title(channel);
        let kind = text(channel, "kind");
        let peer = (kind == "dm").then(|| self.data.peer(channel));
        let (color, image) = self.face_of(channel);
        let face = egui::Rect::from_min_size(rect.min + egui::vec2(8.0, 8.0), egui::Vec2::splat(44.0));
        paint_avatar(ui, face, &title, color, image);
        let painter = ui.painter_at(rect);
        if self.data.is_online(channel) {
            painter.circle(face.right_bottom() - egui::vec2(6.0, 6.0), 5.0, theme::c().online, Stroke::new(2.0_f32, theme::c().side));
        }
        let (left, right) = (rect.min.x + 64.0, rect.max.x - 8.0);
        let (first, second) = (rect.min.y + 20.0, rect.min.y + 41.0);
        let time = channel.pointer("/last/createdAt").and_then(Value::as_i64).map(fmt_time).unwrap_or_default();
        let time = painter.text(egui::pos2(right, first), Align2::RIGHT_CENTER, time, FontId::proportional(12.0), theme::c().muted);
        let muted = flag(channel, "muted");
        let mut edge = time.min.x - 8.0;
        for icon in [(flag(channel, "pinned"), Icon::Pin), (muted, Icon::BellOff)].into_iter().filter(|i| i.0).map(|i| i.1) {
            ui_kit::paint_on(&painter, egui::pos2(edge - 6.0, first), 14.0, icon, theme::c().muted);
            edge -= 18.0;
        }
        let mut from = left;
        if kind == "channel" {
            ui_kit::paint_on(&painter, egui::pos2(left + 7.0, first), 14.0, Icon::Megaphone, theme::c().muted);
            from += 20.0;
        }
        // длинное имя обрезается раньше, чтобы галочка осталась видна
        let verified = peer.map_or(false, |p| self.data.users.get(&p).map_or(false, |u| flag(u, "badge")));
        let room = edge - from - if verified { 20.0 } else { 0.0 };
        let name = cut(&painter, title, FontId::new(theme::BODY, theme::bold()), theme::c().text, room);
        if verified {
            crate::ui_extra::paint_badge(&painter, egui::pos2(from + name.size().x + 12.0, first), 14.0);
        }
        painter.galley(egui::pos2(from, first - name.size().y / 2.0), name, theme::c().text);
        let unread = int(channel, "unread");
        let mut edge = right;
        if unread > 0 {
            let count = painter.layout_no_wrap(if unread > 99 { "99+".into() } else { unread.to_string() }, FontId::proportional(12.0), if muted { theme::c().soft } else { theme::c().accent_ink });
            let width = (count.size().x + 10.0).max(20.0);
            let badge = egui::Rect::from_min_max(egui::pos2(right - width, second - 10.0), egui::pos2(right, second + 10.0));
            painter.rect_filled(badge, theme::ROUND, if muted { theme::c().line } else { theme::c().accent });
            painter.galley(badge.center() - count.size() / 2.0, count, theme::c().accent_ink);
            edge = badge.left() - 8.0;
        }
        let typing = !self.data.typing_in(id).is_empty();
        let line = if typing { "печатает…".into() } else { last_line(self, channel) };
        let line = cut(&painter, line, FontId::proportional(13.0), if typing { theme::c().accent_text } else { theme::c().muted }, edge - left);
        painter.galley(egui::pos2(left, second - line.size().y / 2.0), line, theme::c().muted);
        if response.clicked() {
            self.select(id);
        }
        response.context_menu(|ui| {
            let pinned = flag(channel, "pinned");
            let muted = flag(channel, "muted");
            ui.set_min_width(240.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            if ui_kit::row(ui, Icon::Pin, if pinned { "Открепить" } else { "Закрепить" }, theme::c().text) {
                self.quiet("set_prefs", json!({ "channelId": id, "pinned": !pinned }));
                ui.close_menu();
            }
            if ui_kit::row(ui, if muted { Icon::Bell } else { Icon::BellOff }, if muted { "Включить уведомления" } else { "Без уведомлений" }, theme::c().text) {
                self.quiet("set_prefs", json!({ "channelId": id, "muted": !muted }));
                ui.close_menu();
            }
            if kind != "dm" && ui_kit::row(ui, Icon::Logout, "Выйти из чата", theme::c().danger) {
                self.quiet("leave_chat", json!({ "channelId": id }));
                ui.close_menu();
            }
        });
    }
}

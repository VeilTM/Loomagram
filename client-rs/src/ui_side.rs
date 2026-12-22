//! Левая колонка: профиль и меню, поиск, папки, список чатов.
use crate::{
    app::{App, Folder, Pend},
    net::Conn,
    state::{flag, int, text},
    theme,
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
pub fn avatar(ui: &mut egui::Ui, size: f32, name: &str, color: Color32, image: Option<String>, online: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), Sense::click());
    let painter = ui.painter();
    match image {
        Some(uri) => {
            egui::Image::new(uri).rounding(Rounding::same(size / 2.0)).fit_to_exact_size(rect.size()).paint_at(ui, rect);
        }
        None => {
            painter.circle_filled(rect.center(), size / 2.0, color);
            let initial = name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into());
            painter.text(rect.center(), Align2::CENTER_CENTER, initial, FontId::proportional(size * 0.42), theme::ink_on(color));
        }
    }
    if online {
        let p = rect.right_bottom() - egui::vec2(size * 0.14, size * 0.14);
        painter.circle(p, size * 0.12, Color32::from_rgb(0x4c, 0xd1, 0x7a), Stroke::new(2.0, theme::SIDE));
    }
    response
}

/// Заголовок группы найденного.
fn section(ui: &mut egui::Ui, label: &str) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.label(egui::RichText::new(label).family(theme::bold()).size(theme::SECONDARY).color(theme::MUTED));
    });
}

/// Строка найденного: человек или открытый чат с кружком, сообщение без него.
fn found_row(ui: &mut egui::Ui, id: (&str, i64), title: &str, line: &str, face: Option<(Color32, Option<String>)>) -> bool {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 58.0), Sense::hover());
    let response = ui.interact(rect, egui::Id::new(id), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui.ctx().animate_bool_with_time(response.id, response.hovered(), 0.12);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect.shrink2(egui::vec2(0.0, 1.0)), 12.0, theme::RAISED.gamma_multiply(hover));
    let mut left = rect.min.x + 12.0;
    if let Some((color, image)) = face {
        let at = egui::Rect::from_min_size(rect.min + egui::vec2(8.0, 7.0), egui::Vec2::splat(44.0));
        let mut child = ui.child_ui(at, egui::Layout::left_to_right(egui::Align::Min), None);
        avatar(&mut child, 44.0, title, color, image, false);
        left = rect.min.x + 62.0;
    }
    let painter = painter.with_clip_rect(egui::Rect::from_min_max(rect.min, rect.max - egui::vec2(10.0, 0.0)));
    painter.text(egui::pos2(left, rect.min.y + 9.0), Align2::LEFT_TOP, title, FontId::new(theme::BODY, theme::bold()), theme::TEXT);
    painter.text(egui::pos2(left, rect.min.y + 33.0), Align2::LEFT_TOP, line, FontId::proportional(13.5), theme::MUTED);
    response.clicked()
}

fn last_line(app: &App, channel: &Value) -> String {
    let Some(last) = channel.get("last").filter(|l| l.is_object()) else { return "Нет сообщений".into() };
    let body = match text(last, "text") {
        "" => match last.get("fileName").and_then(Value::as_str) {
            Some("voice.webm") => "Голосовое сообщение".into(),
            Some("circle.webm") => "Кружок".into(),
            Some(n) => format!("Файл: {n}"),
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
                ui.label(egui::RichText::new("Подключаемся…").size(12.5).color(theme::MUTED));
            }
            Conn::Offline(why) => {
                ui.add(egui::Label::new(egui::RichText::new(format!("Нет связи. {why}")).color(theme::DANGER).size(12.5)).wrap());
            }
        }
        let search = ui
            .horizontal(|ui| {
                use crate::ui_kit::{self, Icon, Look};
                if ui_kit::icon_button(ui, Icon::Menu, theme::TAP, Look::Ghost).on_hover_text("Меню").clicked() {
                    self.drawer = true;
                }
                // справа столько же воздуха, сколько слева от значка меню
                let width = ui.available_width() - 10.0;
                ui.vertical(|ui| {
                    ui.set_width(width);
                    crate::ui_kit::search_field(ui, &mut self.filter, "Поиск")
                })
                .inner
            })
            .inner;
        if !self.filter.is_empty() {
            let at = egui::Rect::from_center_size(search.rect.right_center() - egui::vec2(2.0, 0.0), egui::Vec2::splat(24.0));
            let clear = ui.interact(at, egui::Id::new("search-clear"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            crate::ui_kit::paint(ui, at.center(), 14.0, crate::ui_kit::Icon::Close, if clear.hovered() { theme::TEXT } else { theme::MUTED });
            if clear.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.filter.clear();
            }
        }
        ui.add_space(2.0);
        let needle = self.filter.trim().to_lowercase();
        if !needle.is_empty() {
            self.search_results(ui, &needle);
            return;
        }
        self.lookup = Default::default();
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
        let area = ui.available_rect_before_wrap();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if rows.is_empty() {
                ui.add_space(20.0);
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new(if self.ready { "Чатов пока нет" } else { "Загрузка…" }).color(theme::MUTED));
                    if self.ready && self.data.channels.is_empty() && ui.button("Найти группы и каналы").clicked() {
                        self.request("find_chats", json!({}), Pend::Find);
                    }
                });
            }
            for channel in &rows {
                self.chat_row(ui, channel);
            }
            ui.add_space(76.0); // чтобы круглая кнопка не закрывала последний чат
        });
        self.compose_button(ui, area);
    }

    /// Всё найденное прямо в списке, как в Telegram: свои чаты, люди, открытые группы и сообщения.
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
        let open: Vec<Value> = self.lookup.open_chats.iter().filter(|c| !flag(c, "joined") && has(text(c, "name"))).cloned().collect();
        let messages = self.lookup.messages.clone();
        let waiting = needle.chars().count() >= 2 && self.lookup.asked != needle;
        let mut done = false;
        egui::ScrollArea::vertical().id_salt("search-results").auto_shrink([false, false]).show(ui, |ui| {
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
                    if found_row(ui, ("person", int(user, "id")), title, &format!("@{username}"), Some((color, image))) {
                        self.request("open_dm", json!({ "userId": int(user, "id") }), Pend::Open);
                        done = true;
                    }
                }
            }
            if !open.is_empty() {
                section(ui, "Открытые группы и каналы");
                for chat in &open {
                    let kind = if text(chat, "kind") == "channel" { "канал" } else { "группа" };
                    let line = format!("{kind}, {} чел. Нажмите, чтобы вступить", int(chat, "count"));
                    if found_row(ui, ("open", int(chat, "id")), text(chat, "name"), &line, Some((theme::color(None), None))) {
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
                    if found_row(ui, ("message", int(message, "id")), &title, &line, None) {
                        self.select(channel);
                        done = true;
                    }
                }
            }
            if chats.is_empty() && people.is_empty() && open.is_empty() && messages.is_empty() {
                ui.add_space(20.0);
                ui.vertical_centered(|ui| ui.label(egui::RichText::new(if waiting { "Ищем…" } else { "Ничего не найдено" }).color(theme::MUTED)));
            }
        });
        if done {
            self.filter.clear();
        }
    }

    /// Папки вкладками с подчёркиванием и числом чатов с непрочитанным, как в Telegram.
    fn folder_tabs(&mut self, ui: &mut egui::Ui) {
        let folders = [(Folder::All, "Все", ""), (Folder::Direct, "Личные", "dm"), (Folder::Groups, "Группы", "group"), (Folder::Channels, "Каналы", "channel")];
        let width = ui.available_width() / folders.len() as f32;
        let mut under = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (folder, label, kind) in folders {
                let unread = self.data.channels.iter().filter(|c| (kind.is_empty() || text(c, "kind") == kind) && int(c, "unread") > 0 && !flag(c, "muted")).count();
                let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 38.0), Sense::click());
                let on = self.folder == folder;
                let color = if on { theme::TEXT } else if response.hovered() { theme::SOFT } else { theme::MUTED };
                let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::new(14.0, theme::bold()), color);
                let badge = if unread > 0 { 20.0 } else { 0.0 };
                let left = rect.center().x - (galley.size().x + badge) / 2.0;
                let text_width = galley.size().x;
                ui.painter().galley(egui::pos2(left, rect.center().y - galley.size().y / 2.0), galley, color);
                if unread > 0 {
                    let at = egui::pos2(left + text_width + 12.0, rect.center().y);
                    ui.painter().circle_filled(at, 8.5, if on { theme::ACCENT } else { theme::HOVER });
                    ui.painter().text(at, Align2::CENTER_CENTER, unread.min(99).to_string(), FontId::proportional(11.0), if on { theme::ACCENT_INK } else { theme::SOFT });
                }
                if on {
                    under = Some((left, text_width + badge, rect.max.y));
                }
                if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    self.folder = folder;
                }
            }
        });
        // черта под вкладкой переезжает к выбранной
        if let Some((left, width, bottom)) = under {
            let left = ui.ctx().animate_value_with_time(egui::Id::new("tab-left"), left, 0.2);
            let width = ui.ctx().animate_value_with_time(egui::Id::new("tab-width"), width, 0.2);
            let line = egui::Rect::from_min_max(egui::pos2(left, bottom - 3.0), egui::pos2(left + width, bottom));
            ui.painter().rect_filled(line, Rounding { nw: 3.0, ne: 3.0, sw: 0.0, se: 0.0 }, theme::ACCENT);
        }
    }

    /// Круглая кнопка «написать» в правом нижнем углу списка.
    fn compose_button(&mut self, ui: &mut egui::Ui, area: egui::Rect) {
        use crate::ui_kit::{self, Icon};
        let center = area.right_bottom() - egui::vec2(38.0, 40.0);
        let response = ui.interact(egui::Rect::from_center_size(center, egui::Vec2::splat(56.0)), egui::Id::new("compose"), Sense::click());
        ui.painter().circle_filled(center + egui::vec2(0.0, 3.0), 29.0, Color32::from_black_alpha(90));
        ui.painter().circle_filled(center, 28.0, if response.hovered() { Color32::WHITE } else { theme::ACCENT });
        ui_kit::paint(ui, center, 24.0, Icon::Pencil, theme::ACCENT_INK);
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        let id = egui::Id::new("compose-menu");
        if response.clicked() {
            ui.memory_mut(|m| m.toggle_popup(id));
        }
        egui::popup::popup_above_or_below_widget(ui, id, &response, egui::AboveOrBelow::Above, egui::PopupCloseBehavior::CloseOnClick, |ui| {
            ui.set_min_width(230.0);
            if ui_kit::row(ui, Icon::UserPlus, "Написать человеку", theme::TEXT) {
                self.dialogs.direct = Some(String::new());
            }
            if ui_kit::row(ui, Icon::Users, "Новая группа", theme::TEXT) {
                self.dialogs.new_chat = Some((false, String::new()));
            }
            if ui_kit::row(ui, Icon::Megaphone, "Новый канал", theme::TEXT) {
                self.dialogs.new_chat = Some((true, String::new()));
            }
        });
    }

    /// Выезжающее слева меню: профиль и всё, что не относится к конкретному чату.
    pub fn show_drawer(&mut self, ctx: &egui::Context) {
        use crate::ui_kit::{self, Icon};
        let t = ctx.animate_bool_with_time(egui::Id::new("drawer-open"), self.drawer, 0.22);
        if !self.drawer && t <= 0.0 {
            return;
        }
        let screen = ctx.screen_rect();
        let width = 300f32.min(screen.width() - 56.0);
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        egui::Area::new(egui::Id::new("drawer-shade")).fixed_pos(screen.min).order(egui::Order::Middle).show(ctx, |ui| {
            let response = ui.allocate_response(screen.size(), Sense::click());
            ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha((130.0 * t) as u8));
            close |= response.clicked();
        });
        let slide = (1.0 - crate::ui_kit::ease(t)) * width;
        egui::Area::new(egui::Id::new("drawer")).fixed_pos(screen.min - egui::vec2(slide, 0.0)).constrain(false).fade_in(false).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::none().fill(theme::SIDE).inner_margin(egui::Margin::symmetric(10.0, 14.0)).show(ui, |ui| {
                ui.set_width(width - 20.0);
                ui.set_min_height(screen.height() - 28.0);
                let me = self.data.me_id();
                let name = self.data.user_name(me);
                let color = theme::color(self.data.me.get("color").and_then(Value::as_str));
                let image = self.avatar_file(me);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    avatar(ui, 56.0, &name, color, image, false);
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(egui::RichText::new(&name).family(theme::bold()).size(16.0));
                        if let Some(email) = self.data.me.get("email").and_then(Value::as_str) {
                            ui.label(egui::RichText::new(email).color(theme::MUTED).size(theme::SECONDARY));
                        }
                    });
                });
                ui.add_space(8.0);
                ui.separator();
                let mut picked = false;
                // на маленьком экране пункты не помещаются: прокручиваем их, шапка с аватаркой остаётся
                let room = screen.bottom() - ui.cursor().top() - 14.0;
                egui::ScrollArea::vertical().max_height(room).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut item = |ui: &mut egui::Ui, icon, label: &str| {
                    let clicked = ui_kit::row(ui, icon, label, theme::TEXT);
                    picked |= clicked;
                    clicked
                };
                if item(ui, Icon::Pencil, "Мой профиль") {
                    self.dialogs.profile = Some((text(&self.data.me, "displayName").to_string(), text(&self.data.me, "status").to_string()));
                }
                if item(ui, Icon::Users, "Новая группа") {
                    self.dialogs.new_chat = Some((false, String::new()));
                }
                if item(ui, Icon::Megaphone, "Новый канал") {
                    self.dialogs.new_chat = Some((true, String::new()));
                }
                if item(ui, Icon::UserPlus, "Написать человеку") {
                    self.dialogs.direct = Some(String::new());
                }
                if item(ui, Icon::Bookmark, "Избранное") {
                    self.request("open_dm", json!({ "userId": me }), Pend::Open);
                }
                if item(ui, Icon::Search, "Найти группы и каналы") {
                    self.request("find_chats", json!({}), Pend::Find);
                }
                if item(ui, Icon::Bookmark, "Подарки и галочка") {
                    self.open_shop(None);
                }
                if item(ui, Icon::Smile, "Мои боты") {
                    self.open_bots();
                }
                ui.separator();
                if item(ui, Icon::Smile, "Оформление и звук") {
                    self.dialogs.extra = Some(crate::ui_extra::Extra::Look);
                }
                if item(ui, Icon::Key, "Код восстановления") {
                    let tag = self.next_tag();
                    self.pend.insert(tag, Pend::Fingerprint);
                    if let Some(cmd) = &self.cmd {
                        let _ = cmd.send(crate::net::Cmd::ShowCode { tag });
                    }
                }
                if item(ui, Icon::Help, "Поддержка") {
                    self.open_support();
                }
                if crate::ui_staff::is_staff(&self.data.me) && item(ui, Icon::Shield, "Панель команды") {
                    self.open_panel();
                }
                if cfg!(not(any(target_os = "android", target_arch = "wasm32"))) {
                    let autostart = crate::desktop::autostart();
                    let label = if autostart { format!("✔ {}", crate::desktop::AUTOSTART_LABEL) } else { crate::desktop::AUTOSTART_LABEL.to_string() };
                    if item(ui, Icon::Power, &label) && !crate::desktop::set_autostart(!autostart) {
                        self.toast("Не получилось изменить автозапуск");
                    }
                }
                ui.separator();
                if ui_kit::row(ui, Icon::Logout, "Выйти из аккаунта", theme::DANGER) {
                    picked = true;
                    self.dialogs.confirm_logout = true;
                }
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(egui::RichText::new("Loomagram Desktop").color(theme::MUTED).size(theme::SECONDARY));
                        ui.label(egui::RichText::new(format!("Версия {} · личные чаты зашифрованы", env!("CARGO_PKG_VERSION"))).color(theme::MUTED).size(12.5));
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
        let height = 72.0;
        let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::click());
        let selected = self.selected == Some(id);
        let painter = ui.painter_at(rect);
        let hover = ui.ctx().animate_bool_with_time(response.id, response.hovered(), 0.12);
        painter.rect_filled(rect, 0.0, if selected { theme::OWN } else { theme::HOVER.gamma_multiply(hover) });
        let title = self.data.title(channel);
        let kind = text(channel, "kind");
        let (color, peer) = if kind == "dm" {
            let peer = self.data.peer(channel);
            (theme::color(self.data.users.get(&peer).and_then(|u| u.get("color")).and_then(Value::as_str)), Some(peer))
        } else {
            (theme::color(None), None)
        };
        let image = peer.and_then(|p| self.avatar_file(p));
        let avatar_rect = egui::Rect::from_min_size(rect.min + egui::vec2(8.0, 9.0), egui::vec2(54.0, 54.0));
        let mut child = ui.child_ui(avatar_rect, egui::Layout::left_to_right(egui::Align::Min), None);
        avatar(&mut child, 54.0, &title, color, image, self.data.is_online(channel));
        let left = rect.min.x + 72.0;
        let strong = if selected { theme::ACCENT_INK } else { theme::TEXT };
        let weak = if selected { Color32::from_rgb(0xb6, 0xd0, 0xec) } else { theme::MUTED };
        let right = rect.max.x - 12.0;
        let time = channel.pointer("/last/createdAt").and_then(Value::as_i64).map(fmt_time).unwrap_or_default();
        let time_galley = painter.layout_no_wrap(time, FontId::proportional(12.5), weak);
        painter.galley(egui::pos2(right - time_galley.size().x, rect.min.y + 14.0), time_galley.clone(), weak);
        let title_clip = egui::Rect::from_min_max(egui::pos2(left, rect.min.y), egui::pos2(right - time_galley.size().x - 8.0, rect.max.y));
        let mut shown = title;
        if flag(channel, "pinned") {
            shown = format!("{shown}  ·  закреплён");
        }
        let verified = peer.map_or(false, |p| self.data.users.get(&p).map_or(false, |u| flag(u, "badge")));
        // длинное имя обрезается раньше, чтобы галочка осталась видна
        let title_clip = if verified { title_clip.with_max_x(title_clip.max.x - 20.0) } else { title_clip };
        let drawn = painter.with_clip_rect(title_clip).text(egui::pos2(left, rect.min.y + 13.0), Align2::LEFT_TOP, shown, FontId::new(theme::BODY, theme::bold()), strong);
        if verified {
            crate::ui_extra::paint_badge(&painter, egui::pos2(drawn.max.x.min(title_clip.max.x) + 12.0, drawn.center().y), 16.0);
        }
        let unread = int(channel, "unread");
        let badge_w = if unread > 0 { 26.0 } else { 0.0 };
        let line = self.line_for(channel);
        let line_clip = egui::Rect::from_min_max(egui::pos2(left, rect.min.y), egui::pos2(right - badge_w - 6.0, rect.max.y));
        painter.with_clip_rect(line_clip).text(egui::pos2(left, rect.min.y + 41.0), Align2::LEFT_TOP, line, FontId::proportional(14.0), weak);
        if unread > 0 {
            let center = egui::pos2(right - 11.0, rect.min.y + 50.0);
            let muted = flag(channel, "muted");
            painter.circle_filled(center, 11.0, if selected { theme::ACCENT_INK } else if muted { theme::LINE } else { theme::ACCENT });
            painter.text(center, Align2::CENTER_CENTER, if unread > 99 { "99+".into() } else { unread.to_string() }, FontId::proportional(11.5), if selected { theme::OWN } else if muted { theme::SOFT } else { theme::ACCENT_INK });
        }
        if response.clicked() {
            self.select(id);
        }
        response.context_menu(|ui| {
            let pinned = flag(channel, "pinned");
            let muted = flag(channel, "muted");
            use crate::ui_kit::{self, Icon};
            ui.set_min_width(220.0);
            if ui_kit::row(ui, Icon::Pin, if pinned { "Открепить" } else { "Закрепить" }, theme::TEXT) {
                self.quiet("set_prefs", json!({ "channelId": id, "pinned": !pinned }));
                ui.close_menu();
            }
            if ui_kit::row(ui, if muted { Icon::Bell } else { Icon::BellOff }, if muted { "Включить уведомления" } else { "Без уведомлений" }, theme::TEXT) {
                self.quiet("set_prefs", json!({ "channelId": id, "muted": !muted }));
                ui.close_menu();
            }
            if kind != "dm" && ui_kit::row(ui, Icon::Logout, "Выйти из чата", theme::DANGER) {
                self.quiet("leave_chat", json!({ "channelId": id }));
                ui.close_menu();
            }
        });
    }

    fn line_for(&self, channel: &Value) -> String {
        let typing = self.data.typing_in(int(channel, "id"));
        if !typing.is_empty() {
            return "печатает…".into();
        }
        last_line(self, channel)
    }
}

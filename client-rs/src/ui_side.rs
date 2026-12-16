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

fn last_line(app: &App, channel: &Value) -> String {
    let Some(last) = channel.get("last").filter(|l| l.is_object()) else { return "Нет сообщений".into() };
    let body = match text(last, "text") {
        "" => last.get("fileName").and_then(Value::as_str).map(|n| format!("Файл: {n}")).unwrap_or_else(|| "Сообщение".into()),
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
        self.side_header(ui);
        match &self.conn {
            Conn::Online => {}
            Conn::Connecting => {
                ui.label(egui::RichText::new("Подключаемся…").size(12.5).color(theme::MUTED));
            }
            Conn::Offline(why) => {
                ui.add(egui::Label::new(egui::RichText::new(format!("Нет связи. {why}")).color(theme::DANGER).size(12.5)).wrap());
            }
        }
        ui.add_space(6.0);
        let search = crate::ui_kit::search_field(ui, &mut self.filter, "Поиск");
        if search.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && self.filter.trim().len() >= 2 {
            let query = self.filter.trim().to_string();
            self.dialogs.search = Some((query.clone(), vec![]));
            self.dialogs.search_scope = None;
            self.request("search", json!({ "query": query }), Pend::Search);
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (folder, label) in [(Folder::All, "Все"), (Folder::Direct, "Личные"), (Folder::Groups, "Группы"), (Folder::Channels, "Каналы")] {
                if crate::ui_kit::pill(ui, label, self.folder == folder) {
                    self.folder = folder;
                }
            }
        });
        ui.add_space(4.0);
        let needle = self.filter.trim().to_lowercase();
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
            .filter(|c| needle.is_empty() || self.data.title(c).to_lowercase().contains(&needle))
            .cloned()
            .collect();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if rows.is_empty() {
                ui.add_space(20.0);
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new(if self.ready { "Чатов пока нет" } else { "Загрузка…" }).color(theme::MUTED));
                    if self.ready && self.data.channels.is_empty() {
                        if ui.button("Найти группы и каналы").clicked() {
                            self.request("find_chats", json!({}), Pend::Find);
                        }
                    }
                });
            }
            for channel in &rows {
                self.chat_row(ui, channel);
            }
        });
    }

    fn side_header(&mut self, ui: &mut egui::Ui) {
        use crate::ui_kit::{self, Icon, Look};
        ui.horizontal(|ui| {
            let me = self.data.me_id();
            let name = self.data.user_name(me);
            let color = theme::color(self.data.me.get("color").and_then(Value::as_str));
            let image = self.avatar_file(me);
            let button = avatar(ui, 38.0, &name, color, image, false);
            ui_kit::menu(ui, "menu", &button, |ui| {
                ui.label(egui::RichText::new(&name).family(theme::bold()).size(15.5));
                if let Some(email) = self.data.me.get("email").and_then(Value::as_str) {
                    ui.label(egui::RichText::new(email).color(theme::MUTED).size(12.5));
                }
                ui.add_space(4.0);
                ui.separator();
                if ui_kit::item(ui, "Профиль") {
                    self.dialogs.profile = Some((text(&self.data.me, "displayName").to_string(), text(&self.data.me, "status").to_string()));
                }
                if ui_kit::item(ui, "Найти группы и каналы") {
                    self.request("find_chats", json!({}), Pend::Find);
                }
                if ui_kit::item(ui, "Код восстановления") {
                    let tag = self.next_tag();
                    self.pend.insert(tag, Pend::Fingerprint);
                    if let Some(cmd) = &self.cmd {
                        let _ = cmd.send(crate::net::Cmd::ShowCode { tag });
                    }
                }
                if ui_kit::item(ui, "Поддержка") {
                    self.open_support();
                }
                if crate::ui_staff::is_staff(&self.data.me) && ui_kit::item(ui, "Панель команды") {
                    self.open_panel();
                }
                if cfg!(not(target_os = "android")) {
                    let autostart = crate::desktop::autostart();
                    let label = if autostart { format!("✔ {}", crate::desktop::AUTOSTART_LABEL) } else { crate::desktop::AUTOSTART_LABEL.to_string() };
                    if ui_kit::item(ui, &label) && !crate::desktop::set_autostart(!autostart) {
                        self.toast("Не получилось изменить автозапуск");
                    }
                }
                ui.separator();
                if ui_kit::item_colored(ui, "Выйти из аккаунта", theme::DANGER) {
                    self.dialogs.confirm_logout = true;
                }
            });
            ui.add_space(2.0);
            ui.label(egui::RichText::new("Loomagram").size(21.0).family(theme::display()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let plus = ui_kit::icon_button(ui, Icon::Plus, 36.0, Look::Solid);
                ui_kit::menu(ui, "plus", &plus, |ui| {
                    if ui_kit::item(ui, "Новая группа") {
                        self.dialogs.new_chat = Some((false, String::new()));
                    }
                    if ui_kit::item(ui, "Новый канал") {
                        self.dialogs.new_chat = Some((true, String::new()));
                    }
                    if ui_kit::item(ui, "Написать человеку") {
                        self.dialogs.direct = Some(String::new());
                    }
                    if ui_kit::item(ui, "Найти чаты") {
                        self.request("find_chats", json!({}), Pend::Find);
                    }
                });
            });
        });
    }

    fn chat_row(&mut self, ui: &mut egui::Ui, channel: &Value) {
        let id = int(channel, "id");
        let height = 68.0;
        let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::click());
        let selected = self.selected == Some(id);
        let painter = ui.painter_at(rect);
        if selected || response.hovered() {
            painter.rect_filled(rect.shrink2(egui::vec2(0.0, 1.0)), 14.0, if selected { theme::HOVER } else { theme::RAISED });
        }
        let title = self.data.title(channel);
        let kind = text(channel, "kind");
        let (color, peer) = if kind == "dm" {
            let peer = self.data.peer(channel);
            (theme::color(self.data.users.get(&peer).and_then(|u| u.get("color")).and_then(Value::as_str)), Some(peer))
        } else {
            (theme::color(None), None)
        };
        let image = peer.and_then(|p| self.avatar_file(p));
        let avatar_rect = egui::Rect::from_min_size(rect.min + egui::vec2(10.0, 10.0), egui::vec2(48.0, 48.0));
        let mut child = ui.child_ui(avatar_rect, egui::Layout::left_to_right(egui::Align::Min), None);
        avatar(&mut child, 48.0, &title, color, image, self.data.is_online(channel));
        let left = rect.min.x + 70.0;
        let right = rect.max.x - 12.0;
        let time = channel.pointer("/last/createdAt").and_then(Value::as_i64).map(fmt_time).unwrap_or_default();
        let time_galley = painter.layout_no_wrap(time, FontId::proportional(12.0), theme::MUTED);
        painter.galley(egui::pos2(right - time_galley.size().x, rect.min.y + 14.0), time_galley.clone(), theme::MUTED);
        let title_clip = egui::Rect::from_min_max(egui::pos2(left, rect.min.y), egui::pos2(right - time_galley.size().x - 8.0, rect.max.y));
        let mut shown = title;
        if flag(channel, "pinned") {
            shown = format!("{shown}  ·  закреплён");
        }
        painter.with_clip_rect(title_clip).text(egui::pos2(left, rect.min.y + 13.0), Align2::LEFT_TOP, shown, FontId::new(15.5, theme::bold()), theme::TEXT);
        let unread = int(channel, "unread");
        let badge_w = if unread > 0 { 26.0 } else { 0.0 };
        let line = self.line_for(channel);
        let line_clip = egui::Rect::from_min_max(egui::pos2(left, rect.min.y), egui::pos2(right - badge_w - 6.0, rect.max.y));
        painter.with_clip_rect(line_clip).text(egui::pos2(left, rect.min.y + 38.0), Align2::LEFT_TOP, line, FontId::proportional(13.5), if selected { theme::SOFT } else { theme::MUTED });
        if unread > 0 {
            let center = egui::pos2(right - 11.0, rect.min.y + 47.0);
            let muted = flag(channel, "muted");
            painter.circle_filled(center, 11.0, if muted { theme::LINE } else { theme::ACCENT });
            painter.text(center, Align2::CENTER_CENTER, if unread > 99 { "99+".into() } else { unread.to_string() }, FontId::proportional(11.5), if muted { theme::SOFT } else { theme::ACCENT_INK });
        }
        if response.clicked() {
            self.select(id);
        }
        response.context_menu(|ui| {
            let pinned = flag(channel, "pinned");
            let muted = flag(channel, "muted");
            if ui.button(if pinned { "Открепить" } else { "Закрепить" }).clicked() {
                self.quiet("set_prefs", json!({ "channelId": id, "pinned": !pinned }));
                ui.close_menu();
            }
            if ui.button(if muted { "Включить уведомления" } else { "Без уведомлений" }).clicked() {
                self.quiet("set_prefs", json!({ "channelId": id, "muted": !muted }));
                ui.close_menu();
            }
            if kind != "dm" && ui.button("Выйти из чата").clicked() {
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

//! Поддержка, жалобы и панель команды сервера. Все права проверяет сервер, здесь только интерфейс.
use crate::{
    app::{App, Pend},
    state::{flag, int, text},
    theme, ui_kit,
};
use eframe::egui::{self, vec2, RichText};
use serde_json::{json, Value};

const REASONS: [(&str, &str); 4] = [("spam", "Спам или реклама"), ("insult", "Оскорбления"), ("illegal", "Запрещённый контент"), ("other", "Другое")];

#[derive(PartialEq, Clone, Copy, Default)]
pub enum Tab {
    #[default]
    Reports,
    Support,
    People,
    Stats,
}

#[derive(Default)]
pub struct Report {
    user: i64,
    message: Option<i64>,
    story: Option<i64>,
    remark: Option<i64>,
    quote: String,
    reason: usize,
    comment: String,
}

/// Переписка с поддержкой: своя или (для команды) чужая.
#[derive(Default)]
pub struct Thread {
    pub user: i64,
    pub messages: Vec<Value>,
    draft: String,
}

#[derive(Default)]
pub struct Staff {
    pub report: Option<Report>,
    pub support: Option<Thread>,
    pub panel: bool,
    pub tab: Tab,
    pub overview: Value,
    pub ticket: Option<Thread>,
    filter: String,
    /// Действие, которое ждёт подтверждения: вопрос, запрос и данные.
    confirm: Option<(String, &'static str, Value)>,
}

impl Staff {
    /// Закрывает окно поддержки, жалобы или панели (кнопка «Назад» на телефоне).
    #[cfg(target_os = "android")]
    pub fn close(&mut self) -> bool {
        if self.confirm.take().is_some() || self.report.take().is_some() || self.ticket.take().is_some() || self.support.take().is_some() {
            return true;
        }
        std::mem::take(&mut self.panel)
    }
}

pub fn is_staff(me: &Value) -> bool {
    flag(me, "isOwner") || flag(me, "isAdmin")
}

impl App {
    pub fn open_support(&mut self) {
        self.staff.support = Some(Thread { user: self.data.me_id(), ..Thread::default() });
        self.request("support_history", json!({}), Pend::Support);
    }

    pub fn open_panel(&mut self) {
        self.staff.panel = true;
        self.staff.ticket = None;
        self.request("admin_overview", json!({}), Pend::Overview);
    }

    pub fn open_report(&mut self, message: &Value) {
        let quote: String = text(message, "text").chars().take(4000).collect();
        let quote = if quote.is_empty() { "Вложение".to_string() } else { quote };
        self.staff.report = Some(Report { user: int(message, "userId"), message: Some(int(message, "id")), quote, ..Report::default() });
    }

    pub fn open_story_report(&mut self, story: &Value) {
        let quote = if text(story, "text").is_empty() { "История" } else { text(story, "text") };
        self.staff.report = Some(Report { user: int(story, "userId"), story: Some(int(story, "id")), quote: quote.to_string(), ..Report::default() });
    }

    pub fn open_comment_report(&mut self, comment: &Value) {
        self.staff.report = Some(Report { user: int(comment, "userId"), remark: Some(int(comment, "id")), quote: text(comment, "text").to_string(), ..Report::default() });
    }

    fn open_ticket(&mut self, user: i64) {
        self.staff.ticket = Some(Thread { user, ..Thread::default() });
        self.request("admin_thread", json!({ "userId": user }), Pend::Ticket(user));
    }

    /// События сервера про поддержку и жалобы.
    pub fn staff_push(&mut self, msg: &Value) {
        match text(msg, "t") {
            "support" => {
                let message = msg["message"].clone();
                let owner = int(&message, "userId");
                let watching = self.staff.support.is_some() && owner == self.data.me_id();
                for thread in [self.staff.support.as_mut(), self.staff.ticket.as_mut()].into_iter().flatten() {
                    if thread.user == owner && !thread.messages.iter().any(|m| int(m, "id") == int(&message, "id")) {
                        thread.messages.push(message.clone());
                    }
                }
                if flag(&message, "staff") && owner == self.data.me_id() && !watching {
                    self.toast("Поддержка ответила: откройте «Поддержка» в меню");
                }
            }
            "admin_changed" if self.staff.panel => self.request("admin_overview", json!({}), Pend::Overview),
            _ => {}
        }
    }

    pub fn show_staff(&mut self, ctx: &egui::Context) {
        self.dialog_report(ctx);
        self.dialog_support(ctx);
        self.dialog_panel(ctx);
        self.dialog_sure(ctx);
    }

    fn dialog_report(&mut self, ctx: &egui::Context) {
        let Some(mut report) = self.staff.report.take() else { return };
        let (mut open, mut send) = (true, false);
        let name = self.data.user_name(report.user);
        crate::ui_dialogs::modal_small(ctx, "Жалоба", &mut open, |ui| {
            ui.label(RichText::new(format!("На кого: {name}")).family(theme::bold()));
            if report.message.or(report.story).or(report.remark).is_some() {
                ui.label(RichText::new(report.quote.chars().take(200).collect::<String>()).color(theme::c().muted));
            }
            for (i, (_, label)) in REASONS.iter().enumerate() {
                if ui_kit::choice(ui, label, report.reason == i) {
                    report.reason = i;
                }
            }
            ui_kit::text_area(ui, &mut report.comment, "Что произошло (необязательно)", 3, 500);
            ui.label(RichText::new("Команда сервера увидит это сообщение.").size(12.0).color(theme::c().muted));
            send = ui_kit::danger(ui, "Отправить жалобу");
        });
        if send {
            let mut data = json!({ "userId": report.user, "reason": REASONS[report.reason].0, "comment": report.comment.trim() });
            if let Some(id) = report.message {
                data["messageId"] = json!(id);
                data["quote"] = json!(report.quote);
            }
            if let Some(id) = report.story {
                data["storyId"] = json!(id);
            }
            if let Some(id) = report.remark {
                data["commentId"] = json!(id);
            }
            self.request("report", data, Pend::Report);
        } else if open {
            self.staff.report = Some(report);
        }
    }

    fn dialog_support(&mut self, ctx: &egui::Context) {
        let Some(mut thread) = self.staff.support.take() else { return };
        let mut open = true;
        let mut send = None;
        crate::ui_dialogs::modal(ctx, "Поддержка", &mut open, |ui| {
            send = conversation(ui, &mut thread, false, "Напишите, что случилось. Ответ придёт сюда.");
        });
        if let Some(body) = send {
            self.quiet("support_send", json!({ "text": body }));
        }
        if open {
            self.staff.support = Some(thread);
        }
    }

    fn dialog_panel(&mut self, ctx: &egui::Context) {
        if !self.staff.panel {
            return;
        }
        if !is_staff(&self.data.me) {
            self.staff.panel = false;
            return;
        }
        let mut open = true;
        crate::ui_dialogs::modal(ctx, "Панель команды", &mut open, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 20.0;
                for (tab, label) in [(Tab::Reports, "Жалобы"), (Tab::Support, "Поддержка"), (Tab::People, "Люди"), (Tab::Stats, "Сводка")] {
                    if ui_kit::tab(ui, label, 0, self.staff.tab == tab) {
                        self.staff.tab = tab;
                        self.staff.ticket = None;
                    }
                }
            });
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| match self.staff.tab {
                Tab::Reports => self.tab_reports(ui),
                Tab::Support => self.tab_support(ui),
                Tab::People => self.tab_people(ui),
                Tab::Stats => self.tab_stats(ui),
            });
        });
        self.staff.panel = open;
    }

    /// Выключатель нейронки и причина, если она не работает. Сервер без неё этого поля не присылает.
    fn assistant_bar(&mut self, ui: &mut egui::Ui) {
        let state = &self.staff.overview["assistant"];
        if !state.is_object() {
            return;
        }
        let error = text(state, "error").to_string();
        let mut on = flag(state, "enabled");
        let was = on;
        ui.add_enabled_ui(flag(&self.data.me, "isOwner"), |ui| {
            ui_kit::toggle(ui, &mut on, "Нейронка разбирает жалобы и отвечает в поддержку");
        });
        if was && !error.is_empty() {
            ui.label(RichText::new(error).color(theme::c().danger).size(12.0));
        }
        if on != was {
            self.quiet("set_assistant", json!({ "value": on }));
            self.staff.overview["assistant"]["enabled"] = json!(on);
        }
    }

    fn tab_reports(&mut self, ui: &mut egui::Ui) {
        self.assistant_bar(ui);
        let reports = self.staff.overview["reports"].as_array().cloned().unwrap_or_default();
        if reports.is_empty() {
            ui.label(RichText::new("Жалоб нет").color(theme::c().muted));
        }
        for r in &reports {
            let target = int(r, "targetId");
            let id = int(r, "id");
            let reason = REASONS.iter().find(|(v, _)| *v == text(r, "reason")).map_or(text(r, "reason"), |(_, l)| *l);
            card(ui, |ui| {
                ui.label(RichText::new(format!("{}: {reason}", self.data.user_name(target))).family(theme::bold()));
                let body = match text(r, "text") {
                    "" => text(r, "fileName"),
                    t => t,
                };
                if !body.is_empty() {
                    ui.label(RichText::new(body).color(theme::c().soft));
                }
                let story = int(r, "storyId") > 0;
                if story {
                    ui.label(RichText::new("На историю").size(12.0).color(theme::c().muted));
                    self.reported_story(ui, &r["storyFile"]);
                }
                let remark = int(r, "commentId") > 0;
                if remark {
                    ui.label(RichText::new("На комментарий").size(12.0).color(theme::c().muted));
                }
                if !text(r, "comment").is_empty() {
                    ui.label(text(r, "comment"));
                }
                ui.label(RichText::new(format!("Пожаловался: {}", self.data.user_name(int(r, "reporterId")))).size(12.0).color(theme::c().muted));
                if text(r, "status") != "open" {
                    let action = match text(r, "action") {
                        "ban" => "пользователь заблокирован",
                        "delete_message" => "удалено",
                        _ => "отклонена",
                    };
                    ui.label(RichText::new(format!("Решено: {action}")).size(12.0).color(theme::c().muted));
                    return;
                }
                ui.horizontal_wrapped(|ui| {
                    if ui_kit::soft(ui, "Отклонить").clicked() {
                        self.quiet("admin_report", json!({ "reportId": id, "action": "dismiss" }));
                    }
                    if int(r, "messageId") > 0 && !remark && ui_kit::soft(ui, "Удалить сообщение").clicked() {
                        self.staff.confirm = Some(("Удалить сообщение? Вернуть его будет нельзя.".into(), "admin_report", json!({ "reportId": id, "action": "delete_message" })));
                    }
                    if story && ui_kit::soft(ui, "Удалить историю").clicked() {
                        self.staff.confirm = Some(("Удалить историю? Вернуть её будет нельзя.".into(), "admin_report", json!({ "reportId": id, "action": "delete_message" })));
                    }
                    if remark && ui_kit::soft(ui, "Удалить комментарий").clicked() {
                        self.staff.confirm = Some(("Удалить комментарий? Вернуть его будет нельзя.".into(), "admin_report", json!({ "reportId": id, "action": "delete_message" })));
                    }
                    if ui_kit::danger(ui, "Заблокировать") {
                        let ask = format!("Заблокировать {}?", self.data.user_name(target));
                        self.staff.confirm = Some((ask, "admin_report", json!({ "reportId": id, "action": "ban" })));
                    }
                });
            });
        }
    }

    fn reported_story(&mut self, ui: &mut egui::Ui, file: &Value) {
        if text(file, "mime").starts_with("image/") {
            match self.image(file) {
                Some(uri) => {
                    ui.add(egui::Image::new(uri).max_width(240.0).max_height(300.0).rounding(theme::ROUND_ROW));
                }
                None => {
                    ui.spinner();
                }
            }
        } else if file.is_object() && ui_kit::soft(ui, "Смотреть видео").clicked() {
            self.browse_file(text(file, "id"));
        }
    }

    fn tab_support(&mut self, ui: &mut egui::Ui) {
        self.assistant_bar(ui);
        if let Some(mut thread) = self.staff.ticket.take() {
            let user = thread.user;
            let mut back = false;
            ui.horizontal(|ui| {
                back = ui_kit::soft(ui, "К обращениям").clicked();
                ui.label(RichText::new(self.data.user_name(user)).family(theme::bold()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui_kit::soft(ui, "Закрыть обращение").clicked() {
                        self.quiet("admin_close", json!({ "userId": user }));
                        back = true;
                    }
                });
            });
            if let Some(body) = conversation(ui, &mut thread, true, "Сообщений нет") {
                self.quiet("admin_reply", json!({ "userId": user, "text": body }));
            }
            if !back {
                self.staff.ticket = Some(thread);
            }
            return;
        }
        let tickets = self.staff.overview["tickets"].as_array().cloned().unwrap_or_default();
        if tickets.is_empty() {
            ui.label(RichText::new("Обращений нет").color(theme::c().muted));
        }
        for t in &tickets {
            let user = int(t, "userId");
            let mark = if flag(t, "waiting") { "●  " } else { "" };
            let status = if text(t, "status") == "open" { "" } else { " (закрыто)" };
            card(ui, |ui| {
                ui.label(RichText::new(format!("{mark}{}{status}", self.data.user_name(user))).family(theme::bold()));
                ui.label(RichText::new(text(t, "text")).color(theme::c().muted));
                if ui_kit::soft(ui, "Открыть").clicked() {
                    self.open_ticket(user);
                }
            });
        }
    }

    fn tab_people(&mut self, ui: &mut egui::Ui) {
        ui_kit::search_field(ui, &mut self.staff.filter, "Поиск по имени");
        let needle = self.staff.filter.to_lowercase();
        let me = self.data.me_id();
        let owner = flag(&self.data.me, "isOwner");
        let mut people: Vec<Value> = self
            .data
            .users
            .values()
            .filter(|u| int(u, "id") != me && !flag(u, "isBot"))
            .filter(|u| needle.is_empty() || text(u, "displayName").to_lowercase().contains(&needle) || text(u, "username").to_lowercase().contains(&needle))
            .cloned()
            .collect();
        people.sort_by_key(|u| int(u, "id"));
        for u in people.iter().take(100) {
            let id = int(u, "id");
            let name = self.data.user_name(id);
            // имя сверху, кнопки под ним и с переносом: на телефоне в одну строку они не помещаются
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(RichText::new(&name).family(theme::bold())).truncate());
                    ui.label(RichText::new(format!("@{}", text(u, "username"))).color(theme::c().muted).size(12.0));
                    if flag(u, "isOwner") {
                        ui.label(RichText::new("владелец").color(theme::c().soft).size(12.0));
                    }
                });
                if flag(u, "isOwner") {
                    return;
                }
                ui.horizontal(|ui| {
                    let banned = flag(u, "banned");
                    // администратора может заблокировать только владелец, вечный бан снимает тоже только он
                    let may = (owner || !flag(u, "isAdmin")) && (owner || !flag(u, "bannedForever"));
                    if may && banned && ui_kit::soft(ui, "Разблокировать").clicked() {
                        self.quiet("unban", json!({ "userId": id }));
                    }
                    if may && !banned && ui_kit::danger(ui, "Заблокировать") {
                        self.staff.confirm = Some((format!("Заблокировать {name}?"), "ban", json!({ "userId": id })));
                    }
                    if owner && !flag(u, "isOwner") && ui_kit::danger(ui, "Удалить") {
                        let ask = format!("Удалить {name} насовсем? Пропадут аккаунт, его боты, сообщения и личные чаты. Вернуть это нельзя.");
                        self.staff.confirm = Some((ask, "delete_user", json!({ "userId": id })));
                    }
                });
                // права отдельной строкой: три кнопки в одну не помещаются на телефоне
                if owner {
                    let admin = flag(u, "isAdmin");
                    if ui_kit::soft(ui, if admin { "Снять админа" } else { "Сделать админом" }).clicked() {
                        let ask = if admin { format!("Снять права администратора у {name}?") } else { format!("Дать {name} права администратора?") };
                        self.staff.confirm = Some((ask, "set_admin", json!({ "userId": id, "value": !admin })));
                    }
                }
            });
            ui.separator();
        }
    }

    fn tab_stats(&mut self, ui: &mut egui::Ui) {
        let stats = &self.staff.overview["stats"];
        egui::Grid::new("stats").spacing(vec2(24.0, 6.0)).show(ui, |ui| {
            for (key, label) in [("users", "Людей"), ("online", "Сейчас в сети"), ("banned", "Заблокировано"), ("chats", "Групп и каналов"), ("messages", "Сообщений")] {
                ui.label(RichText::new(label).color(theme::c().muted));
                ui.label(int(stats, key).to_string());
                ui.end_row();
            }
            ui.label(RichText::new("Файлы").color(theme::c().muted));
            ui.label(format!("{:.1} МБ", int(stats, "storage") as f64 / 1048576.0));
            ui.end_row();
        });
    }

    fn dialog_sure(&mut self, ctx: &egui::Context) {
        let Some((question, request, data)) = self.staff.confirm.clone() else { return };
        let (mut yes, mut no) = (false, false);
        let mut open = true;
        crate::ui_dialogs::modal_small(ctx, "Подтвердите", &mut open, |ui| {
            ui.label(question);
            ui.horizontal(|ui| {
                yes = ui_kit::danger(ui, "Да");
                no = ui_kit::soft(ui, "Отмена").clicked();
            });
        });
        if yes {
            self.quiet(request, data);
        }
        if yes || no || !open {
            self.staff.confirm = None;
        }
    }
}

fn card(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(4.0);
    ui.scope(content);
    ui.add_space(4.0);
    ui.separator();
}

/// Лента обращения и поле ответа. -> текст, который надо отправить.
fn conversation(ui: &mut egui::Ui, thread: &mut Thread, as_staff: bool, empty: &str) -> Option<String> {
    egui::ScrollArea::vertical().id_salt(("thread", thread.user, as_staff)).max_height(300.0).auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
        if thread.messages.is_empty() {
            ui.label(RichText::new(empty).color(theme::c().muted));
        }
        for m in &thread.messages {
            let mine = flag(m, "staff") == as_staff;
            let who = if mine { "Вы" } else if flag(m, "staff") { "Поддержка" } else { "Пользователь" };
            ui.label(RichText::new(who).size(12.0).color(theme::c().muted));
            ui.label(text(m, "text"));
            ui.add_space(4.0);
        }
    });
    ui_kit::text_area(ui, &mut thread.draft, "Сообщение…", 3, 2000);
    let ready = !thread.draft.trim().is_empty();
    if ui_kit::primary(ui, "Отправить", ready) {
        return Some(std::mem::take(&mut thread.draft).trim().to_string());
    }
    None
}

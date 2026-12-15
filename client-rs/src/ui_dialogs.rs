//! Окна поверх переписки: новый чат, поиск, профиль, коды шифрования, подтверждения.
use crate::{
    app::{App, Pend},
    net::Cmd,
    state::{flag, int, text},
    theme,
};
use eframe::egui::{self, Align2, RichText};
use serde_json::{json, Value};

fn window<'a>(title: &str, ctx: &egui::Context) -> egui::Window<'a> {
    egui::Window::new(RichText::new(title.to_string()).family(crate::theme::bold())).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).min_width(340.0).max_width(420.0).title_bar(true).id(egui::Id::new(title.to_string())).frame(egui::Frame::window(&ctx.style()))
}

fn primary(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).color(theme::ACCENT_INK).family(crate::theme::bold())).fill(theme::ACCENT).min_size(egui::vec2(0.0, 38.0)).rounding(10.0)
}

impl App {
    pub fn show_dialogs(&mut self, ctx: &egui::Context) {
        self.dialog_new_chat(ctx);
        self.dialog_find(ctx);
        self.dialog_direct(ctx);
        self.dialog_profile(ctx);
        self.dialog_code(ctx);
        self.dialog_enter_code(ctx);
        self.dialog_security(ctx);
        self.dialog_search(ctx);
        self.dialog_confirm(ctx);
    }

    fn dialog_new_chat(&mut self, ctx: &egui::Context) {
        let Some((is_channel, mut name)) = self.dialogs.new_chat.clone() else { return };
        let (mut open, mut create, mut cancel) = (true, false, false);
        window(if is_channel { "Новый канал" } else { "Новая группа" }, ctx).open(&mut open).show(ctx, |ui| {
            ui.label(RichText::new(if is_channel { "В канале пишете только вы, остальные читают." } else { "В группе пишут все участники." }).color(theme::SOFT));
            ui.add_space(6.0);
            ui.add(egui::TextEdit::singleline(&mut name).hint_text("Название").desired_width(f32::INFINITY));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(!name.trim().is_empty(), primary("Создать")).clicked() {
                    create = true;
                }
                if ui.button("Отмена").clicked() {
                    cancel = true;
                }
            });
        });
        if create {
            self.request("create_chat", json!({ "type": if is_channel { "channel" } else { "group" }, "name": name.trim() }), Pend::Open);
        } else if !open || cancel {
            self.dialogs.new_chat = None;
        } else {
            self.dialogs.new_chat = Some((is_channel, name));
        }
    }

    fn dialog_find(&mut self, ctx: &egui::Context) {
        let Some(chats) = self.dialogs.find.clone() else { return };
        let (mut open, mut join_code) = (true, None::<String>);
        let mut join: Option<i64> = None;
        let mut code = ctx.data_mut(|d| d.get_temp::<String>(egui::Id::new("invite_code")).unwrap_or_default());
        window("Группы и каналы", ctx).open(&mut open).show(ctx, |ui| {
            ui.label(RichText::new("Есть код приглашения?").color(theme::SOFT));
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut code).hint_text("vg+…").desired_width(220.0));
                if ui.add_enabled(code.trim().len() > 3, primary("Войти")).clicked() {
                    join_code = Some(code.trim().trim_start_matches("vg+").to_string());
                }
            });
            ui.separator();
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                if chats.is_empty() {
                    ui.label(RichText::new("Открытых групп и каналов пока нет").color(theme::MUTED));
                }
                for chat in &chats {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(text(chat, "name")).family(crate::theme::bold()));
                            let kind = if text(chat, "kind") == "channel" { "канал" } else { "группа" };
                            ui.label(RichText::new(format!("{kind}, {} чел.", int(chat, "count"))).size(12.0).color(theme::MUTED));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if flag(chat, "joined") {
                                ui.label(RichText::new("вы здесь").color(theme::MUTED));
                            } else if ui.button("Вступить").clicked() {
                                join = Some(int(chat, "id"));
                            }
                        });
                    });
                }
            });
        });
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("invite_code"), code));
        if let Some(id) = join {
            self.request("join_chat", json!({ "channelId": id }), Pend::Open);
        }
        if let Some(code) = join_code {
            self.request("join_invite", json!({ "code": code }), Pend::Open);
        }
        if !open {
            self.dialogs.find = None;
        }
    }

    fn dialog_direct(&mut self, ctx: &egui::Context) {
        let Some(mut query) = self.dialogs.direct.clone() else { return };
        let mut open = true;
        let mut pick = None;
        window("Написать человеку", ctx).open(&mut open).show(ctx, |ui| {
            ui.add(egui::TextEdit::singleline(&mut query).hint_text("Имя или @username").desired_width(f32::INFINITY));
            ui.add_space(4.0);
            let needle = query.trim().trim_start_matches('@').to_lowercase();
            let mut users: Vec<&Value> = self.data.users.values().filter(|u| !flag(u, "banned")).collect();
            users.sort_by_key(|u| text(u, "displayName").to_lowercase());
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for user in users {
                    let name = text(user, "displayName");
                    let username = text(user, "username");
                    if !needle.is_empty() && !name.to_lowercase().contains(&needle) && !username.to_lowercase().contains(&needle) {
                        continue;
                    }
                    let me = int(user, "id") == self.data.me_id();
                    let label = if me { format!("{name} (Избранное)") } else if name.is_empty() { username.to_string() } else { format!("{name}   @{username}") };
                    if ui.add(egui::Button::new(label).min_size(egui::vec2(ui.available_width(), 30.0))).clicked() {
                        pick = Some(int(user, "id"));
                    }
                }
            });
        });
        if let Some(id) = pick {
            self.request("open_dm", json!({ "userId": id }), Pend::Open);
        }
        self.dialogs.direct = if open { Some(query) } else { None };
    }

    fn dialog_profile(&mut self, ctx: &egui::Context) {
        let Some((mut name, mut status)) = self.dialogs.profile.clone() else { return };
        let (mut open, mut save) = (true, false);
        window("Профиль", ctx).open(&mut open).show(ctx, |ui| {
            ui.label(RichText::new("Имя").color(theme::MUTED).size(12.0));
            ui.add(egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY));
            ui.label(RichText::new("Статус").color(theme::MUTED).size(12.0));
            ui.add(egui::TextEdit::singleline(&mut status).hint_text("Расскажите о себе").desired_width(f32::INFINITY));
            ui.add_space(8.0);
            if ui.add_enabled(!name.trim().is_empty(), primary("Сохранить")).clicked() {
                save = true;
            }
        });
        if save {
            self.quiet("set_profile", json!({ "displayName": name.trim(), "status": status.trim() }));
            self.dialogs.profile = None;
        } else {
            self.dialogs.profile = if open { Some((name, status)) } else { None };
        }
    }

    fn dialog_code(&mut self, ctx: &egui::Context) {
        let Some(code) = self.dialogs.new_code.clone() else { return };
        let (mut open, mut other) = (true, false);
        window("Код восстановления", ctx).open(&mut open).show(ctx, |ui| {
            ui.label(RichText::new("Личные чаты зашифрованы. Ключ привязан к вашему аккаунту и хранится на сервере, поэтому на новом устройстве ничего вводить не нужно. Этот код пригодится, если ключ на сервере потеряется.").color(theme::SOFT));
            ui.add_space(8.0);
            ui.label(RichText::new(&code).monospace().size(15.0).color(theme::TEXT));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Скопировать").clicked() {
                    if let Ok(mut c) = arboard::Clipboard::new() {
                        let _ = c.set_text(code.clone());
                    }
                }
                if ui.button("Ввести другой код").clicked() {
                    other = true;
                }
            });
        });
        if other {
            self.dialogs.new_code = None;
            self.dialogs.enter_code = Some(String::new());
        } else if !open {
            self.dialogs.new_code = None;
        }
    }

    fn dialog_enter_code(&mut self, ctx: &egui::Context) {
        let Some(mut code) = self.dialogs.enter_code.clone() else { return };
        let (mut open, mut apply, mut over) = (true, false, false);
        window("Ввести код восстановления", ctx).open(&mut open).show(ctx, |ui| {
            ui.label(RichText::new("Код нужен, если переписка не открывается: например, ключ на сервере удалили.").color(theme::SOFT));
            ui.add(egui::TextEdit::singleline(&mut code).hint_text("XXXX-XXXX-…").desired_width(f32::INFINITY));
            if !self.dialogs.enter_error.is_empty() {
                ui.label(RichText::new(&self.dialogs.enter_error).color(theme::DANGER));
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(code.trim().len() >= 20, primary("Применить")).clicked() {
                    apply = true;
                }
                if ui.button(RichText::new("Код потерян: начать с новым ключом").color(theme::DANGER)).clicked() {
                    over = true;
                }
            });
        });
        if apply {
            let tag = self.next_tag();
            self.pend.insert(tag, Pend::EnterCode);
            if let Some(cmd) = &self.cmd {
                let _ = cmd.send(Cmd::EnterCode { tag, code: code.clone() });
            }
        }
        if over {
            let tag = self.next_tag();
            self.pend.insert(tag, Pend::Quiet);
            if let Some(cmd) = &self.cmd {
                let _ = cmd.send(Cmd::StartOver { tag });
            }
            self.dialogs.enter_code = None;
            self.toast("Создан новый ключ. Старые личные сообщения на этом компьютере не прочитать.");
        } else {
            self.dialogs.enter_code = if open { Some(code) } else { None };
        }
    }

    fn dialog_security(&mut self, ctx: &egui::Context) {
        let Some((_, digits)) = self.dialogs.security.clone() else { return };
        let mut open = true;
        window("Код безопасности", ctx).open(&mut open).show(ctx, |ui| {
            ui.label(RichText::new("Сверьте эти числа с собеседником (лично или по телефону). Если они одинаковые, переписку никто не подменил.").color(theme::SOFT));
            ui.add_space(8.0);
            ui.label(RichText::new(if digits.is_empty() { "…" } else { &digits }).monospace().size(17.0).family(crate::theme::bold()));
        });
        if !open {
            self.dialogs.security = None;
        }
    }

    fn dialog_search(&mut self, ctx: &egui::Context) {
        let Some((mut query, results)) = self.dialogs.search.clone() else { return };
        let scope = self.dialogs.search_scope;
        let (mut open, mut go, mut jump) = (true, false, None);
        window("Поиск по сообщениям", ctx).open(&mut open).show(ctx, |ui| {
            let field = ui.add(egui::TextEdit::singleline(&mut query).hint_text("Что искать").desired_width(f32::INFINITY));
            if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && query.trim().len() >= 2 {
                go = true;
            }
            egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                for message in &results {
                    let channel = self.data.channel(int(message, "channelId"));
                    let title = channel.map(|c| self.data.title(c)).unwrap_or_default();
                    let who = self.data.user_name(int(message, "userId"));
                    let snippet: String = text(message, "text").chars().take(120).collect();
                    let label = format!("{title} · {who}\n{snippet}");
                    if ui.add(egui::Button::new(label).min_size(egui::vec2(ui.available_width(), 40.0))).clicked() {
                        jump = Some(int(message, "channelId"));
                    }
                }
            });
        });
        if go {
            let mut data = json!({ "query": query.trim() });
            if let Some(c) = scope {
                data["channelId"] = json!(c);
            }
            self.request("search", data, Pend::Search);
        }
        if let Some(id) = jump {
            self.select(id);
            self.dialogs.search = None;
        } else {
            self.dialogs.search = if open { Some((query, results)) } else { None };
        }
    }

    fn dialog_confirm(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.dialogs.confirm_delete {
            let (mut yes, mut no) = (false, false);
            window("Удалить чат?", ctx).show(ctx, |ui| {
                ui.label("Чат и вся переписка удалятся у всех участников. Это нельзя отменить.");
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("Удалить").color(theme::DANGER)).clicked() {
                        yes = true;
                    }
                    if ui.button("Отмена").clicked() {
                        no = true;
                    }
                });
            });
            if yes {
                self.quiet("delete_channel", json!({ "channelId": id }));
                self.selected = None;
            }
            if yes || no {
                self.dialogs.confirm_delete = None;
            }
        }
        if self.dialogs.confirm_logout {
            let (mut yes, mut no) = (false, false);
            window("Выйти из аккаунта?", ctx).show(ctx, |ui| {
                ui.label("Придётся снова войти по коду из письма. Переписка останется на сервере.");
                ui.horizontal(|ui| {
                    if ui.button("Выйти").clicked() {
                        yes = true;
                    }
                    if ui.button("Отмена").clicked() {
                        no = true;
                    }
                });
            });
            if yes {
                self.logout("");
            }
            if yes || no {
                self.dialogs.confirm_logout = false;
            }
        }
    }
}

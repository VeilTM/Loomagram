//! Окна поверх переписки: новый чат, поиск, профиль, коды шифрования, подтверждения.
use crate::{
    app::{App, Pend},
    net::Cmd,
    state::{flag, int, text},
    theme,
    ui_kit::{self, Icon, Look},
    ui_side::entry,
};
use eframe::egui::{self, Align2, RichText};
use serde_json::{json, Value};

/// Большое окно: заголовок с крестиком и прокрутка на всю остальную высоту; на телефоне — весь экран.
/// Высоту окна не подбирают по содержимому: так список не сжимался до первой строки.
pub(crate) fn modal(ctx: &egui::Context, title: &str, open: &mut bool, body: impl FnOnce(&mut egui::Ui)) {
    let screen = ctx.screen_rect();
    let whole = screen.width() < 700.0;
    let window = if whole { screen } else { egui::Rect::from_center_size(screen.center(), egui::vec2(640.0, screen.height() - 96.0)) };
    let shown = shade(ctx, title, open);
    egui::Area::new(egui::Id::new(("modal", title))).fixed_pos(window.min).order(egui::Order::Foreground).show(ctx, |ui| {
        ui.multiply_opacity(shown);
        let (full, _) = ui.allocate_exact_size(window.size(), egui::Sense::click());
        if whole {
            ui.painter().rect_filled(full, 0.0, theme::c().side);
        } else {
            ui.painter().add(theme::shadow().as_shape(full, theme::ROUND_WINDOW));
            ui.painter().rect(full, theme::ROUND_WINDOW, theme::c().side, egui::Stroke::new(1.0_f32, theme::c().line));
        }
        let head = full.height().min(56.0);
        ui.painter().hline(full.x_range(), full.top() + head, egui::Stroke::new(1.0_f32, theme::c().line));
        let title_row = egui::Rect::from_min_size(full.min, egui::vec2(full.width(), head)).shrink2(egui::vec2(if whole { 16.0 } else { 20.0 }, 0.0));
        titled(&mut ui_kit::inside(ui, title_row, egui::Layout::left_to_right(egui::Align::Center)), title, open);
        let area = egui::Rect::from_min_max(egui::pos2(title_row.left(), full.top() + head + 1.0), egui::pos2(title_row.right(), full.bottom() - 4.0));
        let mut inner = ui_kit::inside(ui, area, egui::Layout::top_down(egui::Align::Min));
        let height = inner.available_height();
        egui::ScrollArea::vertical().id_salt(("modal-scroll", title)).auto_shrink([false, false]).max_height(height).show(&mut inner, |ui| {
            ui.set_width(ui.available_width());
            ui.add_space(12.0);
            body(ui);
            ui.add_space(16.0);
        });
    });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        *open = false;
    }
}

/// Небольшое окно для подтверждений и коротких форм.
pub(crate) fn modal_small(ctx: &egui::Context, title: &str, open: &mut bool, body: impl FnOnce(&mut egui::Ui)) {
    let width = 400f32.min(ctx.screen_rect().width() - 32.0);
    let shown = shade(ctx, title, open);
    egui::Area::new(egui::Id::new(("modal", title))).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).order(egui::Order::Foreground).show(ctx, |ui| {
        ui.multiply_opacity(shown);
        egui::Frame::none().fill(theme::c().side).stroke(egui::Stroke::new(1.0_f32, theme::c().line)).rounding(theme::ROUND_WINDOW).inner_margin(egui::Margin::same(20.0)).shadow(theme::shadow()).show(ui, |ui| {
            ui.set_width(width - 40.0);
            ui.horizontal(|ui| titled(ui, title, open));
            body(ui);
        });
    });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        *open = false;
    }
}

/// Затемнение под окном: нажатие по нему закрывает. -> насколько окно проявилось.
fn shade(ctx: &egui::Context, title: &str, open: &mut bool) -> f32 {
    let screen = ctx.screen_rect();
    let shown = ui_kit::appear(ctx, ("modal", title));
    egui::Area::new(egui::Id::new(("shade", title))).fixed_pos(screen.min).order(egui::Order::Middle).show(ctx, |ui| {
        if ui.allocate_response(screen.size(), egui::Sense::click()).clicked() {
            *open = false;
        }
        ui.painter().rect_filled(screen, 0.0, egui::Color32::from_black_alpha((150.0 * shown) as u8));
    });
    shown
}

/// Единственное поле окна сразу готово к вводу; на телефоне клавиатура сама не выезжает.
fn grab(ui: &egui::Ui, field: &egui::Response) {
    if cfg!(not(target_os = "android")) && ui.memory(|m| m.focused().is_none()) {
        field.request_focus();
    }
}

fn titled(ui: &mut egui::Ui, title: &str, open: &mut bool) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui_kit::icon_button(ui, Icon::Close, 32.0, Look::Ghost).on_hover_text("Закрыть").clicked() {
            *open = false;
        }
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add(egui::Label::new(RichText::new(title).size(16.0).family(theme::bold())).truncate());
        });
    });
}

impl App {
    pub fn show_dialogs(&mut self, ctx: &egui::Context) {
        self.dialog_new_chat(ctx);
        self.dialog_poll(ctx);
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
        modal_small(ctx, if is_channel { "Новый канал" } else { "Новая группа" }, &mut open, |ui| {
            ui.label(RichText::new(if is_channel { "В канале пишете только вы, остальные читают." } else { "В группе пишут все участники." }).color(theme::c().soft));
            ui.add_space(6.0);
            ui_kit::field(ui, &mut name, "Название");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui_kit::primary_short(ui, "Создать", !name.trim().is_empty()) {
                    create = true;
                }
                if ui_kit::soft(ui, "Отмена").clicked() {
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

    fn dialog_poll(&mut self, ctx: &egui::Context) {
        let Some((channel, mut question, mut options, mut multi)) = self.dialogs.poll.clone() else { return };
        let (mut open, mut create) = (true, false);
        modal(ctx, "Новый опрос", &mut open, |ui| {
            ui_kit::field(ui, &mut question, "Вопрос");
            ui_kit::caption(ui, "Варианты ответа");
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                for (i, option) in options.iter_mut().enumerate() {
                    ui_kit::field(ui, option, &format!("Вариант {}", i + 1));
                }
            });
            if options.len() < 10 && ui_kit::text_link(ui, "Добавить вариант") {
                options.push(String::new());
            }
            ui_kit::toggle(ui, &mut multi, "Можно выбрать несколько");
            let ready = !question.trim().is_empty() && options.iter().filter(|o| !o.trim().is_empty()).count() >= 2;
            create = ui_kit::primary(ui, "Отправить опрос", ready);
        });
        if create {
            let filled: Vec<&str> = options.iter().map(|o| o.trim()).filter(|o| !o.is_empty()).collect();
            self.stick = true;
            let mut data = json!({ "channelId": channel, "poll": { "question": question.trim(), "options": filled, "multi": multi } });
            self.send_options(channel, &mut data);
            self.request("send", data, Pend::Send);
        }
        self.dialogs.poll = if open && !create { Some((channel, question, options, multi)) } else { None };
    }

    fn dialog_find(&mut self, ctx: &egui::Context) {
        let Some(chats) = self.dialogs.find.clone() else { return };
        let (mut open, mut join_code) = (true, None::<String>);
        let mut join: Option<i64> = None;
        let mut code = ctx.data_mut(|d| d.get_temp::<String>(egui::Id::new("invite_code")).unwrap_or_default());
        modal(ctx, "Группы и каналы", &mut open, |ui| {
            ui.label(RichText::new("Есть код приглашения?").color(theme::c().soft));
            ui.horizontal(|ui| {
                ui.allocate_ui(egui::vec2(240.0, theme::TAP), |ui| ui_kit::field(ui, &mut code, "vg+…"));
                if ui_kit::primary_short(ui, "Войти", code.trim().len() > 3) {
                    join_code = Some(code.trim().trim_start_matches("vg+").to_string());
                }
            });
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                if chats.is_empty() {
                    ui.label(RichText::new("Открытых групп и каналов пока нет").color(theme::c().muted));
                }
                for chat in &chats {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.label(RichText::new(self.data.title(chat)).family(theme::bold()));
                            let kind = if text(chat, "kind") == "channel" { "Канал" } else { "Группа" };
                            ui.label(RichText::new(format!("{kind} · {}", crate::ui_chat::people(chat))).size(12.0).color(theme::c().muted));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if flag(chat, "joined") {
                                ui.label(RichText::new("вы здесь").color(theme::c().muted));
                            } else if ui_kit::soft(ui, "Вступить").clicked() {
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
        modal(ctx, "Написать человеку", &mut open, |ui| {
            let field = ui_kit::field(ui, &mut query, "Имя или @username");
            grab(ui, &field);
            ui.add_space(4.0);
            let needle = query.trim().trim_start_matches('@').to_lowercase();
            let mut users: Vec<&Value> = self.data.users.values().filter(|u| !flag(u, "banned")).collect();
            users.sort_by_key(|u| text(u, "displayName").to_lowercase());
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                for user in users {
                    let name = text(user, "displayName");
                    let username = text(user, "username");
                    if !needle.is_empty() && !name.to_lowercase().contains(&needle) && !username.to_lowercase().contains(&needle) {
                        continue;
                    }
                    let me = int(user, "id") == self.data.me_id();
                    let title = if me { "Избранное" } else if name.is_empty() { username } else { name };
                    if entry(ui, title, &format!("@{username}"), Some((theme::color(user.get("color").and_then(Value::as_str)), None))).clicked() {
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
        let (mut open, mut save, mut gifts, mut erase) = (true, false, false, false);
        let owner = flag(&self.data.me, "isOwner");
        modal_small(ctx, "Профиль", &mut open, |ui| {
            ui_kit::caption(ui, "Имя");
            ui_kit::field(ui, &mut name, "Имя");
            ui_kit::caption(ui, "Статус");
            ui_kit::field(ui, &mut status, "Расскажите о себе");
            ui.add_space(8.0);
            if ui_kit::primary_short(ui, "Сохранить", !name.trim().is_empty()) {
                save = true;
            }
            if ui_kit::text_link(ui, "Мои подарки") {
                gifts = true;
            }
            if !owner {
                erase = ui_kit::text_link(ui, "Удалить аккаунт");
            }
        });
        if erase {
            self.dialogs.profile = None;
            self.open_erase();
            return;
        }
        if gifts {
            self.dialogs.profile = None;
            let me = self.data.me_id();
            self.open_profile(me);
            return;
        }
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
        modal_small(ctx, "Код восстановления", &mut open, |ui| {
            ui.label(RichText::new("Личные чаты зашифрованы. Ключ привязан к вашему аккаунту и хранится на сервере, поэтому на новом устройстве ничего вводить не нужно. Этот код пригодится, если ключ на сервере потеряется.").color(theme::c().soft));
            ui.add_space(8.0);
            ui.label(RichText::new(&code).monospace().size(theme::BODY).color(theme::c().text));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui_kit::soft(ui, "Скопировать").clicked() {
                    crate::platform::copy(&code);
                }
                if ui_kit::soft(ui, "Ввести другой код").clicked() {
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
        modal_small(ctx, "Ввести код восстановления", &mut open, |ui| {
            ui.label(RichText::new("Код нужен, если переписка не открывается: например, ключ на сервере удалили.").color(theme::c().soft));
            ui_kit::field(ui, &mut code, "XXXX-XXXX-…");
            if !self.dialogs.enter_error.is_empty() {
                ui.label(RichText::new(&self.dialogs.enter_error).color(theme::c().danger));
            }
            ui.horizontal(|ui| {
                if ui_kit::primary_short(ui, "Применить", code.trim().len() >= 20) {
                    apply = true;
                }
                if ui_kit::danger(ui, "Код потерян: начать с новым ключом") {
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
        modal_small(ctx, "Код безопасности", &mut open, |ui| {
            ui.label(RichText::new("Сверьте эти числа с собеседником (лично или по телефону). Если они одинаковые, переписку никто не подменил.").color(theme::c().soft));
            ui.add_space(8.0);
            ui.label(RichText::new(if digits.is_empty() { "…" } else { &digits }).monospace().size(16.0).family(theme::bold()));
        });
        if !open {
            self.dialogs.security = None;
        }
    }

    fn dialog_search(&mut self, ctx: &egui::Context) {
        let Some((mut query, results)) = self.dialogs.search.clone() else { return };
        let scope = self.dialogs.search_scope;
        let (mut open, mut go, mut jump) = (true, false, None);
        modal(ctx, "Поиск по сообщениям", &mut open, |ui| {
            let field = ui_kit::field(ui, &mut query, "Что искать");
            grab(ui, &field);
            if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && query.trim().len() >= 2 {
                go = true;
            }
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                for message in &results {
                    let channel = self.data.channel(int(message, "channelId"));
                    let title = channel.map(|c| self.data.title(c)).unwrap_or_default();
                    let who = self.data.user_name(int(message, "userId"));
                    let snippet: String = text(message, "text").chars().take(120).collect();
                    if entry(ui, &format!("{title} · {who}"), &snippet.replace('\n', " "), None).clicked() {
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
            let (mut yes, mut no, mut open) = (false, false, true);
            modal_small(ctx, "Удалить чат?", &mut open, |ui| {
                ui.label("Чат и вся переписка удалятся у всех участников. Это нельзя отменить.");
                ui.horizontal(|ui| {
                    if ui_kit::danger(ui, "Удалить") {
                        yes = true;
                    }
                    if ui_kit::soft(ui, "Отмена").clicked() {
                        no = true;
                    }
                });
            });
            if yes {
                self.quiet("delete_channel", json!({ "channelId": id }));
                self.selected = None;
            }
            if yes || no || !open {
                self.dialogs.confirm_delete = None;
            }
        }
        if self.dialogs.confirm_logout {
            let (mut yes, mut no, mut open) = (false, false, true);
            modal_small(ctx, "Выйти из аккаунта?", &mut open, |ui| {
                ui.label("Придётся снова войти по коду из письма. Переписка останется на сервере.");
                ui.horizontal(|ui| {
                    if ui_kit::soft(ui, "Выйти").clicked() {
                        yes = true;
                    }
                    if ui_kit::soft(ui, "Отмена").clicked() {
                        no = true;
                    }
                });
            });
            if yes {
                self.logout("");
            }
            if yes || no || !open {
                self.dialogs.confirm_logout = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Окно на весь экран: видимая область списка высокая и когда данные ещё грузятся, и после.
    #[test]
    fn modal_fills_the_screen_even_when_content_arrives_later() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut seen = Vec::new();
        for frame in 0..6 {
            let loaded = frame >= 2;
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(2000.0, 1100.0))), time: Some(frame as f64 * 0.1), ..Default::default() };
            let mut open = true;
            let _ = ctx.run(raw, |ctx| {
                modal(ctx, "Подарки и галочка", &mut open, |ui| {
                    seen.push((loaded, ui.clip_rect().height()));
                    if !loaded {
                        ui.label("Загрузка…");
                        return;
                    }
                    egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                        for i in 0..40 {
                            ui.label(format!("Подарок {i}"));
                            ui.separator();
                        }
                    });
                });
            });
        }
        let last = seen.last().unwrap();
        assert!(last.0, "последний кадр должен быть с данными");
        assert!(last.1 > 800.0, "видимая область {:?} слишком низкая", seen);
        assert!(seen.iter().all(|(_, h)| *h > 800.0), "высота менялась: {:?}", seen);
    }
}

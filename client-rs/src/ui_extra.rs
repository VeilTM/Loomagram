//! Функции чата и аккаунта, перенесённые из веб-версии: приглашения, участники, боты,
//! отложенные и исчезающие сообщения, пересылка, блокировка, быстрый переход по Ctrl+K.
use crate::{
    app::{App, Pend},
    state::{flag, int, text},
    theme,
    ui_dialogs::modal,
    ui_kit::{self, Icon, Look},
    ui_side::avatar,
};
use chrono::{Duration, Local, NaiveDateTime, TimeZone};
use eframe::egui::{self, Key, RichText};
use serde_json::{json, Value};

/// Сроки исчезающих сообщений: те же, что принимает сервер.
pub const TTL: [(i64, &str); 6] = [(0, "Не удалять"), (5, "5 секунд"), (60, "1 минута"), (3600, "1 час"), (86400, "1 день"), (604800, "1 неделя")];

pub enum Extra {
    Members(i64),
    Invite { channel: i64, code: String },
    Bots { list: Vec<Value>, name: String, handle: String },
    BotKey { handle: String, token: String },
    /// Профиль человека: кто, и его подарки.
    Profile { user: i64, gifts: Vec<Value> },
    /// Магазин: ответ сервера, вкладка, кому дарим, номер заказа в ожидании ссылки.
    Shop { data: Value, tab: u8, to: Option<i64>, order: Option<i64>, asked: f64, promo: String },
    /// Команды и описание бота: по строке «команда - описание».
    BotEdit { id: i64, handle: String, commands: String, about: String },
    AddBot(i64),
    Ttl(i64),
    Schedule { channel: i64, when: String },
    Scheduled { channel: i64, items: Vec<Value> },
    Forward(i64, bool),
    /// Вложения и ссылки чата, новые сверху.
    Media { channel: i64, items: Vec<Value>, more: bool, loaded: bool },
    Switcher(String),
    ClearDm(i64),
    Block(i64),
    Look,
    /// Громкость участников звонка.
    Volumes,
}

/// Значок платной галочки: круг цвета бренда с белой отметкой.
pub fn badge(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    paint_badge(ui.painter(), rect.center(), size);
}

/// Та же галочка там, где строка рисуется вручную (список чатов).
pub fn paint_badge(p: &egui::Painter, c: egui::Pos2, k: f32) {
    p.circle_filled(c, k * 0.5, theme::ACCENT);
    let stroke = egui::Stroke::new((k * 0.11).max(1.5), theme::ACCENT_INK);
    p.line_segment([c + egui::vec2(-0.2 * k, 0.02 * k), c + egui::vec2(-0.05 * k, 0.17 * k)], stroke);
    p.line_segment([c + egui::vec2(-0.05 * k, 0.17 * k), c + egui::vec2(0.22 * k, -0.15 * k)], stroke);
}

/// Карточка подарка: рисунок, название и пояснение.
fn gift_card(ui: &mut egui::Ui, gift: &Value, note: Option<String>) {
    ui.horizontal(|ui| {
        let serial = gift.get("serial").and_then(Value::as_i64);
        crate::gift_art::tile(ui, 64.0, gift.get("gift").and_then(Value::as_str).or_else(|| gift.get("id").and_then(Value::as_str)).unwrap_or(""), theme::color(gift.get("color").and_then(Value::as_str)), serial.unwrap_or(1), serial.is_some());
        ui.vertical(|ui| {
            ui.label(RichText::new(text(gift, "name")).size(16.0).family(theme::bold()));
            if let Some(note) = note {
                ui.label(RichText::new(note).color(theme::MUTED).size(13.0));
            }
        });
    });
}

pub fn ttl_label(ttl: i64) -> &'static str {
    TTL.iter().find(|(v, _)| *v == ttl).map_or("", |(_, l)| l)
}

pub fn fmt_full(ms: i64) -> String {
    Local.timestamp_millis_opt(ms).single().map(|d| d.format("%d.%m.%Y в %H:%M").to_string()).unwrap_or_default()
}

/// «дд.мм.гггг чч:мм» по местному времени -> миллисекунды.
fn parse_when(input: &str) -> Option<i64> {
    let naive = NaiveDateTime::parse_from_str(input.trim(), "%d.%m.%Y %H:%M").ok()?;
    Local.from_local_datetime(&naive).earliest().map(|d| d.timestamp_millis())
}

/// Строка списка с аватаркой; возвращает нажатие по ней.
fn person(ui: &mut egui::Ui, name: &str, note: &str, color: egui::Color32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 48.0), egui::Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, 10.0, theme::HOVER);
    }
    let square = egui::Rect::from_min_size(rect.min + egui::vec2(6.0, 4.0), egui::vec2(40.0, 40.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(square));
    avatar(&mut child, 40.0, name, color, None, false);
    let painter = ui.painter().with_clip_rect(rect);
    let y = if note.is_empty() { 15.0 } else { 6.0 };
    painter.text(rect.min + egui::vec2(56.0, y), egui::Align2::LEFT_TOP, name, egui::FontId::new(14.5, theme::bold()), theme::TEXT);
    if !note.is_empty() {
        painter.text(rect.min + egui::vec2(56.0, 26.0), egui::Align2::LEFT_TOP, note, egui::FontId::proportional(12.5), theme::MUTED);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

impl App {
    /// Добавляет к отправляемому срок жизни и время отправки, выбранные для чата.
    pub fn send_options(&mut self, channel: i64, data: &mut Value) {
        if let Some(ttl) = self.ttl.get(&channel) {
            data["ttl"] = json!(ttl);
        }
        if let Some((target, at)) = self.send_at {
            if target == channel {
                data["sendAt"] = json!(at);
                self.send_at = None;
            }
        }
    }

    pub fn open_bots(&mut self) {
        self.dialogs.extra = Some(Extra::Bots { list: vec![], name: String::new(), handle: String::new() });
        self.request("my_bots", json!({}), Pend::Bots);
    }

    pub fn open_profile(&mut self, user: i64) {
        self.dialogs.extra = Some(Extra::Profile { user, gifts: vec![] });
        self.request("user_gifts", json!({ "userId": user }), Pend::UserGifts);
    }

    pub fn open_media(&mut self, channel: i64) {
        self.dialogs.extra = Some(Extra::Media { channel, items: vec![], more: false, loaded: false });
        self.request("media", json!({ "channelId": channel }), Pend::Media(channel));
    }

    pub fn save_file_of(&mut self, file: Value) {
        let tag = self.next_tag();
        self.saves.insert(tag, text(&file, "name").to_string());
        if let Some(cmd) = &self.cmd {
            let _ = cmd.send(crate::net::Cmd::Download { tag, file });
        }
    }

    /// Ролик из вкладки «Медиа» открывается в системном проигрывателе.
    pub fn watch_outside(&mut self, file: Value) {
        #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
        if let Some(ext) = crate::video::kind(text(&file, "name"), text(&file, "mime")) {
            let tag = self.next_tag();
            self.outside.insert(tag);
            self.plays.insert(tag, (text(&file, "id").to_string(), ext));
            self.toast("Загружаем видео…");
            if let Some(cmd) = &self.cmd {
                let _ = cmd.send(crate::net::Cmd::Download { tag, file });
            }
        }
        #[cfg(any(target_os = "android", target_arch = "wasm32"))]
        let _ = file;
    }

    pub fn open_shop(&mut self, to: Option<i64>) {
        self.dialogs.extra = Some(Extra::Shop { data: Value::Null, tab: 0, to, order: None, asked: 0.0, promo: String::new() });
        self.request("shop", json!({}), Pend::Shop);
    }

    pub fn open_invite(&mut self, channel: i64, reset: bool) {
        self.request("chat_invite", json!({ "channelId": channel, "reset": reset }), Pend::Invite(channel));
    }

    pub fn open_scheduled(&mut self, channel: i64) {
        self.dialogs.extra = Some(Extra::Scheduled { channel, items: vec![] });
        self.request("scheduled", json!({ "channelId": channel }), Pend::Scheduled);
    }

    /// Пункты меню шапки чата, перенесённые из веб-версии.
    pub fn chat_extra_menu(&mut self, ui: &mut egui::Ui, channel: &Value) {
        let id = int(channel, "id");
        let kind = text(channel, "kind");
        let me = self.data.me_id();
        let owner = int(channel, "createdBy") == me || flag(&self.data.me, "isOwner");
        let manage = owner || channel["admins"].as_array().map_or(false, |a| a.iter().any(|x| x.as_i64() == Some(me)));
        if kind != "dm" {
            if ui_kit::row(ui, Icon::Users, "Участники", theme::TEXT) {
                self.dialogs.extra = Some(Extra::Members(id));
            }
            if manage {
                if ui_kit::row(ui, Icon::UserPlus, "Приглашение", theme::TEXT) {
                    self.open_invite(id, false);
                }
                if ui_kit::row(ui, Icon::Smile, "Добавить бота", theme::TEXT) {
                    self.dialogs.extra = Some(Extra::AddBot(id));
                }
            }
            if owner {
                let private = flag(channel, "private");
                if ui_kit::row(ui, Icon::Lock, if private { "Сделать открытым" } else { "Сделать закрытым" }, theme::TEXT) {
                    self.quiet("set_private", json!({ "channelId": id, "value": !private }));
                    self.toast(if private { "Чат снова виден в поиске" } else { "Чат скрыт из поиска: войти можно по приглашению" });
                }
            }
        } else {
            let peer = self.data.peer(channel);
            if peer != me {
                if ui_kit::row(ui, Icon::Bookmark, "Подарить подарок или галочку", theme::TEXT) {
                    self.open_shop(Some(peer));
                }
                let blocked = self.data.blocked.contains(&peer);
                if ui_kit::row(ui, Icon::Flag, if blocked { "Разблокировать" } else { "Заблокировать" }, theme::TEXT) {
                    if blocked {
                        self.quiet("set_block", json!({ "userId": peer, "value": false }));
                    } else {
                        self.dialogs.extra = Some(Extra::Block(peer));
                    }
                }
                if ui_kit::row(ui, Icon::Trash, "Удалить чат у себя", theme::DANGER) {
                    self.dialogs.extra = Some(Extra::ClearDm(id));
                }
            }
        }
    }

    pub fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, Key::K)) {
            self.dialogs.extra = Some(Extra::Switcher(String::new()));
        }
    }

    pub fn show_extra(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.dialogs.extra.take() else { return };
        let mut open = true;
        // действие, выбранное в окне, выполняется после отрисовки; оно может открыть другое окно
        let mut then: Option<Box<dyn FnOnce(&mut App)>> = None;
        match &mut state {
            Extra::Members(id) => {
                let id = *id;
                let Some(channel) = self.data.channel(id).cloned() else { return };
                let me = self.data.me_id();
                let creator = int(&channel, "createdBy");
                let can_assign = creator == me || flag(&self.data.me, "isOwner");
                modal(ctx, "Участники", &mut open, |ui| {
                    egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                        for user in channel["members"].as_array().into_iter().flatten().filter_map(Value::as_i64) {
                            let admin = channel["admins"].as_array().map_or(false, |a| a.iter().any(|x| x.as_i64() == Some(user)));
                            let role = if user == creator { "создатель" } else if admin { "администратор" } else { "" };
                            let color = theme::color(self.data.users.get(&user).and_then(|u| u.get("color")).and_then(Value::as_str));
                            let response = person(ui, &self.data.user_name(user), role, color);
                            if response.clicked() && user != me {
                                then = Some(Box::new(move |app| app.request("open_dm", json!({ "userId": user }), Pend::Open)));
                            }
                            if can_assign && user != creator {
                                response.context_menu(|ui| {
                                    let label = if admin { "Снять администратора" } else { "Сделать администратором" };
                                    if ui_kit::row(ui, Icon::Shield, label, theme::TEXT) {
                                        then = Some(Box::new(move |app| app.quiet("set_chat_admin", json!({ "channelId": id, "userId": user, "value": !admin }))));
                                        ui.close_menu();
                                    }
                                });
                            }
                        }
                    });
                    if can_assign {
                        ui_kit::caption(ui, "Правая кнопка или долгое нажатие по участнику — назначить администратором");
                    }
                });
            }
            Extra::Invite { channel, code } => {
                let id = *channel;
                let full = format!("vg+{code}");
                crate::ui_dialogs::modal_small(ctx, "Приглашение", &mut open, |ui| {
                    ui.label(RichText::new("Отправьте этот код человеку: он вставит его в «Найти группы и каналы».").color(theme::SOFT));
                    ui.label(RichText::new(&full).monospace().size(17.0));
                    if ui_kit::primary(ui, "Скопировать", true) {
                        crate::platform::copy(&full);
                        then = Some(Box::new(|app| app.toast("Код скопирован")));
                    }
                    if ui_kit::text_link(ui, "Отозвать и выдать новый") {
                        then = Some(Box::new(move |app| app.open_invite(id, true)));
                    }
                });
            }
            Extra::Bots { list, name, handle } => {
                modal(ctx, "Мои боты", &mut open, |ui| {
                    ui.label(RichText::new("Бот отвечает в чатах. Напишите ему лично или добавьте в группу через меню чата.").color(theme::SOFT));
                    egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                        for bot in list.iter() {
                            let (id, username) = (int(bot, "id"), text(bot, "username").to_string());
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("@{username}")).family(theme::bold()));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui_kit::icon_button(ui, Icon::Trash, 34.0, Look::Ghost).on_hover_text("Удалить бота").clicked() {
                                        then = Some(Box::new(move |app| {
                                            app.request("delete_bot", json!({ "botId": id }), Pend::Quiet);
                                            app.open_bots();
                                        }));
                                    }
                                    if ui_kit::icon_button(ui, Icon::Pencil, 34.0, Look::Ghost).on_hover_text("Команды и описание").clicked() {
                                        let commands: Vec<String> = bot["commands"].as_array().into_iter().flatten().map(|c| format!("{} - {}", text(c, "command"), text(c, "description"))).collect();
                                        let (username, about) = (username.clone(), text(bot, "about").to_string());
                                        then = Some(Box::new(move |app| {
                                            app.dialogs.extra = Some(Extra::BotEdit { id, handle: username, commands: commands.join("\n"), about });
                                        }));
                                    }
                                    if ui_kit::icon_button(ui, Icon::Key, 34.0, Look::Ghost).on_hover_text("Новый ключ (старый перестанет работать)").clicked() {
                                        let username = username.clone();
                                        then = Some(Box::new(move |app| app.request("bot_token", json!({ "botId": id }), Pend::BotKey(username))));
                                    }
                                });
                            });
                        }
                    });
                    ui_kit::field(ui, name, "Имя, например Погода");
                    ui_kit::field(ui, handle, "Юзернейм, например weather_bot");
                    let ready = !name.trim().is_empty() && !handle.trim().is_empty();
                    if ui_kit::primary(ui, "Создать бота", ready) {
                        let data = json!({ "name": name.trim(), "username": handle.trim().trim_start_matches('@') });
                        let username = handle.trim().trim_start_matches('@').to_string();
                        then = Some(Box::new(move |app| app.request("create_bot", data, Pend::BotKey(username))));
                    }
                });
            }
            Extra::Profile { user, gifts } => {
                let user = *user;
                let info = self.data.users.get(&user).cloned().unwrap_or(Value::Null);
                let name = self.data.user_name(user);
                let color = theme::color(info.get("color").and_then(Value::as_str));
                let image = self.avatar_file(user);
                let me = self.data.me_id();
                let mut gift_to = false;
                let mut write = false;
                let mut media = false;
                let dm = self.data.channels.iter().find(|c| text(c, "kind") == "dm" && self.data.peer(c) == user).map(|c| int(c, "id"));
                modal(ctx, "Профиль", &mut open, |ui| {
                    ui.horizontal(|ui| {
                        avatar(ui, 64.0, &name, color, image, false);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&name).size(19.0).family(theme::bold()));
                                if flag(&info, "badge") {
                                    badge(ui, 18.0);
                                }
                            });
                            ui.label(RichText::new(format!("@{}", text(&info, "username"))).color(theme::MUTED));
                            if !text(&info, "status").is_empty() {
                                ui.add(egui::Label::new(RichText::new(text(&info, "status")).color(theme::SOFT)).wrap());
                            }
                        });
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if user != me {
                            write = ui.button("Написать").clicked();
                        }
                        if dm.is_some() {
                            media = ui.button("Медиа и файлы").clicked();
                        }
                    });
                    ui_kit::caption(ui, "Подарки");
                    if gifts.is_empty() {
                        ui.label(RichText::new("Подарков пока нет").color(theme::MUTED));
                    }
                    egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for g in gifts.iter() {
                                let id = g.get("gift").and_then(Value::as_str).unwrap_or("");
                                let tip = format!("{} №{} из {}", text(g, "name"), int(g, "serial"), int(g, "supply"));
                                crate::gift_art::tile(ui, 76.0, id, theme::color(g.get("color").and_then(Value::as_str)), int(g, "serial"), true).on_hover_text(tip);
                            }
                        });
                    });
                    if user != me && ui_kit::primary(ui, "Подарить", true) {
                        gift_to = true;
                    }
                });
                if gift_to {
                    then = Some(Box::new(move |app| app.open_shop(Some(user))));
                }
                if write {
                    open = false;
                    then = Some(Box::new(move |app| app.request("open_dm", json!({ "userId": user }), Pend::Open)));
                }
                if let (true, Some(channel)) = (media, dm) {
                    then = Some(Box::new(move |app| app.open_media(channel)));
                }
            }
            Extra::Shop { data, tab, to, order, asked, promo } => {
                let now = ctx.input(|i| i.time);
                let waiting = *order;
                if let Some(id) = waiting {
                    ctx.request_repaint_after(std::time::Duration::from_millis(900));
                    if now - *asked > 1.2 {
                        *asked = now;
                        let id = id;
                        then = Some(Box::new(move |app| app.request("order", json!({ "orderId": id }), Pend::OrderUrl)));
                    }
                }
                let to = *to;
                let who = to.map(|u| self.data.user_name(u));
                let title = if who.is_some() { "Подарок другу" } else { "Подарки и галочка" };
                let (card, crypto) = (flag(data, "card"), flag(data, "crypto"));
                let transfer = text(data, "transfer").to_string();
                let donation = text(data, "transferKind") == "donation";
                // в сообщении к переводу пишут ник того, кто получит покупку
                let nick = to.and_then(|u| self.data.users.get(&u)).map_or_else(|| text(data, "nick").to_string(), |u| text(u, "username").to_string());
                let mut copy_text: Option<String> = None;
                let mut give: Option<i64> = None;
                let mut open_page: Option<String> = None;
                let mut buy: Option<(&'static str, String, &'static str)> = None;
                let mut redeem: Option<String> = None;
                modal(ctx, title, &mut open, |ui| {
                    if data.is_null() {
                        ui.label(RichText::new("Загрузка…").color(theme::MUTED));
                        return;
                    }
                    if let Some(name) = &who {
                        ui.label(RichText::new(format!("Получит: {name}")).color(theme::SOFT));
                    }
                    ui.horizontal_wrapped(|ui| {
                        for (i, label) in ["Подарки", "Галочка", "Мои подарки"].iter().enumerate() {
                            if ui_kit::pill(ui, label, *tab == i as u8) {
                                *tab = i as u8;
                            }
                        }
                    });
                    if to.is_none() {
                        // промокод с эфира: открывается в назначенный момент, получают самые быстрые
                        ui.horizontal(|ui| {
                            let field = ui.add(egui::TextEdit::singleline(promo).hint_text("Промокод с эфира").desired_width(240.0).char_limit(24));
                            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            if (ui.button("Получить").clicked() || enter) && !promo.trim().is_empty() {
                                redeem = Some(promo.clone());
                            }
                        });
                    }
                    ui.add_space(6.0);
                    if waiting.is_some() {
                        ui.label(RichText::new("Готовим оплату…").color(theme::SOFT));
                    }
                    if !card && !crypto && transfer.is_empty() && *tab < 2 {
                        ui.label(RichText::new("На этом сервере оплата пока не подключена.").color(theme::MUTED));
                    }
                    let mut pay = |ui: &mut egui::Ui, kind: &'static str, item: &str, rub: i64| {
                        if !transfer.is_empty() {
                            let line = if donation {
                                format!("Задонатьте ровно {rub} ₽ и напишите в сообщении @{nick}. Кнопка ниже открывает страницу с уже подставленными суммой и сообщением; если они не подставились, нажмите «Скопировать сообщение» и вставьте.")
                            } else {
                                format!("Переведите {rub} ₽ на карту {transfer}. В сообщении к переводу напишите @{nick}: покупка придёт сама через минуту.")
                            };
                            ui.add(egui::Label::new(RichText::new(line).color(theme::SOFT).size(13.5)).wrap());
                            if donation {
                                // сумма и сообщение подставляются в ссылку; если страница их не понимает, сообщение можно скопировать
                                let sep = if transfer.contains('?') { '&' } else { '?' };
                                if ui.button("Открыть страницу доната").clicked() {
                                    open_page = Some(format!("{transfer}{sep}amount={rub}&currency=RUB&message=%40{nick}"));
                                }
                                if ui.button(format!("Скопировать сообщение @{nick}")).clicked() {
                                    copy_text = Some(format!("@{nick}"));
                                }
                            } else if ui.button("Скопировать номер карты").clicked() {
                                copy_text = Some(transfer.clone());
                            }
                        }
                        if waiting.is_some() {
                            return;
                        }
                        ui.horizontal(|ui| {
                            if card && ui.button("Картой").clicked() {
                                buy = Some((kind, item.to_string(), "card"));
                            }
                            if crypto && ui.button("Криптой").clicked() {
                                buy = Some((kind, item.to_string(), "crypto"));
                            }
                        });
                    };
                    egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| match *tab {
                        0 => {
                            for g in data["gifts"].as_array().into_iter().flatten() {
                                gift_card(ui, g, Some(format!("{}  ·  {} ₽  ·  осталось {} из {}", text(g, "rarity"), int(g, "rub"), int(g, "left"), int(g, "supply"))));
                                if int(g, "left") > 0 {
                                    pay(ui, "gift", text(g, "id"), int(g, "rub"));
                                }
                                ui.separator();
                            }
                        }
                        1 => {
                            let b = &data["badge"];
                            ui.horizontal(|ui| {
                                badge(ui, 22.0);
                                ui.label(RichText::new("Галочка рядом с именем").size(16.0).family(theme::bold()));
                            });
                            ui.label(RichText::new(format!("{} ₽ на {} дней. Отличается от официальной отметки сервера.", int(b, "rub"), int(b, "days"))).color(theme::SOFT));
                            let until = int(b, "until");
                            if until > chrono::Utc::now().timestamp_millis() {
                                ui.label(RichText::new(format!("Уже действует до {}", fmt_full(until))).color(theme::MUTED));
                            }
                            pay(ui, "badge", "", int(b, "rub"));
                        }
                        _ => {
                            let mine = data["mine"].as_array().cloned().unwrap_or_default();
                            if mine.is_empty() {
                                ui.label(RichText::new("Подарков пока нет").color(theme::MUTED));
                            }
                            for g in &mine {
                                gift_card(ui, g, Some(format!("{} · №{} из {}", text(g, "rarity"), int(g, "serial"), int(g, "supply"))));
                                if to.is_some() {
                                    if ui.button(format!("Подарить {}", who.as_deref().unwrap_or(""))).clicked() {
                                        give = Some(int(g, "id"));
                                    }
                                }
                                ui.separator();
                            }
                            if to.is_none() && !mine.is_empty() {
                                ui.label(RichText::new("Чтобы передарить, откройте чат с человеком и выберите «Подарить подарок».").color(theme::MUTED).size(12.5));
                            }
                        }
                    });
                });
                if let (Some(row), Some(friend)) = (give, to) {
                    then = Some(Box::new(move |app| {
                        app.request("transfer_gift", json!({ "giftId": row, "toUserId": friend }), Pend::Quiet);
                        app.request("shop", json!({}), Pend::Shop);
                        app.toast("Подарок отправлен");
                    }));
                }
                if let Some(url) = open_page {
                    then = Some(Box::new(move |app| app.browse(&url)));
                }
                if let Some(value) = copy_text {
                    then = Some(Box::new(move |app| {
                        crate::platform::copy(&value);
                        app.toast("Скопировано");
                    }));
                }
                if let Some(code) = redeem {
                    then = Some(Box::new(move |app| app.request("redeem", json!({ "code": code }), Pend::Redeemed)));
                }
                if let Some((kind, item, method)) = buy {
                    let mut body = json!({ "kind": kind, "item": item, "method": method });
                    if let Some(user) = to {
                        body["toUserId"] = json!(user);
                    }
                    then = Some(Box::new(move |app| app.request("buy", body, Pend::Bought)));
                }
            }
            Extra::BotEdit { id, handle, commands, about } => {
                let (id, title) = (*id, format!("Бот @{handle}"));
                modal(ctx, &title, &mut open, |ui| {
                    ui.label(RichText::new("Описание видят в пустом чате с ботом").color(theme::MUTED).size(12.0));
                    ui.add(egui::TextEdit::multiline(about).desired_rows(2).desired_width(f32::INFINITY).hint_text("Что умеет бот"));
                    ui.label(RichText::new("Команды: по одной в строке, «команда - описание»").color(theme::MUTED).size(12.0));
                    ui.add(egui::TextEdit::multiline(commands).desired_rows(6).desired_width(f32::INFINITY).hint_text("start - Начать\nhelp - Помощь"));
                    if ui_kit::primary(ui, "Сохранить", true) {
                        let list: Vec<Value> = commands
                            .lines()
                            .filter(|l| !l.trim().is_empty())
                            .map(|l| {
                                let (command, description) = l.split_once(|c| c == '-' || c == '—' || c == ':').unwrap_or((l, ""));
                                json!({ "command": command.trim(), "description": description.trim() })
                            })
                            .collect();
                        let data = json!({ "botId": id, "commands": list, "about": about.trim() });
                        then = Some(Box::new(move |app| {
                            app.request("set_bot_info", data, Pend::Quiet);
                            app.toast("Сохранено");
                            app.open_bots();
                        }));
                    }
                });
            }
            Extra::BotKey { handle, token } => {
                let title = format!("Ключ @{handle}");
                modal(ctx, &title, &mut open, |ui| {
                    ui.label(RichText::new("Показывается один раз. С этим ключом бот входит на сервер, никому его не передавайте.").color(theme::SOFT));
                    ui.add(egui::Label::new(RichText::new(token.as_str()).monospace().size(13.0)).wrap());
                    if ui_kit::primary(ui, "Скопировать", true) {
                        crate::platform::copy(token);
                        then = Some(Box::new(|app| app.toast("Ключ скопирован")));
                    }
                });
            }
            Extra::AddBot(channel) => {
                let id = *channel;
                let mut bots: Vec<(i64, String, String)> = self.data.users.values().filter(|u| flag(u, "isBot") && !flag(u, "banned")).map(|u| (int(u, "id"), text(u, "displayName").to_string(), text(u, "username").to_string())).collect();
                bots.sort_by(|a, b| a.2.cmp(&b.2));
                modal(ctx, "Добавить бота", &mut open, |ui| {
                    if bots.is_empty() {
                        ui.label(RichText::new("Ботов пока нет. Создать своего можно в меню «Мои боты».").color(theme::MUTED));
                    }
                    egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                        for (user, name, username) in &bots {
                            let user = *user;
                            if person(ui, name, &format!("@{username}"), theme::color(None)).clicked() {
                                then = Some(Box::new(move |app| {
                                    app.quiet("add_bot", json!({ "channelId": id, "userId": user }));
                                    app.dialogs.extra = None;
                                }));
                            }
                        }
                    });
                });
            }
            Extra::Ttl(channel) => {
                let id = *channel;
                let current = self.ttl.get(&id).copied().unwrap_or(0);
                crate::ui_dialogs::modal_small(ctx, "Исчезающие сообщения", &mut open, |ui| {
                    ui.label(RichText::new("Новые сообщения сами удалятся у всех через выбранное время.").color(theme::SOFT));
                    for (value, label) in TTL {
                        if ui_kit::row(ui, if value == current { Icon::Check } else { Icon::Trash }, label, theme::TEXT) {
                            then = Some(Box::new(move |app| {
                                if value == 0 {
                                    app.ttl.remove(&id);
                                } else {
                                    app.ttl.insert(id, value);
                                }
                                app.dialogs.extra = None;
                            }));
                        }
                    }
                });
            }
            Extra::Schedule { channel, when } => {
                let id = *channel;
                crate::ui_dialogs::modal_small(ctx, "Отправить позже", &mut open, |ui| {
                    ui.label(RichText::new("Сообщение уйдёт в указанное время, даже если вы закроете приложение.").color(theme::SOFT));
                    ui.horizontal_wrapped(|ui| {
                        for (label, ahead) in [("Через час", Duration::hours(1)), ("Через 3 часа", Duration::hours(3)), ("Через сутки", Duration::days(1))] {
                            if ui_kit::soft(ui, label).clicked() {
                                *when = (Local::now() + ahead).format("%d.%m.%Y %H:%M").to_string();
                            }
                        }
                    });
                    ui_kit::field(ui, when, "дд.мм.гггг чч:мм");
                    let at = parse_when(when).filter(|at| *at > Local::now().timestamp_millis());
                    if ui_kit::primary(ui, "Выбрать это время", at.is_some()) {
                        then = Some(Box::new(move |app| {
                            app.send_at = at.map(|at| (id, at));
                            app.dialogs.extra = None;
                            app.toast("Напишите сообщение и отправьте: оно уйдёт в выбранное время");
                        }));
                    }
                });
            }
            Extra::Scheduled { channel, items } => {
                let id = *channel;
                modal(ctx, "Отложенные сообщения", &mut open, |ui| {
                    if items.is_empty() {
                        ui.label(RichText::new("Отложенных сообщений нет").color(theme::MUTED));
                    }
                    egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                        for item in items.iter() {
                            let item_id = int(item, "id");
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.set_max_width(280.0);
                                    let body = text(item, "text");
                                    ui.add(egui::Label::new(if body.is_empty() { "Вложение" } else { body }).truncate());
                                    ui.label(RichText::new(fmt_full(int(item, "sendAt"))).size(12.5).color(theme::MUTED));
                                });
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui_kit::icon_button(ui, Icon::Trash, 34.0, Look::Ghost).on_hover_text("Отменить отправку").clicked() {
                                        then = Some(Box::new(move |app| {
                                            app.quiet("unschedule", json!({ "id": item_id }));
                                            app.open_scheduled(id);
                                        }));
                                    }
                                });
                            });
                        }
                    });
                });
            }
            Extra::Media { channel, items, more, loaded } => {
                let (channel, more, loaded) = (*channel, *more, *loaded);
                // картинки запрашиваем заранее: внутри окна приложение уже занято
                let thumbs: Vec<Option<String>> = items
                    .iter()
                    .map(|m| if text(&m["file"], "mime").starts_with("image/") && int(&m["file"], "size") < 25 * 1024 * 1024 { self.image(&m["file"]) } else { None })
                    .collect();
                let mut save: Option<Value> = None;
                let mut watch: Option<Value> = None;
                let mut older: Option<i64> = None;
                modal(ctx, "Медиа и файлы", &mut open, |ui| {
                    if !loaded {
                        ui.label(RichText::new("Загрузка…").color(theme::MUTED));
                        return;
                    }
                    if items.is_empty() {
                        ui.label(RichText::new("Здесь пока нет фото, файлов и ссылок").color(theme::MUTED));
                    }
                    ui.horizontal_wrapped(|ui| {
                        for (m, uri) in items.iter().zip(&thumbs) {
                            if let Some(uri) = uri {
                                let picture = egui::Image::new(uri.clone()).fit_to_exact_size(egui::vec2(116.0, 116.0)).maintain_aspect_ratio(false).rounding(10.0).sense(egui::Sense::click());
                                if ui.add(picture).on_hover_text("Нажмите, чтобы сохранить").clicked() {
                                    save = Some(m["file"].clone());
                                }
                            }
                        }
                    });
                    for (m, uri) in items.iter().zip(&thumbs) {
                        let file = &m["file"];
                        let date = chrono::DateTime::from_timestamp_millis(int(m, "createdAt")).map(|d| d.with_timezone(&chrono::Local).format("%d.%m.%Y %H:%M").to_string()).unwrap_or_default();
                        if file.is_object() && uri.is_none() {
                            let video = cfg!(not(any(target_os = "android", target_arch = "wasm32"))) && text(file, "mime").starts_with("video/");
                            let title = match text(m, "media") {
                                "voice" => "Голосовое сообщение".to_string(),
                                "circle" => "Видеокружок".to_string(),
                                _ => text(file, "name").to_string(),
                            };
                            ui.label(RichText::new(title).family(theme::bold()));
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(date.clone()).color(theme::MUTED).size(13.0));
                                if video && ui.button("Смотреть").clicked() {
                                    watch = Some(file.clone());
                                }
                                if ui.button("Сохранить").clicked() {
                                    save = Some(file.clone());
                                }
                            });
                            ui.separator();
                        }
                        for link in text(m, "text").split_whitespace().filter(|w| w.starts_with("https://") || w.starts_with("http://")) {
                            ui.hyperlink_to(link, link);
                            ui.label(RichText::new(date.clone()).color(theme::MUTED).size(13.0));
                            ui.separator();
                        }
                    }
                    if more && ui.button("Показать ещё").clicked() {
                        older = items.last().map(|m| int(m, "id"));
                    }
                });
                if let Some(file) = save {
                    then = Some(Box::new(move |app| app.save_file_of(file)));
                }
                if let Some(file) = watch {
                    then = Some(Box::new(move |app| app.watch_outside(file)));
                }
                if let Some(before) = older {
                    then = Some(Box::new(move |app| app.request("media", json!({ "channelId": channel, "before": before }), Pend::Media(channel))));
                }
            }
            Extra::Forward(message, sealed) => {
                let (message, sealed) = (*message, *sealed);
                let chats: Vec<(i64, String)> = self.data.channels.iter().filter(|c| self.can_post(c)).map(|c| (int(c, "id"), self.data.title(c))).collect();
                modal(ctx, "Переслать", &mut open, |ui| {
                    if sealed {
                        ui.label(RichText::new("Сообщение из зашифрованного чата: в группе или канале оно будет без шифрования.").color(theme::DANGER));
                    }
                    egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                        for (id, title) in &chats {
                            let id = *id;
                            if person(ui, title, "", theme::color(None)).clicked() {
                                then = Some(Box::new(move |app| {
                                    app.request("forward", json!({ "messageId": message, "channelId": id }), Pend::Send);
                                    app.dialogs.extra = None;
                                    app.select(id);
                                }));
                            }
                        }
                    });
                });
            }
            Extra::Switcher(query) => {
                let needle = query.trim().to_lowercase();
                let chats: Vec<(i64, String)> = self.data.channels.iter().map(|c| (int(c, "id"), self.data.title(c))).filter(|(_, t)| t.to_lowercase().contains(&needle)).take(12).collect();
                modal(ctx, "Перейти к чату", &mut open, |ui| {
                    let field = ui_kit::field(ui, query, "Название или имя");
                    let mut pick = (field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))).then(|| chats.first().map(|c| c.0)).flatten();
                    field.request_focus();
                    for (id, title) in &chats {
                        if person(ui, title, "", theme::color(None)).clicked() {
                            pick = Some(*id);
                        }
                    }
                    if let Some(id) = pick {
                        then = Some(Box::new(move |app| {
                            app.dialogs.extra = None;
                            app.select(id);
                        }));
                    }
                });
            }
            Extra::ClearDm(channel) => {
                let id = *channel;
                crate::ui_dialogs::modal_small(ctx, "Удалить чат у себя?", &mut open, |ui| {
                    ui.label("Переписка пропадёт только у вас, у собеседника она останется. Вернуть её нельзя.");
                    if ui_kit::primary(ui, "Удалить", true) {
                        then = Some(Box::new(move |app| {
                            app.quiet("clear_dm", json!({ "channelId": id }));
                            app.selected = None;
                            app.dialogs.extra = None;
                        }));
                    }
                });
            }
            Extra::Look => {
                let mut settings = self.settings.clone();
                modal(ctx, "Оформление и звук", &mut open, |ui| {
                    ui_kit::caption(ui, "Фон переписки");
                    ui.horizontal_wrapped(|ui| {
                        for (value, label) in [(0, "Без фона"), (1, "Значки"), (2, "Точки"), (3, "Клетка")] {
                            if ui_kit::pill(ui, label, settings.wall == value) {
                                settings.wall = value;
                            }
                        }
                    });
                    ui_kit::caption(ui, "Размер интерфейса");
                    let sizes = [0.9, 1.0, 1.15, 1.3];
                    let current = sizes.iter().position(|v| (settings.scale - v).abs() < 0.01).unwrap_or(1);
                    if let Some(i) = ui_kit::segmented(ui, "scale", &["Мелкий", "Обычный", "Крупный", "Огромный"], current) {
                        settings.scale = sizes[i];
                    }
                    ui_kit::caption(ui, "Звонки");
                    ui_kit::toggle(ui, &mut settings.denoise, "Шумоподавление");
                    if cfg!(windows) {
                        ui_kit::toggle(ui, &mut settings.ptt, "Говорить, пока зажата клавиша F9");
                    }
                });
                if settings.scale != self.settings.scale {
                    ctx.set_zoom_factor(settings.scale);
                }
                if let Some(call) = &self.call {
                    call.set_denoise(settings.denoise);
                }
                crate::settings::save(&settings);
                self.settings = settings;
            }
            Extra::Volumes => {
                let Some(call) = &self.call else { return };
                let me = self.data.me_id();
                let people: Vec<(i64, String)> = self.data.rooms.get(&call.channel_id).into_iter().flatten().map(|p| int(p, "userId")).filter(|u| *u != me).map(|u| (u, self.data.user_name(u))).collect();
                modal(ctx, "Громкость участников", &mut open, |ui| {
                    if people.is_empty() {
                        ui.label(RichText::new("Пока вы здесь одни").color(theme::MUTED));
                    }
                    for (user, name) in &people {
                        ui_kit::caption(ui, name);
                        let mut percent = (call.volume(*user) * 100.0).round();
                        if ui.add(egui::Slider::new(&mut percent, 0.0..=200.0).suffix(" %")).changed() {
                            call.set_volume(*user, percent / 100.0);
                        }
                    }
                });
            }
            Extra::Block(user) => {
                let user = *user;
                let title = format!("Заблокировать {}?", self.data.user_name(user));
                modal(ctx, &title, &mut open, |ui| {
                    ui.label("Этот человек не сможет писать вам в личку и звонить. В общих группах всё останется как есть.");
                    if ui_kit::primary(ui, "Заблокировать", true) {
                        then = Some(Box::new(move |app| {
                            app.quiet("set_block", json!({ "userId": user, "value": true }));
                            app.dialogs.extra = None;
                        }));
                    }
                });
            }
        }
        if open && !(matches!(state, Extra::Volumes) && self.call.is_none()) {
            self.dialogs.extra = Some(state);
        }
        if let Some(action) = then {
            action(self);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn when_is_parsed_in_local_time() {
        let at = parse_when("16.12.2026 14:05").expect("время разбирается");
        assert_eq!(fmt_full(at), "16.12.2026 в 14:05");
        assert!(parse_when("завтра").is_none());
    }
}

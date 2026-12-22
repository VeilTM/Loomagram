//! Уведомления («кто оценил, ответил, подписался»), поиск по постам, ссылки наружу и приглашения друзей.
use crate::{
    app::{App, Pend},
    state::{flag, int, text},
    theme,
    ui_chat::plain,
    ui_dialogs::modal_small,
    ui_kit::{self, Icon, Look},
    ui_side::{fmt_time, paint_avatar},
};
use eframe::egui::{self, vec2, Align2, FontId, RichText, Sense};
use serde_json::{json, Value};

#[derive(Default)]
pub struct Alerts {
    pub unread: i64,
    items: Vec<Value>,
    more: bool,
    busy: bool,
    error: Option<String>,
    invite: Option<Value>,
    /// Что в последний раз сказали серверу: смотрит ли человек в окно.
    active: Option<bool>,
}

fn tag_id() -> egui::Id {
    egui::Id::new("open-tag")
}

/// Нажали хештег в тексте: откроется на следующем кадре.
pub fn open_tag(ctx: &egui::Context, tag: &str) {
    ctx.data_mut(|d| d.insert_temp(tag_id(), tag.to_string()));
}

/// `#футбол,` -> (`#футбол`, `,`). None — это не хештег.
pub fn split_tag(word: &str) -> Option<(&str, &str)> {
    let body = word.strip_prefix('#')?;
    let end = body.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(body.len());
    (body[..end].chars().count() >= 2).then(|| word.split_at(end + 1))
}

/// Ссылками делимся с основного домена: web., api. и прочие — служебные.
fn public_base(url: &str) -> String {
    let base = crate::api::base(url);
    for scheme in ["https://", "http://"] {
        if let Some(host) = base.strip_prefix(scheme) {
            let host = ["web.", "api.", "files.", "calls."].iter().find_map(|p| host.strip_prefix(p)).unwrap_or(host);
            return format!("{scheme}{host}");
        }
    }
    base
}

/// Число из адреса вида `/?post=12`.
fn query_id(url: &str, name: &str) -> Option<i64> {
    url.split_once('?')?.1.split('&').find_map(|kv| kv.strip_prefix(name)?.strip_prefix('=')?.parse().ok()).filter(|id| *id > 0)
}

fn words(kind: &str) -> &'static str {
    match kind {
        "like" => "оценил(а) ваш пост",
        "comment" => "комментирует ваш пост",
        "reply" => "отвечает на ваш комментарий",
        "comment_like" => "оценил(а) ваш комментарий",
        "repost" => "делится вашим постом",
        "follow" => "теперь читает вашу страницу",
        "gift" => "дарит вам подарок",
        "referral" => "теперь с нами. Вам обоим подарок",
        _ => "есть новости",
    }
}

impl Alerts {
    #[cfg(target_os = "android")]
    pub fn close(&mut self) -> bool {
        self.invite.take().is_some()
    }
}

impl App {
    /// Каждый кадр: нажатый хештег, адрес из уведомления, смотрит ли человек в окно.
    pub fn alerts_tick(&mut self) {
        if let Some(tag) = self.ctx.data_mut(|d| d.remove_temp::<String>(tag_id())) {
            self.search_posts(tag);
        }
        if !self.ready || !matches!(self.conn, crate::net::Conn::Online) {
            self.alerts.active = None;
            return;
        }
        self.send_views();
        #[cfg(target_os = "android")]
        {
            if let Some(url) = crate::platform::android::take_open() {
                self.open_link(&url);
            }
            let session = self.session.as_ref().filter(|_| self.settings.push).map(|s| (crate::api::base(&s.url), s.token.clone()));
            crate::platform::android::push_service(session);
        }
        // на телефоне свёрнутая программа замирает и не успевает сказать «ушёл»: там решает служба уведомлений
        #[cfg(not(target_os = "android"))]
        if self.alerts.active != Some(self.focused) {
            self.alerts.active = Some(self.focused);
            self.request("active", json!({ "value": self.focused }), Pend::Silent);
        }
    }

    /// Адрес из уведомления: пост, страница или чат.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub fn open_link(&mut self, url: &str) {
        if let Some(id) = query_id(url, "post") {
            self.open_post(id, false);
        } else if let Some(id) = query_id(url, "user") {
            self.open_profile(id);
        } else if let Some(id) = query_id(url, "chat").filter(|id| self.data.channel(*id).is_some()) {
            self.select(id);
        }
    }

    pub fn load_notices(&mut self) {
        let before = self.alerts.items.last().map(|n| n["id"].clone()).unwrap_or(Value::Null);
        (self.alerts.busy, self.alerts.error) = (true, None);
        self.request("notices", json!({ "before": before }), Pend::Notices);
    }

    pub fn open_notices(&mut self) {
        (self.alerts.items, self.alerts.more) = (vec![], false);
        self.load_notices();
        if self.alerts.unread > 0 {
            self.alerts.unread = 0;
            self.request("notices_seen", json!({}), Pend::Silent);
        }
    }

    pub fn show_notices(&mut self, ui: &mut egui::Ui) {
        let items = std::mem::take(&mut self.alerts.items);
        let mut open = None;
        for n in &items {
            let user = int(n, "userId");
            let name = self.data.user_name(user);
            let color = theme::color(self.data.users.get(&user).and_then(|u| u["color"].as_str()));
            let image = self.avatar_file(user);
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::click());
            if response.hovered() || response.has_focus() {
                ui.painter().rect_filled(rect.expand2(vec2(8.0, 0.0)), theme::ROUND_ROW, theme::c().raised);
            }
            let face = egui::Rect::from_center_size(rect.left_center() + vec2(18.0, 0.0), vec2(36.0, 36.0));
            paint_avatar(ui, face, &name, color, image);
            let time = ui.painter().text(rect.right_center(), Align2::RIGHT_CENTER, fmt_time(int(n, "createdAt")), FontId::proportional(12.0), theme::c().muted);
            if !flag(n, "seen") {
                ui.painter().circle_filled(time.left_center() - vec2(10.0, 0.0), 4.0, theme::c().accent_text);
            }
            let (mut what, mut about) = (words(text(n, "kind")).to_string(), plain(text(n, "text")).replace('\n', " "));
            if self.narrow {
                // на телефоне рядом с именем фраза не помещается: ставим её строкой ниже
                about = if about.is_empty() { what } else { format!("{what}: {about}") };
                what = String::new();
            }
            let lines = ui.painter().with_clip_rect(rect.with_max_x(time.left() - 20.0));
            let left = rect.left() + 48.0;
            let first = rect.center().y - if about.is_empty() { 0.0 } else { 9.0 };
            let bold = lines.text(egui::pos2(left, first), Align2::LEFT_CENTER, &name, FontId::new(theme::BODY, theme::bold()), theme::c().text);
            lines.text(egui::pos2(bold.right() + 5.0, first), Align2::LEFT_CENTER, what, FontId::proportional(theme::BODY), theme::c().text);
            if !about.is_empty() {
                lines.text(egui::pos2(left, first + 19.0), Align2::LEFT_CENTER, about, FontId::proportional(13.0), theme::c().muted);
            }
            if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                open = Some(n.clone());
            }
            ui.separator();
        }
        let empty = items.is_empty();
        self.alerts.items = items;
        if let Some(error) = self.alerts.error.clone() {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(error).color(theme::c().muted));
                if ui_kit::soft(ui, "Повторить").clicked() {
                    self.load_notices();
                }
            });
        } else if self.alerts.busy {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| ui.spinner());
        } else if empty {
            ui_kit::empty(ui, "Пока ничего нового", "Здесь появятся отметки «нравится», комментарии и новые подписчики");
        } else if self.alerts.more && ui_kit::text_link(ui, "Показать ранее") {
            self.load_notices();
        }
        if let Some(n) = open {
            match int(&n, "messageId") {
                post if post > 0 => self.open_post(post, int(&n, "commentId") > 0),
                _ => self.open_profile(if text(&n, "kind") == "gift" { self.data.me_id() } else { int(&n, "userId") }),
            }
        }
    }

    pub fn alerts_push(&mut self, msg: &Value) {
        match text(msg, "t") {
            "notice" => {
                self.alerts.unread = int(msg, "unread");
                if self.feed.on_notices() {
                    self.alerts.items.insert(0, msg["notice"].clone());
                    self.alerts.unread = 0;
                    self.request("notices_seen", json!({}), Pend::Silent);
                }
            }
            "notices_seen" => self.alerts.unread = 0,
            _ => {}
        }
    }

    pub fn alerts_reply(&mut self, pend: Pend, ok: Value) {
        match pend {
            Pend::Notices => {
                self.alerts.busy = false;
                let fresh = ok["items"].as_array().cloned().unwrap_or_default();
                self.alerts.more = flag(&ok, "hasMore") && !fresh.is_empty();
                for n in fresh {
                    if !self.alerts.items.iter().any(|x| int(x, "id") == int(&n, "id")) {
                        self.alerts.items.push(n);
                    }
                }
            }
            Pend::Share => {
                let url = self.link(text(&ok, "path"));
                self.give_link(&url);
            }
            Pend::Referral => self.alerts.invite = Some(ok),
            _ => {}
        }
    }

    pub fn alerts_failed(&mut self, error: String) {
        (self.alerts.busy, self.alerts.error) = (false, Some(error));
    }

    fn link(&self, path: &str) -> String {
        self.session.as_ref().map_or_else(String::new, |s| public_base(&s.url) + path)
    }

    /// На телефоне — окно «Поделиться», на компьютере ссылка копируется.
    fn give_link(&mut self, url: &str) {
        #[cfg(target_os = "android")]
        crate::platform::android::share(url);
        #[cfg(not(target_os = "android"))]
        self.toast(if crate::platform::copy(url) { "Ссылка скопирована" } else { "Не получилось скопировать" });
    }

    pub fn share_post(&mut self, id: i64) {
        self.request("share", json!({ "messageId": id }), Pend::Share);
    }

    pub fn open_referral(&mut self) {
        self.request("referral", json!({}), Pend::Referral);
    }

    pub fn show_invite(&mut self, ctx: &egui::Context) {
        let Some(info) = self.alerts.invite.clone() else { return };
        let url = self.link(text(&info, "path"));
        let (mut open, mut send) = (true, false);
        modal_small(ctx, "Пригласить друга", &mut open, |ui| {
            ui.add(egui::Label::new("Друг зарегистрируется по вашей ссылке, проведёт с нами сутки и напишет 5 сообщений — и вы оба получите подарок «Искра».").wrap());
            ui.add_space(4.0);
            egui::Frame::none().fill(theme::c().deep).rounding(theme::ROUND).stroke(egui::Stroke::new(1.0_f32, theme::c().line)).inner_margin(12.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(RichText::new(&url).size(13.0)).wrap());
            });
            let line = format!("Приглашено: {}. Подарков получено: {} из {}.", int(&info, "invited"), int(&info, "rewarded"), int(&info, "limit"));
            ui.label(RichText::new(line).size(13.0).color(theme::c().muted));
            ui.add_space(4.0);
            send = ui_kit::primary(ui, if cfg!(target_os = "android") { "Поделиться" } else { "Скопировать ссылку" }, true);
        });
        if send {
            self.give_link(&url);
        }
        if !open || send {
            self.alerts.invite = None;
        }
    }

    /// Кнопки справа в шапке ленты. -> (открыть поиск, открыть уведомления).
    pub fn alert_buttons(&self, ui: &mut egui::Ui) -> (bool, bool) {
        ui.spacing_mut().item_spacing.x = 4.0;
        let bell = ui_kit::icon_button(ui, Icon::Bell, theme::TAP, Look::Ghost).on_hover_text("Уведомления");
        if self.alerts.unread > 0 {
            let label = if self.alerts.unread > 99 { "99+".to_string() } else { self.alerts.unread.to_string() };
            let place = bell.rect.right_top() + vec2(-8.0, 8.0);
            ui.painter().circle_filled(place, 8.0, theme::c().accent);
            ui.painter().text(place, Align2::CENTER_CENTER, label, FontId::new(10.0, theme::bold()), theme::c().accent_ink);
        }
        let find = ui_kit::icon_button(ui, Icon::Search, theme::TAP, Look::Ghost).on_hover_text("Поиск по постам");
        (find.clicked(), bell.clicked())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_links_and_addresses() {
        assert_eq!(split_tag("#футбол,"), Some(("#футбол", ",")));
        assert_eq!(split_tag("#a_1"), Some(("#a_1", "")));
        for no in ["#", "#1", "футбол", "##x", "#-ab"] {
            assert_eq!(split_tag(no), None, "{no}");
        }
        assert_eq!(public_base("https://api.loomagram.site/"), "https://loomagram.site");
        assert_eq!(public_base("http://192.168.1.55:47600"), "http://192.168.1.55:47600");
        assert_eq!(query_id("/?post=12&x=1", "post"), Some(12));
        assert_eq!(query_id("/?chat=-1", "chat"), None);
        assert_eq!(query_id("/post=1", "post"), None);
    }
}

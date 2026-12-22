//! Лента: посты подписок, популярное и видео; страница человека; комментарии к посту.
//! Страница человека — обычный канал с `pageOf`, поэтому подписка и публикация идут теми же запросами, что и у каналов.
use crate::{
    app::{App, Pend},
    net::Cmd,
    state::{flag, int, text},
    theme,
    ui_chat::{self, plural, Act},
    ui_kit::{self, Icon, Look},
    ui_side::{avatar, fmt_time, paint_avatar},
    ui_stories::Media,
};
use eframe::egui::{self, pos2, vec2, Align, FontId, Layout, Rect, RichText, Sense, Stroke};
use serde_json::{json, Value};

const TABS: [(&str, &str); 3] = [("following", "Подписки"), ("popular", "Для вас"), ("videos", "Клипы")];
const POPULAR: usize = 1;
const VIDEOS: usize = 2;
/// Без вкладок: поиск, один пост и уведомления открываются кнопками.
const SEARCH: usize = 3;
const POST: usize = 4;
const NOTICES: usize = 5;
/// Ширина колонки с постами.
const COLUMN: f32 = 600.0;

/// Откуда список постов: вкладка ленты или страница человека.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Src {
    Tab(usize),
    Page(i64),
}

#[derive(Default)]
struct List {
    posts: Vec<Value>,
    next: Option<i64>,
    loaded: bool,
    busy: bool,
    error: Option<String>,
}

#[derive(Default)]
struct Page {
    user: i64,
    /// Канал страницы, как его прислал сервер; пусто, пока человек ничего не публиковал.
    brief: Value,
    known: bool,
    count: i64,
    gifts: Vec<Value>,
    list: List,
}

#[derive(Default)]
struct Comments {
    post: Value,
    owner: i64,
    list: Vec<Value>,
    more: bool,
    loaded: bool,
    busy: bool,
    error: Option<String>,
    draft: String,
    sending: bool,
    /// Кому отвечаем: номер комментария и имя.
    reply: Option<(i64, String)>,
}

#[derive(Default)]
struct Draft {
    text: String,
    media: Option<Media>,
    busy: bool,
}

#[derive(Default)]
pub struct Feed {
    open: bool,
    tab: usize,
    tabs: [List; 5],
    query: String,
    asked: String,
    /// Кого почитать: показывается, пока в подписках мало постов.
    suggest: Vec<Value>,
    /// Увиденные посты: все за этот запуск и те, о которых сервер ещё не знает.
    seen: std::collections::HashSet<i64>,
    unsent: Vec<i64>,
    /// Пост, которым собираются поделиться у себя.
    sharing: Option<i64>,
    /// Пост, открытый по уведомлению, и нужны ли сразу его комментарии.
    post: (i64, bool),
    page: Option<Page>,
    comments: Option<Comments>,
    /// Пост на свою страницу; переживает уход со страницы.
    draft: Draft,
    /// Файл из окна выбора предназначен посту.
    pub picking: bool,
    /// Видео на экране: номер в списке, id уже запущенного файла, пауза, звук.
    clip: usize,
    #[cfg(windows)]
    started: String,
    paused: bool,
    loud: bool,
    /// Накопленная прокрутка и когда листали в последний раз.
    pull: f32,
    turned: f64,
}

/// Что нажали в посте.
enum Do {
    Chat(Act),
    React(String),
    Comments,
    Follow,
    Page(i64),
    Open,
    Delete,
    Share,
    Repost,
    Source(i64),
}

fn post_id(post: &Value) -> i64 {
    int(&post["message"], "id")
}

impl List {
    fn take(&mut self, ok: &Value, first: bool) {
        (self.busy, self.loaded, self.error) = (false, true, None);
        if first {
            self.posts.clear();
        }
        let before = self.posts.len();
        for post in ok["posts"].as_array().into_iter().flatten() {
            let id = post_id(post);
            if id > 0 && !self.posts.iter().any(|p| post_id(p) == id) {
                self.posts.push(post.clone());
            }
        }
        // порция без новых постов не должна запрашиваться снова и снова
        self.next = ok["next"].as_i64().filter(|_| self.posts.len() > before);
    }

    /// Нужен ли запрос: первый или, если `end`, следующий.
    fn wants(&self, end: bool) -> bool {
        !self.busy && self.error.is_none() && (!self.loaded || (end && self.next.is_some()))
    }
}

/// Сердце под постом: (сколько, есть ли моё, каким знаком отвечать). Знак бывает с невидимым хвостом и без него.
fn heart(message: &Value, me: i64) -> (usize, bool, String) {
    let (mut count, mut mine, mut sign) = (0, false, "❤\u{fe0f}".to_string());
    for r in message["reactions"].as_array().into_iter().flatten().filter(|r| ui_chat::plain(text(r, "emoji")) == "❤") {
        let users = r["userIds"].as_array().map(Vec::as_slice).unwrap_or_default();
        let here = users.iter().any(|u| u.as_i64() == Some(me));
        if here || !mine {
            sign = text(r, "emoji").to_string();
        }
        count += users.len();
        mine |= here;
    }
    (count, mine, sign)
}

impl Feed {
    pub fn shown(&self) -> bool {
        self.open || self.page.is_some()
    }

    pub fn on_notices(&self) -> bool {
        self.open && self.page.is_none() && self.tab == NOTICES
    }

    pub fn commenting(&self) -> bool {
        self.comments.is_some()
    }

    pub fn leave(&mut self) {
        (self.open, self.page, self.comments) = (false, None, None);
    }

    /// Запросы прежнего соединения ответа уже не получат.
    pub fn reconnected(&mut self) {
        for list in self.lists() {
            (list.busy, list.error) = (false, None);
        }
        if let Some(c) = &mut self.comments {
            if c.busy && !c.loaded {
                c.error = Some("Связь прерывалась".into());
            }
            (c.busy, c.sending) = (false, false);
        }
        self.draft.busy = false;
    }

    #[cfg(target_os = "android")]
    pub fn close(&mut self) -> bool {
        self.sharing.take().is_some() || self.comments.take().is_some() || self.page.take().is_some() || std::mem::take(&mut self.open)
    }

    fn lists(&mut self) -> impl Iterator<Item = &mut List> {
        self.tabs.iter_mut().chain(self.page.as_mut().map(|p| &mut p.list))
    }

    fn list(&mut self, src: Src) -> Option<&mut List> {
        match src {
            Src::Tab(i) => self.tabs.get_mut(i),
            Src::Page(user) => self.page.as_mut().filter(|p| p.user == user).map(|p| &mut p.list),
        }
    }

    /// Все показанные копии поста.
    fn copies(&mut self, id: i64) -> impl Iterator<Item = &mut Value> {
        let panel = self.comments.as_mut().map(|c| &mut c.post);
        let lists = self.tabs.iter_mut().chain(self.page.as_mut().map(|p| &mut p.list));
        lists.flat_map(|l| l.posts.iter_mut().map(|p| &mut p["message"])).chain(panel).filter(move |m| int(m, "id") == id)
    }

    fn patch(&mut self, message: &Value) {
        for old in self.copies(int(message, "id")) {
            let comments = old["comments"].take();
            *old = message.clone();
            if !old["comments"].is_i64() {
                old["comments"] = comments;
            }
        }
    }

    fn drop_post(&mut self, id: i64) {
        if let Some(page) = self.page.as_mut().filter(|p| p.list.posts.iter().any(|p| post_id(p) == id)) {
            page.count = (page.count - 1).max(0);
        }
        for list in self.lists() {
            list.posts.retain(|p| post_id(p) != id);
        }
        if self.comments.as_ref().map_or(false, |c| int(&c.post, "id") == id) {
            self.comments = None;
        }
    }

    /// Новый пост на открытой странице встаёт первым.
    fn add_post(&mut self, message: &Value) {
        let Some(page) = self.page.as_mut().filter(|p| int(&p.brief, "id") > 0 && int(&p.brief, "id") == int(message, "channelId")) else { return };
        if int(message, "id") > 0 && !page.list.posts.iter().any(|p| post_id(p) == int(message, "id")) {
            page.list.posts.insert(0, json!({ "message": message, "channel": page.brief }));
            page.count += 1;
        }
    }

    fn set_count(&mut self, id: i64, count: &Value) {
        if count.is_i64() {
            for m in self.copies(id) {
                m["comments"] = count.clone();
            }
        }
    }

    fn panel(&mut self, post: i64) -> Option<&mut Comments> {
        self.comments.as_mut().filter(|c| int(&c.post, "id") == post)
    }

    fn add_comments(&mut self, post: i64, fresh: &[Value]) {
        let Some(c) = self.panel(post) else { return };
        for one in fresh.iter().filter(|x| int(x, "id") > 0) {
            if !c.list.iter().any(|x| int(x, "id") == int(one, "id")) {
                c.list.push(one.clone());
            }
        }
        c.list.sort_by_key(|x| int(x, "id"));
    }

    fn drop_comment(&mut self, post: i64, id: i64) {
        if let Some(c) = self.panel(post) {
            c.list.retain(|x| int(x, "id") != id && int(x, "replyTo") != id);
            if c.reply.as_ref().map_or(false, |(to, _)| !c.list.iter().any(|x| int(x, "id") == *to)) {
                c.reply = None;
            }
        }
    }

    fn push(&mut self, msg: &Value) {
        match text(msg, "t") {
            "message" => self.add_post(&msg["message"]),
            "message_updated" => self.patch(&msg["message"]),
            "message_deleted" => self.drop_post(int(msg, "messageId")),
            "comment" => {
                let post = int(&msg["comment"], "messageId");
                self.set_count(post, &msg["count"]);
                self.add_comments(post, std::slice::from_ref(&msg["comment"]));
            }
            "comment_likes" => {
                let id = int(msg, "id");
                if let Some(one) = self.panel(int(msg, "messageId")).and_then(|c| c.list.iter_mut().find(|x| int(x, "id") == id)) {
                    one["likes"] = msg["likes"].clone();
                }
            }
            "comment_deleted" => {
                self.set_count(int(msg, "messageId"), &msg["count"]);
                self.drop_comment(int(msg, "messageId"), int(msg, "id"));
            }
            _ => {}
        }
    }
}

/// Порядок показа: под комментарием его ответы; ответ, чей комментарий ещё не подгружен, стоит сам по себе.
fn threads(list: &[Value]) -> Vec<(&Value, bool)> {
    let known = |id: i64| id > 0 && list.iter().any(|x| int(x, "id") == id);
    let roots = list.iter().filter(|c| !known(int(c, "replyTo")));
    roots.flat_map(|c| std::iter::once((c, false)).chain(list.iter().filter(|r| int(r, "replyTo") == int(c, "id")).map(|r| (r, true)))).collect()
}

/// Подписчики с учётом того, что человек подписался или отписался уже после ответа сервера.
fn followers(brief: &Value, joined: Option<&Value>) -> i64 {
    match joined.and_then(|c| c["count"].as_i64()) {
        Some(count) => count,
        None => (int(brief, "count") - flag(brief, "joined") as i64).max(0),
    }
}

/// Кнопка под постом: значок и подпись.
fn action(ui: &mut egui::Ui, icon: Icon, label: &str, on: bool) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.0), egui::Color32::PLACEHOLDER);
    let width = if label.is_empty() { 26.0 } else { galley.size().x + 34.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(width, theme::TAP), Sense::click());
    let hover = ui.ctx().animate_bool_with_time(response.id, response.hovered() || response.has_focus(), theme::FAST);
    // значок стоит вровень с текстом поста, подсветка выступает влево
    ui.painter().rect_filled(rect.with_min_x(rect.left() - 8.0), theme::ROUND, theme::c().hover.gamma_multiply(hover));
    let ink = if on { theme::c().accent_text } else if response.hovered() { theme::c().text } else { theme::c().muted };
    ui_kit::paint(ui, pos2(rect.left() + 9.0, rect.center().y), 18.0, icon, ink);
    ui.painter().galley(pos2(rect.left() + 26.0, rect.center().y - galley.size().y / 2.0), galley, ink);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Колонка по центру: строка поста не должна тянуться на всё окно.
fn column(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    let room = ui.available_rect_before_wrap();
    let width = (room.width() - 32.0).min(COLUMN);
    let place = Rect::from_min_size(pos2(room.center().x - width / 2.0, room.top()), vec2(width, room.height()));
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(place).layout(Layout::top_down(Align::Min)), body);
}

/// Верхняя полоса раздела высотой с шапку чата.
fn top_bar(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0_f32, theme::c().line));
    body(&mut ui_kit::inside(ui, rect.shrink2(vec2(12.0, 0.0)), Layout::left_to_right(Align::Center)));
}

/// Низ списка: загрузка, ошибка с повтором. -> нажали ли «Повторить».
fn tail(ui: &mut egui::Ui, busy: bool, error: Option<&str>) -> bool {
    let mut again = false;
    ui.vertical_centered(|ui| {
        ui.add_space(24.0);
        if let Some(error) = error {
            ui.add(egui::Label::new(RichText::new(error).color(theme::c().muted)).wrap());
            again = ui_kit::soft(ui, "Повторить").clicked();
        } else if busy {
            ui.spinner();
        }
        ui.add_space(24.0);
    });
    again
}

impl App {
    fn has_page(&self) -> bool {
        self.data.channels.iter().any(|c| int(c, "pageOf") == self.data.me_id())
    }

    /// Своя страница из ленты; если её ещё нет, сервер заводит.
    fn open_my_page(&mut self) {
        if !self.has_page() {
            self.quiet("page_create", json!({}));
        }
        self.open_profile(self.data.me_id());
    }

    pub fn open_feed(&mut self) {
        self.feed.leave();
        self.feed.open = true;
        self.open_tab(if self.alerts.unread > 0 { NOTICES } else if self.feed.tab < SEARCH { self.feed.tab } else { 0 });
    }

    pub fn search_posts(&mut self, query: String) {
        self.feed.leave();
        self.feed.open = true;
        self.feed.query = query;
        self.open_tab(SEARCH);
    }

    pub fn open_post(&mut self, id: i64, comments: bool) {
        self.feed.leave();
        self.feed.open = true;
        self.feed.post = (id, comments);
        self.feed.tabs[POST] = List::default();
        self.open_tab(POST);
    }

    /// Вкладка каждый раз обновляется; прежние посты видны, пока не придёт ответ.
    fn open_tab(&mut self, tab: usize) {
        self.feed.tab = tab;
        self.feed.comments = None;
        (self.feed.clip, self.feed.paused) = (0, false);
        if tab == NOTICES {
            self.open_notices();
            return;
        }
        if tab == 0 {
            self.request("suggest", json!({}), Pend::Suggest);
        }
        if tab == SEARCH {
            self.feed.asked = self.feed.query.trim().to_string();
            self.feed.tabs[SEARCH].posts.clear();
        }
        let list = &mut self.feed.tabs[tab];
        (list.loaded, list.error) = (false, None);
    }

    /// Страница человека; она же его профиль.
    pub fn open_profile(&mut self, user: i64) {
        self.feed.comments = None;
        self.feed.page = Some(Page { user, ..Page::default() });
        self.request("page_info", json!({ "userId": user }), Pend::PageInfo(user));
        self.request("user_gifts", json!({ "userId": user }), Pend::PageGifts(user));
    }

    /// Строка «Лента» над списком чатов.
    pub fn feed_entry(&mut self, ui: &mut egui::Ui) {
        if self.feed.open && self.feed.page.is_none() && self.feed.tab != VIDEOS {
            let place = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), theme::TAP));
            ui.painter().rect_filled(place, theme::ROUND, theme::c().hover);
        }
        let place = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), theme::TAP));
        if ui_kit::row(ui, Icon::Feed, "Лента", theme::c().text) {
            self.open_feed();
        }
        if self.alerts.unread > 0 {
            let spot = place.right_center() - vec2(20.0, 0.0);
            ui.painter().circle_filled(spot, 9.0, theme::c().accent);
            ui.painter().text(spot, egui::Align2::CENTER_CENTER, self.alerts.unread.min(99), FontId::new(11.0, theme::bold()), theme::c().accent_ink);
        }
        if self.feed.open && self.feed.page.is_none() && self.feed.tab == VIDEOS {
            let place = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), theme::TAP));
            ui.painter().rect_filled(place, theme::ROUND, theme::c().hover);
        }
        if ui_kit::row(ui, Icon::Clips, "Клипы", theme::c().text) {
            self.open_feed();
            self.open_tab(VIDEOS);
        }
    }

    fn pull_posts(&mut self, src: Src, end: bool) {
        if src == Src::Tab(SEARCH) && self.feed.asked.chars().count() < 2 {
            return;
        }
        let (query, post) = (self.feed.asked.clone(), self.feed.post.0);
        let Some(list) = self.feed.list(src).filter(|l| l.wants(end)) else { return };
        list.busy = true;
        let first = !list.loaded;
        if src == Src::Tab(POST) {
            self.request("post", json!({ "messageId": post }), Pend::OnePost);
            return;
        }
        let mut data = match src {
            Src::Tab(SEARCH) => json!({ "tab": "search", "q": query }),
            Src::Tab(i) => json!({ "tab": TABS[i].0 }),
            Src::Page(user) => json!({ "tab": "page", "userId": user }),
        };
        if let (false, Some(next)) = (first, list.next) {
            data["cursor"] = json!(next);
        }
        self.request("feed", data, Pend::Feed { list: src, first });
    }

    fn following(&self, channel: i64) -> bool {
        self.data.channel(channel).is_some()
    }

    /// Управляет ли каналом тот, кто сидит за программой.
    fn runs(&self, channel: i64, owner: i64) -> bool {
        self.data.channel(channel).map_or(owner == self.data.me_id() || flag(&self.data.me, "isOwner"), |c| self.can_manage(c))
    }

    pub fn show_social(&mut self, ui: &mut egui::Ui) {
        if self.feed.page.is_some() {
            self.show_page(ui);
            return;
        }
        let mut go = (false, false);
        let mut mine = false;
        top_bar(ui, |ui| {
            if self.narrow && ui_kit::icon_button(ui, Icon::Back, theme::TAP, Look::Ghost).on_hover_text("К чатам").clicked() {
                self.feed.leave();
            }
            ui.add_space(4.0);
            ui.spacing_mut().item_spacing.x = if self.narrow { 12.0 } else { 20.0 };
            // на узком телефоне вкладки прокручиваются: поиск и уведомления должны быть видны всегда
            let room = ui.available_width() - 3.0 * theme::TAP - 16.0;
            egui::ScrollArea::horizontal().id_salt("feed-tabs").max_width(room).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    for (i, (_, label)) in TABS.iter().enumerate() {
                        if ui_kit::tab(ui, label, 0, self.feed.tab == i) {
                            self.open_tab(i);
                        }
                    }
                });
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                go = self.alert_buttons(ui);
                mine = ui_kit::icon_button(ui, Icon::Plus, theme::TAP, Look::Ghost).on_hover_text("Выложить на свою страницу").clicked();
            });
        });
        if mine {
            self.open_my_page();
            return;
        }
        if go.0 {
            self.search_posts(String::new());
        } else if go.1 {
            self.open_tab(NOTICES);
        }
        let tab = self.feed.tab;
        if tab == NOTICES {
            egui::ScrollArea::vertical().id_salt("notices").auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(8.0);
                column(ui, |ui| self.show_notices(ui));
            });
            return;
        }
        self.pull_posts(Src::Tab(tab), false);
        if tab == VIDEOS {
            self.show_clips(ui);
            return;
        }
        egui::ScrollArea::vertical().id_salt(("posts", tab)).auto_shrink([false, false]).show(ui, |ui| {
            column(ui, |ui| {
                if tab == SEARCH {
                    ui.add_space(12.0);
                    let mut query = std::mem::take(&mut self.feed.query);
                    let field = ui_kit::field(ui, &mut query, "Слово или #хештег");
                    if self.feed.asked.is_empty() && query.is_empty() && !ui.ctx().wants_keyboard_input() {
                        field.request_focus();
                    }
                    self.feed.query = query;
                    // ищем, когда человек перестал печатать
                    let now = ui.input(|i| i.time);
                    if field.changed() {
                        self.feed.turned = now;
                    }
                    if self.feed.query.trim() != self.feed.asked {
                        if now - self.feed.turned > 0.4 {
                            self.open_tab(SEARCH);
                        } else {
                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                        }
                    }
                    if self.feed.asked.chars().count() < 2 {
                        ui_kit::empty(ui, "Поиск по постам", "Введите хотя бы две буквы");
                        return;
                    }
                }
                if tab != SEARCH && tab != POST && !self.has_page() {
                    ui.add_space(16.0);
                    ui.label(RichText::new("Своя страница").family(theme::bold()));
                    ui.add(egui::Label::new(RichText::new("Выкладывайте видео и фото: их увидят все в ленте.").size(13.0).color(theme::c().muted)).wrap());
                    ui.add_space(4.0);
                    if ui_kit::primary_short(ui, "Создать страницу", true) {
                        self.open_my_page();
                    }
                    ui.add_space(8.0);
                    ui.separator();
                }
                if tab == 0 && self.feed.tabs[0].loaded && self.feed.tabs[0].posts.len() < 10 {
                    self.show_suggest(ui);
                }
                let list = &self.feed.tabs[tab];
                if !list.loaded || !list.posts.is_empty() {
                    self.show_posts(ui, Src::Tab(tab), true);
                } else if tab == SEARCH {
                    ui_kit::empty(ui, "Ничего не нашлось", "Попробуйте другое слово или хештег");
                } else if tab == POPULAR {
                    ui_kit::empty(ui, "Постов пока нет", "Здесь будут посты со страниц людей");
                } else {
                    ui_kit::empty(ui, "Пока пусто", "Здесь появятся посты людей, на которых вы подписаны");
                    ui.add_space(12.0);
                    if ui.vertical_centered(|ui| ui_kit::soft(ui, "Открыть популярное").clicked()).inner {
                        self.open_tab(POPULAR);
                    }
                }
            });
        });
    }

    fn show_posts(&mut self, ui: &mut egui::Ui, src: Src, named: bool) {
        let Some(list) = self.feed.list(src) else { return };
        let posts = std::mem::take(&mut list.posts);
        let (busy, error) = (list.busy, list.error.clone());
        let mut acts: Vec<(Value, Do)> = vec![];
        for post in &posts {
            let done = ui.push_id(post_id(post), |ui| self.show_post(ui, post, named)).inner;
            acts.extend(done.into_iter().map(|what| (post.clone(), what)));
            ui.add_space(8.0);
            ui.separator();
        }
        let end = ui.cursor().min;
        let again = tail(ui, busy, error.as_deref());
        // следующую порцию просим заранее, за экран до конца
        let near = ui.is_rect_visible(Rect::from_min_size(end - vec2(0.0, 600.0), vec2(1.0, 640.0)));
        if let Some(list) = self.feed.list(src) {
            list.posts = posts;
            if again {
                list.error = None;
            }
        }
        self.pull_posts(src, near);
        for (post, what) in acts {
            self.do_post(&post, what);
        }
    }

    /// Пост побыл на экране: сообщим серверу пачкой.
    fn saw(&mut self, m: &Value) {
        let id = int(m, "id");
        if int(m, "userId") != self.data.me_id() && self.feed.seen.insert(id) {
            self.feed.unsent.push(id);
        }
        if !self.feed.unsent.is_empty() && self.feed.unsent.len() < 50 {
            self.ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
    }

    /// Зовётся каждый кадр.
    pub fn send_views(&mut self) {
        let time = self.ctx.input(|i| i.time);
        if !self.feed.unsent.is_empty() && (time * 2.0) as i64 % 2 == 0 {
            let ids: Vec<i64> = self.feed.unsent.drain(..).take(50).collect();
            self.request("viewed", json!({ "ids": ids }), Pend::Silent);
        }
    }

    /// «Из „Дворовый футбол“»: откуда репост.
    pub fn repost_source(&self, from: &Value) -> String {
        let name = match from["pageOf"].as_i64() {
            Some(user) => self.data.user_name(user),
            None => text(from, "name").to_string(),
        };
        format!("Из «{name}»")
    }

    fn show_suggest(&mut self, ui: &mut egui::Ui) {
        let list = self.feed.suggest.clone();
        if list.is_empty() {
            return;
        }
        ui.add_space(16.0);
        ui.label(RichText::new("Кого почитать").family(theme::bold()));
        let mut act = None;
        for c in &list {
            let title = self.data.title(c);
            let (color, image) = self.face_of(c);
            let joined = self.following(int(c, "id"));
            ui.horizontal(|ui| {
                let mut open = avatar(ui, 36.0, &title, color, image).on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.set_max_width((ui.available_width() - 150.0).max(80.0));
                    let name = egui::Label::new(RichText::new(&title).family(theme::bold())).truncate().sense(Sense::click());
                    open |= ui.add(name).on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                    let n = int(c, "count");
                    let about = if text(c, "about").is_empty() { format!("{n} {}", plural(n, ["подписчик", "подписчика", "подписчиков"])) } else { text(c, "about").to_string() };
                    ui.add(egui::Label::new(RichText::new(about).size(13.0).color(theme::c().muted)).truncate());
                });
                if open && int(c, "pageOf") > 0 {
                    act = Some(Do::Page(int(c, "pageOf")));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if joined {
                        ui.label(RichText::new("Вы подписаны").size(13.0).color(theme::c().muted));
                    } else if ui_kit::soft(ui, "Подписаться").clicked() {
                        act = Some(Do::Source(int(c, "id")));
                    }
                });
            });
        }
        ui.add_space(8.0);
        ui.separator();
        match act {
            Some(Do::Page(user)) => self.open_profile(user),
            Some(Do::Source(channel)) => self.follow(channel),
            _ => {}
        }
    }

    pub fn show_repost(&mut self, ctx: &egui::Context) {
        let Some(id) = self.feed.sharing else { return };
        let (mut open, mut go) = (true, false);
        crate::ui_dialogs::modal_small(ctx, "Поделиться у себя?", &mut open, |ui| {
            ui.add(egui::Label::new("Пост появится на вашей странице со ссылкой на автора.").wrap());
            ui.add_space(8.0);
            go = ui_kit::primary(ui, "Поделиться", true);
        });
        if go {
            self.request("repost", json!({ "messageId": id }), Pend::Reposted);
        }
        if go || !open {
            self.feed.sharing = None;
        }
    }

    fn show_post(&mut self, ui: &mut egui::Ui, post: &Value, named: bool) -> Vec<Do> {
        let (m, channel) = (&post["message"], &post["channel"]);
        let (me, id) = (self.data.me_id(), int(m, "channelId"));
        let following = self.following(id);
        let mut out = vec![];
        ui.add_space(12.0);
        let top = ui.cursor().min;
        ui.horizontal(|ui| {
            let time = RichText::new(fmt_time(int(m, "createdAt"))).size(12.0).color(theme::c().muted);
            if named {
                let title = self.data.title(channel);
                let (color, image) = self.face_of(channel);
                let mut open = avatar(ui, 36.0, &title, color, image).on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.set_max_width((ui.available_width() - 180.0).max(80.0));
                    let name = egui::Label::new(RichText::new(title).family(theme::bold())).truncate().sense(Sense::click());
                    open |= ui.add(name).on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                    ui.label(time);
                });
                if open {
                    out.push(match int(channel, "pageOf") {
                        owner if owner > 0 => Do::Page(owner),
                        _ => Do::Open,
                    });
                }
            } else {
                ui.label(time);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let more = ui_kit::icon_button(ui, Icon::More, 32.0, Look::Ghost).on_hover_text("Ещё");
                ui_kit::menu(ui, &format!("post-{}-{named}", int(m, "id")), &more, |ui| {
                    if following && ui_kit::row(ui, Icon::Megaphone, "Открыть канал", theme::c().text) {
                        out.push(Do::Open);
                    }
                    if !text(m, "text").is_empty() && ui_kit::row(ui, Icon::Copy, "Копировать текст", theme::c().text) {
                        out.push(Do::Chat(Act::Copy(text(m, "text").to_string())));
                    }
                    if ui_kit::row(ui, Icon::Clip, "Поделиться ссылкой", theme::c().text) {
                        out.push(Do::Share);
                    }
                    if crate::ui_stories::is_video(&m["file"]) && ui_kit::row(ui, Icon::Download, "Сохранить видео", theme::c().text) {
                        out.push(Do::Chat(Act::Save(m["file"].clone())));
                    }
                    if int(m, "userId") != me && ui_kit::row(ui, Icon::Flag, "Пожаловаться", theme::c().text) {
                        out.push(Do::Chat(Act::Report(m.clone())));
                    }
                    if (int(m, "userId") == me || self.runs(id, int(channel, "ownerId"))) && ui_kit::row(ui, Icon::Trash, "Удалить пост", theme::c().danger) {
                        out.push(Do::Delete);
                    }
                });
                if named && !following && ui_kit::soft(ui, "Подписаться").clicked() {
                    out.push(Do::Follow);
                }
            });
        });
        if m["repost"].is_object() {
            let line = egui::Label::new(RichText::new(self.repost_source(&m["repost"])).size(13.0).color(theme::c().muted)).sense(Sense::click());
            if ui.add(line).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Открыть первоисточник").clicked() {
                out.push(Do::Source(int(&m["repost"], "messageId")));
            }
        }
        let body = text(m, "text");
        if !body.is_empty() {
            ui_chat::rich_text(ui, body);
        }
        let mut acts = vec![];
        self.attachments(ui, m, theme::c().muted, true, &mut acts);
        out.extend(acts.into_iter().map(Do::Chat));
        // на телефоне ролик открывается отдельным экраном: посты не зашифрованы, и он играет прямо с сервера
        if cfg!(any(target_os = "android", target_arch = "wasm32")) && crate::ui_stories::is_video(&m["file"]) && ui_kit::soft(ui, "Смотреть видео").clicked() {
            self.browse_file(text(&m["file"], "id"));
        }
        ui_chat::link_card(ui, m, theme::c().muted);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            let (count, mine, sign) = heart(m, me);
            let number = if count > 0 { count.to_string() } else { String::new() };
            if action(ui, if mine { Icon::HeartFull } else { Icon::Heart }, &number, mine).on_hover_text("Нравится").clicked() {
                out.push(Do::React(sign));
            }
            if let Some(n) = m["comments"].as_i64() {
                if action(ui, Icon::Comment, &ui_chat::comments_label(n), false).clicked() {
                    out.push(Do::Comments);
                }
            }
            let home = |c: &Value| c["pageOf"].as_i64() == Some(me);
            if m["views"].is_i64() && !m["poll"].is_object() && channel["pageOf"].is_i64() && !home(channel) && !home(&m["repost"]) && action(ui, Icon::Repost, "", false).on_hover_text("Поделиться у себя").clicked() {
                out.push(Do::Repost);
            }
            if let Some(views) = m["views"].as_i64().filter(|n| *n > 0) {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(RichText::new(views.to_string()).size(12.0).color(theme::c().muted));
                    let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                    ui_kit::paint(ui, rect.center(), 16.0, Icon::Eye, theme::c().muted);
                });
            }
        });
        // видна большая часть поста или он занял весь экран
        let area = Rect::from_min_max(top, pos2(ui.max_rect().right(), ui.cursor().top()));
        let shown = area.intersect(ui.clip_rect());
        if shown.height() > (area.height() * 0.66).min(ui.clip_rect().height() * 0.6) {
            self.saw(m);
        }
        out
    }

    fn do_post(&mut self, post: &Value, what: Do) {
        let (id, channel) = (post_id(post), int(&post["message"], "channelId"));
        match what {
            // в открытом посте голосуют и без подписки, а событие об этом приходит только подписчикам
            Do::Chat(Act::Vote(id, option)) => self.request("vote", json!({ "messageId": id, "option": option }), Pend::Fresh),
            Do::Chat(act) => self.apply(act, channel),
            Do::React(sign) => self.request("react", json!({ "messageId": id, "emoji": sign }), Pend::Fresh),
            Do::Comments => {
                self.open_comments(post["message"].clone());
                if let Some(c) = &mut self.feed.comments {
                    c.owner = int(&post["channel"], "ownerId");
                }
            }
            Do::Follow => self.follow(channel),
            Do::Page(user) => self.open_profile(user),
            Do::Open if self.following(channel) => self.select(channel),
            Do::Open => self.toast("Подпишитесь, чтобы открыть канал"),
            Do::Share => self.share_post(id),
            Do::Repost => self.feed.sharing = Some(id),
            Do::Source(post) => self.open_post(post, false),
            Do::Delete => self.quiet("delete", json!({ "messageId": id })),
        }
    }

    fn follow(&mut self, channel: i64) {
        self.request("join_chat", json!({ "channelId": channel }), Pend::Joined);
    }

    /* ---------- видео ---------- */

    /// На сколько роликов перелистнуть: колесо, свайп или клавиши.
    fn clip_turn(&mut self, ui: &egui::Ui, touch: &egui::Response) -> i64 {
        let wheel = ui.input(|i| i.raw_scroll_delta.y);
        if touch.dragged() {
            self.feed.pull += touch.drag_delta().y;
        } else if ui.rect_contains_pointer(ui.max_rect()) {
            self.feed.pull += wheel;
        }
        let time = ui.input(|i| i.time);
        let mut turn = 0;
        if touch.drag_stopped() || (!touch.dragged() && self.feed.pull.abs() > 40.0) {
            // колесо и тачпад шлют прокрутку пачкой: одно движение — один ролик
            if self.feed.pull.abs() > 40.0 && time - self.feed.turned > 0.4 {
                turn = if self.feed.pull < 0.0 { 1 } else { -1 };
            }
            self.feed.pull = 0.0;
        }
        if !ui.ctx().wants_keyboard_input() {
            ui.input(|i| {
                let hit = |key| i.key_pressed(key) as i64;
                turn += hit(egui::Key::ArrowDown) + hit(egui::Key::PageDown) - hit(egui::Key::ArrowUp) - hit(egui::Key::PageUp);
                self.feed.paused ^= i.key_pressed(egui::Key::Space);
            });
        }
        turn
    }

    fn show_clips(&mut self, ui: &mut egui::Ui) {
        let list = &mut self.feed.tabs[VIDEOS];
        let (count, busy, error) = (list.posts.len(), list.busy, list.error.clone());
        self.feed.clip = self.feed.clip.min(count.saturating_sub(1));
        let Some(post) = list.posts.get(self.feed.clip).cloned() else {
            if !busy && error.is_none() {
                ui_kit::empty(ui, "Клипов пока нет", "Выложите первый: его увидят все");
                ui.add_space(12.0);
                if ui.vertical_centered(|ui| ui_kit::soft(ui, "Выложить видео").clicked()).inner {
                    self.open_my_page();
                }
            } else if tail(ui, busy, error.as_deref()) {
                self.feed.tabs[VIDEOS].error = None;
            }
            return;
        };
        let m = &post["message"];
        self.saw(m);
        let full = ui.available_rect_before_wrap();
        // справа от ролика столбик действий, снизу строка с автором
        let room = Rect::from_min_max(full.min + vec2(12.0, 12.0), full.max - vec2(68.0, 72.0));
        let touch = ui.interact(room, egui::Id::new("clip"), Sense::click_and_drag());
        let mut turn = self.clip_turn(ui, &touch);
        if touch.clicked() {
            self.feed.loud = !self.feed.loud;
        }
        let stage = self.clip_stage(ui, room, &m["file"]);
        let mut todo = vec![];

        let place = Rect::from_min_max(pos2(stage.right() + 12.0, stage.top()), pos2(stage.right() + 56.0, stage.bottom()));
        let mut side = ui_kit::inside(ui, place, Layout::bottom_up(Align::Center));
        side.spacing_mut().item_spacing.y = 4.0;
        let mut tool = |icon: Icon, tip: &str, count: Option<i64>| {
            if let Some(n) = count {
                side.label(RichText::new(n.to_string()).size(12.0).color(theme::c().muted));
            }
            ui_kit::icon_button(&mut side, icon, 40.0, Look::Ghost).on_hover_text(tip).clicked()
        };
        turn += tool(Icon::Down, "Следующее", None) as i64;
        turn -= tool(Icon::Up, "Предыдущее", None) as i64;
        if int(m, "userId") != self.data.me_id() && tool(Icon::Flag, "Пожаловаться", None) {
            todo.push(Do::Chat(Act::Report(m.clone())));
        }
        if cfg!(windows) {
            let (icon, tip) = if self.feed.loud { (Icon::Sound, "Выключить звук") } else { (Icon::SoundOff, "Включить звук") };
            self.feed.loud ^= tool(icon, tip, None);
        }
        if let Some(n) = m["comments"].as_i64() {
            if tool(Icon::Comment, "Комментарии", Some(n)) {
                todo.push(Do::Comments);
            }
        }
        let (hearts, mine, sign) = heart(m, self.data.me_id());
        if tool(if mine { Icon::HeartFull } else { Icon::Heart }, "Нравится", Some(hearts as i64)) {
            todo.push(Do::React(sign));
        }

        let channel = &post["channel"];
        let title = self.data.title(channel);
        let (color, image) = self.face_of(channel);
        // подпись не уже ролика с кнопками, но и не уже, чем нужно имени и «Подписаться»
        let width = (stage.width() + 56.0).max(360.0).min(full.width() - 24.0);
        let left = stage.left().min(full.right() - 12.0 - width);
        let foot = Rect::from_min_size(pos2(left, full.bottom() - 60.0), vec2(width, 52.0));
        let mut foot = ui_kit::inside(ui, foot, Layout::left_to_right(Align::Center));
        if avatar(&mut foot, 36.0, &title, color, image).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            todo.push(match int(channel, "pageOf") {
                owner if owner > 0 => Do::Page(owner),
                _ => Do::Open,
            });
        }
        foot.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if !self.following(int(m, "channelId")) && ui_kit::soft(ui, "Подписаться").clicked() {
                todo.push(Do::Follow);
            }
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add_space(8.0);
                ui.add(egui::Label::new(RichText::new(title).family(theme::bold())).truncate());
                let line = if text(m, "text").is_empty() { fmt_time(int(m, "createdAt")) } else { ui_chat::plain(text(m, "text")).replace('\n', " ") };
                ui.add(egui::Label::new(RichText::new(line).size(13.0).color(theme::c().muted)).truncate());
            });
        });

        let target = (self.feed.clip as i64 + turn.signum()).clamp(0, count as i64 - 1) as usize;
        if target != self.feed.clip {
            (self.feed.clip, self.feed.paused, self.feed.turned) = (target, false, ui.input(|i| i.time));
            #[cfg(windows)]
            self.forget_clips();
        }
        self.pull_posts(Src::Tab(VIDEOS), self.feed.clip + 3 > count);
        for what in todo {
            self.do_post(&post, what);
        }
    }

    /// Проигрыватели далёких роликов закрываем: каждый держит поток и звук в памяти.
    #[cfg(windows)]
    fn forget_clips(&mut self) {
        for (i, post) in self.feed.tabs[VIDEOS].posts.iter().enumerate() {
            if i.abs_diff(self.feed.clip) > 1 {
                self.videos.remove(text(&post["message"]["file"], "id"));
            }
        }
    }

    /// Ролик в области `room`. -> где он нарисован.
    #[cfg(windows)]
    fn clip_stage(&mut self, ui: &mut egui::Ui, room: Rect, file: &Value) -> Rect {
        use crate::app::Video;
        let id = text(file, "id").to_string();
        if !self.videos.contains_key(&id) {
            let known = crate::video::kind(text(file, "name"), text(file, "mime")).is_some();
            self.videos.insert(id.clone(), if known { Video::Loading } else { Video::Failed });
            self.play_file(file.clone());
        }
        let size = self.video_frame(ui.ctx(), &id).unwrap_or(vec2(9.0, 16.0));
        let stage = crate::ui_stories::fit(room, size);
        let note = |line: &str| {
            ui.painter().text(stage.center(), egui::Align2::CENTER_CENTER, line, FontId::proportional(theme::BODY), theme::c().soft);
        };
        ui.painter().rect_filled(stage, theme::ROUND_ROW, egui::Color32::BLACK);
        match self.videos.get(&id) {
            Some(Video::Ready { player, .. }) if player.state().error => note("Не получилось воспроизвести"),
            Some(Video::Ready { player, texture, .. }) => {
                if let Some(t) = texture {
                    egui::Image::from_texture((t.id(), t.size_vec2())).rounding(theme::ROUND_ROW).paint_at(ui, stage);
                }
                let state = player.state();
                player.set_quiet(!self.feed.loud);
                let ended = !state.playing && state.duration > 0.0 && state.position >= state.duration - 0.05;
                if self.feed.started != id || (ended && !self.feed.paused) {
                    self.feed.started = id;
                    player.restart();
                } else if state.playing == (self.feed.paused || crate::desktop::hidden()) {
                    player.toggle();
                }
                if self.feed.paused {
                    ui_chat::play_mark(ui.painter(), stage.center(), false);
                }
                let part = if state.duration > 0.0 { (state.position / state.duration).clamp(0.0, 1.0) } else { 0.0 };
                let bar = Rect::from_min_max(pos2(stage.left() + 8.0, stage.bottom() - 10.0), pos2(stage.right() - 8.0, stage.bottom() - 8.0));
                ui.painter().rect_filled(bar, 1.0, egui::Color32::from_white_alpha(60));
                ui.painter().rect_filled(bar.with_max_x(bar.left() + bar.width() * part), 1.0, egui::Color32::WHITE);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
            }
            Some(Video::Failed) => note("Не удалось загрузить"),
            _ => {
                ui.put(Rect::from_center_size(stage.center(), vec2(28.0, 28.0)), egui::Spinner::new());
            }
        }
        stage
    }

    /// В самом окне показать ролик нечем: на телефоне открывается свой проигрыватель, на Linux — браузер.
    #[cfg(not(windows))]
    fn clip_stage(&mut self, ui: &mut egui::Ui, room: Rect, file: &Value) -> Rect {
        let stage = crate::ui_stories::fit(room, vec2(9.0, 16.0));
        ui.painter().rect(stage, theme::ROUND_ROW, theme::c().deep, Stroke::new(1.0_f32, theme::c().line));
        if ui.put(Rect::from_center_size(stage.center(), vec2(160.0, 44.0)), egui::Button::new("Смотреть видео")).clicked() {
            #[cfg(target_os = "android")]
            self.play_clips();
            #[cfg(not(target_os = "android"))]
            self.browse_file(text(file, "id"));
        }
        #[cfg(target_os = "android")]
        let _ = file;
        stage
    }

    /// Все загруженные ролики подряд: дальше листает проигрыватель.
    #[cfg(target_os = "android")]
    fn play_clips(&mut self) {
        let Some(base) = self.session.as_ref().map(|s| crate::api::base(&s.url)) else { return };
        let clip = |p: &Value| {
            let body = ui_chat::plain(text(&p["message"], "text")).replace('\n', " ");
            let name = self.data.title(&p["channel"]);
            (format!("{base}/files/{}", text(&p["message"]["file"], "id")), if body.is_empty() { name } else { format!("{name}: {body}") })
        };
        let clips: Vec<(String, String)> = self.feed.tabs[VIDEOS].posts.iter().map(clip).collect();
        crate::platform::android::play(&clips, self.feed.clip);
    }

    /* ---------- страница человека ---------- */

    fn show_page(&mut self, ui: &mut egui::Ui) {
        let Some(user) = self.feed.page.as_ref().map(|p| p.user) else { return };
        self.pull_posts(Src::Page(user), false);
        let own = user == self.data.me_id();
        let name = self.data.user_name(user);
        let mut back = false;
        top_bar(ui, |ui| {
            back = ui_kit::icon_button(ui, Icon::Back, theme::TAP, Look::Ghost).on_hover_text("Назад").clicked();
            ui.add(egui::Label::new(RichText::new(if own { "Моя страница" } else { &name }).family(theme::bold())).truncate());
        });
        egui::ScrollArea::vertical().id_salt(("page", user)).auto_shrink([false, false]).show(ui, |ui| {
            column(ui, |ui| {
                self.page_head(ui, user, &name);
                if own {
                    self.page_composer(ui);
                }
                ui.add_space(8.0);
                ui.separator();
                if self.feed.page.as_ref().map_or(false, |p| p.list.loaded && p.list.posts.is_empty()) {
                    ui_kit::empty(ui, "Постов пока нет", if own { "Напишите первый: его увидят подписчики" } else { "" });
                } else {
                    self.show_posts(ui, Src::Page(user), false);
                }
            });
        });
        if back {
            (self.feed.page, self.feed.comments) = (None, None);
        }
    }

    fn page_head(&mut self, ui: &mut egui::Ui, user: i64, name: &str) {
        let Some(page) = &self.feed.page else { return };
        let (brief, known, count, gifts) = (page.brief.clone(), page.known, page.count, page.gifts.clone());
        let info = self.data.users.get(&user).cloned().unwrap_or(Value::Null);
        let image = self.avatar_file(user);
        let (me, id) = (self.data.me_id(), int(&brief, "id"));
        ui.add_space(24.0);
        ui.horizontal(|ui| {
            avatar(ui, 72.0, name, theme::color(info["color"].as_str()), image);
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.spacing_mut().interact_size.y = 0.0;
                ui.horizontal(|ui| {
                    if flag(&info, "badge") {
                        crate::ui_extra::badge(ui, 16.0);
                    }
                    ui.add(egui::Label::new(RichText::new(name).size(20.0).family(theme::bold())).truncate());
                });
                let mut line = format!("@{}", text(&info, "username"));
                if user != me && flag(&info, "online") {
                    line += " · в сети";
                } else if user != me && int(&info, "lastSeen") > 0 {
                    line += &format!(" · был(а) в сети {}", fmt_time(int(&info, "lastSeen")));
                }
                ui.label(RichText::new(line).size(13.0).color(theme::c().muted));
                if known {
                    let n = followers(&brief, self.data.channel(id));
                    let line = format!("{n} {} · {count} {}", plural(n, ["подписчик", "подписчика", "подписчиков"]), plural(count, ["пост", "поста", "постов"]));
                    ui.label(RichText::new(line).size(13.0).color(theme::c().soft));
                }
            });
        });
        if !text(&info, "status").is_empty() {
            ui.add_space(4.0);
            ui.add(egui::Label::new(text(&info, "status")).wrap());
        }
        ui.add_space(8.0);
        let dm = self.data.channels.iter().find(|c| text(c, "kind") == "dm" && self.data.peer(c) == user).map(|c| int(c, "id"));
        ui.horizontal_wrapped(|ui| {
            if user == me {
                if ui_kit::soft(ui, "Изменить имя и статус").clicked() {
                    self.dialogs.profile = Some((text(&self.data.me, "displayName").to_string(), text(&self.data.me, "status").to_string()));
                }
                if ui_kit::soft(ui, "Подарки и галочка").clicked() {
                    self.open_shop(None);
                }
                return;
            }
            if id > 0 && self.following(id) {
                let anchor = ui_kit::soft(ui, "Вы подписаны");
                ui_kit::menu(ui, "unfollow", &anchor, |ui| {
                    if ui_kit::row(ui, Icon::Logout, "Отписаться", theme::c().danger) {
                        self.quiet("leave_chat", json!({ "channelId": id }));
                    }
                });
            } else if id > 0 && ui_kit::primary_short(ui, "Подписаться", true) {
                self.follow(id);
            }
            if ui_kit::soft(ui, "Поделиться").clicked() {
                self.request("share", json!({ "userId": user }), Pend::Share);
            }
            if ui_kit::soft(ui, "Написать").clicked() {
                self.request("open_dm", json!({ "userId": user }), Pend::Open);
            }
            if ui_kit::soft(ui, "Подарить").clicked() {
                self.open_shop(Some(user));
            }
            if let Some(dm) = dm {
                if ui_kit::soft(ui, "Медиа и файлы").clicked() {
                    self.open_media(dm);
                }
            }
        });
        if !gifts.is_empty() {
            ui_kit::caption(ui, "Подарки");
            ui.horizontal_wrapped(|ui| {
                for g in &gifts {
                    let tip = format!("{} №{} из {}", text(g, "name"), int(g, "serial"), int(g, "supply"));
                    crate::gift_art::tile(ui, 64.0, text(g, "gift"), theme::color(g["color"].as_str()), int(g, "serial"), true).on_hover_text(tip);
                }
            });
        }
    }

    fn page_composer(&mut self, ui: &mut egui::Ui) {
        let mut draft = std::mem::take(&mut self.feed.draft);
        let (mut pick, mut post, mut clear) = (false, false, false);
        ui.add_space(12.0);
        ui.add_enabled_ui(!draft.busy, |ui| {
            ui_kit::text_area(ui, &mut draft.text, "Что нового?", 2, 4000);
            if let Some(media) = &draft.media {
                ui.horizontal(|ui| {
                    clear = ui_kit::icon_button(ui, Icon::Close, 32.0, Look::Ghost).on_hover_text("Убрать файл").clicked();
                    if let Some(uri) = &media.uri {
                        ui.add(egui::Image::new(uri.clone()).fit_to_original_size(1.0).max_height(96.0).max_width(200.0).rounding(theme::ROUND_ROW));
                    } else {
                        ui.add(egui::Label::new(RichText::new(&media.name).size(13.0).color(theme::c().soft)).truncate());
                    }
                });
            }
        });
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!draft.busy, |ui| pick = ui_kit::soft(ui, "Фото или видео").clicked());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let full = draft.media.is_some() || !draft.text.trim().is_empty();
                post = ui_kit::primary_short(ui, if draft.busy { "Публикуем…" } else { "Опубликовать" }, full && !draft.busy);
            });
        });
        if clear {
            self.forget_picture(&mut draft);
        }
        self.feed.draft = draft;
        if pick {
            (self.picking, self.feed.picking) = (None, true);
            crate::platform::pick_file();
        }
        if post {
            self.feed.draft.busy = true;
            match self.feed.page.as_ref().map(|p| int(&p.brief, "id")).filter(|id| *id > 0) {
                Some(id) => self.send_post(id),
                None => self.request("page_create", json!({}), Pend::PageCreated),
            }
        }
    }

    fn forget_picture(&mut self, draft: &mut Draft) {
        if let Some(uri) = draft.media.take().and_then(|m| m.uri) {
            self.ctx.forget_image(&uri);
        }
    }

    /// Файл, выбранный для поста.
    pub fn page_media(&mut self, name: String, bytes: Vec<u8>) {
        self.feed.picking = false;
        match self.read_media(name, bytes) {
            Ok(media) => {
                let mut draft = std::mem::take(&mut self.feed.draft);
                self.forget_picture(&mut draft);
                draft.media = Some(media);
                self.feed.draft = draft;
            }
            Err(error) => self.toast(error),
        }
    }

    fn send_post(&mut self, channel: i64) {
        let body = self.feed.draft.text.trim().to_string();
        match (&self.feed.draft.media, self.cmd.clone()) {
            (Some(m), Some(cmd)) => {
                let (name, mime, bytes) = (m.name.clone(), m.mime.clone(), m.bytes.clone());
                let tag = self.next_tag();
                self.pend.insert(tag, Pend::PagePosted);
                let _ = cmd.send(Cmd::Upload { tag, channel_id: channel, name, mime, bytes, text: body, extra: json!({}) });
            }
            _ => self.request("send", json!({ "channelId": channel, "text": body }), Pend::PagePosted),
        }
    }

    /* ---------- комментарии ---------- */

    pub fn open_comments(&mut self, post: Value) {
        let id = int(&post, "id");
        self.feed.comments = Some(Comments { post, busy: true, ..Comments::default() });
        self.request("comments", json!({ "messageId": id }), Pend::Comments { message: id, older: false });
    }

    pub fn show_comments(&mut self, ui: &mut egui::Ui) {
        let Some(mut c) = self.feed.comments.take() else { return };
        let (id, runs) = (int(&c.post, "id"), self.runs(int(&c.post, "channelId"), c.owner));
        let (mut close, mut load, mut send, mut page) = (false, false, false, None);
        top_bar(ui, |ui| {
            let n = int(&c.post, "comments");
            ui.add_space(4.0);
            ui.label(RichText::new(if n > 0 { ui_chat::comments_label(n) } else { "Комментарии".into() }).family(theme::bold()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                close = ui_kit::icon_button(ui, Icon::Close, 32.0, Look::Ghost).on_hover_text("Закрыть").clicked();
            });
        });
        egui::TopBottomPanel::bottom("comment-field").frame(egui::Frame::none().inner_margin(egui::Margin::same(12.0))).show_inside(ui, |ui| {
            if let Some((_, name)) = &c.reply {
                let line = format!("Ответ: {name}");
                let cancel = ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    let cancel = ui_kit::icon_button(ui, Icon::Close, 28.0, Look::Ghost).on_hover_text("Не отвечать").clicked();
                    ui.with_layout(Layout::left_to_right(Align::Min), |ui| ui.add(egui::Label::new(RichText::new(line).size(13.0).color(theme::c().muted)).truncate()));
                    cancel
                });
                if cancel.inner {
                    c.reply = None;
                }
            }
            ui.horizontal(|ui| {
                let width = ui.available_width() - theme::TAP - ui.spacing().item_spacing.x;
                let field = ui.allocate_ui(vec2(width, theme::TAP), |ui| ui_kit::field(ui, &mut c.draft, "Комментарий")).inner;
                if let Some((end, _)) = c.draft.char_indices().nth(1000) {
                    c.draft.truncate(end);
                }
                let ready = !c.draft.trim().is_empty() && !c.sending;
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let button = ui.add_enabled_ui(ready, |ui| ui_kit::icon_button(ui, Icon::Send, theme::TAP, Look::Solid).on_hover_text("Отправить").clicked()).inner;
                send = ready && (enter || button);
                if enter {
                    field.request_focus();
                }
            });
        });
        egui::ScrollArea::vertical().id_salt(("comments", id)).auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
            egui::Frame::none().inner_margin(egui::Margin::symmetric(16.0, 12.0)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let body = text(&c.post, "text");
                if !body.is_empty() {
                    ui_chat::rich_text(ui, body);
                    ui.separator();
                }
                if c.more && !c.busy && c.error.is_none() {
                    load = ui_kit::text_link(ui, "Показать ранее");
                }
                for (one, nested) in threads(&c.list) {
                    ui.push_id(int(one, "id"), |ui| {
                        ui.horizontal_top(|ui| {
                            if nested {
                                ui.add_space(32.0);
                            }
                            ui.vertical(|ui| {
                                if self.show_comment(ui, one, runs, &mut page) {
                                    c.reply = Some((int(one, "id"), self.data.user_name(int(one, "userId"))));
                                }
                            });
                        });
                    });
                }
                if c.busy || c.error.is_some() {
                    load |= tail(ui, c.busy, c.error.as_deref());
                } else if c.loaded && c.list.is_empty() {
                    ui_kit::empty(ui, "Комментариев пока нет", "Напишите первый");
                }
            });
        });
        if load {
            (c.busy, c.error) = (true, None);
            let mut data = json!({ "messageId": id });
            // пока первая порция не пришла, в списке может стоять только что написанный комментарий
            if let Some(first) = c.list.first().filter(|_| c.loaded) {
                data["before"] = first["id"].clone();
            }
            self.request("comments", data, Pend::Comments { message: id, older: c.loaded });
        }
        if send {
            c.sending = true;
            self.request("comment_add", json!({ "messageId": id, "text": c.draft.trim(), "replyTo": c.reply.as_ref().map(|(to, _)| *to) }), Pend::CommentAdded(id));
        }
        if !close {
            self.feed.comments = Some(c);
        }
        if let Some(user) = page {
            self.open_profile(user);
        }
    }

    /// -> нажали ли «Ответить».
    fn show_comment(&mut self, ui: &mut egui::Ui, one: &Value, runs: bool, page: &mut Option<i64>) -> bool {
        let mut reply = false;
        let (id, user) = (int(one, "id"), int(one, "userId"));
        let name = self.data.user_name(user);
        let color = theme::color(self.data.users.get(&user).and_then(|u| u["color"].as_str()));
        let image = self.avatar_file(user);
        let own = user == self.data.me_id();
        ui.add_space(4.0);
        ui.horizontal_top(|ui| {
            let (face, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
            paint_avatar(ui, face, &name, color, image);
            let mut open = response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let head = vec2(ui.available_width(), 28.0);
                ui.allocate_ui_with_layout(head, Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if !own && ui_kit::icon_button(ui, Icon::Flag, 28.0, Look::Ghost).on_hover_text("Пожаловаться").clicked() {
                        self.open_comment_report(one);
                    }
                    if (own || runs) && ui_kit::icon_button(ui, Icon::Trash, 28.0, Look::Ghost).on_hover_text("Удалить комментарий").clicked() {
                        self.request("comment_delete", json!({ "id": id }), Pend::CommentDeleted { message: int(one, "messageId"), id });
                    }
                    ui.label(RichText::new(fmt_time(int(one, "createdAt"))).size(12.0).color(theme::c().muted));
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let label = egui::Label::new(RichText::new(&name).size(13.0).family(theme::bold())).truncate().sense(Sense::click());
                        open |= ui.add(label).on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                    });
                });
                ui.add(egui::Label::new(&*ui_chat::plain(text(one, "text"))).wrap());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let link = |label: String, ink| egui::Label::new(RichText::new(label).size(12.0).color(ink)).sense(Sense::click());
                    reply = ui.add(link("Ответить".into(), theme::c().muted)).on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                    // прежний сервер лайков у комментариев не знает
                    if let Some(likes) = one["likes"].as_i64() {
                        let liked = flag(one, "liked");
                        let (rect, press) = ui.allocate_exact_size(vec2(if likes > 0 { 36.0 } else { 20.0 }, 24.0), Sense::click());
                        let ink = if liked { theme::c().accent_text } else if press.hovered() { theme::c().text } else { theme::c().muted };
                        ui_kit::paint(ui, rect.left_center() + vec2(8.0, 0.0), 14.0, if liked { Icon::HeartFull } else { Icon::Heart }, ink);
                        if likes > 0 {
                            ui.painter().text(rect.left_center() + vec2(20.0, 0.0), egui::Align2::LEFT_CENTER, likes, FontId::proportional(12.0), ink);
                        }
                        if press.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Нравится").clicked() {
                            self.request("comment_like", json!({ "id": id }), Pend::CommentLiked(int(one, "messageId")));
                        }
                    }
                });
            });
            if open {
                *page = Some(user);
            }
        });
        reply
    }

    /* ---------- ответы сервера ---------- */

    pub fn feed_push(&mut self, msg: &Value) {
        self.feed.push(msg);
    }

    pub fn feed_reply(&mut self, pend: Pend, ok: Value) {
        match pend {
            Pend::Feed { list, first } => {
                if let Some(list) = self.feed.list(list) {
                    list.take(&ok, first);
                }
            }
            Pend::Suggest => self.feed.suggest = ok["items"].as_array().cloned().unwrap_or_default(),
            Pend::Reposted => {
                self.feed.add_post(&ok["message"]);
                self.data.push(&json!({ "t": "message", "message": ok["message"] }), None);
                self.toast("Пост на вашей странице");
            }
            Pend::OnePost => {
                let post = ok["post"].clone();
                self.feed.tabs[POST].take(&json!({ "posts": [post] }), true);
                if std::mem::take(&mut self.feed.post.1) && post["message"].is_object() {
                    self.do_post(&post, Do::Comments);
                }
            }
            Pend::CommentLiked(message) => {
                let fresh = &ok["comment"];
                if let Some(one) = self.feed.panel(message).and_then(|c| c.list.iter_mut().find(|x| int(x, "id") == int(fresh, "id"))) {
                    *one = fresh.clone();
                }
            }
            Pend::Fresh if ok["message"].is_object() => {
                self.feed.patch(&ok["message"]);
                self.data.push(&json!({ "t": "message_updated", "message": ok["message"] }), None);
            }
            Pend::PageInfo(user) => {
                if let Some(page) = self.feed.page.as_mut().filter(|p| p.user == user) {
                    (page.brief, page.known, page.count) = (ok["page"].clone(), true, int(&ok, "posts"));
                }
            }
            Pend::PageGifts(user) => {
                if let Some(page) = self.feed.page.as_mut().filter(|p| p.user == user) {
                    page.gifts = ok["gifts"].as_array().cloned().unwrap_or_default();
                }
            }
            Pend::PageCreated => {
                let channel = ok["channel"].clone();
                let (id, me) = (int(&channel, "id"), self.data.me_id());
                if id == 0 {
                    self.feed_failed(Pend::PageCreated, "Не удалось создать страницу".into());
                    return;
                }
                if let Some(page) = self.feed.page.as_mut().filter(|p| p.user == me) {
                    page.brief = json!({ "id": id, "name": channel["name"], "kind": "channel", "pageOf": me, "ownerId": me, "count": channel["count"], "joined": true });
                    page.known = true;
                }
                self.data.upsert_channel(channel);
                if self.feed.draft.busy {
                    self.send_post(id);
                }
            }
            Pend::PagePosted => {
                let mut draft = std::mem::take(&mut self.feed.draft);
                self.forget_picture(&mut draft);
                if ok["message"].is_object() {
                    self.feed.add_post(&ok["message"]);
                    self.data.push(&json!({ "t": "message", "message": ok["message"] }), None);
                }
                self.toast("Опубликовано");
            }
            Pend::Joined if ok["channel"].is_object() => self.data.upsert_channel(ok["channel"].clone()),
            Pend::Comments { message, older } => {
                let fresh = ok["comments"].as_array().cloned().unwrap_or_default();
                if let Some(c) = self.feed.panel(message) {
                    (c.busy, c.loaded, c.error) = (false, true, None);
                    // пустая порция «ранее» — конец, что бы ни обещал сервер
                    c.more = flag(&ok, "hasMore") && !(older && fresh.is_empty());
                }
                self.feed.add_comments(message, &fresh);
            }
            Pend::CommentAdded(message) => {
                if let Some(c) = self.feed.panel(message) {
                    c.sending = false;
                    c.reply = None;
                    c.draft.clear();
                }
                self.count_comments(message, &ok["count"]);
                self.feed.add_comments(message, std::slice::from_ref(&ok["comment"]));
            }
            Pend::CommentDeleted { message, id } => {
                self.count_comments(message, &ok["count"]);
                self.feed.drop_comment(message, id);
            }
            _ => {}
        }
    }

    /// Новое число комментариев: в ленте и в открытом чате.
    fn count_comments(&mut self, message: i64, count: &Value) {
        self.feed.set_count(message, count);
        for post in self.data.messages.values_mut().flatten().filter(|m| count.is_i64() && int(m, "id") == message) {
            post["comments"] = count.clone();
        }
    }

    pub fn feed_failed(&mut self, pend: Pend, error: String) {
        match pend {
            Pend::Feed { list, .. } => {
                if let Some(list) = self.feed.list(list) {
                    (list.busy, list.error) = (false, Some(error));
                }
            }
            Pend::OnePost => {
                let list = &mut self.feed.tabs[POST];
                (list.busy, list.error) = (false, Some(error));
            }
            Pend::Comments { message, .. } => {
                if let Some(c) = self.feed.panel(message) {
                    (c.busy, c.error) = (false, Some(error));
                }
            }
            Pend::CommentAdded(message) => {
                if let Some(c) = self.feed.panel(message) {
                    c.sending = false;
                }
                self.toast(error);
            }
            Pend::PageInfo(_) => {} // об ошибке скажет список постов той же страницы
            _ => {
                self.feed.draft.busy = false;
                self.toast(error);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post(id: i64) -> Value {
        json!({ "message": { "id": id, "channelId": 9, "comments": 0, "text": "старый" }, "channel": { "id": 9 } })
    }

    #[test]
    fn portions_merge_without_repeats_and_stop() {
        let mut l = List::default();
        assert!(l.wants(false), "первый запрос нужен сразу");
        l.take(&json!({ "posts": [post(5), post(4)], "next": 4 }), true);
        assert!(!l.wants(false) && l.wants(true));
        l.take(&json!({ "posts": [post(4), post(3), { "channel": null }], "next": 3 }), false);
        assert_eq!(l.posts.iter().map(post_id).collect::<Vec<_>>(), [5, 4, 3]);
        l.take(&json!({ "posts": [post(3)], "next": 3 }), false);
        assert!(!l.wants(true), "те же посты с тем же next не зацикливают загрузку");
        l.take(&json!({ "posts": [post(8)], "next": null }), true);
        assert_eq!(l.posts.len(), 1, "обновление заменяет список");
        l.take(&json!({}), true);
        assert!(l.posts.is_empty() && !l.wants(true), "ответ без полей не ломает ленту");
        (l.loaded, l.error) = (false, Some("Неизвестный запрос".into()));
        assert!(!l.wants(true), "после ошибки ждём человека, а не повторяем сами");
    }

    #[test]
    fn events_update_every_copy_of_a_post() {
        let mut f = Feed::default();
        f.tabs[0].posts = vec![post(5)];
        let list = List { posts: vec![post(5)], ..List::default() };
        f.page = Some(Page { user: 1, brief: json!({ "id": 9 }), count: 1, list, ..Page::default() });
        f.comments = Some(Comments { post: post(5)["message"].clone(), ..Comments::default() });
        for _ in 0..2 {
            f.push(&json!({ "t": "comment", "comment": { "id": 7, "messageId": 5, "channelId": 9 }, "count": 1 }));
        }
        assert_eq!(f.comments.as_ref().unwrap().list.len(), 1, "ответ и событие об одном комментарии");
        f.push(&json!({ "t": "message_updated", "message": { "id": 5, "channelId": 9, "text": "новый" } }));
        assert_eq!(f.copies(5).map(|m| (text(m, "text").to_string(), int(m, "comments"))).collect::<Vec<_>>(), vec![("новый".to_string(), 1); 3]);
        for (id, channel) in [(6, 9), (6, 9), (7, 10)] {
            f.push(&json!({ "t": "message", "message": { "id": id, "channelId": channel } }));
        }
        let page = f.page.as_ref().unwrap();
        assert_eq!((page.list.posts.len(), page.count), (2, 2));
        f.push(&json!({ "t": "comment_deleted", "id": 7, "messageId": 5, "channelId": 9, "count": 0 }));
        assert!(f.comments.as_ref().unwrap().list.is_empty());
        f.push(&json!({ "t": "message_deleted", "messageId": 5, "channelId": 9 }));
        assert!(f.tabs[0].posts.is_empty() && f.comments.is_none() && f.page.as_ref().unwrap().count == 1);
        for t in ["comment", "comment_deleted", "message", "message_updated", "message_deleted"] {
            f.push(&json!({ "t": t }));
        }
    }

    #[test]
    fn heart_joins_both_spellings() {
        let m = json!({ "reactions": [{ "emoji": "👍", "userIds": [1] }, { "emoji": "❤", "userIds": [2, 3] }, { "emoji": "❤\u{fe0f}", "userIds": [4] }] });
        assert_eq!(heart(&m, 3), (3, true, "❤".into()), "снимается своя");
        assert_eq!(heart(&m, 1).0, 3);
        assert_eq!(heart(&Value::Null, 1), (0, false, "❤\u{fe0f}".into()));
    }

    #[test]
    fn follower_count_follows_the_button() {
        let brief = json!({ "count": 5, "joined": true });
        assert_eq!(followers(&brief, None), 4, "отписался");
        assert_eq!(followers(&json!({ "count": 5, "joined": false }), Some(&json!({ "count": 6 }))), 6);
        assert_eq!(followers(&Value::Null, None), 0);
    }

    #[test]
    fn comment_words() {
        for (n, want) in [(0, "Комментировать"), (1, "1 комментарий"), (3, "3 комментария"), (12, "12 комментариев"), (21, "21 комментарий")] {
            assert_eq!(ui_chat::comments_label(n), want);
        }
    }
}

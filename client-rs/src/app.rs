//! Состояние программы и обработка событий сети. Рисуют интерфейс модули ui_*.
use crate::{
    api, config,
    invite,
    net::{self, Cmd, Conn, Event, Link, Sink},
    state::{int, text, Data},
};
use crate::rt::Instant;
use eframe::egui;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        mpsc::{channel, Receiver},
        Arc,
    },
    time::Duration,
};
use tokio::sync::mpsc::UnboundedSender;

#[derive(PartialEq, Clone, Copy)]
pub enum Screen {
    Setup,
    Login,
    Main,
}

#[derive(PartialEq, Clone, Copy)]
pub enum Step {
    Email,
    Code,
    Name,
}

#[derive(PartialEq, Clone, Copy)]
pub enum Folder {
    All,
    Direct,
    Groups,
    Channels,
}

/// Что нашлось по строке поиска сверх своих чатов.
#[derive(Default)]
pub struct Lookup {
    pub typed: String,
    pub since: f64,
    pub asked: String,
    pub messages: Vec<Value>,
    pub open_chats: Vec<Value>,
}

/// Что делать, когда придёт ответ на запрос.
pub enum Pend {
    /// Ответы для поиска в боковой панели: сообщения по запросу и список открытых чатов.
    Lookup(String),
    Browse,
    History { channel: i64, older: bool },
    Send,
    Quiet,
    Open,
    Find,
    Users,
    SendCode,
    Login,
    Search,
    Fingerprint,
    EnterCode,
    VoiceJoin(i64),
    Support,
    Overview,
    Ticket(i64),
    Report,
    Invite(i64),
    Bots,
    Shop,
    /// Заказ создан: ждём ссылку на оплату.
    Bought,
    OrderUrl,
    Redeemed,
    Media(i64),
    /// Ответ с ключом бота (юзернейм).
    BotKey(String),
    Scheduled,
    Stories,
    StorySeen,
    StoryViews,
    /// Файл истории загружен / история опубликована (номер черновика).
    StoryFile(u64),
    StoryPosted(u64),
    /// Порция ленты: какой список и первая ли она.
    Feed { list: crate::ui_feed::Src, first: bool },
    /// Свежий пост в ответ на реакцию или голос.
    Fresh,
    PageInfo(i64),
    PageGifts(i64),
    PageCreated,
    PagePosted,
    /// Подписка: чат добавляется в список, но не открывается.
    Joined,
    Comments { message: i64, older: bool },
    CommentAdded(i64),
    CommentDeleted { message: i64, id: i64 },
    CommentLiked(i64),
    /// Один пост: по уведомлению или ссылке.
    OnePost,
    Notices,
    Share,
    Referral,
    Suggest,
    Reposted,
    Packs,
    PackOpen,
    PackSaved,
    StickerFile,
    Devices,
    DeviceOut,
    Erased,
    /// Ответ не важен, а прежний сервер такого запроса и не знает.
    Silent,
}

pub enum Img {
    Loading,
    Ready(String),
    Failed,
}

#[derive(Default)]
pub struct Forms {
    pub url: String,
    pub invite: String,
    pub email: String,
    pub code: String,
    pub username: String,
    pub error: String,
    pub busy: bool,
}

#[derive(Default)]
pub struct Dialogs {
    pub new_chat: Option<(bool, String)>, // (канал?, название)
    pub find: Option<Vec<Value>>,
    pub direct: Option<String>,
    pub profile: Option<(String, String)>,
    pub new_code: Option<String>,
    pub enter_code: Option<String>,
    pub enter_error: String,
    pub security: Option<(i64, String)>,
    pub search: Option<(String, Vec<Value>)>,
    pub search_scope: Option<i64>,
    pub confirm_delete: Option<i64>,
    pub confirm_logout: bool,
    pub extra: Option<crate::ui_extra::Extra>,
    /// Новый опрос: чат, вопрос, варианты, можно выбрать несколько.
    pub poll: Option<(i64, String, Vec<String>, bool)>,
}

pub struct App {
    pub rt: crate::rt::Rt,
    pub sink: Sink,
    pub rx: Receiver<Event>,
    pub cmd: Option<UnboundedSender<Cmd>>,
    pub build: config::Build,
    pub screen: Screen,
    pub step: Step,
    pub forms: Forms,
    pub session: Option<config::Session>,
    pub data: Data,
    pub conn: Conn,
    pub ready: bool,
    pub selected: Option<i64>,
    pub folder: Folder,
    pub filter: String,
    pub lookup: Lookup,
    pub drafts: HashMap<i64, String>,
    pub reply_to: Option<Value>,
    pub editing: Option<i64>,
    pub tag: u64,
    pub pend: HashMap<u64, Pend>,
    pub images: HashMap<String, Img>,
    pub image_tags: HashMap<u64, String>,
    pub saves: HashMap<u64, String>,
    /// Ролики, которые скачиваются для просмотра: тег → (id файла, расширение).
    pub plays: HashMap<u64, (String, &'static str)>,
    /// Из них те, что открыть снаружи, а не в переписке.
    pub outside: std::collections::HashSet<u64>,
    /// Картинка из буфера обмена, ждущая подтверждения отправки (PNG).
    pub pasted: Option<Vec<u8>>,
    /// Ролики в переписке: по id файла.
    #[cfg(windows)]
    pub videos: HashMap<String, Video>,
    /// Ролик, открытый на весь экран.
    #[cfg(windows)]
    pub theater: Option<String>,
    pub toasts: Vec<(String, Instant)>,
    pub dialogs: Dialogs,
    pub last_typing: Instant,
    pub stick: bool,
    pub focused: bool,
    pub ctx: egui::Context,
    pub call: Option<crate::call::Call>,
    pub callui: crate::ui_call::CallUi,
    pub update: Option<crate::update::Info>,
    pub updating: bool,
    pub staff: crate::ui_staff::Staff,
    pub stories: crate::ui_stories::Stories,
    pub feed: crate::ui_feed::Feed,
    pub alerts: crate::ui_alerts::Alerts,
    pub packs: crate::ui_packs::Packs,
    pub devices: crate::ui_packs::Devices,
    pub tray: Option<crate::desktop::Tray>,
    pub start_hidden: bool,
    /// Окно узкое, как на телефоне.
    pub narrow: bool,
    /// Открыто боковое меню.
    pub drawer: bool,
    /// Срок жизни новых сообщений по чатам.
    pub ttl: HashMap<i64, i64>,
    /// (чат, время): следующее сообщение в этот чат отправить позже.
    pub send_at: Option<(i64, i64)>,
    pub voices: crate::ui_voice::Voices,
    pub settings: crate::settings::Settings,
    /// Чат, в который уйдёт выбранный файл.
    pub picking: Option<i64>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
        crate::video::clear();
        crate::theme::apply(&cc.egui_ctx);
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let rt = crate::rt::Rt::new();
        let (tx, rx) = channel();
        let ctx = cc.egui_ctx.clone();
        let repaint_ctx = ctx.clone();
        let sink = Sink { tx, repaint: Arc::new(move || repaint_ctx.request_repaint()) };
        let build = config::build();
        let session = config::load_session();
        let mut app = Self {
            rt, sink, rx, cmd: None, screen: Screen::Login, step: Step::Email, forms: Forms::default(), session: None,
            data: Data::default(), conn: Conn::Connecting, ready: false, selected: None, folder: Folder::All, filter: String::new(), lookup: Default::default(),
            drafts: HashMap::new(), reply_to: None, editing: None, tag: 0, pend: HashMap::new(), images: HashMap::new(),
            image_tags: HashMap::new(), saves: HashMap::new(), plays: HashMap::new(), outside: Default::default(), pasted: None, #[cfg(windows)] videos: HashMap::new(), #[cfg(windows)] theater: None, toasts: vec![], dialogs: Dialogs::default(),
            last_typing: Instant::now().checked_sub(Duration::from_secs(10)).unwrap_or_else(Instant::now), stick: true, focused: true, ctx, build, call: None, callui: Default::default(), update: None, updating: false, staff: Default::default(), stories: Default::default(), feed: Default::default(), alerts: Default::default(), packs: Default::default(), devices: Default::default(), tray: crate::desktop::tray(cc), start_hidden: std::env::args().any(|a| a == "--hidden"), narrow: false, picking: None, drawer: false, ttl: HashMap::new(), send_at: None, voices: Default::default(), settings: crate::settings::load(),
        };
        app.watch_updates();
        app.ctx.set_zoom_factor(app.settings.scale);
        match session {
            Some(s) => {
                app.session = Some(s);
                app.screen = Screen::Main;
                app.connect();
            }
            None if app.build.invite.is_some() && app.build.url.is_some() => app.screen = Screen::Login,
            None => app.screen = Screen::Setup,
        }
        app
    }

    /// Раз в несколько часов смотрит, нет ли выпуска новее.
    fn watch_updates(&self) {
        let sink = self.sink.clone();
        self.rt.spawn(async move {
            loop {
                if let Some(info) = crate::update::check().await {
                    sink.emit(Event::Update(info));
                }
                crate::rt::sleep(Duration::from_secs(6 * 3600)).await;
            }
        });
    }

    pub fn install_update(&mut self) {
        let Some(info) = self.update.clone() else { return };
        if cfg!(windows) && info.installer.is_some() {
            self.updating = true;
            let sink = self.sink.clone();
            self.rt.spawn(async move {
                let result = crate::update::install(&info).await;
                sink.emit(Event::Updated(result));
            });
        } else {
            #[cfg(target_os = "android")]
            crate::platform::android::open_url(&info.page);
            #[cfg(not(target_os = "android"))]
            self.ctx.open_url(egui::OpenUrl::new_tab(&info.page));
        }
    }

    /// Всё, что лежит поверх экрана: «Назад» на телефоне закрывает по одному.
    #[cfg(target_os = "android")]
    pub fn close_overlay(&mut self) -> bool {
        let dialogs = &self.dialogs;
        let open = dialogs.new_chat.is_some() || dialogs.find.is_some() || dialogs.search.is_some() || dialogs.confirm_delete.is_some() || dialogs.confirm_logout || dialogs.poll.is_some() || dialogs.direct.is_some() || dialogs.profile.is_some() || dialogs.new_code.is_some() || dialogs.enter_code.is_some() || dialogs.security.is_some() || dialogs.extra.is_some();
        if std::mem::take(&mut self.drawer) {
            return true;
        }
        let other = self.ctx.memory(|m| m.any_popup_open());
        if other {
            self.ctx.memory_mut(|m| m.close_popup());
        } else if open {
            self.dialogs = Dialogs::default();
        }
        open || other || self.packs.close() || self.devices.close() || self.alerts.close() || self.staff.close() || self.stories.close() || self.feed.close()
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        self.toasts.push((text.into(), Instant::now()));
    }

    pub fn next_tag(&mut self) -> u64 {
        self.tag += 1;
        self.tag
    }

    /// Адрес сервера и приглашение: вшитые при сборке или введённые на первом экране.
    pub fn server(&self) -> (String, String) {
        let url = self.build.url.clone().unwrap_or_else(|| self.forms.url.clone());
        let invite = self.build.invite.clone().unwrap_or_else(|| self.forms.invite.clone());
        (api::base(&url), invite)
    }

    pub fn connect(&mut self) {
        let Some(session) = self.session.clone() else { return };
        let Ok(parsed) = invite::parse(&session.invite) else {
            self.logout("Приглашение повреждено: войдите заново");
            return;
        };
        self.ready = false;
        self.cmd = Some(net::spawn(&self.rt, Link { url: session.url, token: session.token, public_key: parsed.public_key }, self.sink.clone()));
    }

    pub fn logout(&mut self, message: &str) {
        if let Some(session) = &self.session {
            let (url, token) = (session.url.clone(), session.token.clone());
            self.rt.spawn(async move { api::logout(&url, &token).await });
        }
        self.end_call();
        self.staff = Default::default();
        self.stories = Default::default();
        self.feed = Default::default();
        self.alerts = Default::default();
        self.packs = Default::default();
        self.devices = Default::default();
        #[cfg(target_os = "android")]
        crate::platform::android::push_service(None);
        if let Some(cmd) = self.cmd.take() {
            let _ = cmd.send(Cmd::Stop);
        }
        config::clear_session();
        crate::vault::remove(&format!("e2e-{}.bin", self.data.me_id())); // копия секрета на сервере: вернётся при входе
        self.session = None;
        self.data = Data::default();
        self.selected = None;
        self.ready = false;
        self.pend.clear();
        self.images.clear();
        self.screen = Screen::Login;
        self.step = Step::Email;
        self.forms.code.clear();
        self.forms.error = message.to_string();
    }

    /// Открывает ссылку в браузере.
    pub fn browse(&self, url: &str) {
        #[cfg(target_os = "android")]
        crate::platform::android::open_url(url);
        #[cfg(not(target_os = "android"))]
        self.ctx.open_url(egui::OpenUrl::new_tab(url));
    }

    pub fn request(&mut self, t: &str, data: Value, pend: Pend) {
        let tag = self.next_tag();
        self.pend.insert(tag, pend);
        match &self.cmd {
            Some(cmd) => {
                let _ = cmd.send(Cmd::Request { tag, t: t.into(), data });
            }
            None => {
                self.pend.remove(&tag);
                self.toast("Нет связи с сервером");
            }
        }
    }

    /// Обычный запрос без особой обработки ответа: ошибку покажем плашкой.
    pub fn quiet(&mut self, t: &str, data: Value) {
        self.request(t, data, Pend::Quiet);
    }

    pub fn load_history(&mut self, channel: i64, before: Option<i64>) {
        let mut data = json!({ "channelId": channel, "limit": 50 });
        if let Some(b) = before {
            data["before"] = json!(b);
        }
        self.request("history", data, Pend::History { channel, older: before.is_some() });
    }

    pub fn select(&mut self, id: i64) {
        self.feed.leave();
        self.load_chat(id);
    }

    /// Чат, который человек сейчас видит: лента и страница его закрывают.
    pub fn in_chat(&self) -> Option<i64> {
        self.selected.filter(|_| !self.feed.shown())
    }

    fn load_chat(&mut self, id: i64) {
        self.selected = Some(id);
        self.reply_to = None;
        self.editing = None;
        self.stick = true;
        if !self.data.messages.contains_key(&id) {
            self.data.messages.insert(id, vec![]);
            self.load_history(id, None);
        }
    }

    /// Просит картинку или файл; кэш по id файла. Файл — объект сообщения (с ключами, если зашифрован).
    pub fn image(&mut self, file: &Value) -> Option<String> {
        let id = text(file, "id").to_string();
        match self.images.get(&id) {
            Some(Img::Ready(uri)) => return Some(uri.clone()),
            Some(_) => return None,
            None => {}
        }
        let tag = self.next_tag();
        self.image_tags.insert(tag, id.clone());
        self.images.insert(id, Img::Loading);
        if let Some(cmd) = &self.cmd {
            let _ = cmd.send(Cmd::Download { tag, file: file.clone() });
        }
        None
    }

    pub fn avatar_file(&mut self, user_id: i64) -> Option<String> {
        let file_id = self.data.users.get(&user_id)?.get("avatarFileId")?.as_str()?.to_string();
        self.image(&json!({ "id": file_id }))
    }

    pub fn send_text(&mut self, channel: i64, body: String) {
        if let Some(id) = self.editing.take() {
            self.quiet("edit", json!({ "messageId": id, "text": body }));
            return;
        }
        let mut data = json!({ "channelId": channel, "text": body });
        if let Some(reply) = self.reply_to.take() {
            data["replyTo"] = reply["id"].clone();
        }
        self.send_options(channel, &mut data);
        self.stick = true;
        self.request("send", data, Pend::Send);
    }

    pub fn send_sticker(&mut self, channel: i64, name: &str) {
        let mut data = json!({ "channelId": channel, "sticker": name });
        if let Some(reply) = self.reply_to.take() {
            data["replyTo"] = reply["id"].clone();
        }
        self.send_options(channel, &mut data);
        self.stick = true;
        self.request("send", data, Pend::Send);
    }

    pub fn send_file(&mut self, channel: i64, path: std::path::PathBuf) {
        let Ok(bytes) = std::fs::read(&path) else {
            self.toast("Не удалось прочитать файл");
            return;
        };
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
        self.send_bytes(channel, name, bytes);
    }

    pub fn send_bytes(&mut self, channel: i64, name: String, bytes: Vec<u8>) {
        if bytes.len() > 50 * 1024 * 1024 {
            self.toast("Файл больше 50 МБ");
            return;
        }
        let mime = guess_mime(&name);
        let tag = self.next_tag();
        self.pend.insert(tag, Pend::Send);
        let mut extra = json!({});
        if let Some(reply) = self.reply_to.take() {
            extra["replyTo"] = reply["id"].clone();
        }
        self.send_options(channel, &mut extra);
        self.stick = true;
        if let Some(cmd) = &self.cmd {
            let _ = cmd.send(Cmd::Upload { tag, channel_id: channel, name, mime, bytes, text: String::new(), extra });
            self.toast("Файл отправляется…");
        }
    }

    pub fn poll(&mut self) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Conn(c) => self.conn = c,
                Event::Ready(msg) => {
                    self.data.ready(&msg);
                    self.feed.reconnected();
                    self.alerts.unread = int(&msg, "notices");
                    self.ready = true;
                    self.call_reconnected();
                    self.request("stories", json!({}), Pend::Stories);
                    let keep = self.selected.filter(|id| self.data.channel(*id).is_some());
                    self.selected = None;
                    if let Some(id) = keep {
                        self.data.messages.remove(&id); // после переподключения догружаем пропущенное
                        self.load_chat(id);
                    }
                    // только в отладочной сборке: открыть чат по части названия (для снимков экрана)
                    #[cfg(debug_assertions)]
                    match std::env::var("LOOMAGRAM_DEBUG_UI").as_deref() {
                        Ok("panel") => self.open_panel(),
                        Ok("drawer") => self.drawer = true,
                        Ok("look") => self.dialogs.extra = Some(crate::ui_extra::Extra::Look),
                        Ok("poll") => self.dialogs.poll = Some((self.data.channels.first().map_or(0, |c| int(c, "id")), String::new(), vec![String::new(), String::new()], false)),
                        Ok("support") => self.open_support(),
                        Ok("stickers") => self.ctx.memory_mut(|m| m.open_popup(egui::Id::new("sticker-popup"))),
                        Ok("feed") => self.open_feed(),
                        Ok("mypage") => self.open_profile(self.data.me_id()),
                        _ => {}
                    }
                    #[cfg(debug_assertions)]
                    if let Ok(name) = std::env::var("LOOMAGRAM_DEBUG_OPEN") {
                        let found = self.data.channels.iter().find(|c| self.data.title(c).contains(&name)).map(|c| int(c, "id"));
                        if let Some(id) = found {
                            self.select(id);
                        }
                    }
                }
                Event::Push(msg) => {
                    let kind = text(&msg, "t").to_string();
                    if kind == "voice_kicked" {
                        self.end_call();
                        self.toast("Вы вошли в звонок с другого устройства");
                    }
                    if let Some(note) = self.data.push(&msg, if self.focused { self.in_chat() } else { None }) {
                        if !note.muted && (!self.focused || self.in_chat() != Some(note.channel_id)) {
                            let (title, body) = (note.title, note.body);
                            #[cfg(not(target_arch = "wasm32"))]
                            std::thread::spawn(move || {
                                crate::platform::notify(&title, &body);
                            });
                            #[cfg(target_arch = "wasm32")]
                            crate::platform::notify(&title, &body);
                        }
                    }
                    self.staff_push(&msg);
                    self.story_push(&msg);
                    self.feed_push(&msg);
                    self.alerts_push(&msg);
                    if kind == "voice_state" {
                        self.voice_changed(int(&msg, "channelId"));
                    }
                }
                Event::Reply { tag, result } => self.reply(tag, result),
                Event::Bytes { tag, result } => self.bytes(tag, result),
                Event::KeysChanged => {
                    self.data.messages.clear();
                    if let Some(id) = self.selected {
                        self.load_chat(id);
                    }
                    if let Some(cmd) = &self.cmd {
                        for channel in self.data.channels.iter().filter(|c| c.pointer("/last/enc").or(c.pointer("/pinnedMessage/enc")).is_some()) {
                            let _ = cmd.send(Cmd::Reopen { channel: channel.clone() });
                        }
                    }
                }
                // Ключ создан и сам сохранён на сервере: человеку ничего показывать не нужно, код доступен в меню.
                Event::NewCode(_) => {}
                Event::AuthLost => self.logout("Сессия закончилась, войдите снова"),
                Event::Update(info) => {
                    self.update = Some(info);
                    // только в отладочной сборке: поставить обновление сразу (для проверки установки)
                    #[cfg(debug_assertions)]
                    if std::env::var("LOOMAGRAM_DEBUG_AUTOUPDATE").is_ok() {
                        self.install_update();
                    }
                }
                // выходим сами: установщик заменит файл и запустит новую версию
                Event::Updated(Ok(())) => {
                    crate::desktop::QUIT.store(true, std::sync::atomic::Ordering::Relaxed);
                    self.end_call();
                    self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Event::Updated(Err(error)) => {
                    self.updating = false;
                    self.toast(error);
                }
            }
        }
        self.toasts.retain(|(_, at)| at.elapsed() < Duration::from_secs(5));
    }

    fn bytes(&mut self, tag: u64, result: Result<Vec<u8>, String>) {
        if self.voice_bytes(tag, &result) {
            return;
        }
        #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
        if let Some((id, ext)) = self.plays.remove(&tag) {
            if self.outside.remove(&tag) {
                match result.and_then(|bytes| crate::video::store(&id, ext, &bytes).map_err(|e| e.to_string())) {
                    Ok(path) => {
                        if crate::video::open_external(&path).is_err() {
                            self.toast("Не удалось открыть видео: сохраните файл и откройте вручную");
                        }
                    }
                    Err(error) => self.toast(error),
                }
                return;
            }
            let stored = result.and_then(|bytes| crate::video::store(&id, ext, &bytes).map_err(|e| format!("Не удалось записать видео: {e}")));
            match stored {
                #[cfg(windows)]
                Ok(path) => {
                    let player = crate::video_player::Player::open(path, self.ctx.clone());
                    self.videos.insert(id, Video::Ready { player, texture: None, seen: 0 });
                }
                #[cfg(not(windows))]
                Ok(path) => {
                    if crate::video::open_external(&path).is_err() {
                        self.toast("Не удалось открыть видео: сохраните файл и откройте вручную");
                    }
                }
                Err(error) => {
                    #[cfg(windows)]
                    self.videos.insert(id, Video::Failed);
                    self.toast(error);
                }
            }
            return;
        }
        if let Some(name) = self.saves.remove(&tag) {
            match result {
                Ok(bytes) => {
                    match crate::platform::save_file(&name, &bytes) {
                        Some(true) => self.toast(if cfg!(target_os = "android") { "Файл в «Загрузках»" } else { "Файл сохранён" }),
                        Some(false) => self.toast("Не удалось сохранить файл"),
                        None => {}
                    }
                }
                Err(error) => self.toast(error),
            }
            return;
        }
        let Some(id) = self.image_tags.remove(&tag) else { return };
        match result {
            Ok(bytes) => {
                let uri = format!("bytes://file-{id}");
                self.ctx.include_bytes(uri.clone(), bytes);
                self.images.insert(id, Img::Ready(uri));
            }
            Err(_) => {
                self.images.insert(id, Img::Failed);
            }
        }
    }

    fn reply(&mut self, tag: u64, result: Result<Value, String>) {
        let Some(pend) = self.pend.remove(&tag) else { return };
        let ok = match result {
            Ok(v) => v,
            Err(error) => {
                match pend {
                    Pend::SendCode | Pend::Login => {
                        self.forms.busy = false;
                        self.forms.error = error;
                    }
                    Pend::EnterCode => self.dialogs.enter_error = error,
                    Pend::Stories | Pend::StorySeen | Pend::Silent | Pend::Suggest => {} // сервер без историй или история уже исчезла
                    Pend::StoryFile(id) | Pend::StoryPosted(id) => {
                        self.story_failed(id);
                        self.toast(error);
                    }
                    Pend::Notices => self.alerts_failed(error),
                    Pend::StickerFile | Pend::PackSaved => self.packs_failed(error),
                    pend @ (Pend::OnePost | Pend::Feed { .. } | Pend::Comments { .. } | Pend::CommentAdded(_) | Pend::PageInfo(_) | Pend::PageCreated | Pend::PagePosted) => self.feed_failed(pend, error),
                    Pend::VoiceJoin(_) => {
                        self.callui.joined = false;
                        self.call = None; // сервер не пустил: освобождаем микрофон
                        self.toast(error);
                    }
                    Pend::History { channel, .. } => {
                        self.data.messages.remove(&channel);
                        self.toast(error);
                    }
                    _ => self.toast(error),
                }
                return;
            }
        };
        match pend {
            Pend::History { channel, older } => {
                let mut list: Vec<Value> = ok["messages"].as_array().cloned().unwrap_or_default();
                self.data.more.insert(channel, ok["hasMore"].as_bool().unwrap_or(false));
                let current = self.data.messages.entry(channel).or_default();
                if older {
                    list.append(current);
                    *current = list;
                } else {
                    *current = list;
                }
                if !older {
                    self.stick = true;
                }
            }
            Pend::Send => {
                if let Some(at) = ok.pointer("/scheduled/sendAt").and_then(Value::as_i64) {
                    self.toast(format!("Отправится {}", crate::ui_extra::fmt_full(at)));
                }
                if let Some(m) = ok.get("message").filter(|m| m.is_object()) {
                    self.data.push(&json!({ "t": "message", "message": m }), self.selected);
                }
            }
            Pend::Open => {
                if let Some(channel) = ok.get("channel").cloned() {
                    let id = int(&channel, "id");
                    self.data.upsert_channel(channel);
                    self.dialogs.find = None;
                    self.dialogs.direct = None;
                    self.dialogs.new_chat = None;
                    self.select(id);
                }
            }
            Pend::VoiceJoin(channel) => self.voice_joined(channel, &ok),
            Pend::Support => {
                if let Some(thread) = self.staff.support.as_mut() {
                    thread.messages = ok["messages"].as_array().cloned().unwrap_or_default();
                }
            }
            Pend::Ticket(user) => {
                if let Some(thread) = self.staff.ticket.as_mut().filter(|t| t.user == user) {
                    thread.messages = ok["messages"].as_array().cloned().unwrap_or_default();
                }
            }
            Pend::Overview => self.staff.overview = ok,
            Pend::Invite(channel) => {
                let code = text(&ok, "code").to_string();
                self.dialogs.extra = Some(crate::ui_extra::Extra::Invite { channel, code });
            }
            Pend::Shop => {
                if let Some(crate::ui_extra::Extra::Shop { data, .. }) = self.dialogs.extra.as_mut() {
                    *data = ok;
                }
            }
            Pend::Bought => {
                if let Some(crate::ui_extra::Extra::Shop { order, .. }) = self.dialogs.extra.as_mut() {
                    *order = ok["orderId"].as_i64();
                }
            }
            Pend::Media(wanted) => {
                if let Some(crate::ui_extra::Extra::Media { channel, items, more, loaded }) = self.dialogs.extra.as_mut() {
                    if *channel == wanted {
                        items.extend(ok["messages"].as_array().cloned().unwrap_or_default());
                        *more = ok["hasMore"].as_bool() == Some(true);
                        *loaded = true;
                    }
                }
            }
            Pend::Redeemed => {
                let name = text(&ok, "name").to_string();
                let kind = text(&ok, "kind").to_string();
                if let Some(crate::ui_extra::Extra::Shop { tab, promo, .. }) = self.dialogs.extra.as_mut() {
                    *tab = if kind == "gift" { 2 } else { 1 };
                    promo.clear();
                }
                self.toast(format!("Вы получили: {name}"));
                self.request("shop", json!({}), Pend::Shop);
            }
            Pend::OrderUrl => {
                let url = text(&ok, "url").to_string();
                let status = text(&ok, "status").to_string();
                if !url.is_empty() {
                    self.browse(&url);
                    if let Some(crate::ui_extra::Extra::Shop { order, .. }) = self.dialogs.extra.as_mut() {
                        *order = None;
                    }
                    self.toast("Оплатите в открывшемся окне: подарок или галочка появятся сами");
                } else if matches!(status.as_str(), "failed" | "expired") {
                    if let Some(crate::ui_extra::Extra::Shop { order, .. }) = self.dialogs.extra.as_mut() {
                        *order = None;
                    }
                    self.toast("Не удалось создать оплату, попробуйте ещё раз");
                }
            }
            Pend::Bots => {
                if let Some(crate::ui_extra::Extra::Bots { list, .. }) = self.dialogs.extra.as_mut() {
                    *list = ok["bots"].as_array().cloned().unwrap_or_default();
                }
            }
            Pend::BotKey(handle) => {
                if let Some(bot) = ok.get("bot") {
                    self.data.users.insert(int(bot, "id"), bot.clone());
                }
                self.dialogs.extra = Some(crate::ui_extra::Extra::BotKey { handle, token: text(&ok, "token").to_string() });
            }
            Pend::Scheduled => {
                if let Some(crate::ui_extra::Extra::Scheduled { items, .. }) = self.dialogs.extra.as_mut() {
                    *items = ok["items"].as_array().cloned().unwrap_or_default();
                }
            }
            Pend::Stories => {
                self.stories.load(ok["stories"].as_array().cloned().unwrap_or_default());
                #[cfg(debug_assertions)]
                self.debug_story();
            }
            Pend::StorySeen | Pend::Silent => {}
            pend @ (Pend::Packs | Pend::PackOpen | Pend::PackSaved | Pend::StickerFile) => self.packs_reply(pend, ok),
            pend @ (Pend::Devices | Pend::DeviceOut | Pend::Erased) => self.devices_reply(pend, ok),
            pend @ (Pend::Notices | Pend::Share | Pend::Referral) => self.alerts_reply(pend, ok),
            Pend::StoryViews => self.story_viewers(ok["views"].as_array().cloned().unwrap_or_default()),
            Pend::StoryFile(id) => self.story_uploaded(id, &ok),
            Pend::StoryPosted(id) => self.story_posted(id, ok["story"].clone()),
            pend @ (Pend::Suggest | Pend::Reposted | Pend::OnePost | Pend::CommentLiked(_) | Pend::Feed { .. } | Pend::Fresh | Pend::PageInfo(_) | Pend::PageGifts(_) | Pend::PageCreated | Pend::PagePosted | Pend::Joined | Pend::Comments { .. } | Pend::CommentAdded(_) | Pend::CommentDeleted { .. }) => self.feed_reply(pend, ok),
            Pend::Report => self.toast("Жалоба отправлена"),
            Pend::Find => self.dialogs.find = Some(ok["chats"].as_array().cloned().unwrap_or_default()),
            Pend::Users | Pend::Quiet | Pend::Fingerprint | Pend::EnterCode => {
                if let Some(f) = ok.get("fingerprint").and_then(Value::as_str) {
                    if let Some((_, slot)) = self.dialogs.security.as_mut() {
                        *slot = f.to_string();
                    }
                }
                if let Some(code) = ok.get("code").and_then(Value::as_str) {
                    self.dialogs.new_code = Some(code.to_string());
                }
                if matches!(pend, Pend::EnterCode) {
                    self.dialogs.enter_code = None;
                    self.dialogs.enter_error.clear();
                }
            }
            Pend::Lookup(query) => {
                if query == self.lookup.asked {
                    self.lookup.messages = ok["messages"].as_array().cloned().unwrap_or_default();
                }
            }
            Pend::Browse => self.lookup.open_chats = ok["chats"].as_array().cloned().unwrap_or_default(),
            Pend::Search => {
                if let Some((_, found)) = self.dialogs.search.as_mut() {
                    *found = ok["messages"].as_array().cloned().unwrap_or_default();
                }
            }
            Pend::SendCode => {
                self.forms.busy = false;
                self.forms.error.clear();
                self.step = Step::Code;
            }
            Pend::Login => {
                self.forms.busy = false;
                if ok.get("needName").and_then(Value::as_bool) == Some(true) {
                    self.step = Step::Name;
                    self.forms.error = "Это новый аккаунт: придумайте имя пользователя".into();
                } else if let Some(token) = ok.get("token").and_then(Value::as_str) {
                    let (url, invite) = self.server();
                    let session = config::Session { invite, url, token: token.to_string() };
                    config::save_session(&session);
                    self.session = Some(session);
                    self.screen = Screen::Main;
                    self.forms.error.clear();
                    self.connect();
                }
            }
        }
    }

    // ----- вход: запросы идут по HTTP, ответ приходит тем же путём, что и от сокета -----

    pub fn ask_code(&mut self) {
        let (url, invite) = self.server();
        let Ok(parsed) = invite::parse(&invite) else {
            self.forms.error = "Это не похоже на код приглашения Loomagram".into();
            return;
        };
        let email = self.forms.email.trim().to_lowercase();
        let tag = self.next_tag();
        self.pend.insert(tag, Pend::SendCode);
        self.forms.busy = true;
        self.forms.error.clear();
        let sink = self.sink.clone();
        self.rt.spawn(async move {
            let result = match api::probe(&url, &parsed.public_key).await {
                Ok(()) => api::send_code(&url, &parsed.access_token, &email).await.map(|_| json!({})),
                Err(e) => Err(e),
            };
            sink.emit(Event::Reply { tag, result });
        });
    }

    pub fn do_login(&mut self) {
        let (url, invite) = self.server();
        let Ok(parsed) = invite::parse(&invite) else { return };
        let email = self.forms.email.trim().to_lowercase();
        let code = self.forms.code.trim().to_string();
        let name = self.forms.username.trim().to_string();
        let tag = self.next_tag();
        self.pend.insert(tag, Pend::Login);
        self.forms.busy = true;
        self.forms.error.clear();
        let sink = self.sink.clone();
        self.rt.spawn(async move {
            let result = api::login(&url, &parsed.access_token, &email, &code, Some(&name)).await.map(|r| match r {
                api::Login::Done { token } => json!({ "token": token }),
                api::Login::NeedName => json!({ "needName": true }),
            });
            sink.emit(Event::Reply { tag, result });
        });
    }
}

#[cfg(windows)]
pub enum Video {
    Loading,
    Ready { player: crate::video_player::Player, texture: Option<egui::TextureHandle>, seen: u64 },
    Failed,
}

pub fn guess_mime(name: &str) -> String {
    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "mp3" => "audio/mpeg",
        "ogg" | "opus" => "audio/ogg",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "m4v" => "video/mp4",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        _ => "application/octet-stream",
    }
    .to_string()
}

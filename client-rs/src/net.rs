//! Соединение с сервером: WebSocket, запросы с rid, переподключение и шифрование на границе.
use crate::{api, e2e};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{atomic::{AtomicUsize, Ordering}, mpsc::Sender, Arc},
    time::Duration,
};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender, WeakUnboundedSender};
use crate::{rt, socket::{self, Incoming as Frame}};

pub enum Cmd {
    Request { tag: u64, t: String, data: Value },
    Upload { tag: u64, channel_id: i64, name: String, mime: String, bytes: Vec<u8>, text: String, extra: Value },
    /// Файл без сообщения и без шифрования: для истории. В ответе — сам файл.
    UploadPlain { tag: u64, name: String, mime: String, bytes: Vec<u8> },
    Download { tag: u64, file: Value },
    EnterCode { tag: u64, code: String },
    StartOver { tag: u64 },
    Trust { channel_id: i64 },
    /// Ключи сменились: прочитать заново последнее сообщение чата для списка.
    Reopen { channel: Value },
    Fingerprint { tag: u64, channel_id: i64 },
    ShowCode { tag: u64 },
    /// Голосовая комната сменилась: `channel_id` нужен для шифрования кадров, `route` получает чужие кадры.
    Voice { channel_id: Option<i64>, route: Option<std::sync::mpsc::Sender<Vec<u8>>> },
    /// Кадр звука или видео (шапка и данные); `backlog` — сколько байт ждут отправки.
    Media { packet: Vec<u8>, backlog: Arc<AtomicUsize> },
    Stop,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Conn {
    Connecting,
    Online,
    Offline(String),
}

pub enum Event {
    Conn(Conn),
    Ready(Value),
    Push(Value),
    Reply { tag: u64, result: Result<Value, String> },
    Bytes { tag: u64, result: Result<Vec<u8>, String> },
    /// Ключи переписки изменились: открытое надо загрузить заново.
    KeysChanged,
    /// Только что создан новый код восстановления (показываем человеку один раз).
    NewCode(String),
    /// Токен больше не годится: нужен вход.
    AuthLost,
    /// На GitHub есть выпуск новее этой программы.
    Update(crate::update::Info),
    /// Результат установки обновления.
    Updated(Result<(), String>),
}

pub struct Link {
    pub url: String,
    pub token: String,
    pub public_key: String,
}

type Pending = HashMap<u64, Waiting>;

struct Waiting {
    tag: Option<u64>,
    /// Чат запроса: нужен, чтобы расшифровать отложенные сообщения.
    channel: i64,
    t: String,
    internal: Option<Internal>,
}

enum Internal {
    Recover { published: String },
    Plain,
}

enum Done {
    Upload { tag: u64, channel_id: i64, text: String, extra: Value, meta: Option<Value>, result: Result<Value, String> },
}

/// Куда складывать события для интерфейса и как его разбудить.
#[derive(Clone)]
pub struct Sink {
    pub tx: Sender<Event>,
    pub repaint: Arc<dyn Fn() + Send + Sync>,
}

impl Sink {
    pub fn emit(&self, event: Event) {
        let _ = self.tx.send(event);
        (self.repaint)();
    }
}

pub fn spawn(rt: &rt::Rt, link: Link, sink: Sink) -> UnboundedSender<Cmd> {
    let (tx, rx) = unbounded_channel();
    let again = tx.downgrade(); // чтобы вернуть себе запрос после подготовки
    rt.spawn(run(link, rx, sink, again));
    tx
}

async fn run(link: Link, mut cmds: UnboundedReceiver<Cmd>, sink: Sink, again: WeakUnboundedSender<Cmd>) {
    let emit = |event: Event| sink.emit(event);
    let mut session = e2e::Session::new();
    let mut backoff = 1u64;
    loop {
        emit(Event::Conn(Conn::Connecting));
        match connect(&link, &mut session, &mut cmds, &sink, &again).await {
            Outcome::Stop => return,
            Outcome::AuthLost => {
                emit(Event::AuthLost);
                return;
            }
            Outcome::Lost(reason) => {
                emit(Event::Conn(Conn::Offline(reason)));
                // запросы, пришедшие пока нет связи, получают отказ сразу
                let wait = rt::sleep(Duration::from_secs(backoff));
                tokio::pin!(wait);
                loop {
                    tokio::select! {
                        _ = &mut wait => break,
                        cmd = cmds.recv() => match cmd {
                            None | Some(Cmd::Stop) => return,
                            Some(Cmd::Request { tag, .. }) | Some(Cmd::Upload { tag, .. }) | Some(Cmd::UploadPlain { tag, .. }) | Some(Cmd::Download { tag, .. })
                            | Some(Cmd::EnterCode { tag, .. }) | Some(Cmd::StartOver { tag }) | Some(Cmd::Fingerprint { tag, .. }) | Some(Cmd::ShowCode { tag }) =>
                                emit(Event::Reply { tag, result: Err("Нет связи с сервером. Подключаемся заново…".into()) }),
                            Some(Cmd::Trust { .. }) | Some(Cmd::Reopen { .. }) | Some(Cmd::Voice { .. }) | Some(Cmd::Media { .. }) => {}
                        }
                    }
                }
                backoff = (backoff + 1).min(3);
            }
        }
    }
}

enum Outcome {
    Stop,
    AuthLost,
    Lost(String),
}

async fn connect(link: &Link, session: &mut e2e::Session, cmds: &mut UnboundedReceiver<Cmd>, sink: &Sink, again: &WeakUnboundedSender<Cmd>) -> Outcome {
    let emit = |event: Event| sink.emit(event);
    if let Err(error) = api::probe(&link.url, &link.public_key).await {
        return Outcome::Lost(error);
    }
    let Some((mut write, mut read)) = socket::connect(&api::ws_url(&link.url)).await else {
        return Outcome::Lost("Не удалось подключиться к серверу".into());
    };
    if !write.text(json!({ "t": "auth", "token": link.token, "media": 1, "camera": 1, "device": crate::ui_packs::device() }).to_string()).await {
        return Outcome::Lost("Связь оборвалась".into());
    }
    let (done_tx, mut done_rx) = unbounded_channel::<Done>();
    let mut pending: Pending = HashMap::new();
    let mut rid = 0u64;
    let mut online = false;
    let mut voice_channel: Option<i64> = None;
    let mut route: Option<std::sync::mpsc::Sender<Vec<u8>>> = None;
    let mut last_seen = rt::Instant::now();
    let mut next_ping = Box::pin(rt::sleep(Duration::from_secs(25)));

    macro_rules! send_request {
        ($tag:expr, $t:expr, $data:expr, $internal:expr) => {{
            rid += 1;
            let mut channel = 0;
            let frame = {
                let mut body = $data;
                channel = body.get("channelId").and_then(Value::as_i64).unwrap_or(0);
                body["t"] = json!($t);
                body["rid"] = json!(rid);
                body.to_string()
            };
            pending.insert(rid, Waiting { tag: $tag, channel, t: $t.to_string(), internal: $internal });
            write.text(frame).await
        }};
    }

    loop {
        tokio::select! {
            _ = &mut next_ping => {
                next_ping = Box::pin(rt::sleep(Duration::from_secs(25)));
                if last_seen.elapsed() > Duration::from_secs(75) {
                    return Outcome::Lost("Сервер перестал отвечать".into());
                }
                if online && !send_request!(None, "ping", json!({}), Some(Internal::Plain)) {
                    return Outcome::Lost("Связь оборвалась".into());
                }
            }
            frame = read.next() => {
                last_seen = rt::Instant::now();
                let text = match frame {
                    Some(Frame::Text(text)) => text,
                    Some(Frame::Closed(Some(4001))) => return Outcome::AuthLost,
                    Some(Frame::Closed(_)) => return Outcome::Lost("Сервер закрыл соединение".into()),
                    Some(Frame::Binary(bytes)) => {
                        if let (Some(channel), Some(route)) = (voice_channel, &route) {
                            if let Some(open) = session.open_frame(channel, &bytes) {
                                let _ = route.send(open);
                            }
                        }
                        continue;
                    }
                    Some(Frame::Other) => continue, // пинги
                    None => return Outcome::Lost("Связь оборвалась".into()),
                };
                let Ok(mut msg) = serde_json::from_str::<Value>(&text) else { continue };
                let kind = msg.get("t").and_then(Value::as_str).unwrap_or("").to_string();
                let waiting = msg.get("rid").and_then(Value::as_u64).and_then(|r| pending.remove(&r));
                if kind == "error" && waiting.is_none() {
                    if msg.get("code").and_then(Value::as_str) == Some("auth") {
                        return Outcome::AuthLost;
                    }
                    continue;
                }
                if kind == "error" {
                    let w = waiting.unwrap();
                    if let Some(tag) = w.tag {
                        emit(Event::Reply { tag, result: Err(msg.get("error").and_then(Value::as_str).unwrap_or("Ошибка").to_string()) });
                    }
                    continue;
                }
                let plan = session.incoming(&mut msg);
                match plan {
                    e2e::Plan::Nothing => {}
                    e2e::Plan::Publish { key, secret } => {
                        send_request!(None, "e2e_publish", json!({ "key": key }), Some(Internal::Plain));
                        send_request!(None, "e2e_escrow_put", json!({ "secret": secret }), Some(Internal::Plain));
                        if let Some(code) = session.code() {
                            emit(Event::NewCode(code));
                        }
                    }
                    e2e::Plan::Store { secret } => {
                        send_request!(None, "e2e_escrow_put", json!({ "secret": secret }), Some(Internal::Plain));
                    }
                    e2e::Plan::Recover { published } => {
                        send_request!(None, "e2e_escrow_get", json!({}), Some(Internal::Recover { published }));
                    }
                }
                if kind == "ready" {
                    online = true;
                    emit(Event::Conn(Conn::Online));
                    emit(Event::Ready(msg));
                    continue;
                }
                if kind == "ok" {
                    let Some(w) = waiting else { continue };
                    if let Some(Internal::Recover { published }) = &w.internal {
                        let secret = msg.get("secret").and_then(Value::as_str).unwrap_or("");
                        if session.recovered(secret, published) {
                            emit(Event::KeysChanged);
                        }
                        continue;
                    }
                    if w.t == "scheduled" {
                        session.open_scheduled(w.channel, &mut msg);
                    }
                    if let Some(tag) = w.tag {
                        emit(Event::Reply { tag, result: Ok(msg) });
                    }
                    continue;
                }
                emit(Event::Push(msg));
            }
            done = done_rx.recv() => {
                let Some(Done::Upload { tag, channel_id, text, extra, meta, result }) = done else { continue };
                match result {
                    Err(error) => emit(Event::Reply { tag, result: Err(error) }),
                    Ok(file) => {
                        let id = file.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                        if let Some(meta) = meta {
                            session.uploaded(&id, meta);
                        }
                        let mut request = json!({ "channelId": channel_id, "text": text, "fileId": id });
                        // ответ, срок жизни, время отправки, вид вложения
                        for (key, value) in extra.as_object().into_iter().flatten() {
                            request[key] = value.clone();
                        }
                        match session.outgoing("send", request) {
                            Ok((t, data)) => {
                                if !send_request!(Some(tag), t, data, None) {
                                    return Outcome::Lost("Связь оборвалась".into());
                                }
                            }
                            Err(error) => emit(Event::Reply { tag, result: Err(error) }),
                        }
                    }
                }
            }
            cmd = cmds.recv() => {
                let Some(cmd) = cmd else { return Outcome::Stop };
                match cmd {
                    Cmd::Stop => {
                        write.close().await;
                        return Outcome::Stop;
                    }
                    // сообщение со ссылкой сначала получает карточку страницы и возвращается сюда же
                    Cmd::Request { tag, t, data } if t == "send" && data.get("preview").is_none() && data["text"].as_str().and_then(crate::preview::first_link).is_some() => {
                        let url = data["text"].as_str().and_then(crate::preview::first_link).unwrap_or_default().to_string();
                        let Some(back) = again.upgrade() else { continue };
                        rt::detach(async move {
                            let mut data = data;
                            data["preview"] = crate::preview::fetch(url).await.unwrap_or(Value::Null);
                            let _ = back.send(Cmd::Request { tag, t, data });
                        });
                    }
                    Cmd::Request { tag, t, data } => match session.outgoing(&t, data) {
                        Ok((t, data)) => {
                            if !send_request!(Some(tag), t, data, None) {
                                return Outcome::Lost("Связь оборвалась".into());
                            }
                        }
                        Err(error) => emit(Event::Reply { tag, result: Err(error) }),
                    },
                    Cmd::Upload { tag, channel_id, name, mime, bytes, text, extra } => {
                        let (name, mime, bytes, meta) = match session.seal_file(channel_id, &name, &mime, &bytes) {
                            Ok(Some((sealed, meta))) => ("file.bin".to_string(), "application/octet-stream".to_string(), sealed, Some(meta)),
                            Ok(None) => (name, mime, bytes, None),
                            Err(error) => { emit(Event::Reply { tag, result: Err(error) }); continue; }
                        };
                        let (url, token, tx) = (link.url.clone(), link.token.clone(), done_tx.clone());
                        rt::detach(async move {
                            let result = api::upload(&url, &token, &name, &mime, bytes).await;
                            let _ = tx.send(Done::Upload { tag, channel_id, text, extra, meta, result });
                        });
                    }
                    Cmd::UploadPlain { tag, name, mime, bytes } => {
                        let (url, token, sink) = (link.url.clone(), link.token.clone(), sink.clone());
                        rt::detach(async move {
                            let result = api::upload(&url, &token, &name, &mime, bytes).await;
                            sink.emit(Event::Reply { tag, result });
                        });
                    }
                    Cmd::Download { tag, file } => {
                        let url = link.url.clone();
                        let sink = sink.clone();
                        let id = file.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                        rt::detach(async move {
                            let result = match api::download(&url, &id).await {
                                Ok(bytes) if file.get("e2e").is_some() => e2e::Session::open_file(&file, &bytes).ok_or_else(|| "Файл не расшифровался".to_string()),
                                other => other,
                            };
                            sink.emit(Event::Bytes { tag, result });
                        });
                    }
                    Cmd::EnterCode { tag, code } => match session.enter_code(&code) {
                        Ok(()) => {
                            emit(Event::Reply { tag, result: Ok(json!({})) });
                            emit(Event::KeysChanged);
                        }
                        Err(error) => emit(Event::Reply { tag, result: Err(error) }),
                    },
                    Cmd::StartOver { tag } => {
                        let (key, secret) = session.start_over();
                        send_request!(None, "e2e_publish", json!({ "key": key, "replace": true }), Some(Internal::Plain));
                        send_request!(None, "e2e_escrow_put", json!({ "secret": secret, "replace": true }), Some(Internal::Plain));
                        emit(Event::Reply { tag, result: Ok(json!({})) });
                        if let Some(code) = session.code() {
                            emit(Event::NewCode(code));
                        }
                        emit(Event::KeysChanged);
                    }
                    Cmd::Voice { channel_id, route: new_route } => {
                        voice_channel = channel_id;
                        route = new_route;
                    }
                    Cmd::Media { packet, backlog } => {
                        backlog.fetch_sub(packet.len().min(backlog.load(Ordering::Relaxed)), Ordering::Relaxed);
                        if let Some(sealed) = voice_channel.and_then(|c| session.seal_frame(c, &packet)) {
                            if !write.binary(sealed).await {
                                return Outcome::Lost("Связь оборвалась".into());
                            }
                        }
                    }
                    Cmd::Trust { channel_id } => {
                        session.trust(channel_id);
                        emit(Event::KeysChanged);
                    }
                    Cmd::Reopen { mut channel } => {
                        session.open_channel(&mut channel);
                        emit(Event::Push(json!({ "t": "reopened", "channel": channel })));
                    }
                    Cmd::ShowCode { tag } => {
                        let result = session.code().map(|c| json!({ "code": c })).ok_or_else(|| "Ключ переписки ещё не получен".to_string());
                        emit(Event::Reply { tag, result });
                    }
                    Cmd::Fingerprint { tag, channel_id } => {
                        let result = session.fingerprint(channel_id).map(|f| json!({ "fingerprint": f })).ok_or_else(|| "Нет ключей".to_string());
                        emit(Event::Reply { tag, result });
                    }
                }
            }
        }
    }
}


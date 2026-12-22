//! WebSocket /ws: вход по токену сессии, запросы с rid, события, кадры звука и экрана.
use crate::app::Ctx;
use crate::handlers;
use crate::hub::{Conn, Out};
use crate::p;
use crate::util::*;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Map, Value};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::unbounded_channel;

const MAX_FRAME: usize = 1024 * 1024; // ключевой кадр демонстрации экрана
const MAX_TEXT: usize = 256 * 1024;
const AUTH_TIMEOUT: Duration = Duration::from_secs(10);
const HEARTBEAT: Duration = Duration::from_secs(30);
const MAX_PENDING: usize = 200;
const MAX_PER_USER: usize = 20;

static PENDING: AtomicUsize = AtomicUsize::new(0);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub async fn upgrade(State(ctx): State<Arc<Ctx>>, ws: WebSocketUpgrade) -> Response {
    if PENDING.load(Ordering::Relaxed) >= MAX_PENDING {
        return StatusCode::NOT_FOUND.into_response();
    }
    ws.max_message_size(MAX_FRAME)
        .max_frame_size(MAX_FRAME)
        .on_upgrade(move |socket| run(ctx, socket))
}

fn parse(text: &str) -> Option<Value> {
    serde_json::from_str::<Value>(text).ok().filter(Value::is_object)
}

fn dispatch(ctx: &Arc<Ctx>, conn: &Arc<Conn>, request: &Value) {
    let rid = match request.get("rid") {
        Some(v) if v.is_number() => v.clone(),
        _ => return,
    };
    let t = request.get("t").and_then(Value::as_str).unwrap_or("").to_string();
    let reply = (|| -> R<Value> {
        check_s(conn.bucket.lock().unwrap().take(1.0), "Слишком много запросов", 429)?;
        check(handlers::NAMES.contains(&t.as_str()), "Неизвестный запрос")?;
        check_s(!conn.bot || crate::handlers::bots::BOT_REQUESTS.contains(&t.as_str()), "Ботам это недоступно", 403)?;
        let _g = ctx.lock();
        match catch_unwind(AssertUnwindSafe(|| handlers::dispatch(ctx, conn, &t, request))) {
            Ok(Some(result)) => result,
            Ok(None) => Err(ApiError::new(400, "Неизвестный запрос")),
            Err(_) => {
                eprintln!("[loomagram] ws {t}: паника в обработчике");
                Err(ApiError::new(500, "Внутренняя ошибка сервера"))
            }
        }
    })();
    match reply {
        Ok(result) => {
            let mut message = Map::new();
            message.insert("t".into(), json!("ok"));
            message.insert("rid".into(), rid);
            if let Value::Object(map) = result {
                for (k, v) in map {
                    message.insert(k, v);
                }
            }
            ctx.hub.send(conn, &Value::Object(message));
            if matches!(t.as_str(), "send" | "edit" | "forward" | "comment_add") {
                if let Some(a) = ctx.assistant.get() {
                    a.kick(); // новое проверяется сразу
                }
            }
        }
        Err(error) => {
            if error.status >= 500 {
                eprintln!("[loomagram] ws {t}: {}", error.message);
            }
            ctx.hub.send(conn, &json!({"t": "error", "rid": rid, "error": error.message}));
        }
    }
}

struct Pre {
    tx: tokio::sync::mpsc::UnboundedSender<Out>,
    pending: Arc<AtomicUsize>,
    bucket: Arc<Mutex<TokenBucket>>,
}

fn authenticate(ctx: &Arc<Ctx>, pre: &Pre, request: &Value) -> Option<Arc<Conn>> {
    let _g = ctx.lock();
    let token = request.get("token").and_then(Value::as_str).unwrap_or("");
    let user = ctx.session_user(token).ok().flatten();
    let Some(user) = user else {
        let _ = pre.tx.send(Out::Text(Arc::from(
            json!({"t": "error", "error": "Сессия недействительна, войдите заново", "code": "auth"}).to_string(),
        )));
        let _ = pre.tx.send(Out::Close(4001, "auth"));
        return None;
    };
    let uid = user.int("id");
    if ctx.hub.count(uid) >= MAX_PER_USER {
        let _ = pre.tx.send(Out::Close(1013, "too many connections"));
        return None;
    }
    // прежние сеансы получают название, как только программа обновится и подключится
    let session = crate::auth::token_hash(token);
    let device = crate::account::device_name(request.get("device").unwrap_or(&Value::Null));
    let _ = ctx.db.run("UPDATE sessions SET seen_at = ?, device = CASE WHEN ? = '' THEN device ELSE ? END WHERE token_hash = ?", crate::p![now_ms(), &device, &device, &session]);
    let media = request.get("media") == Some(&json!(1));
    let conn = Arc::new(Conn {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        user_id: uid,
        bot: !user.is_null("bot_owner"),
        media,
        camera: media && request.get("camera") == Some(&json!(1)),
        session,
        active: std::sync::atomic::AtomicBool::new(false),
        voice_channel: Mutex::new(None),
        tx: pre.tx.clone(),
        pending: pre.pending.clone(),
        bucket: pre.bucket.clone(),
    });
    let first = ctx.hub.add(conn.clone());
    let ready = (|| -> R<Value> {
        let mut me = ctx.public_user(&user);
        me["email"] = user.val("email"); // свою почту видит только сам
        Ok(json!({
            "t": "ready", "me": me, "users": ctx.list_users()?, "channels": ctx.list_channels(uid)?,
            "voice": ctx.voice_snapshot(uid)?, "blocked": ctx.blocked_by(uid)?,
            "media": 1, // сервер умеет пересылать звук и экран
            "e2e": 1, "camera": 1, "notices": ctx.unread_notices(uid)?,
        }))
    })();
    match ready {
        Ok(message) => ctx.hub.send(&conn, &message),
        Err(error) => {
            eprintln!("[loomagram] ws ready: {}", error.message);
            ctx.hub.remove(&conn);
            let _ = pre.tx.send(Out::Close(1011, "internal error"));
            return None;
        }
    }
    if first {
        ctx.hub.broadcast_except(&json!({"t": "presence", "userId": uid, "online": true}), Some(conn.id));
    }
    Some(conn)
}

fn disconnect(ctx: &Arc<Ctx>, conn: &Arc<Conn>) {
    let _g = ctx.lock();
    let _ = ctx.voice_leave(conn);
    if ctx.hub.remove(conn) {
        let uid = conn.user_id;
        let _ = ctx.db.run("UPDATE users SET last_seen = ? WHERE id = ?", p![now_ms(), uid]);
        ctx.hub.broadcast(&json!({"t": "presence", "userId": uid, "online": false}));
        if let Ok(row) = ctx.user_row(uid) {
            ctx.hub.broadcast(&json!({"t": "user", "user": ctx.public_user(&row)}));
        }
    }
}

async fn run(ctx: Arc<Ctx>, socket: WebSocket) {
    let (mut sink, mut stream) = socket.split();
    let (tx, mut rx) = unbounded_channel::<Out>();
    let pending = Arc::new(AtomicUsize::new(0));
    let alive = Arc::new(AtomicBool::new(true));
    PENDING.fetch_add(1, Ordering::Relaxed);

    let writer = {
        let pending = pending.clone();
        let alive = alive.clone();
        tokio::spawn(async move {
            let mut beat = tokio::time::interval(HEARTBEAT);
            beat.tick().await;
            let spent = |n: usize| {
                let _ = pending.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |p| Some(p.saturating_sub(n)));
            };
            loop {
                tokio::select! {
                    out = rx.recv() => match out {
                        None | Some(Out::Terminate) => break,
                        Some(Out::Text(t)) => {
                            let n = t.len();
                            let ok = sink.send(Message::Text(t.to_string())).await.is_ok();
                            spent(n);
                            if !ok { break; }
                        }
                        Some(Out::Bin(b)) => {
                            let n = b.len();
                            let ok = sink.send(Message::Binary(b.as_ref().clone())).await.is_ok();
                            spent(n);
                            if !ok { break; }
                        }
                        Some(Out::Close(code, reason)) => {
                            let _ = sink.send(Message::Close(Some(CloseFrame { code, reason: reason.into() }))).await;
                            break;
                        }
                    },
                    // Пинги держат соединение живым за туннелем и отсеивают оборванные.
                    _ = beat.tick() => {
                        if !alive.swap(false, Ordering::Relaxed) { break; }
                        if sink.send(Message::Ping(Vec::new())).await.is_err() { break; }
                    }
                }
            }
        })
    };

    let pre = Pre { tx: tx.clone(), pending: pending.clone(), bucket: Arc::new(Mutex::new(TokenBucket::new(300.0, 60.0))) };
    // Звук и экран идут отдельным счётом: кадров в секунду и байт в секунду.
    let mut frames = TokenBucket::new(600.0, 300.0);
    let mut bytes = TokenBucket::new(8.0 * 1024.0 * 1024.0, 2.0 * 1024.0 * 1024.0);
    let mut conn: Option<Arc<Conn>> = None;
    let mut strays = 0;
    let mut unauthenticated = true;
    let deadline = tokio::time::Instant::now() + AUTH_TIMEOUT;

    loop {
        let message = if unauthenticated {
            tokio::select! {
                m = stream.next() => m,
                _ = tokio::time::sleep_until(deadline) => {
                    let _ = tx.send(Out::Close(4000, "auth timeout"));
                    break;
                }
            }
        } else {
            stream.next().await
        };
        let Some(Ok(message)) = message else { break };
        alive.store(true, Ordering::Relaxed);
        match message {
            Message::Binary(data) => {
                if let Some(c) = &conn {
                    if frames.take(1.0) && bytes.take(data.len() as f64) {
                        ctx.voice_relay(c, &data);
                    }
                } else {
                    strays += 1;
                    if strays > 5 {
                        let _ = tx.send(Out::Close(1008, "auth required"));
                        break;
                    }
                }
            }
            Message::Text(text) => {
                if text.len() > MAX_TEXT {
                    let _ = tx.send(Out::Close(1009, "too big"));
                    break;
                }
                let request = parse(&text);
                match (&conn, request) {
                    (Some(c), Some(r)) => dispatch(&ctx, c, &r),
                    (Some(_), None) => {
                        if !pre.bucket.lock().unwrap().take(1.0) {
                            let _ = tx.send(Out::Close(1008, "flood"));
                            break;
                        }
                    }
                    (None, Some(r)) if r.get("t").and_then(Value::as_str) == Some("auth") => {
                        if let Some(c) = authenticate(&ctx, &pre, &r) {
                            conn = Some(c);
                            if unauthenticated {
                                unauthenticated = false;
                                PENDING.fetch_sub(1, Ordering::Relaxed);
                            }
                        } else {
                            // сессия недействительна или слишком много соединений: писатель закроет сокет
                            break;
                        }
                    }
                    (None, _) => {
                        strays += 1;
                        if strays > 5 {
                            let _ = tx.send(Out::Close(1008, "auth required"));
                            break;
                        }
                    }
                }
            }
            Message::Close(_) => break,
            Message::Ping(_) | Message::Pong(_) => {}
        }
    }

    if unauthenticated {
        PENDING.fetch_sub(1, Ordering::Relaxed);
    }
    if let Some(c) = &conn {
        disconnect(&ctx, c);
    }
    drop(pre);
    drop(tx);
    // отказ в доступе уже отправлен писателю: дать ему досказать
    let _ = tokio::time::timeout(Duration::from_secs(2), writer).await;
}

//! Сообщения: отправка, правка, удаление, реакции, опросы, история, поиск, отложенные и исчезающие.
use crate::app::Ctx;
use crate::content::{extra_of, falsy, TTL};
use crate::db::Row;
use crate::hub::Conn;
use crate::model::sealed;
use crate::p;
use crate::util::*;
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::sync::Arc;

const MAX_TEXT: usize = 4000;
const MAX_REACTION_KINDS: usize = 30;
const MAX_SCHEDULED: i64 = 30;
const MAX_AHEAD: i64 = 365 * 24 * 60 * 60 * 1000;
static ENVELOPE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^e2e1\.[A-Za-z0-9_-]{16,48000}$").unwrap());

fn text_of(value: &Value) -> R<String> {
    if value.is_null() {
        return Ok(String::new());
    }
    let s = value.as_str();
    check(s.map_or(false, |s| ulen(s) <= MAX_TEXT * 2), "Сообщение слишком длинное")?;
    let text = clean_text(s.unwrap());
    check(ulen(&text) <= MAX_TEXT, "Сообщение слишком длинное (максимум 4000 символов)")?;
    Ok(text)
}

/// Конверт сквозного шифрования: только в личке и вместо всего содержимого сразу.
fn sealed_of(request: &Value, channel: &Row) -> R<Option<String>> {
    let enc = get(request, "enc");
    if enc.is_null() {
        return Ok(None);
    }
    check(channel.str("kind") == "dm", "Шифруются только личные чаты")?;
    check(enc.as_str().map_or(false, |s| ENVELOPE.is_match(s)), "Неверное зашифрованное сообщение")?;
    check(
        ["text", "sticker", "media", "preview"].iter().all(|k| falsy(get(request, k))),
        "Лишние открытые данные",
    )?;
    Ok(enc.as_str().map(String::from))
}

/// От опроса серверу нужно только число вариантов: по нему считаются голоса.
fn sealed_extra(request: &Value) -> R<Map<String, Value>> {
    let mut extra = Map::new();
    extra.insert("e2e".into(), json!(1));
    let poll = get(request, "poll");
    if !falsy(poll) {
        let n = as_int(get(poll, "n"));
        check(n.map_or(false, |n| (2..=10).contains(&n)), "В опросе от 2 до 10 вариантов")?;
        let options: Vec<Value> = (0..n.unwrap()).map(|_| json!("")).collect();
        extra.insert("poll".into(), json!({"question": "", "options": options, "multi": get(poll, "multi") == &json!(true)}));
    }
    Ok(extra)
}

fn extra_of_row(row: &Row) -> Value {
    row.opt_str("extra").and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null)
}

struct Post {
    file_id: Option<String>,
    reply: Option<i64>,
    extra: Map<String, Value>,
    ttl: Option<i64>,
    forwarded_from: Option<i64>,
}

impl Post {
    fn from_json(data: &Value) -> Post {
        Post {
            file_id: data.get("fileId").and_then(Value::as_str).map(String::from),
            reply: data.get("reply").and_then(as_id),
            extra: data.get("extra").and_then(Value::as_object).cloned().unwrap_or_default(),
            ttl: data.get("ttl").and_then(as_int),
            forwarded_from: data.get("forwardedFrom").and_then(as_int),
        }
    }

    fn to_json(&self) -> Value {
        let mut v = json!({"fileId": self.file_id, "reply": self.reply, "extra": self.extra, "ttl": self.ttl});
        if let Some(f) = self.forwarded_from {
            v["forwardedFrom"] = json!(f);
        }
        v
    }
}

impl Ctx {
    fn updated(&self, channel: &Row, message_id: i64) -> R<Value> {
        let row = self.message_row(message_id)?.ok_or_else(|| ApiError::new(404, "Сообщение не найдено"))?;
        let message = self.public_message(&row)?;
        self.to_channel(channel, &json!({"t": "message_updated", "message": message}), None)?;
        Ok(json!({"message": message}))
    }

    fn post(&self, channel: &Row, user_id: i64, body: &str, data: &Post, nonce: Option<&Value>) -> R<Value> {
        let now = now_ms();
        let json_extra = if data.extra.is_empty() { None } else { Some(Value::Object(data.extra.clone()).to_string()) };
        // вопрос опроса тоже находится поиском
        let searchable = if data.extra.contains_key("e2e") {
            String::new()
        } else {
            let q = data.extra.get("poll").and_then(|p| p.get("question")).and_then(Value::as_str).unwrap_or("");
            format!("{body} {q}").trim().to_lowercase()
        };
        self.revive(channel)?;
        let (_, id) = self.db.run(
            "INSERT INTO messages (channel_id, user_id, text, text_lower, created_at, file_id, reply_to, extra, expires_at, forwarded_from)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            p![
                channel.int("id"),
                user_id,
                body,
                searchable,
                now,
                data.file_id.clone(),
                data.reply,
                json_extra,
                data.ttl.map(|t| now + t * 1000),
                data.forwarded_from
            ],
        )?;
        let row = self.message_row(id)?.ok_or_else(|| ApiError::new(500, "Внутренняя ошибка сервера"))?;
        let message = self.public_message(&row)?;
        let mut event = json!({"t": "message", "message": message});
        if let Some(n) = nonce.filter(|n| !n.is_null()) {
            event["nonce"] = n.clone();
        }
        self.to_channel(channel, &event, None)?;
        self.push_message(channel, &message)?;
        self.reward_inviter(user_id)?;
        Ok(message)
    }

    fn erase(&self, channel: &Row, message: &Row) -> R<()> {
        self.db.run("DELETE FROM messages WHERE id = ?", p![message.int("id")])?;
        self.remove_unused(&[message.opt_str("file_id").map(String::from)])?;
        // «последнее сообщение» у каждого своё: удалённая у себя переписка не должна всплыть
        for user_id in self.member_ids(channel.int("id"))? {
            let last = self.last_message(channel.int("id"), self.cleared_id(channel.int("id"), user_id)?)?;
            self.hub.send_user(
                user_id,
                &json!({"t": "message_deleted", "channelId": channel.int("id"), "messageId": message.int("id"), "last": last}),
            );
        }
        Ok(())
    }

    /// Раз в секунду: отправить отложенные, убрать отжившие.
    pub fn tick(&self) -> R<()> {
        let _g = self.lock();
        let now = now_ms();
        for item in self.db.all("SELECT * FROM scheduled WHERE send_at <= ? ORDER BY send_at, id LIMIT 50", p![now])? {
            self.db.run("DELETE FROM scheduled WHERE id = ?", p![item.int("id")])?;
            let Some(channel) = self.channel_row(item.int("channel_id"))? else { continue };
            let user = self.user_row(item.int("user_id"))?;
            let uid = user.int("id");
            // за это время человека могли заблокировать или убрать из чата
            if user.flag("banned")
                || !self.can_access(&channel, uid)?
                || !self.can_post(&channel, uid)?
                || self.block_state(&channel, uid)?.is_some()
            {
                continue;
            }
            let mut data: Value = serde_json::from_str(item.str("data")).unwrap_or(Value::Null);
            if let Some(fid) = data.get("fileId").and_then(Value::as_str) {
                if self.db.get("SELECT 1 AS x FROM files WHERE id = ?", p![fid])?.is_none() {
                    continue;
                }
            }
            if let Some(r) = data.get("reply").and_then(as_id) {
                if self.message_row(r)?.is_none() {
                    data["reply"] = Value::Null;
                }
            }
            self.post(&channel, uid, item.str("text"), &Post::from_json(&data), None)?;
        }
        for message in self.db.all("SELECT * FROM messages WHERE expires_at <= ? LIMIT 100", p![now])? {
            if let Some(channel) = self.channel_row(message.int("channel_id"))? {
                self.erase(&channel, &message)?;
            }
        }
        self.expire_stories()
    }
}

pub fn handle(ctx: &Arc<Ctx>, conn: &Arc<Conn>, t: &str, req: &Value) -> Option<R<Value>> {
    let uid = conn.user_id;
    Some(match t {
        "scheduled" => (|| {
            let channel = ctx.require_channel(uid, get(req, "channelId"))?;
            let rows = ctx.db.all(
                "SELECT id, send_at, text, data FROM scheduled WHERE user_id = ? AND channel_id = ? ORDER BY send_at, id",
                p![uid, channel.int("id")],
            )?;
            let items: Vec<Value> = rows
                .iter()
                .map(|r| {
                    let data: Value = serde_json::from_str(r.str("data")).unwrap_or(Value::Null);
                    let enc = data.get("extra").and_then(|e| e.get("e2e")).map_or(false, |v| !falsy(v));
                    if enc {
                        json!({"id": r.int("id"), "sendAt": r.int("send_at"), "text": "", "enc": r.str("text")})
                    } else {
                        json!({"id": r.int("id"), "sendAt": r.int("send_at"), "text": r.str("text")})
                    }
                })
                .collect();
            Ok(json!({"items": items}))
        })(),

        "unschedule" => (|| {
            let id = as_id(get(req, "id"));
            let item = match id {
                Some(id) => ctx.db.get("SELECT * FROM scheduled WHERE id = ? AND user_id = ?", p![id, uid])?,
                None => None,
            };
            let item = item.ok_or_else(|| ApiError::new(404, "Отложенное сообщение не найдено"))?;
            ctx.db.run("DELETE FROM scheduled WHERE id = ?", p![item.int("id")])?;
            let data: Value = serde_json::from_str(item.str("data")).unwrap_or(Value::Null);
            ctx.remove_unused(&[data.get("fileId").and_then(Value::as_str).map(String::from)])?;
            Ok(empty())
        })(),

        "vote" => (|| {
            let (message, channel) = ctx.reachable_message(uid, get(req, "messageId"))?;
            let poll = extra_of_row(&message).get("poll").cloned().filter(|p| !p.is_null());
            let poll = poll.ok_or_else(|| ApiError::new(404, "Это не опрос"))?;
            let n = poll.get("options").and_then(Value::as_array).map_or(0, Vec::len) as i64;
            let option = as_int(get(req, "option"));
            check(option.map_or(false, |o| o >= 0 && o < n), "Нет такого варианта")?;
            let option = option.unwrap();
            let mid = message.int("id");
            let (removed, _) = ctx.db.run(
                "DELETE FROM poll_votes WHERE message_id = ? AND user_id = ? AND option = ?",
                p![mid, uid, option],
            )?;
            if removed == 0 {
                if poll.get("multi") != Some(&json!(true)) {
                    ctx.db.run("DELETE FROM poll_votes WHERE message_id = ? AND user_id = ?", p![mid, uid])?;
                }
                ctx.db.run("INSERT INTO poll_votes (message_id, user_id, option) VALUES (?, ?, ?)", p![mid, uid, option])?;
            }
            ctx.updated(&channel, mid)
        })(),

        "history" => (|| {
            let channel = ctx.require_channel(uid, get(req, "channelId"))?;
            let before = get(req, "before");
            check(before.is_null() || as_id(before).is_some(), "Неверный параметр before")?;
            let size = as_int(get(req, "limit")).map_or(50, |l| l.clamp(1, 100));
            let rows = ctx.db.all(
                "SELECT * FROM messages WHERE channel_id = ? AND id < ? AND id > ? ORDER BY id DESC LIMIT ?",
                p![channel.int("id"), as_id(before).unwrap_or(9_007_199_254_740_991), ctx.cleared_id(channel.int("id"), uid)?, size + 1],
            )?;
            let has_more = rows.len() as i64 > size;
            let mut messages = Vec::new();
            for r in rows.iter().take(size as usize).rev() {
                messages.push(ctx.public_message(r)?);
            }
            Ok(json!({"messages": messages, "hasMore": has_more}))
        })(),

        // вкладка «Медиа»: сообщения с вложениями и ссылками. В зашифрованных чатах текст закрыт, там находятся только вложения.
        "media" => (|| {
            let channel = ctx.require_channel(uid, get(req, "channelId"))?;
            let before = get(req, "before");
            check(before.is_null() || as_id(before).is_some(), "Неверный параметр before")?;
            let rows = ctx.db.all(
                "SELECT * FROM messages WHERE channel_id = ? AND id < ? AND id > ? AND (file_id IS NOT NULL OR text LIKE '%http://%' OR text LIKE '%https://%') ORDER BY id DESC LIMIT 61",
                p![channel.int("id"), as_id(before).unwrap_or(9_007_199_254_740_991), ctx.cleared_id(channel.int("id"), uid)?],
            )?;
            let has_more = rows.len() > 60;
            let mut messages = Vec::new();
            for r in rows.iter().take(60) {
                messages.push(ctx.public_message(r)?);
            }
            Ok(json!({"messages": messages, "hasMore": has_more}))
        })(),

        "send" => send(ctx, uid, req),

        "forward" => (|| {
            let (message, _) = ctx.require_message(uid, get(req, "messageId"))?;
            let channel = ctx.require_channel(uid, get(req, "channelId"))?;
            check_s(ctx.can_post(&channel, uid)?, "В этом канале пишет только создатель", 403)?;
            ctx.check_open(&channel, uid)?;
            check(message.is_null("expires_at"), "Исчезающее сообщение переслать нельзя")?;
            check(extra_of_row(&message).get("poll").map_or(true, Value::is_null), "Опрос переслать нельзя")?;
            check(!sealed(&message), "Обновите Loomagram, чтобы переслать это сообщение")?;
            check_s(
                ctx.user_row(uid)?.flag("is_owner") || ctx.flood.hit(&uid.to_string()),
                "Слишком часто. Подождите несколько секунд",
                429,
            )?;
            ctx.revive(&channel)?;
            let from = message.opt_int("forwarded_from").unwrap_or_else(|| message.int("user_id"));
            let (_, id) = ctx.db.run(
                "INSERT INTO messages (channel_id, user_id, text, text_lower, created_at, file_id, forwarded_from, extra)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                p![
                    channel.int("id"),
                    uid,
                    message.str("text"),
                    message.str("text_lower"),
                    now_ms(),
                    message.opt_str("file_id").map(String::from),
                    from,
                    message.opt_str("extra").map(String::from)
                ],
            )?;
            let row = ctx.message_row(id)?.ok_or_else(|| ApiError::new(500, "Внутренняя ошибка сервера"))?;
            let sent = ctx.public_message(&row)?;
            let mut event = json!({"t": "message", "message": sent});
            let nonce = get(req, "nonce");
            if !nonce.is_null() {
                event["nonce"] = nonce.clone();
            }
            ctx.to_channel(&channel, &event, None)?;
            ctx.push_message(&channel, &sent)?;
            Ok(json!({"message": sent}))
        })(),

        "edit" => (|| {
            let (message, channel) = ctx.require_message(uid, get(req, "messageId"))?;
            check_s(message.int("user_id") == uid, "Можно изменять только свои сообщения", 403)?;
            ctx.check_open(&channel, uid)?;
            let envelope = sealed_of(req, &channel)?;
            check(envelope.is_some() || !sealed(&message), "Это сообщение зашифровано: измените его из обновлённой программы")?;
            let body = match &envelope {
                Some(e) => e.clone(),
                None => text_of(get(req, "text"))?,
            };
            check(!body.is_empty() || !message.is_null("file_id"), "Пустое сообщение")?;
            if body == message.str("text") {
                return Ok(empty());
            }
            let mut extra = extra_of_row(&message).as_object().cloned().unwrap_or_default();
            if envelope.is_some() {
                extra.insert("e2e".into(), json!(1));
                for k in ["preview", "sticker", "media", "duration"] {
                    extra.remove(k); // всё, что было открытым, теперь внутри конверта
                }
            }
            ctx.db.run(
                "UPDATE messages SET text = ?, text_lower = ?, edited_at = ?, extra = ? WHERE id = ?",
                p![
                    &body,
                    if envelope.is_some() { String::new() } else { body.to_lowercase() },
                    now_ms(),
                    if extra.is_empty() { None } else { Some(Value::Object(extra).to_string()) },
                    message.int("id")
                ],
            )?;
            ctx.updated(&channel, message.int("id"))?;
            Ok(empty())
        })(),

        "delete" => (|| {
            let (message, channel) = ctx.require_message(uid, get(req, "messageId"))?;
            // Модерирует хозяин сервера, а в группе и канале — ещё и создатель.
            check_s(message.int("user_id") == uid || ctx.can_manage(&channel, uid)?, "Недостаточно прав", 403)?;
            ctx.erase(&channel, &message)?;
            Ok(empty())
        })(),

        "react" => (|| {
            let (message, channel) = ctx.reachable_message(uid, get(req, "messageId"))?;
            ctx.check_open(&channel, uid)?;
            let emoji = get(req, "emoji").as_str();
            check(
                emoji.map_or(false, |e| {
                    (1..=32).contains(&ulen(e)) && !e.chars().any(|c| c.is_whitespace() || (c as u32) < 0x20 || c as u32 == 0x7F)
                }),
                "Неверная реакция",
            )?;
            let emoji = emoji.unwrap();
            let mid = message.int("id");
            let (removed, _) =
                ctx.db.run("DELETE FROM reactions WHERE message_id = ? AND user_id = ? AND emoji = ?", p![mid, uid, emoji])?;
            if removed == 0 {
                let kinds = ctx.db.all("SELECT DISTINCT emoji FROM reactions WHERE message_id = ?", p![mid])?;
                check(
                    kinds.len() < MAX_REACTION_KINDS || kinds.iter().any(|k| k.str("emoji") == emoji),
                    "Слишком много разных реакций",
                )?;
                ctx.db.run(
                    "INSERT INTO reactions (message_id, user_id, emoji, created_at) VALUES (?, ?, ?, ?)",
                    p![mid, uid, emoji, now_ms()],
                )?;
            }
            if channel.opt_str("type") == Some("channel") {
                if removed == 0 {
                    ctx.notice(message.int("user_id"), "like", uid, Some(mid), None)?;
                } else if ctx.db.get("SELECT 1 AS x FROM reactions WHERE message_id = ? AND user_id = ?", p![mid, uid])?.is_none() {
                    ctx.unnotice("like", uid, Some(mid), None)?;
                }
            }
            ctx.updated(&channel, mid)
        })(),

        "typing" => (|| {
            let channel = ctx.require_channel(uid, get(req, "channelId"))?;
            if !ctx.can_post(&channel, uid)? || ctx.block_state(&channel, uid)?.is_some() {
                return Ok(empty());
            }
            ctx.to_channel(&channel, &json!({"t": "typing", "channelId": channel.int("id"), "userId": uid}), Some(uid))?;
            Ok(empty())
        })(),

        "read" => (|| {
            let channel = ctx.require_channel(uid, get(req, "channelId"))?;
            let message_id = as_id(get(req, "messageId"));
            check(message_id.is_some(), "Неверный номер сообщения")?;
            let cid = channel.int("id");
            let last = ctx.db.get("SELECT MAX(id) AS id FROM messages WHERE channel_id = ?", p![cid])?.map_or(0, |r| r.int("id"));
            let value = message_id.unwrap().min(last);
            if value == 0 {
                return Ok(empty());
            }
            // Отметка прочитанного только растёт.
            ctx.db.run(
                "INSERT INTO reads (user_id, channel_id, message_id) VALUES (?, ?, ?)
                 ON CONFLICT (user_id, channel_id) DO UPDATE SET message_id = MAX(message_id, excluded.message_id)",
                p![uid, cid, value],
            )?;
            if channel.opt_str("type") == Some("channel") {
                ctx.db.run(
                    "INSERT OR IGNORE INTO post_views (message_id, user_id) SELECT id, ?1 FROM (SELECT id FROM messages WHERE channel_id = ?2 AND id <= ?3 AND user_id != ?1 ORDER BY id DESC LIMIT 100)",
                    p![uid, cid, value],
                )?;
            }
            let saved = ctx
                .db
                .get("SELECT message_id FROM reads WHERE user_id = ? AND channel_id = ?", p![uid, cid])?
                .map_or(value, |r| r.int("message_id"));
            ctx.hub.send_user_except(uid, &json!({"t": "read", "channelId": cid, "messageId": saved}), Some(conn.id));
            ctx.to_channel(&channel, &json!({"t": "peer_read", "channelId": cid, "messageId": saved}), Some(uid))?;
            Ok(empty())
        })(),

        "search" => (|| {
            let query = get(req, "query").as_str();
            check(query.map_or(false, |q| ulen(q) <= 200), "Неверный поисковый запрос")?;
            let needle = clean_text(query.unwrap()).to_lowercase();
            let scoped = !get(req, "channelId").is_null();
            let channel = if scoped { Some(ctx.require_channel(uid, get(req, "channelId"))?) } else { None };
            if needle.is_empty() {
                return Ok(json!({"messages": []}));
            }
            let rows = match &channel {
                Some(c) => ctx.db.all(
                    "SELECT * FROM messages WHERE channel_id = ? AND id > ? AND instr(text_lower, ?) > 0 ORDER BY id DESC LIMIT 50",
                    p![c.int("id"), ctx.cleared_id(c.int("id"), uid)?, &needle],
                )?,
                None => ctx.db.all(
                    "SELECT m.* FROM messages m JOIN channels c ON c.id = m.channel_id
                     WHERE instr(m.text_lower, ?) > 0 AND (c.kind = 'dm' OR c.type IS NOT NULL)
                       AND EXISTS (SELECT 1 FROM channel_members cm WHERE cm.channel_id = c.id AND cm.user_id = ?)
                       AND m.id > IFNULL((SELECT cleared_id FROM chat_prefs p WHERE p.channel_id = c.id AND p.user_id = ?), 0)
                     ORDER BY m.id DESC LIMIT 50",
                    p![&needle, uid, uid],
                )?,
            };
            let mut messages = Vec::new();
            for r in &rows {
                messages.push(ctx.public_message(r)?);
            }
            Ok(json!({"messages": messages}))
        })(),

        _ => return None,
    })
}

fn send(ctx: &Arc<Ctx>, uid: i64, req: &Value) -> R<Value> {
    let channel = ctx.require_channel(uid, get(req, "channelId"))?;
    check_s(ctx.can_post(&channel, uid)?, "В этом канале пишет только создатель", 403)?;
    ctx.check_open(&channel, uid)?;
    let envelope = sealed_of(req, &channel)?;
    let body = match &envelope {
        Some(e) => e.clone(),
        None => text_of(get(req, "text"))?,
    };
    // Пересылка из личного чата идёт заново от пересылающего: сервер расшифровать оригинал не может.
    let forward_of = get(req, "forwardOf");
    let source = if forward_of.is_null() {
        None
    } else {
        let (m, _) = ctx.require_message(uid, forward_of)?;
        check(m.is_null("expires_at"), "Исчезающее сообщение переслать нельзя")?;
        Some(m)
    };
    let file_id = get(req, "fileId");
    let file = if file_id.is_null() {
        None
    } else if source.as_ref().map_or(false, |s| s.opt_str("file_id") == file_id.as_str()) {
        ctx.db.get("SELECT * FROM files WHERE id = ?", p![file_id.as_str().unwrap_or("")])?
    } else {
        Some(ctx.require_own(uid, file_id)?)
    };
    let extra = match &envelope {
        Some(_) => sealed_extra(req)?,
        None => extra_of(req, &body, file.as_ref())?,
    };
    check(!body.is_empty() || file.is_some() || extra.contains_key("sticker") || extra.contains_key("poll"), "Пустое сообщение")?;
    if let Some(own) = extra.get("sticker").and_then(Value::as_str).filter(|s| crate::packs::file_of(s).is_some()) {
        check(ctx.sticker_exists(own)?, "Этот стикер удалён")?;
    }
    let ttl = get(req, "ttl");
    check(ttl.is_null() || as_int(ttl).map_or(false, |t| TTL.contains(&t)), "Неверный срок жизни сообщения")?;
    check_s(
        ctx.user_row(uid)?.flag("is_owner") || ctx.flood.hit(&uid.to_string()),
        "Слишком часто. Подождите несколько секунд",
        429,
    )?;
    let reply_to = get(req, "replyTo");
    let mut reply = None;
    if !reply_to.is_null() {
        let target = match as_id(reply_to) {
            Some(id) => ctx.message_row(id)?,
            None => None,
        };
        // Только из того же канала: иначе цитатой можно вытащить чужой DM.
        let target = target.filter(|t| t.int("channel_id") == channel.int("id"));
        reply = Some(target.ok_or_else(|| ApiError::new(404, "Сообщение для ответа не найдено"))?.int("id"));
    }
    let nonce = get(req, "nonce");
    check(nonce.is_null() || nonce.is_number() || nonce.as_str().map_or(false, |s| ulen(s) <= 100), "Неверный nonce")?;

    let data = Post {
        file_id: file.as_ref().map(|f| f.str("id").to_string()),
        reply,
        extra,
        ttl: as_int(ttl),
        forwarded_from: source.as_ref().map(|s| s.opt_int("forwarded_from").unwrap_or_else(|| s.int("user_id"))),
    };
    let send_at = get(req, "sendAt");
    if !send_at.is_null() {
        let at = as_int(send_at);
        check(at.map_or(false, |a| a > now_ms() && a < now_ms() + MAX_AHEAD), "Выберите время в будущем")?;
        let count = ctx.db.get("SELECT COUNT(*) AS n FROM scheduled WHERE user_id = ?", p![uid])?.map_or(0, |r| r.int("n"));
        check(count < MAX_SCHEDULED, &format!("Отложенных сообщений может быть не больше {MAX_SCHEDULED}"))?;
        let at = at.unwrap();
        let (_, id) = ctx.db.run(
            "INSERT INTO scheduled (user_id, channel_id, send_at, text, data) VALUES (?, ?, ?, ?, ?)",
            p![uid, channel.int("id"), at, &body, data.to_json().to_string()],
        )?;
        return Ok(json!({"scheduled": {"id": id, "sendAt": at, "text": body}}));
    }
    Ok(json!({"message": ctx.post(&channel, uid, &body, &data, Some(nonce))?}))
}

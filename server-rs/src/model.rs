//! Чтение из БД в формы протокола и проверки доступа.
use crate::app::Ctx;
use crate::db::Row;
use crate::p;
use crate::util::*;
use serde_json::{json, Map, Value};

fn parse_extra(row: &Row) -> Value {
    row.opt_str("extra").and_then(|s| serde_json::from_str(s).ok()).unwrap_or_else(|| json!({}))
}

/// Зашифрованное сообщение сервер прочитать не может: отдаёт конверт как есть, в поле enc.
pub fn sealed(row: &Row) -> bool {
    parse_extra(row).get("e2e").map_or(false, |v| !v.is_null() && v != &json!(0) && v != &json!(false))
}

/// Поля text (и enc для зашифрованного) для сообщения.
pub fn text_fields(row: &Row, max: Option<usize>, into: &mut Map<String, Value>) {
    if sealed(row) {
        into.insert("text".into(), json!(""));
        into.insert("enc".into(), json!(row.str("text")));
    } else {
        let text = row.str("text");
        into.insert("text".into(), json!(max.map_or_else(|| text.to_string(), |m| clip(text, m))));
    }
}

pub fn label_of(extra: &Value) -> Value {
    if extra.get("sticker").map_or(false, |v| !v.is_null()) {
        return json!("Стикер");
    }
    if let Some(poll) = extra.get("poll").filter(|v| !v.is_null()) {
        let q = poll.get("question").and_then(Value::as_str).unwrap_or("");
        return json!(clip(&format!("Опрос: {q}"), 200));
    }
    if let Some(media) = extra.get("media").and_then(Value::as_str) {
        return json!(if media == "voice" { "Голосовое сообщение" } else { "Кружок" });
    }
    Value::Null
}

impl Ctx {
    pub fn user_row_opt(&self, id: i64) -> R<Option<Row>> {
        self.db.get("SELECT * FROM users WHERE id = ?", p![id])
    }

    pub fn user_row(&self, id: i64) -> R<Row> {
        self.user_row_opt(id)?.ok_or_else(|| ApiError::new(404, "Пользователь не найден"))
    }

    pub fn public_user(&self, row: &Row) -> Value {
        json!({
            "id": row.int("id"),
            "username": row.str("username"),
            "displayName": row.str("display_name"),
            "avatarFileId": row.val("avatar_file_id"),
            "color": row.str("color"),
            "online": self.hub.is_online(row.int("id")),
            "status": row.str("status"),
            "lastSeen": row.val("last_seen"),
            "isOwner": row.flag("is_owner"),
            "isAdmin": row.flag("is_admin"),
            "banned": row.flag("banned"),
            "bannedForever": row.flag("banned_forever"),
            "isBot": !row.is_null("bot_owner"),
            "commands": row.opt_str("bot_commands").and_then(|t| serde_json::from_str::<Value>(t).ok()).unwrap_or_else(|| json!([])),
            "about": row.opt_str("bot_about").unwrap_or(""),
            "badge": row.opt_int("badge_until").map_or(false, |until| until > now_ms()),
            "e2eKey": row.val("e2e_key"),
        })
    }

    pub fn is_staff(row: &Row) -> bool {
        row.flag("is_owner") || row.flag("is_admin")
    }

    pub fn list_users(&self) -> R<Vec<Value>> {
        Ok(self.db.all("SELECT * FROM users ORDER BY id", p![])?.iter().map(|r| self.public_user(r)).collect())
    }

    pub fn member_ids(&self, channel_id: i64) -> R<Vec<i64>> {
        Ok(self
            .db
            .all("SELECT user_id FROM channel_members WHERE channel_id = ? ORDER BY user_id", p![channel_id])?
            .iter()
            .map(|r| r.int("user_id"))
            .collect())
    }

    pub fn is_member(&self, channel_id: i64, user_id: i64) -> R<bool> {
        Ok(self.db.get("SELECT 1 AS x FROM channel_members WHERE channel_id = ? AND user_id = ?", p![channel_id, user_id])?.is_some())
    }

    pub fn is_chat_admin(&self, channel_id: i64, user_id: i64) -> R<bool> {
        Ok(self
            .db
            .get("SELECT 1 AS x FROM channel_members WHERE channel_id = ? AND user_id = ? AND admin = 1", p![channel_id, user_id])?
            .is_some())
    }

    /// Создатель, назначенные им администраторы и хозяин сервера.
    pub fn can_manage(&self, channel: &Row, user_id: i64) -> R<bool> {
        if channel.str("kind") == "dm" {
            return Ok(false);
        }
        Ok(channel.opt_int("created_by") == Some(user_id)
            || self.is_chat_admin(channel.int("id"), user_id)?
            || self.user_row(user_id)?.flag("is_owner"))
    }

    /// В канале пишут только создатель и администраторы.
    pub fn can_post(&self, channel: &Row, user_id: i64) -> R<bool> {
        Ok(channel.opt_str("type") != Some("channel")
            || channel.opt_int("created_by") == Some(user_id)
            || self.is_chat_admin(channel.int("id"), user_id)?)
    }

    /// Чат без type и не личный — общий чат прошлых версий: он скрыт от всех.
    pub fn can_access(&self, channel: &Row, user_id: i64) -> R<bool> {
        Ok((channel.str("kind") == "dm" || !channel.is_null("type")) && self.is_member(channel.int("id"), user_id)?)
    }

    pub fn blocked_by(&self, user_id: i64) -> R<Vec<i64>> {
        Ok(self
            .db
            .all("SELECT blocked_id FROM blocks WHERE user_id = ? ORDER BY blocked_id", p![user_id])?
            .iter()
            .map(|r| r.int("blocked_id"))
            .collect())
    }

    pub fn has_blocked(&self, user_id: i64, other: i64) -> R<bool> {
        Ok(self.db.get("SELECT 1 AS x FROM blocks WHERE user_id = ? AND blocked_id = ?", p![user_id, other])?.is_some())
    }

    /// Личка с блокировкой: "me" — заблокировал сам, "them" — заблокировали его.
    pub fn block_state(&self, channel: &Row, user_id: i64) -> R<Option<&'static str>> {
        if channel.str("kind") != "dm" {
            return Ok(None);
        }
        let Some(peer) = self.member_ids(channel.int("id"))?.into_iter().find(|id| *id != user_id) else { return Ok(None) };
        if self.has_blocked(user_id, peer)? {
            return Ok(Some("me"));
        }
        Ok(if self.has_blocked(peer, user_id)? { Some("them") } else { None })
    }

    pub fn check_open(&self, channel: &Row, user_id: i64) -> R<()> {
        let state = self.block_state(channel, user_id)?;
        check_s(state != Some("me"), "Вы заблокировали этого человека. Чтобы писать и звонить, разблокируйте его", 403)?;
        check_s(state != Some("them"), "Этот человек ограничил вам сообщения и звонки", 403)
    }

    /// До какого сообщения человек удалил переписку у себя.
    pub fn cleared_id(&self, channel_id: i64, user_id: i64) -> R<i64> {
        Ok(self
            .db
            .get("SELECT cleared_id FROM chat_prefs WHERE user_id = ? AND channel_id = ?", p![user_id, channel_id])?
            .map_or(0, |r| r.int("cleared_id")))
    }

    pub fn is_hidden(&self, channel_id: i64, user_id: i64) -> R<bool> {
        Ok(self
            .db
            .get("SELECT 1 AS x FROM chat_prefs WHERE user_id = ? AND channel_id = ? AND hidden = 1", p![user_id, channel_id])?
            .is_some())
    }

    /// Последнее сообщение для списка чатов.
    pub fn last_message(&self, channel_id: i64, after: i64) -> R<Value> {
        let row = self.db.get(
            "SELECT m.id, m.user_id, m.text, m.created_at, m.extra, f.name AS file_name
             FROM messages m LEFT JOIN files f ON f.id = m.file_id
             WHERE m.channel_id = ? AND m.id > ? ORDER BY m.id DESC LIMIT 1",
            p![channel_id, after],
        )?;
        let Some(row) = row else { return Ok(Value::Null) };
        let mut out = Map::new();
        out.insert("id".into(), json!(row.int("id")));
        out.insert("userId".into(), json!(row.int("user_id")));
        text_fields(&row, Some(200), &mut out);
        out.insert("fileName".into(), if sealed(&row) { Value::Null } else { row.val("file_name") });
        out.insert("label".into(), label_of(&parse_extra(&row)));
        out.insert("createdAt".into(), json!(row.int("created_at")));
        Ok(Value::Object(out))
    }

    pub fn channel_row(&self, id: i64) -> R<Option<Row>> {
        self.db.get("SELECT * FROM channels WHERE id = ?", p![id])
    }

    /// Канал, видимый пользователю. Чужой DM неотличим от несуществующего.
    pub fn require_channel(&self, user_id: i64, channel_id: &Value) -> R<Row> {
        let channel = match as_id(channel_id) {
            Some(id) => self.channel_row(id)?,
            None => None,
        };
        match channel {
            Some(c) if self.can_access(&c, user_id)? => Ok(c),
            _ => Err(ApiError::new(404, "Канал не найден")),
        }
    }

    pub fn mentioned(text: &str, username: &str) -> bool {
        let pattern = format!(r"(?i)(?:^|[^\p{{L}}\p{{N}}_.-])@{}(?:[^\p{{L}}\p{{N}}_-]|$)", regex::escape(username));
        regex::Regex::new(&pattern).map_or(false, |re| re.is_match(text))
    }

    fn mention_count(&self, channel_id: i64, user_id: i64, after: i64) -> R<i64> {
        let username = self.user_row(user_id)?.str("username").to_string();
        let rows = self.db.all(
            "SELECT text FROM messages WHERE channel_id = ? AND id > ? AND user_id != ? AND instr(text, '@') > 0
             ORDER BY id DESC LIMIT 100",
            p![channel_id, after, user_id],
        )?;
        Ok(rows.iter().filter(|m| Self::mentioned(m.str("text"), &username)).count() as i64)
    }

    fn pinned_message(&self, row: &Row) -> R<Value> {
        let Some(pinned) = row.opt_int("pinned_id") else { return Ok(Value::Null) };
        let message = self.db.get(
            "SELECT m.id, m.user_id, m.text, m.extra, f.name AS file_name FROM messages m LEFT JOIN files f ON f.id = m.file_id
             WHERE m.id = ? AND m.channel_id = ?",
            p![pinned, row.int("id")],
        )?;
        Ok(match message {
            Some(m) => {
                let mut out = Map::new();
                out.insert("id".into(), json!(m.int("id")));
                out.insert("userId".into(), json!(m.int("user_id")));
                text_fields(&m, Some(200), &mut out);
                out.insert("fileName".into(), m.val("file_name"));
                Value::Object(out)
            }
            None => Value::Null,
        })
    }

    pub fn public_channel(&self, row: &Row, user_id: i64) -> R<Value> {
        let id = row.int("id");
        let cleared = self.cleared_id(id, user_id)?;
        let last = self.last_message(id, cleared)?;
        let read = self.db.get("SELECT message_id FROM reads WHERE user_id = ? AND channel_id = ?", p![user_id, id])?;
        let last_read = read.map(|r| r.int("message_id"));
        let after = last_read.unwrap_or(0).max(cleared);
        let unread = self
            .db
            .get("SELECT COUNT(*) AS n FROM messages WHERE channel_id = ? AND id > ? AND user_id != ?", p![id, after, user_id])?
            .map_or(0, |r| r.int("n"));
        let kind = if row.str("kind") == "dm" { Value::String("dm".into()) } else { row.val("type") };
        let members = self.member_ids(id)?;
        // Кто подписан на канал, видят только его создатель и хозяин сервера.
        let hidden = kind == json!("channel") && !self.can_manage(row, user_id)?;
        let peer_read = self
            .db
            .get("SELECT MAX(message_id) AS id FROM reads WHERE channel_id = ? AND user_id != ?", p![id, user_id])?
            .map_or(Value::Null, |r| r.val("id"));
        let prefs = self.db.get("SELECT * FROM chat_prefs WHERE user_id = ? AND channel_id = ?", p![user_id, id])?;
        let pinned_ok = row.opt_int("pinned_id").map_or(false, |p| p > cleared);
        let admins: Vec<i64> = self
            .db
            .all("SELECT user_id FROM channel_members WHERE channel_id = ? AND admin = 1 ORDER BY user_id", p![id])?
            .iter()
            .map(|r| r.int("user_id"))
            .collect();
        Ok(json!({
            "peerReadId": peer_read,
            "pinnedMessage": if pinned_ok { self.pinned_message(row)? } else { Value::Null },
            "muted": prefs.as_ref().map_or(false, |p| p.flag("muted")),
            "pinned": prefs.as_ref().map_or(false, |p| p.flag("pinned")),
            "folder": prefs.as_ref().map_or("", |p| p.str("folder")),
            "mentions": self.mention_count(id, user_id, after)?,
            "private": row.flag("private"),
            "inFeed": row.flag("in_feed"),
            "admins": admins,
            "id": id,
            "name": self.channel_name(row)?,
            "pageOf": row.val("page_of"),
            "kind": kind,
            "members": if hidden { vec![user_id] } else { members.clone() },
            "count": members.len(),
            "createdBy": row.val("created_by"),
            "lastMessageId": last.get("id").cloned().unwrap_or(Value::Null),
            "lastReadId": last_read,
            "unread": unread,
            "last": last,
        }))
    }

    pub fn list_channels(&self, user_id: i64) -> R<Vec<Value>> {
        let rows = self.db.all(
            "SELECT c.* FROM channels c JOIN channel_members m ON m.channel_id = c.id AND m.user_id = ?
             LEFT JOIN chat_prefs p ON p.channel_id = c.id AND p.user_id = m.user_id
             WHERE (c.kind = 'dm' OR c.type IS NOT NULL) AND IFNULL(p.hidden, 0) = 0 ORDER BY c.id",
            p![user_id],
        )?;
        rows.iter().map(|r| self.public_channel(r, user_id)).collect()
    }

    pub fn public_file(row: &Row) -> Value {
        json!({"id": row.str("id"), "name": row.str("name"), "size": row.int("size"), "mime": row.str("mime")})
    }

    fn reactions_of(&self, message_id: i64) -> R<Value> {
        let rows = self.db.all("SELECT emoji, user_id FROM reactions WHERE message_id = ? ORDER BY created_at, rowid", p![message_id])?;
        let mut order: Vec<String> = Vec::new();
        let mut groups: std::collections::HashMap<String, Vec<i64>> = Default::default();
        for r in rows {
            let emoji = r.str("emoji").to_string();
            if !groups.contains_key(&emoji) {
                order.push(emoji.clone());
            }
            groups.entry(emoji).or_default().push(r.int("user_id"));
        }
        Ok(Value::Array(order.iter().map(|e| json!({"emoji": e, "userIds": groups[e]})).collect()))
    }

    fn public_poll(&self, message_id: i64, poll: &Value) -> R<Value> {
        let votes = self.db.all("SELECT user_id, option FROM poll_votes WHERE message_id = ? ORDER BY rowid", p![message_id])?;
        let options: Vec<Value> = poll
            .get("options")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(i, text)| {
                let ids: Vec<i64> = votes.iter().filter(|v| v.int("option") == i as i64).map(|v| v.int("user_id")).collect();
                json!({"text": text, "userIds": ids})
            })
            .collect();
        Ok(json!({
            "question": poll.get("question").cloned().unwrap_or(Value::Null),
            "multi": poll.get("multi").cloned().unwrap_or(json!(false)),
            "options": options,
        }))
    }

    pub fn public_message(&self, row: &Row) -> R<Value> {
        let extra = parse_extra(row);
        let file = match row.opt_str("file_id") {
            Some(fid) => self.db.get("SELECT * FROM files WHERE id = ?", p![fid])?,
            None => None,
        };
        let reply = match row.opt_int("reply_to") {
            Some(r) if r != 0 => self.db.get(
                "SELECT id, user_id, text, extra FROM messages WHERE id = ? AND channel_id = ?",
                p![r, row.int("channel_id")],
            )?,
            _ => None,
        };
        let mut out = Map::new();
        out.insert("id".into(), json!(row.int("id")));
        out.insert("channelId".into(), json!(row.int("channel_id")));
        out.insert("userId".into(), json!(row.int("user_id")));
        text_fields(row, None, &mut out);
        out.insert("createdAt".into(), json!(row.int("created_at")));
        out.insert("editedAt".into(), row.val("edited_at"));
        out.insert("file".into(), file.as_ref().map_or(Value::Null, Self::public_file));
        out.insert(
            "replyTo".into(),
            match &reply {
                Some(r) => {
                    let mut m = Map::new();
                    m.insert("id".into(), json!(r.int("id")));
                    m.insert("userId".into(), json!(r.int("user_id")));
                    text_fields(r, None, &mut m);
                    Value::Object(m)
                }
                None => Value::Null,
            },
        );
        out.insert("reactions".into(), self.reactions_of(row.int("id"))?);
        out.insert("forwardedFrom".into(), row.val("forwarded_from"));
        let pick = |k: &str| extra.get(k).cloned().unwrap_or(Value::Null);
        out.insert("media".into(), pick("media"));
        out.insert("duration".into(), pick("duration"));
        out.insert("sticker".into(), pick("sticker"));
        out.insert("preview".into(), pick("preview"));
        out.insert(
            "poll".into(),
            match extra.get("poll").filter(|v| !v.is_null()) {
                Some(poll) => self.public_poll(row.int("id"), poll)?,
                None => Value::Null,
            },
        );
        out.insert("expiresAt".into(), row.val("expires_at"));
        let comments = self.comments_of(row)?;
        out.insert("views".into(), if comments.is_null() { Value::Null } else { json!(self.views_of(row.int("id"))?) });
        out.insert("comments".into(), comments);
        out.insert("repost".into(), self.repost_of(row)?);
        Ok(Value::Object(out))
    }

    pub fn message_row(&self, id: i64) -> R<Option<Row>> {
        self.db.get("SELECT * FROM messages WHERE id = ?", p![id])
    }

    /// Сообщение вместе с каналом, если пользователь имеет к нему доступ.
    pub fn require_message(&self, user_id: i64, message_id: &Value) -> R<(Row, Row)> {
        let message = match as_id(message_id) {
            Some(id) => self.message_row(id)?,
            None => None,
        };
        let channel = match &message {
            Some(m) => self.channel_row(m.int("channel_id"))?,
            None => None,
        };
        match (message, channel) {
            (Some(m), Some(c)) if self.can_access(&c, user_id)? => Ok((m, c)),
            _ => Err(ApiError::new(404, "Сообщение не найдено")),
        }
    }

    /// Событие всем, кто видит канал; except — кроме этого пользователя.
    pub fn to_channel(&self, channel: &Row, payload: &Value, except: Option<i64>) -> R<()> {
        for user_id in self.member_ids(channel.int("id"))? {
            if Some(user_id) != except {
                self.hub.send_user(user_id, payload);
            }
        }
        Ok(())
    }

    /// Удалённая у себя личка возвращается, когда в ней снова пишут или звонят.
    pub fn revive(&self, channel: &Row) -> R<()> {
        if channel.str("kind") != "dm" {
            return Ok(());
        }
        for user_id in self.member_ids(channel.int("id"))? {
            if !self.is_hidden(channel.int("id"), user_id)? {
                continue;
            }
            self.db.run("UPDATE chat_prefs SET hidden = 0 WHERE user_id = ? AND channel_id = ?", p![user_id, channel.int("id")])?;
            self.hub.send_user(user_id, &json!({"t": "channel", "channel": self.public_channel(channel, user_id)?}));
        }
        Ok(())
    }
}

//! Чаты, группы, каналы, личные настройки, профиль и ключ шифрования.
use crate::app::Ctx;
use crate::db::Row;
use crate::hub::Conn;
use crate::p;
use crate::util::*;
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};
use std::sync::Arc;

const MAX_OWN_CHATS: i64 = 20;
const MAX_CHATS: i64 = 500;
static INVITE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[0-9a-f]{16}$").unwrap());
static E2E_KEY: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[A-Za-z0-9_-]{43}$").unwrap());
static SECRET: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[0-9A-Z]{28}$").unwrap());
static COLOR: Lazy<Regex> = Lazy::new(|| Regex::new(r"^#[0-9a-fA-F]{6}$").unwrap());

impl Ctx {
    /// Событие channel: lastReadId и unread у каждого получателя свои.
    pub fn announce(&self, row: &Row, user_ids: &[i64]) -> R<()> {
        for user_id in user_ids {
            self.hub.send_user(*user_id, &json!({"t": "channel", "channel": self.public_channel(row, *user_id)?}));
        }
        Ok(())
    }

    fn is_host(&self, user_id: i64) -> R<bool> {
        Ok(self.user_row(user_id)?.flag("is_owner"))
    }

    /// Группа или канал: найти и вступить может любой.
    fn require_chat(&self, channel_id: &Value) -> R<Row> {
        let row = match as_id(channel_id) {
            Some(id) => self.channel_row(id)?,
            None => None,
        };
        row.filter(|r| !r.is_null("type")).ok_or_else(|| ApiError::new(404, "Группа или канал не найдены"))
    }

    fn add_member(&self, channel_id: i64, user_id: i64) -> R<()> {
        self.db.run("INSERT OR IGNORE INTO channel_members (channel_id, user_id) VALUES (?, ?)", p![channel_id, user_id])?;
        Ok(())
    }

    fn enter(&self, row: &Row, user_id: i64) -> R<Value> {
        if let Some(owner) = row.opt_int("page_of") {
            self.notice(owner, "follow", user_id, None, None)?;
        }
        self.add_member(row.int("id"), user_id)?;
        self.announce(row, &self.member_ids(row.int("id"))?)?;
        Ok(json!({"channel": self.public_channel(row, user_id)?, "voice": self.voice_snapshot(user_id)?}))
    }

    pub fn blocks_of(&self, user_id: i64) -> R<Vec<i64>> {
        self.blocked_by(user_id)
    }
}

pub fn handle(ctx: &Arc<Ctx>, conn: &Arc<Conn>, t: &str, req: &Value) -> Option<R<Value>> {
    let uid = conn.user_id;
    Some(match t {
        "create_chat" => (|| {
            let kind = get(req, "type").as_str();
            check(matches!(kind, Some("group") | Some("channel")), "Выберите, что создать: группу или канал")?;
            let title = clean_name(get(req, "name"), 48, "Название: от 1 до 48 символов")?;
            let own = ctx
                .db
                .get("SELECT COUNT(*) AS n FROM channels WHERE type IS NOT NULL AND page_of IS NULL AND created_by = ?", p![uid])?
                .map_or(0, |r| r.int("n"));
            check(own < MAX_OWN_CHATS, &format!("Можно создать не больше {MAX_OWN_CHATS} групп и каналов"))?;
            let all = ctx.db.get("SELECT COUNT(*) AS n FROM channels WHERE type IS NOT NULL", p![])?.map_or(0, |r| r.int("n"));
            check(all < MAX_CHATS, "На сервере слишком много групп и каналов")?;
            let closed = get(req, "private") == &json!(true);
            let id = ctx.db.tx(|| {
                let (_, id) = ctx.db.run(
                    "INSERT INTO channels (name, kind, type, created_by, created_at, private) VALUES (?, 'text', ?, ?, ?, ?)",
                    p![title, kind.unwrap(), uid, now_ms(), closed],
                )?;
                ctx.add_member(id, uid)?;
                Ok(id)
            })?;
            let row = ctx.channel_row(id)?.ok_or_else(|| ApiError::new(500, "Внутренняя ошибка сервера"))?;
            ctx.announce(&row, &[uid])?;
            Ok(json!({"channel": ctx.public_channel(&row, uid)?}))
        })(),

        "find_chats" => (|| {
            let rows = ctx.db.all(
                "SELECT c.id, IFNULL((SELECT display_name FROM users u WHERE u.id = c.page_of), c.name) AS name, c.page_of, c.type, c.created_by, COUNT(m.user_id) AS count, MAX(m.user_id = ?) AS joined
                 FROM channels c JOIN channel_members m ON m.channel_id = c.id
                 WHERE c.type IS NOT NULL GROUP BY c.id HAVING c.private = 0 OR joined = 1 ORDER BY count DESC, c.id",
                p![uid],
            )?;
            let chats: Vec<Value> = rows
                .iter()
                .map(|r| json!({"id": r.int("id"), "name": r.str("name"), "kind": r.val("type"), "ownerId": r.val("created_by"), "pageOf": r.val("page_of"),
                                "count": r.int("count"), "joined": r.int("joined") == 1}))
                .collect();
            Ok(json!({"chats": chats}))
        })(),

        "join_chat" => (|| {
            let row = ctx.require_chat(get(req, "channelId"))?;
            // закрытый чат для посторонних неотличим от несуществующего
            check_s(!row.flag("private") || ctx.is_member(row.int("id"), uid)?, "Группа или канал не найдены", 404)?;
            ctx.enter(&row, uid)
        })(),

        "join_invite" => (|| {
            let code = get(req, "code").as_str().filter(|c| INVITE.is_match(c));
            let row = match code {
                Some(c) => ctx.db.get("SELECT * FROM channels WHERE invite_code = ?", p![c])?,
                None => None,
            };
            let row = row.filter(|r| !r.is_null("type")).ok_or_else(|| ApiError::new(404, "Приглашение недействительно"))?;
            ctx.enter(&row, uid)
        })(),

        "chat_invite" => (|| {
            let row = ctx.require_chat(get(req, "channelId"))?;
            check_s(ctx.can_manage(&row, uid)?, "Приглашать по ссылке могут только администраторы", 403)?;
            let mut code = row.opt_str("invite_code").map(String::from);
            if code.is_none() || get(req, "reset") == &json!(true) {
                let c = random_hex(8);
                ctx.db.run("UPDATE channels SET invite_code = ? WHERE id = ?", p![&c, row.int("id")])?;
                code = Some(c);
            }
            Ok(json!({"code": code}))
        })(),

        "set_private" => (|| {
            let row = ctx.require_chat(get(req, "channelId"))?;
            check_s(row.opt_int("created_by") == Some(uid) || ctx.is_host(uid)?, "Это может только создатель", 403)?;
            check(row.is_null("page_of"), "Страница человека открыта для всех")?;
            ctx.db.run("UPDATE channels SET private = ? WHERE id = ?", p![get(req, "value") == &json!(true), row.int("id")])?;
            let fresh = ctx.channel_row(row.int("id"))?.unwrap_or(row);
            ctx.announce(&fresh, &ctx.member_ids(fresh.int("id"))?)?;
            Ok(empty())
        })(),

        // Канал попадает в ленту, только когда этого захотел его создатель.
        "set_feed" => (|| {
            let row = ctx.require_chat(get(req, "channelId"))?;
            check_s(row.opt_int("created_by") == Some(uid), "Это может только создатель", 403)?;
            check(row.str("type") == "channel" && row.is_null("page_of"), "В ленту можно добавить только канал")?;
            let on = get(req, "value") == &json!(true);
            check(!on || !row.flag("private"), "Сначала сделайте канал открытым")?;
            ctx.db.run("UPDATE channels SET in_feed = ? WHERE id = ?", p![on, row.int("id")])?;
            let fresh = ctx.channel_row(row.int("id"))?.unwrap_or(row);
            ctx.announce(&fresh, &ctx.member_ids(fresh.int("id"))?)?;
            Ok(empty())
        })(),

        "set_chat_admin" => (|| {
            let row = ctx.require_chat(get(req, "channelId"))?;
            check_s(
                row.opt_int("created_by") == Some(uid) || ctx.is_host(uid)?,
                "Назначать администраторов может только создатель",
                403,
            )?;
            let target = as_id(get(req, "userId"));
            check_s(target.map_or(false, |u| ctx.is_member(row.int("id"), u).unwrap_or(false)), "Этого человека нет в чате", 404)?;
            ctx.db.run(
                "UPDATE channel_members SET admin = ? WHERE channel_id = ? AND user_id = ?",
                p![get(req, "value") == &json!(true), row.int("id"), target.unwrap()],
            )?;
            ctx.announce(&row, &ctx.member_ids(row.int("id"))?)?;
            Ok(empty())
        })(),

        "leave_chat" => (|| {
            let row = ctx.require_chat(get(req, "channelId"))?;
            check_s(ctx.is_member(row.int("id"), uid)?, "Группа или канал не найдены", 404)?;
            check(row.opt_int("created_by") != Some(uid), "Создатель не может выйти, но может удалить для всех")?;
            ctx.voice_expel(uid, &[row.int("id")])?;
            ctx.db.run("DELETE FROM channel_members WHERE channel_id = ? AND user_id = ?", p![row.int("id"), uid])?;
            ctx.hub.send_user(uid, &json!({"t": "channel_deleted", "channelId": row.int("id")}));
            ctx.announce(&row, &ctx.member_ids(row.int("id"))?)?;
            Ok(empty())
        })(),

        "delete_channel" => (|| {
            let row = match as_id(get(req, "channelId")) {
                Some(id) => ctx.channel_row(id)?,
                None => None,
            };
            let row = match row {
                Some(r) if !r.is_null("type") || ctx.can_access(&r, uid)? => r,
                _ => return Err(ApiError::new(404, "Группа или канал не найдены")),
            };
            check_s(row.str("kind") != "dm", "Личный чат удалить нельзя", 403)?;
            check_s(row.opt_int("created_by") == Some(uid) || ctx.is_host(uid)?, "Удалить может только создатель", 403)?;
            let id = row.int("id");
            let members = ctx.member_ids(id)?;
            let file_ids: Vec<Option<String>> = ctx
                .db
                .all("SELECT file_id FROM messages WHERE channel_id = ? AND file_id IS NOT NULL", p![id])?
                .iter()
                .map(|m| m.opt_str("file_id").map(String::from))
                .collect();
            ctx.voice_drop(id)?;
            ctx.db.run("DELETE FROM channels WHERE id = ?", p![id])?; // сообщения, участники и отметки уходят каскадом
            ctx.remove_unused(&file_ids)?;
            for m in members {
                ctx.hub.send_user(m, &json!({"t": "channel_deleted", "channelId": id}));
            }
            Ok(empty())
        })(),

        "open_dm" => (|| {
            let other = as_id(get(req, "userId"));
            let other = match other {
                Some(o) if ctx.user_row_opt(o)?.is_some() => o,
                _ => return Err(ApiError::new(404, "Пользователь не найден")),
            };
            let mut members = vec![uid, other];
            members.sort();
            members.dedup();
            let key = format!("{}:{}", members[0], members[members.len() - 1]);
            let mut row = ctx.db.get("SELECT * FROM channels WHERE dm_key = ?", p![&key])?;
            if row.is_none() {
                ctx.db.tx(|| {
                    let (_, id) = ctx.db.run(
                        "INSERT INTO channels (name, kind, created_by, dm_key, created_at) VALUES ('', 'dm', ?, ?, ?)",
                        p![uid, &key, now_ms()],
                    )?;
                    for m in &members {
                        ctx.db.run("INSERT INTO channel_members (channel_id, user_id) VALUES (?, ?)", p![id, *m])?;
                    }
                    Ok(())
                })?;
                row = ctx.db.get("SELECT * FROM channels WHERE dm_key = ?", p![&key])?;
            }
            let row = row.ok_or_else(|| ApiError::new(500, "Внутренняя ошибка сервера"))?;
            ctx.db.run("UPDATE chat_prefs SET hidden = 0 WHERE user_id = ? AND channel_id = ?", p![uid, row.int("id")])?;
            // Заблокированный не должен подсовывать пустой чат, а удаливший переписку — получать её обратно без сообщений.
            let mut targets = Vec::new();
            for id in &members {
                if *id == uid || (!ctx.has_blocked(*id, uid)? && !ctx.is_hidden(row.int("id"), *id)?) {
                    targets.push(*id);
                }
            }
            ctx.announce(&row, &targets)?;
            Ok(json!({"channel": ctx.public_channel(&row, uid)?}))
        })(),

        // Убрать личку из своего списка вместе со своей копией переписки. У собеседника всё остаётся.
        "clear_dm" => (|| {
            let row = ctx.require_channel(uid, get(req, "channelId"))?;
            check_s(
                row.str("kind") == "dm" && ctx.member_ids(row.int("id"))?.len() == 2,
                "Удалить у себя можно только личный чат",
                403,
            )?;
            let id = row.int("id");
            let last = ctx
                .db
                .get("SELECT IFNULL(MAX(id), 0) AS id FROM messages WHERE channel_id = ?", p![id])?
                .map_or(0, |r| r.int("id"));
            ctx.voice_expel(uid, &[id])?;
            ctx.db.tx(|| {
                ctx.db.run(
                    "INSERT INTO chat_prefs (user_id, channel_id, hidden, cleared_id) VALUES (?, ?, 1, ?)
                     ON CONFLICT (user_id, channel_id) DO UPDATE SET hidden = 1, cleared_id = excluded.cleared_id, pinned = 0",
                    p![uid, id, last],
                )?;
                ctx.db.run(
                    "INSERT INTO reads (user_id, channel_id, message_id) SELECT ?, ?, ? WHERE ? > 0
                     ON CONFLICT (user_id, channel_id) DO UPDATE SET message_id = MAX(message_id, excluded.message_id)",
                    p![uid, id, last, last],
                )?;
                ctx.db.run("DELETE FROM scheduled WHERE user_id = ? AND channel_id = ?", p![uid, id])?;
                Ok(())
            })?;
            ctx.hub.send_user(uid, &json!({"t": "channel_deleted", "channelId": id}));
            Ok(empty())
        })(),

        "set_block" => (|| {
            let other = as_id(get(req, "userId"));
            let other = match other {
                Some(o) if o != uid && ctx.user_row_opt(o)?.is_some() => o,
                _ => return Err(ApiError::new(404, "Пользователь не найден")),
            };
            if get(req, "value") == &json!(true) {
                ctx.db.run("INSERT OR IGNORE INTO blocks (user_id, blocked_id) VALUES (?, ?)", p![uid, other])?;
                let (a, b) = if uid < other { (uid, other) } else { (other, uid) };
                if let Some(dm) = ctx.db.get("SELECT id FROM channels WHERE dm_key = ?", p![format!("{a}:{b}")])? {
                    ctx.voice_close(dm.int("id"))?;
                }
            } else {
                ctx.db.run("DELETE FROM blocks WHERE user_id = ? AND blocked_id = ?", p![uid, other])?;
            }
            ctx.hub.send_user(uid, &json!({"t": "blocks", "users": ctx.blocked_by(uid)?}));
            Ok(empty())
        })(),

        "pin" => (|| {
            let row = ctx.require_channel(uid, get(req, "channelId"))?;
            ctx.check_open(&row, uid)?;
            check_s(row.str("kind") == "dm" || ctx.can_manage(&row, uid)?, "Закреплять могут только администраторы", 403)?;
            let mut pinned = None;
            let message_id = get(req, "messageId");
            if !message_id.is_null() {
                let message = match as_id(message_id) {
                    Some(id) => ctx.message_row(id)?,
                    None => None,
                };
                let message = message
                    .filter(|m| m.int("channel_id") == row.int("id"))
                    .ok_or_else(|| ApiError::new(404, "Сообщение не найдено"))?;
                pinned = Some(message.int("id"));
            }
            ctx.db.run("UPDATE channels SET pinned_id = ? WHERE id = ?", p![pinned, row.int("id")])?;
            let fresh = ctx.channel_row(row.int("id"))?.unwrap_or(row);
            ctx.announce(&fresh, &ctx.member_ids(fresh.int("id"))?)?;
            Ok(empty())
        })(),

        // Отключение уведомлений, закреп чата и своя папка — личные настройки, другим их не видно.
        "set_prefs" => (|| {
            let row = ctx.require_channel(uid, get(req, "channelId"))?;
            let now = ctx.db.get("SELECT * FROM chat_prefs WHERE user_id = ? AND channel_id = ?", p![uid, row.int("id")])?;
            let old = |k: &str| now.as_ref().map_or(0, |r| r.int(k));
            let name = match req.get("folder") {
                None => now.as_ref().map_or(String::new(), |r| r.str("folder").to_string()),
                Some(Value::String(s)) if s.is_empty() => String::new(),
                Some(v) => clean_name(v, 20, "Название папки: до 20 символов")?,
            };
            let flag = |k: &str| match req.get(k) {
                None => old(k),
                Some(v) => (v == &json!(true)) as i64,
            };
            let (muted, pinned) = (flag("muted"), flag("pinned"));
            ctx.db.run(
                "INSERT INTO chat_prefs (user_id, channel_id, muted, pinned, folder) VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT (user_id, channel_id) DO UPDATE SET muted = excluded.muted, pinned = excluded.pinned, folder = excluded.folder",
                p![uid, row.int("id"), muted, pinned, &name],
            )?;
            ctx.hub.send_user(
                uid,
                &json!({"t": "prefs", "channelId": row.int("id"), "muted": muted == 1, "pinned": pinned == 1, "folder": name}),
            );
            Ok(empty())
        })(),

        // Открытый ключ для сквозного шифрования. Сменить его можно только осознанно: старую переписку новый не откроет.
        "e2e_publish" => (|| {
            let key = get(req, "key").as_str().filter(|k| E2E_KEY.is_match(k));
            check(key.is_some(), "Неверный ключ шифрования")?;
            let key = key.unwrap();
            let me = ctx.user_row(uid)?;
            let current = me.opt_str("e2e_key");
            if current == Some(key) {
                return Ok(empty());
            }
            check_s(current.is_none() || get(req, "replace") == &json!(true), "Ключ уже есть: введите код восстановления", 409)?;
            ctx.db.run("UPDATE users SET e2e_key = ? WHERE id = ?", p![key, uid])?;
            ctx.hub.broadcast(&json!({"t": "user", "user": ctx.public_user(&ctx.user_row(uid)?)}));
            Ok(empty())
        })(),

        // Секрет ключа шифрования: человек получает его сам при входе с любого устройства.
        "e2e_escrow_get" => ctx.escrow_get(uid).map(|s| json!({"secret": s})),

        "e2e_escrow_put" => (|| {
            let secret = get(req, "secret").as_str().filter(|s| SECRET.is_match(s));
            check(secret.is_some(), "Неверный секрет ключа")?;
            let stored = ctx.escrow_put(uid, secret.unwrap(), get(req, "replace") == &json!(true))?;
            Ok(json!({"stored": stored}))
        })(),

        "set_profile" => (|| {
            let status = req.get("status");
            check(
                status.map_or(true, |s| s.as_str().map_or(false, |s| ulen(s) <= 200)),
                "Статус: до 70 символов",
            )?;
            let about = match status.and_then(Value::as_str) {
                None => None,
                Some(s) if collapse(s).is_empty() => Some(String::new()),
                Some(s) => Some(clean_name_str(s, 70, "Статус: до 70 символов")?),
            };
            let user = ctx.user_row(uid)?;
            let handle = match req.get("username") {
                None => user.str("username").to_string(),
                Some(v) => check_username(v)?,
            };
            let taken = ctx.db.get(
                "SELECT 1 AS x FROM users WHERE username_lower = ? AND id != ?",
                p![handle.to_lowercase(), user.int("id")],
            )?;
            check(taken.is_none(), "Этот юзернейм уже занят")?;
            let name = match req.get("displayName") {
                None => user.str("display_name").to_string(),
                Some(v) => clean_name(v, 32, "Имя: от 1 до 32 символов")?,
            };
            let mut avatar = user.opt_str("avatar_file_id").map(String::from);
            if let Some(v) = req.get("avatarFileId") {
                if !v.is_null() && v.as_str() != avatar.as_deref() {
                    ctx.require_avatar(uid, v)?;
                }
                avatar = v.as_str().map(String::from);
            }
            let color = req.get("color");
            check(color.map_or(true, |c| c.is_null() || c.as_str().map_or(false, |c| COLOR.is_match(c))), "Неверный цвет")?;
            let color = color.and_then(Value::as_str).unwrap_or(user.str("color")).to_string();
            ctx.db.run(
                "UPDATE users SET display_name = ?, avatar_file_id = ?, color = ?, username = ?, username_lower = ?, status = ? WHERE id = ?",
                p![
                    name,
                    avatar.clone(),
                    color,
                    &handle,
                    handle.to_lowercase(),
                    about.unwrap_or_else(|| user.str("status").to_string()),
                    user.int("id")
                ],
            )?;
            if user.opt_str("avatar_file_id") != avatar.as_deref() {
                ctx.remove_unused(&[user.opt_str("avatar_file_id").map(String::from)])?;
            }
            let result = ctx.public_user(&ctx.user_row(user.int("id"))?);
            ctx.hub.broadcast(&json!({"t": "user", "user": result}));
            Ok(json!({"user": result}))
        })(),

        _ => return None,
    })
}

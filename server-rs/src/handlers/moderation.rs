//! Блокировка пользователей командой сервера: сервер открыт всему интернету.
use crate::app::Ctx;
use crate::db::{Db, Row};
use crate::hub::Conn;
use crate::p;
use crate::util::*;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

/// Стирает аккаунт насовсем, вместе с его ботами: имя и почта освобождаются, его сообщения и личные чаты пропадают.
/// Группы, которые он создал, переходят к другому участнику, пустые удаляются. Отменить это нельзя.
pub fn erase_user(db: &Db, files_dir: &Path, user_id: i64) -> R<()> {
    let user = db.get("SELECT * FROM users WHERE id = ?", p![user_id])?.ok_or_else(|| ApiError::new(404, "Пользователь не найден"))?;
    check_s(!user.flag("is_owner"), "Владельца удалить нельзя: сначала передайте права другому", 403)?;
    let heir = db
        .get("SELECT id FROM users WHERE is_owner = 1", p![])?
        .ok_or_else(|| ApiError::new(400, "У сервера нет владельца"))?
        .int("id");
    let mut files: Vec<String> = vec![];
    db.tx(|| {
        let mut ids: Vec<i64> = db.all("SELECT id FROM users WHERE bot_owner = ?", p![user_id])?.iter().map(|r| r.int("id")).collect();
        ids.push(user_id);
        for id in ids {
            // чаты, которые исчезают целиком: личные и те, где кроме него никого нет
            let doomed = "SELECT c.id FROM channels c WHERE
                (c.kind = 'dm' AND c.id IN (SELECT channel_id FROM channel_members WHERE user_id = ?1))
                OR c.page_of = ?1
                OR (c.created_by = ?1 AND NOT EXISTS (SELECT 1 FROM channel_members m WHERE m.channel_id = c.id AND m.user_id != ?1))";
            let found = db.all(
                &format!(
                    "SELECT file_id AS f FROM messages WHERE file_id IS NOT NULL AND (user_id = ?1 OR channel_id IN ({doomed}))
                     UNION SELECT id FROM files WHERE user_id = ?1"
                ),
                p![id],
            )?;
            files.extend(found.iter().map(|r| r.str("f").to_string()));
            db.run(&format!("DELETE FROM channels WHERE id IN ({doomed})"), p![id])?;
            db.run("DELETE FROM messages WHERE user_id = ?", p![id])?;
            db.run(
                "UPDATE channels SET created_by = (SELECT user_id FROM channel_members m WHERE m.channel_id = channels.id AND m.user_id != ?1
                 ORDER BY m.admin DESC, m.user_id LIMIT 1) WHERE created_by = ?1",
                p![id],
            )?;
            db.run("DELETE FROM reports WHERE reporter_id = ?1 OR target_id = ?1", p![id])?;
            db.run("DELETE FROM support_messages WHERE user_id = ?", p![id])?;
            db.run("UPDATE support_messages SET from_id = ? WHERE from_id = ?", p![heir, id])?;
            db.run("DELETE FROM support_tickets WHERE user_id = ?", p![id])?;
            db.run("DELETE FROM settings WHERE name = ?", p![format!("operator:{id}")])?;
            db.run("DELETE FROM e2e_escrow WHERE user_id = ?", p![id])?;
            db.run("DELETE FROM gifts_owned WHERE owner_id = ?", p![id])?;
            db.run("UPDATE gifts_owned SET from_id = NULL WHERE from_id = ?", p![id])?;
            db.run("DELETE FROM orders WHERE user_id = ? OR to_user_id = ?", p![id, id])?;
            db.run("DELETE FROM banned_ips WHERE user_id = ?", p![id])?;
            db.run("UPDATE servers SET owner_id = ? WHERE owner_id = ?", p![heir, id])?;
            db.run("UPDATE files SET user_id = ? WHERE user_id = ?", p![heir, id])?;
            db.run("DELETE FROM users WHERE id = ?", p![id])?;
        }
        db.run("UPDATE channels SET pinned_id = NULL WHERE pinned_id IS NOT NULL AND pinned_id NOT IN (SELECT id FROM messages)", p![])?;
        Ok(())
    })?;
    // файлы, на которые больше никто не ссылается
    for id in files {
        let used = db.get(
            "SELECT 1 AS x FROM messages WHERE file_id = ?1
             UNION ALL SELECT 1 FROM users WHERE avatar_file_id = ?1
             UNION ALL SELECT 1 FROM scheduled WHERE json_extract(data, '$.fileId') = ?1 LIMIT 1",
            p![&id],
        )?;
        if used.is_none() && db.run("DELETE FROM files WHERE id = ?", p![&id])?.0 > 0 {
            let _ = std::fs::remove_file(files_dir.join(&id));
        }
    }
    Ok(())
}

impl Ctx {
    /// Стирает аккаунт со всем, что в нём было, и отключает его устройства.
    pub fn erase_account(self: &Arc<Self>, id: i64) -> R<()> {
        erase_user(&self.db, &self.files_dir, id)?;
        // остальные переподключаются и получают список без удалённого; пауза, чтобы ответ успел уйти
        let ctx = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(700)).await;
            for gone in ctx.hub.conns_of(id) {
                gone.close(4001, "deleted");
            }
            ctx.hub.close_all(1012, "reload");
        });
        Ok(())
    }

    /// Администратора может тронуть только владелец, владельца — никто.
    fn ban_allowed(&self, staff: &Row, user: &Row) -> R<()> {
        check_s(Ctx::is_staff(staff), "Это может только команда сервера", 403)?;
        check_s(!user.flag("is_owner"), "Владельца заблокировать нельзя", 403)?;
        check_s(!user.flag("is_admin") || staff.flag("is_owner"), "Администратора может заблокировать только владелец", 403)
    }

    fn ban_target(&self, staff_id: i64, user_id: &Value) -> R<(Row, Row)> {
        let staff = self.user_row(staff_id)?;
        check_s(Ctx::is_staff(&staff), "Это может только команда сервера", 403)?;
        let user = match as_id(user_id) {
            Some(id) => self.user_row_opt(id)?,
            None => None,
        };
        let user = user.ok_or_else(|| ApiError::new(404, "Пользователь не найден"))?;
        self.ban_allowed(&staff, &user)?;
        Ok((staff, user))
    }

    pub fn announce_user(&self, user_id: i64) -> R<()> {
        self.hub.broadcast(&json!({"t": "user", "user": self.public_user(&self.user_row(user_id)?)}));
        Ok(())
    }

    fn remove_messages(&self, user_id: i64) -> R<()> {
        let rows = self.db.all("SELECT id, channel_id, file_id FROM messages WHERE user_id = ?", p![user_id])?;
        self.db.run("DELETE FROM messages WHERE user_id = ?", p![user_id])?;
        for comment in self.db.all("SELECT id FROM comments WHERE user_id = ?", p![user_id])? {
            self.drop_comment(comment.int("id"))?;
        }
        for row in &rows {
            if let Some(channel) = self.channel_row(row.int("channel_id"))? {
                let last = self.last_message(row.int("channel_id"), 0)?;
                self.to_channel(
                    &channel,
                    &json!({"t": "message_deleted", "channelId": row.int("channel_id"), "messageId": row.int("id"), "last": last}),
                    None,
                )?;
            }
        }
        let ids: Vec<Option<String>> = rows.iter().map(|r| r.opt_str("file_id").map(String::from)).collect();
        self.remove_unused(&ids)
    }

    /// forever — за запрещённое (наркотики и подобное): такой бан снимает только владелец.
    pub fn ban(&self, staff: &Row, user: &Row, purge: bool, forever: bool) -> R<()> {
        self.ban_allowed(staff, user)?;
        self.db.tx(|| {
            self.db.run(
                "UPDATE users SET banned = 1, banned_forever = MAX(banned_forever, ?) WHERE id = ?",
                p![forever, user.int("id")],
            )?;
            self.db.run("DELETE FROM sessions WHERE user_id = ?", p![user.int("id")])?;
            if let Some(ip) = user.opt_str("reg_ip") {
                self.db.run("INSERT OR REPLACE INTO banned_ips (ip, user_id) VALUES (?, ?)", p![ip, user.int("id")])?;
            }
            Ok(())
        })?;
        // 4001 отправляет клиента на экран входа, где он увидит, что заблокирован.
        for other in self.hub.conns_of(user.int("id")) {
            other.close(4001, "banned");
        }
        if purge {
            self.remove_messages(user.int("id"))?;
            self.drop_stories_of(user.int("id"))?;
        }
        self.announce_user(user.int("id"))?;
        // вместе с хозяином выключаются его боты
        for bot in self.db.all("SELECT id FROM users WHERE bot_owner = ? AND banned = 0", p![user.int("id")])? {
            self.db.run("UPDATE users SET banned = 1 WHERE id = ?", p![bot.int("id")])?;
            self.db.run("DELETE FROM sessions WHERE user_id = ?", p![bot.int("id")])?;
            for other in self.hub.conns_of(bot.int("id")) {
                other.close(4001, "banned");
            }
            self.announce_user(bot.int("id"))?;
        }
        Ok(())
    }
}

pub fn handle(ctx: &Arc<Ctx>, conn: &Arc<Conn>, t: &str, req: &Value) -> Option<R<Value>> {
    let uid = conn.user_id;
    Some(match t {
        "ban" => (|| {
            let (staff, user) = ctx.ban_target(uid, get(req, "userId"))?;
            ctx.ban(&staff, &user, get(req, "purge") == &json!(true), false)?;
            Ok(empty())
        })(),

        "delete_user" => (|| {
            check_s(ctx.user_row(uid)?.flag("is_owner"), "Удалять аккаунты может только владелец сервера", 403)?;
            let id = as_id(get(req, "userId")).ok_or_else(|| ApiError::new(404, "Пользователь не найден"))?;
            check(id != uid, "Себя удалить нельзя")?;
            ctx.erase_account(id)?;
            Ok(empty())
        })(),

        "unban" => (|| {
            let (_, user) = ctx.ban_target(uid, get(req, "userId"))?;
            let me = ctx.user_row(uid)?;
            check_s(!user.flag("banned_forever") || me.flag("is_owner"), "Вечный бан может снять только владелец", 403)?;
            ctx.db.run("UPDATE users SET banned = 0, banned_forever = 0 WHERE id = ?", p![user.int("id")])?;
            ctx.db.run("DELETE FROM banned_ips WHERE user_id = ?", p![user.int("id")])?;
            ctx.announce_user(user.int("id"))?;
            Ok(empty())
        })(),

        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(db: &Db, sql: &str) -> i64 {
        db.get(sql, p![]).unwrap().map_or(0, |r| r.int("n"))
    }

    #[test]
    fn erase_user_leaves_no_traces_and_keeps_shared_groups() {
        let dir = std::env::temp_dir().join(format!("lg-erase-{}", now_ms()));
        let db = crate::db::open(&dir).unwrap();
        let user = |name: &str, owner: bool, bot_of: Option<i64>| {
            db.run(
                "INSERT INTO users (username, username_lower, display_name, pass_salt, pass_hash, color, is_owner, bot_owner, created_at)
                 VALUES (?, ?, ?, x'', x'', '#fff', ?, ?, 0)",
                p![name, name, name, owner, bot_of],
            )
            .unwrap()
            .1
        };
        let owner = user("owner", true, None);
        let gone = user("gone", false, None);
        user("gonebot", false, Some(gone));
        let friend = user("friend", false, None);
        let channel = |kind: &str, ty: Option<&str>, by: i64, members: &[i64]| {
            let id = db
                .run("INSERT INTO channels (name, kind, type, created_by, created_at) VALUES ('c', ?, ?, ?, 0)", p![kind, ty, by])
                .unwrap()
                .1;
            for m in members {
                db.run("INSERT INTO channel_members (channel_id, user_id) VALUES (?, ?)", p![id, *m]).unwrap();
            }
            id
        };
        let dm = channel("dm", None, gone, &[gone, friend]);
        let shared = channel("text", Some("group"), gone, &[gone, friend]);
        channel("text", Some("group"), gone, &[gone]);
        let say = |c: i64, u: i64| {
            db.run("INSERT INTO messages (channel_id, user_id, text, text_lower, created_at) VALUES (?, ?, 't', 't', 0)", p![c, u]).unwrap().1
        };
        say(dm, friend);
        let pinned = say(shared, gone);
        say(shared, friend);
        db.run("UPDATE channels SET pinned_id = ? WHERE id = ?", p![pinned, shared]).unwrap();
        db.run("INSERT INTO support_tickets (user_id, status) VALUES (?, 'open')", p![gone]).unwrap();
        db.run("INSERT INTO support_messages (user_id, from_id, text, created_at) VALUES (?, ?, 'h', 0)", p![gone, gone]).unwrap();
        db.run("INSERT INTO reports (reporter_id, target_id, text, reason, comment, created_at) VALUES (?, ?, '', 'r', '', 0)", p![friend, gone]).unwrap();

        assert!(erase_user(&db, &dir, owner).is_err(), "владельца удалить нельзя");
        erase_user(&db, &dir, gone).unwrap();

        assert_eq!(number(&db, "SELECT COUNT(*) AS n FROM users"), 2);
        assert_eq!(number(&db, "SELECT COUNT(*) AS n FROM channels"), 1);
        assert_eq!(number(&db, "SELECT created_by AS n FROM channels"), friend);
        assert_eq!(number(&db, "SELECT COUNT(*) AS n FROM channels WHERE pinned_id IS NOT NULL"), 0);
        assert_eq!(number(&db, "SELECT COUNT(*) AS n FROM messages"), 1);
        assert_eq!(number(&db, "SELECT COUNT(*) AS n FROM reports"), 0);
        assert_eq!(number(&db, "SELECT COUNT(*) AS n FROM support_messages"), 0);
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }
}

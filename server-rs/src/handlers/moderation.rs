//! Блокировка пользователей командой сервера: сервер открыт всему интернету.
use crate::app::Ctx;
use crate::db::Row;
use crate::hub::Conn;
use crate::p;
use crate::util::*;
use serde_json::{json, Value};
use std::sync::Arc;

impl Ctx {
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

    fn announce_user(&self, user_id: i64) -> R<()> {
        self.hub.broadcast(&json!({"t": "user", "user": self.public_user(&self.user_row(user_id)?)}));
        Ok(())
    }

    fn remove_messages(&self, user_id: i64) -> R<()> {
        let rows = self.db.all("SELECT id, channel_id, file_id FROM messages WHERE user_id = ?", p![user_id])?;
        self.db.run("DELETE FROM messages WHERE user_id = ?", p![user_id])?;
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

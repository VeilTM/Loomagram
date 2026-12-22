//! Раздел «Уведомления»: кому понравился пост, кто ответил и подписался. И награда за приглашённого друга.
use crate::app::Ctx;
use crate::db::Row;
use crate::hub::Conn;
use crate::p;
use crate::util::*;
use serde_json::{json, Value};
use std::sync::Arc;

const PAGE: i64 = 40;
const REWARD: &str = "iskra";
const MAX_REWARDS: i64 = 10;
/// Награда — только за живого человека: сутки с нами и несколько сообщений.
const REWARD_AFTER: i64 = 24 * 60 * 60 * 1000;
const REWARD_MESSAGES: i64 = 5;

const COLUMNS: &str = "SELECT n.*, m.channel_id, IFNULL(k.text, m.text) AS about, n.id <= (SELECT notices_seen FROM users WHERE id = n.user_id) AS seen
    FROM notices n LEFT JOIN messages m ON m.id = n.message_id LEFT JOIN comments k ON k.id = n.comment_id";

fn public_notice(row: &Row) -> Value {
    json!({
        "id": row.int("id"), "kind": row.str("kind"), "userId": row.int("actor_id"), "messageId": row.val("message_id"), "channelId": row.val("channel_id"),
        "commentId": row.val("comment_id"), "text": clip(row.opt_str("about").unwrap_or(""), 140), "createdAt": row.int("created_at"), "seen": row.flag("seen"),
    })
}

fn headline(kind: &str) -> &'static str {
    match kind {
        "like" => "оценил(а) ваш пост",
        "comment" => "комментирует ваш пост",
        "reply" => "отвечает на ваш комментарий",
        "comment_like" => "оценил(а) ваш комментарий",
        "repost" => "делится вашим постом",
        "follow" => "теперь читает вашу страницу",
        "gift" => "дарит вам подарок",
        _ => "теперь с нами. Вам обоим подарок",
    }
}

impl Ctx {
    pub fn unread_notices(&self, user_id: i64) -> R<i64> {
        let row = self.db.get("SELECT COUNT(*) AS n FROM notices WHERE user_id = ?1 AND id > (SELECT notices_seen FROM users WHERE id = ?1)", p![user_id])?;
        Ok(row.map_or(0, |r| r.int("n")))
    }

    /// Повтор того же события от того же человека второй раз не приходит.
    pub fn notice(&self, user_id: i64, kind: &str, actor: i64, message: Option<i64>, comment: Option<i64>) -> R<()> {
        if user_id == actor || self.has_blocked(user_id, actor)? {
            return Ok(());
        }
        let (added, id) = self.db.run(
            "INSERT OR IGNORE INTO notices (user_id, kind, actor_id, message_id, comment_id, created_at) VALUES (?, ?, ?, ?, ?, ?)",
            p![user_id, kind, actor, message, comment, now_ms()],
        )?;
        if added == 0 {
            return Ok(());
        }
        let row = self.db.get(&format!("{COLUMNS} WHERE n.id = ?"), p![id])?.ok_or_else(|| ApiError::new(500, "Внутренняя ошибка сервера"))?;
        let notice = public_notice(&row);
        let about = notice["text"].as_str().unwrap_or("").to_string();
        self.hub.send_user(user_id, &json!({"t": "notice", "notice": notice, "unread": self.unread_notices(user_id)?}));
        let title = format!("{} {}", self.user_row(actor)?.str("display_name"), headline(kind));
        let url = message.map_or_else(|| format!("/?user={actor}"), |m| format!("/?post={m}"));
        self.push_user(user_id, &title, &about, &format!("notice-{kind}-{}", message.unwrap_or(actor)), &url);
        Ok(())
    }

    /// Снял сердце — уведомление о нём уходит.
    pub fn unnotice(&self, kind: &str, actor: i64, message: Option<i64>, comment: Option<i64>) -> R<()> {
        self.db.run("DELETE FROM notices WHERE kind = ? AND actor_id = ? AND message_id IS ? AND comment_id IS ?", p![kind, actor, message, comment])?;
        Ok(())
    }

    /// Кто привёл нового человека. Сам себя со второго адреса почты не пригласишь: с того же IP награды нет.
    pub fn remember_inviter(&self, user_id: i64, ip: &str, inviter: &Value) -> R<()> {
        let Some(name) = inviter.as_str().filter(|n| ulen(n) <= 64) else { return Ok(()) };
        let Some(host) = self.db.get("SELECT id, reg_ip FROM users WHERE username_lower = ? AND banned = 0 AND bot_owner IS NULL", p![name.trim_start_matches('@').to_lowercase()])? else {
            return Ok(());
        };
        if host.int("id") != user_id && host.opt_str("reg_ip") != Some(ip) {
            self.db.run("INSERT OR IGNORE INTO referrals (user_id, inviter_id, created_at) VALUES (?, ?, ?)", p![user_id, host.int("id"), now_ms()])?;
        }
        Ok(())
    }

    /// Зовётся после каждого сообщения: пора ли наградить того, кто привёл автора.
    pub fn reward_inviter(&self, user_id: i64) -> R<()> {
        let Some(row) = self.db.get("SELECT * FROM referrals WHERE user_id = ? AND rewarded_at IS NULL AND created_at < ?", p![user_id, now_ms() - REWARD_AFTER])? else {
            return Ok(());
        };
        let inviter = row.int("inviter_id");
        let count = |sql: &str, id: i64| -> R<i64> { Ok(self.db.get(sql, p![id])?.map_or(0, |r| r.int("n"))) };
        if count("SELECT COUNT(*) AS n FROM messages WHERE user_id = ?", user_id)? < REWARD_MESSAGES
            || count("SELECT COUNT(*) AS n FROM referrals WHERE inviter_id = ? AND rewarded_at IS NOT NULL", inviter)? >= MAX_REWARDS
        {
            return Ok(());
        }
        let given = self.db.tx(|| {
            crate::shop::grant_row(&self.db, user_id, Some(inviter), "gift", REWARD)?;
            crate::shop::grant_row(&self.db, inviter, Some(user_id), "gift", REWARD)?;
            self.db.run("UPDATE referrals SET rewarded_at = ? WHERE user_id = ?", p![now_ms(), user_id])?;
            Ok(())
        });
        if given.is_err() {
            return Ok(()); // подарки закончились: сообщение человека из-за этого пропасть не должно
        }
        self.notice(inviter, "referral", user_id, None, None)?;
        self.notice(user_id, "referral", inviter, None, None)
    }
}

pub fn handle(ctx: &Arc<Ctx>, conn: &Arc<Conn>, t: &str, req: &Value) -> Option<R<Value>> {
    let uid = conn.user_id;
    Some(match t {
        "notices" => (|| {
            let before = get(req, "before");
            check(before.is_null() || as_id(before).is_some(), "Неверный параметр before")?;
            let rows = ctx.db.all(&format!("{COLUMNS} WHERE n.user_id = ? AND n.id < ? ORDER BY n.id DESC LIMIT ?"), p![uid, as_id(before).unwrap_or(i64::MAX), PAGE + 1])?;
            let items: Vec<Value> = rows.iter().take(PAGE as usize).map(public_notice).collect();
            Ok(json!({"items": items, "hasMore": rows.len() as i64 > PAGE, "unread": ctx.unread_notices(uid)?}))
        })(),
        "notices_seen" => (|| {
            ctx.db.run("UPDATE users SET notices_seen = IFNULL((SELECT MAX(id) FROM notices WHERE user_id = ?1), 0) WHERE id = ?1", p![uid])?;
            ctx.hub.send_user(uid, &json!({"t": "notices_seen"}));
            Ok(empty())
        })(),
        "referral" => (|| {
            let count = |sql: &str| -> R<i64> { Ok(ctx.db.get(sql, p![uid])?.map_or(0, |r| r.int("n"))) };
            Ok(json!({
                "path": format!("/i/{}", ctx.user_row(uid)?.str("username")), "limit": MAX_REWARDS,
                "invited": count("SELECT COUNT(*) AS n FROM referrals WHERE inviter_id = ?")?,
                "rewarded": count("SELECT COUNT(*) AS n FROM referrals WHERE inviter_id = ? AND rewarded_at IS NOT NULL")?,
            }))
        })(),
        _ => return None,
    })
}

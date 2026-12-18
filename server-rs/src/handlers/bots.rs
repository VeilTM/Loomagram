//! Боты. Бот — обычный пользователь без почты: входит по ключу (токену сессии) вместо кода из письма.
use crate::app::Ctx;
use crate::db::Row;
use crate::hub::Conn;
use crate::p;
use crate::util::*;
use serde_json::{json, Value};
use std::sync::Arc;

const MAX_BOTS: i64 = 10;
const COLOR: &str = "#6ec9cb";

/// Всё остальное боту закрыто: он не заводит чатов, не пишет первым, не жалуется и не командует сервером.
pub const BOT_REQUESTS: [&str; 9] = ["history", "send", "edit", "delete", "react", "typing", "read", "ping", "set_commands"];

const MAX_COMMANDS: usize = 30;

/// Список команд бота: `[{"command": "start", "description": "Начать"}]`. Слэш в начале команды не нужен.
fn clean_commands(value: &Value) -> R<Value> {
    let list = value.as_array().ok_or_else(|| ApiError::new(400, "Команды: нужен список"))?;
    check(list.len() <= MAX_COMMANDS, &format!("Команд может быть не больше {MAX_COMMANDS}"))?;
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for item in list {
        let command = get(item, "command").as_str().unwrap_or("").trim().trim_start_matches('/').to_lowercase();
        check(!command.is_empty() && command.len() <= 32 && command.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'), "Команда: латинские буквы, цифры и _, до 32 знаков")?;
        check(seen.insert(command.clone()), "Команды не должны повторяться")?;
        let description = clean_name(get(item, "description"), 64, "Описание команды: от 1 до 64 символов")?;
        out.push(json!({"command": command, "description": description}));
    }
    Ok(Value::Array(out))
}

impl Ctx {
    fn bot_person(&self, user_id: i64) -> R<Row> {
        let user = self.user_row(user_id)?;
        check_s(user.is_null("bot_owner"), "Бот не может заводить ботов", 403)?;
        Ok(user)
    }

    fn own_bot(&self, user_id: i64, bot_id: &Value) -> R<Row> {
        self.bot_person(user_id)?;
        let bot = match as_id(bot_id) {
            Some(id) => self.user_row_opt(id)?,
            None => None,
        };
        bot.filter(|b| b.opt_int("bot_owner") == Some(user_id)).ok_or_else(|| ApiError::new(404, "Это не ваш бот"))
    }

    /// Старые ключи перестают работать сразу.
    fn bot_disconnect(&self, bot_id: i64) -> R<()> {
        self.db.run("DELETE FROM sessions WHERE user_id = ?", p![bot_id])?;
        for other in self.hub.conns_of(bot_id) {
            other.close(4001, "token");
        }
        Ok(())
    }

    /// Команды и описание бота; `about` не меняется, если его не прислали.
    fn save_bot_info(&self, bot_id: i64, req: &Value) -> R<()> {
        if !get(req, "commands").is_null() {
            let commands = clean_commands(get(req, "commands"))?;
            self.db.run("UPDATE users SET bot_commands = ? WHERE id = ?", p![commands.to_string(), bot_id])?;
        }
        if let Some(about) = get(req, "about").as_str() {
            check(about.chars().count() <= 200, "Описание бота: до 200 символов")?;
            self.db.run("UPDATE users SET bot_about = ? WHERE id = ?", p![about.trim(), bot_id])?;
        }
        self.announce_one(bot_id)
    }

    fn announce_one(&self, user_id: i64) -> R<()> {
        self.hub.broadcast(&json!({"t": "user", "user": self.public_user(&self.user_row(user_id)?)}));
        Ok(())
    }
}

pub fn handle(ctx: &Arc<Ctx>, conn: &Arc<Conn>, t: &str, req: &Value) -> Option<R<Value>> {
    let uid = conn.user_id;
    Some(match t {
        "create_bot" => (|| {
            ctx.bot_person(uid)?;
            let title = clean_name(get(req, "name"), 32, "Имя бота: от 1 до 32 символов")?;
            let handle = check_username(get(req, "username"))?;
            check(handle.to_lowercase().ends_with("bot"), "Юзернейм бота должен заканчиваться на bot, например weather_bot")?;
            let lower = handle.to_lowercase();
            check_s(
                ctx.db.get("SELECT 1 AS x FROM users WHERE username_lower = ?", p![&lower])?.is_none(),
                "Этот юзернейм уже занят",
                409,
            )?;
            let own = ctx.db.get("SELECT COUNT(*) AS n FROM users WHERE bot_owner = ?", p![uid])?.map_or(0, |r| r.int("n"));
            check(own < MAX_BOTS, &format!("Ботов может быть не больше {MAX_BOTS}"))?;
            let (_, id) = ctx.db.run(
                "INSERT INTO users (username, username_lower, display_name, pass_salt, pass_hash, color, bot_owner, created_at)
                 VALUES (?, ?, ?, x'', x'', ?, ?, ?)",
                p![&handle, &lower, &title, COLOR, uid, now_ms()],
            )?;
            ctx.announce_one(id)?;
            Ok(json!({"bot": ctx.public_user(&ctx.user_row(id)?), "token": ctx.create_session(id)?}))
        })(),

        "my_bots" => (|| {
            let rows = ctx.db.all("SELECT * FROM users WHERE bot_owner = ? ORDER BY id", p![uid])?;
            Ok(json!({"bots": rows.iter().map(|r| ctx.public_user(r)).collect::<Vec<_>>()}))
        })(),

        "bot_token" => (|| {
            let bot = ctx.own_bot(uid, get(req, "botId"))?;
            check_s(!bot.flag("banned"), "Бот заблокирован", 403)?;
            ctx.bot_disconnect(bot.int("id"))?;
            Ok(json!({"token": ctx.create_session(bot.int("id"))?}))
        })(),

        // Сообщения бота остаются, поэтому запись не стирается: у неё просто больше нет ни хозяина, ни ключа.
        "delete_bot" => (|| {
            let bot = ctx.own_bot(uid, get(req, "botId"))?;
            let id = bot.int("id");
            ctx.bot_disconnect(id)?;
            ctx.db.run(
                "DELETE FROM channel_members WHERE user_id = ? AND channel_id IN (SELECT id FROM channels WHERE type IS NOT NULL)",
                p![id],
            )?;
            ctx.db.run(
                "UPDATE users SET banned = 1, bot_owner = 0, username_lower = ?, username = ? WHERE id = ?",
                p![format!("deleted_{}", random_hex(6)), format!("deleted_{id}"), id],
            )?;
            ctx.announce_one(id)?;
            Ok(empty())
        })(),

        // команды ставит и сам бот (по своему ключу), и его хозяин из меню «Мои боты»
        "set_commands" => (|| {
            check_s(!ctx.user_row(uid)?.is_null("bot_owner"), "Это запрос для ботов", 403)?;
            ctx.save_bot_info(uid, req)?;
            Ok(empty())
        })(),

        "set_bot_info" => (|| {
            let bot = ctx.own_bot(uid, get(req, "botId"))?;
            ctx.save_bot_info(bot.int("id"), req)?;
            Ok(empty())
        })(),

        "add_bot" => (|| {
            let row = match as_id(get(req, "channelId")) {
                Some(id) => ctx.channel_row(id)?,
                None => None,
            };
            let row = match row {
                Some(r) if !r.is_null("type") && ctx.is_member(r.int("id"), uid)? => r,
                _ => return Err(ApiError::new(404, "Группа или канал не найдены")),
            };
            check_s(ctx.can_manage(&row, uid)?, "Добавлять ботов могут только администраторы чата", 403)?;
            let bot = match as_id(get(req, "userId")) {
                Some(id) => ctx.user_row_opt(id)?,
                None => None,
            };
            let bot = bot.filter(|b| !b.is_null("bot_owner") && !b.flag("banned")).ok_or_else(|| ApiError::new(404, "Бот не найден"))?;
            ctx.db.run("INSERT OR IGNORE INTO channel_members (channel_id, user_id) VALUES (?, ?)", p![row.int("id"), bot.int("id")])?;
            for id in ctx.member_ids(row.int("id"))? {
                ctx.hub.send_user(id, &json!({"t": "channel", "channel": ctx.public_channel(&row, id)?}));
            }
            Ok(empty())
        })(),

        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_cleaned_and_validated() {
        let ok = clean_commands(&json!([{"command": "/Start", "description": " Начать "}, {"command": "help_me", "description": "Помощь"}])).unwrap();
        assert_eq!(ok, json!([{"command": "start", "description": "Начать"}, {"command": "help_me", "description": "Помощь"}]));
        assert!(clean_commands(&json!([{"command": "bad command", "description": "x"}])).is_err());
        assert!(clean_commands(&json!([{"command": "a", "description": "x"}, {"command": "A", "description": "y"}])).is_err());
        assert!(clean_commands(&json!([{"command": "", "description": "x"}])).is_err());
        assert!(clean_commands(&json!("start")).is_err());
    }
}

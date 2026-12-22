//! Свои устройства и удаление своего аккаунта.
use crate::app::Ctx;
use crate::hub::Conn;
use crate::p;
use crate::util::*;
use serde_json::{json, Value};
use std::sync::Arc;

/// Название устройства приходит от клиента: чистим, как и любые имена.
pub fn device_name(value: &Value) -> String {
    clip(&collapse(&defang(&clean_text(&clip(value.as_str().unwrap_or(""), 200)))), 60)
}

impl Ctx {
    /// Закрывает сеансы вместе с их соединениями и уведомлениями. hashes — какие именно.
    fn close_sessions(&self, user_id: i64, hashes: &[String]) -> R<()> {
        for hash in hashes {
            self.db.run("DELETE FROM sessions WHERE user_id = ? AND token_hash = ?", p![user_id, hash])?;
            self.db.run("DELETE FROM push_subs WHERE user_id = ? AND session = ?", p![user_id, hash])?;
        }
        for conn in self.hub.conns_of(user_id) {
            if hashes.contains(&conn.session) {
                conn.close(4001, "auth");
            }
        }
        // потоки уведомлений откроются заново, а закрытый сеанс получит отказ
        self.push_streams.lock().unwrap().remove(&user_id);
        Ok(())
    }
}

pub fn handle(ctx: &Arc<Ctx>, conn: &Arc<Conn>, t: &str, req: &Value) -> Option<R<Value>> {
    let uid = conn.user_id;
    Some(match t {
        "sessions" => (|| {
            let rows = ctx.db.all("SELECT rowid AS id, * FROM sessions WHERE user_id = ? ORDER BY IFNULL(seen_at, created_at) DESC", p![uid])?;
            let items: Vec<Value> = rows
                .iter()
                .map(|r| json!({"id": r.int("id"), "device": r.str("device"), "createdAt": r.int("created_at"), "seenAt": r.val("seen_at"), "current": r.str("token_hash") == conn.session}))
                .collect();
            Ok(json!({"items": items}))
        })(),
        "session_drop" => (|| {
            let rows = ctx.db.all("SELECT rowid AS id, token_hash FROM sessions WHERE user_id = ?", p![uid])?;
            let others = get(req, "others") == &json!(true);
            let one = as_id(get(req, "id"));
            let chosen: Vec<String> = rows
                .iter()
                .filter(|r| r.str("token_hash") != conn.session && (others || Some(r.int("id")) == one))
                .map(|r| r.str("token_hash").to_string())
                .collect();
            check_s(others || !chosen.is_empty(), "Это устройство уже вышло из аккаунта", 404)?;
            ctx.close_sessions(uid, &chosen)?;
            Ok(json!({"closed": chosen.len()}))
        })(),
        // Необратимо, поэтому человек набирает свой юзернейм целиком.
        "delete_me" => (|| {
            let me = ctx.user_row(uid)?;
            check_s(!me.flag("is_owner"), "Владелец сервера не может удалить свой аккаунт", 403)?;
            let typed = get(req, "username").as_str().unwrap_or("").trim().trim_start_matches('@').to_lowercase();
            check(typed == me.str("username").to_lowercase(), "Юзернейм не совпал: аккаунт не удалён")?;
            ctx.erase_account(uid)?;
            crate::notify::push("👋 Человек удалил аккаунт", format!("@{}", me.str("username")));
            Ok(empty())
        })(),
        _ => return None,
    })
}

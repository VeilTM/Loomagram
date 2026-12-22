//! Истории: фото, видео или текст на сутки. Не зашифрованы: их видят сразу многие.
use crate::app::Ctx;
use crate::db::Row;
use crate::hub::Conn;
use crate::p;
use crate::util::*;
use serde_json::{json, Value};
use std::sync::Arc;

pub const LIFE_MS: i64 = 24 * 60 * 60 * 1000;
const MAX_ACTIVE: i64 = 20;
const MAX_TEXT: usize = 500;
const BACKGROUNDS: i64 = 6;

/// Видит ли человек {v} истории человека {a}. Личный чат может открыть кто угодно,
/// поэтому мало самого чата: автор должен был в нём написать. Блокировка прячет истории в обе стороны.
fn sees(a: &str, v: &str) -> String {
    format!(
        "(EXISTS (SELECT 1 FROM channels c WHERE c.dm_key = MIN({a}, {v}) || ':' || MAX({a}, {v})
            AND EXISTS (SELECT 1 FROM messages m WHERE m.channel_id = c.id AND m.user_id = {a}))
          AND NOT EXISTS (SELECT 1 FROM blocks b WHERE (b.user_id = {a} AND b.blocked_id = {v}) OR (b.user_id = {v} AND b.blocked_id = {a})))"
    )
}

impl Ctx {
    fn story_viewers(&self, author: i64) -> R<Vec<i64>> {
        let sql = format!("SELECT u.id FROM users u WHERE u.id != ?1 AND u.banned = 0 AND u.bot_owner IS NULL AND {}", sees("?1", "u.id"));
        Ok(self.db.all(&sql, p![author])?.iter().map(|r| r.int("id")).collect())
    }

    /// Живые истории, которые человек вправе видеть: его собственные и тех, кто ему писал.
    fn visible_stories(&self, viewer: i64, only: Option<i64>) -> R<Vec<Row>> {
        let sql = format!(
            "SELECT s.* FROM stories s JOIN users a ON a.id = s.user_id
             WHERE s.expires_at > ?2 AND a.banned = 0 AND (?3 IS NULL OR s.id = ?3) AND (s.user_id = ?1 OR {}) ORDER BY s.id",
            sees("s.user_id", "?1")
        );
        self.db.all(&sql, p![viewer, now_ms(), only])
    }

    pub fn visible_story(&self, viewer: i64, id: &Value) -> R<Row> {
        let found = match as_id(id) {
            Some(id) => self.visible_stories(viewer, Some(id))?.into_iter().next(),
            None => None,
        };
        found.ok_or_else(|| ApiError::new(404, "История уже исчезла"))
    }

    fn public_story(&self, row: &Row, viewer: i64) -> R<Value> {
        let id = row.int("id");
        let file = match row.opt_str("file_id") {
            Some(f) => self.db.get("SELECT * FROM files WHERE id = ?", p![f])?.map(|f| Ctx::public_file(&f)),
            None => None,
        };
        let mut out = json!({
            "id": id, "userId": row.int("user_id"), "text": row.str("text"), "bg": row.int("bg"), "file": file,
            "createdAt": row.int("created_at"), "expiresAt": row.int("expires_at"),
        });
        if row.int("user_id") == viewer {
            out["seen"] = json!(true);
            out["views"] = json!(self.db.get("SELECT COUNT(*) AS n FROM story_views WHERE story_id = ?", p![id])?.map_or(0, |r| r.int("n")));
        } else {
            let mine = self.db.get("SELECT emoji FROM story_views WHERE story_id = ? AND user_id = ?", p![id, viewer])?;
            out["seen"] = json!(mine.is_some());
            out["emoji"] = mine.map_or(Value::Null, |r| r.val("emoji"));
        }
        Ok(out)
    }

    fn story_gone(&self, row: &Row) -> R<()> {
        let event = json!({"t": "story_deleted", "id": row.int("id"), "userId": row.int("user_id")});
        self.hub.send_user(row.int("user_id"), &event);
        for id in self.story_viewers(row.int("user_id"))? {
            self.hub.send_user(id, &event);
        }
        Ok(())
    }

    /// Стирает историю вместе с файлом.
    pub fn drop_story(&self, row: &Row) -> R<()> {
        self.db.run("DELETE FROM stories WHERE id = ?", p![row.int("id")])?;
        self.remove_unused(&[row.opt_str("file_id").map(String::from)])?;
        self.story_gone(row)
    }

    pub fn story_row(&self, id: i64) -> R<Option<Row>> {
        self.db.get("SELECT * FROM stories WHERE id = ?", p![id])
    }

    pub fn drop_stories_of(&self, user_id: i64) -> R<()> {
        for row in self.db.all("SELECT * FROM stories WHERE user_id = ?", p![user_id])? {
            self.drop_story(&row)?;
        }
        Ok(())
    }

    /// Отжившие истории. Та, на которую пожаловались, уже никому не видна, но ждёт решения команды.
    pub fn expire_stories(&self) -> R<()> {
        for row in self.db.all(
            "SELECT * FROM stories s WHERE s.expires_at <= ?
             AND NOT EXISTS (SELECT 1 FROM reports r WHERE r.story_id = s.id AND r.status = 'open') LIMIT 100",
            p![now_ms()],
        )? {
            self.drop_story(&row)?;
        }
        Ok(())
    }

    fn post_story(&self, uid: i64, req: &Value) -> R<Value> {
        let text = clean_text(get(req, "text").as_str().unwrap_or(""));
        check(ulen(&text) <= MAX_TEXT, "Текст истории: до 500 символов")?;
        let file = match get(req, "fileId") {
            Value::Null => None,
            id => Some(self.require_story_media(uid, id)?),
        };
        check(file.is_some() || !text.is_empty(), "Добавьте фото, видео или текст")?;
        let bg = as_int(get(req, "bg")).unwrap_or(0);
        check((0..BACKGROUNDS).contains(&bg), "Неизвестный фон")?;
        let now = now_ms();
        let active = self.db.get("SELECT COUNT(*) AS n FROM stories WHERE user_id = ? AND expires_at > ?", p![uid, now])?.map_or(0, |r| r.int("n"));
        check_s(active < MAX_ACTIVE, "Больше 20 историй за сутки нельзя. Удалите старую", 429)?;
        let (_, id) = self.db.run(
            "INSERT INTO stories (user_id, file_id, text, bg, created_at, expires_at) VALUES (?, ?, ?, ?, ?, ?)",
            p![uid, file.as_ref().map(|f| f.str("id")), &text, bg, now, now + LIFE_MS],
        )?;
        let row = self.story_row(id)?.ok_or_else(|| ApiError::new(500, "Внутренняя ошибка сервера"))?;
        for viewer in self.story_viewers(uid)? {
            self.hub.send_user(viewer, &json!({"t": "story", "story": self.public_story(&row, viewer)?}));
        }
        let mine = self.public_story(&row, uid)?;
        self.hub.send_user(uid, &json!({"t": "story", "story": mine}));
        Ok(json!({"story": mine}))
    }

    /// Отметка «посмотрел» и реакция. Новая реакция заменяет старую.
    fn view_story(&self, uid: i64, req: &Value) -> R<Value> {
        let row = self.visible_story(uid, get(req, "id"))?;
        if row.int("user_id") == uid {
            return Ok(empty());
        }
        let emoji = match get(req, "emoji") {
            Value::Null => None,
            e => {
                let ok = e.as_str().filter(|e| (1..=32).contains(&ulen(e)) && !e.chars().any(|c| c.is_whitespace() || c.is_control()));
                Some(ok.ok_or_else(|| ApiError::new(400, "Неверная реакция"))?)
            }
        };
        self.db.run(
            "INSERT INTO story_views (story_id, user_id, emoji, created_at) VALUES (?, ?, ?, ?)
             ON CONFLICT (story_id, user_id) DO UPDATE SET emoji = COALESCE(excluded.emoji, emoji)",
            p![row.int("id"), uid, emoji, now_ms()],
        )?;
        let author = row.int("user_id");
        self.hub.send_user(author, &json!({"t": "story", "story": self.public_story(&row, author)?}));
        Ok(empty())
    }
}

pub fn handle(ctx: &Arc<Ctx>, conn: &Arc<Conn>, t: &str, req: &Value) -> Option<R<Value>> {
    let uid = conn.user_id;
    Some(match t {
        "stories" => (|| {
            let list = ctx.visible_stories(uid, None)?.iter().map(|r| ctx.public_story(r, uid)).collect::<R<Vec<Value>>>()?;
            Ok(json!({"stories": list}))
        })(),
        "story_post" => ctx.post_story(uid, req),
        "story_view" => ctx.view_story(uid, req),
        "story_views" => (|| {
            let row = ctx.visible_story(uid, get(req, "id"))?;
            check_s(row.int("user_id") == uid, "Кто смотрел, видит только автор", 403)?;
            let views = ctx.db.all("SELECT user_id, emoji FROM story_views WHERE story_id = ? ORDER BY emoji IS NULL, created_at DESC", p![row.int("id")])?;
            Ok(json!({"views": views.iter().map(|v| json!({"userId": v.int("user_id"), "emoji": v.val("emoji")})).collect::<Vec<_>>()}))
        })(),
        "story_delete" => (|| {
            let row = ctx.visible_story(uid, get(req, "id"))?;
            check_s(row.int("user_id") == uid, "Это чужая история", 403)?;
            // не стираем сразу: на историю могла прийти жалоба, остальное уберёт expire_stories
            ctx.db.run("UPDATE stories SET expires_at = ? WHERE id = ?", p![now_ms(), row.int("id")])?;
            ctx.story_gone(&row)?;
            ctx.expire_stories()?;
            Ok(empty())
        })(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_people_the_author_wrote_to_see_the_story() {
        let dir = std::env::temp_dir().join(format!("lg-stories-{}", now_ms()));
        let db = crate::db::open(&dir).unwrap();
        for name in ["author", "friend", "stranger", "blocked"] {
            db.run(
                "INSERT INTO users (username, username_lower, display_name, pass_salt, pass_hash, color, created_at) VALUES (?, ?, ?, x'', x'', '#fff', 0)",
                p![name, name, name],
            )
            .unwrap();
        }
        // автор 1; личка есть со всеми, но незнакомцу 3 автор не отвечал, а 4 заблокирован
        for (peer, writer) in [(2, 1), (3, 3), (4, 1)] {
            let id = db.run("INSERT INTO channels (name, kind, dm_key, created_at) VALUES ('', 'dm', ?, 0)", p![format!("1:{peer}")]).unwrap().1;
            db.run("INSERT INTO messages (channel_id, user_id, text, text_lower, created_at) VALUES (?, ?, 'x', 'x', 0)", p![id, writer]).unwrap();
        }
        db.run("INSERT INTO blocks (user_id, blocked_id) VALUES (1, 4)", p![]).unwrap();
        let who = |a: i64| -> Vec<i64> {
            db.all(&format!("SELECT u.id FROM users u WHERE u.id != ?1 AND {} ORDER BY u.id", sees("?1", "u.id")), p![a]).unwrap().iter().map(|r| r.int("id")).collect()
        };
        assert_eq!(who(1), vec![2], "историю автора видит только тот, кому он писал");
        assert_eq!(who(3), vec![1], "а незнакомец, написав сам, свои истории автору показывает");
        assert_eq!(who(2), Vec::<i64>::new());
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }
}

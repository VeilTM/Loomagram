//! Команда сервера: жалобы, поддержка, администраторы. Команда — это владелец и назначенные им администраторы.
use crate::app::Ctx;
use crate::assistant::HANDOFF;
use crate::db::Row;
use crate::hub::Conn;
use crate::p;
use crate::util::*;
use serde_json::{json, Value};
use std::sync::Arc;

const MAX_SUPPORT: usize = 2000;

fn body(value: &Value, max: usize, message: &str) -> R<String> {
    let s = value.as_str();
    check(s.map_or(false, |s| ulen(s) <= max * 2), message)?;
    let text = clean_text(s.unwrap());
    check(ulen(&text) >= 1 && ulen(&text) <= max, message)?;
    Ok(text)
}

fn public_report(r: &Row) -> Value {
    json!({
        "id": r.int("id"), "reporterId": r.val("reporter_id"), "targetId": r.val("target_id"), "messageId": r.val("message_id"),
        "text": r.val("text"), "fileName": r.val("file_name"), "reason": r.val("reason"), "comment": r.val("comment"),
        "status": r.val("status"), "action": r.val("action"), "resolvedBy": r.val("resolved_by"), "createdAt": r.val("created_at"),
        "note": r.val("note"), "category": r.val("category"), "storyId": r.val("story_id"), "commentId": r.val("comment_id"),
    })
}

/// staff: ответ команды. Кто именно из команды ответил, человеку не сообщаем.
fn public_support(r: &Row) -> Value {
    json!({"id": r.int("id"), "userId": r.int("user_id"), "staff": r.int("from_id") != r.int("user_id"), "text": r.val("text"), "createdAt": r.val("created_at")})
}

impl Ctx {
    fn staff_ids(&self) -> R<Vec<i64>> {
        Ok(self
            .db
            .all("SELECT id FROM users WHERE (is_owner = 1 OR is_admin = 1) AND banned = 0", p![])?
            .iter()
            .map(|r| r.int("id"))
            .collect())
    }

    fn to_staff(&self, payload: &Value, except: Option<i64>) {
        for id in self.staff_ids().unwrap_or_default() {
            if Some(id) != except {
                self.hub.send_user(id, payload);
            }
        }
    }

    pub fn admin_changed(&self) {
        self.to_staff(&json!({"t": "admin_changed"}), None);
    }

    fn require_staff(&self, user_id: i64) -> R<Row> {
        let user = self.user_row(user_id)?;
        check_s(Ctx::is_staff(&user), "Это может только команда сервера", 403)?;
        Ok(user)
    }

    pub fn require_user(&self, user_id: &Value) -> R<Row> {
        let user = match as_id(user_id) {
            Some(id) => self.user_row_opt(id)?,
            None => None,
        };
        user.ok_or_else(|| ApiError::new(404, "Пользователь не найден"))
    }

    pub fn save_support(&self, user_id: i64, from_id: i64, text: &str) -> R<Value> {
        let (_, id) = self.db.run(
            "INSERT INTO support_messages (user_id, from_id, text, created_at) VALUES (?, ?, ?, ?)",
            p![user_id, from_id, text, now_ms()],
        )?;
        self.db.run(
            "INSERT INTO support_tickets (user_id, status) VALUES (?, 'open') ON CONFLICT (user_id) DO UPDATE SET status = 'open'",
            p![user_id],
        )?;
        let row = self
            .db
            .get("SELECT * FROM support_messages WHERE id = ?", p![id])?
            .ok_or_else(|| ApiError::new(500, "Внутренняя ошибка сервера"))?;
        let message = public_support(&row);
        self.hub.send_user(user_id, &json!({"t": "support", "message": message}));
        self.to_staff(&json!({"t": "support", "message": message}), Some(user_id));
        self.admin_changed();
        Ok(json!({"message": message}))
    }

    fn support_thread(&self, user_id: i64) -> R<Vec<Value>> {
        Ok(self
            .db
            .all(
                "SELECT * FROM (SELECT * FROM support_messages WHERE user_id = ? ORDER BY id DESC LIMIT 200) ORDER BY id",
                p![user_id],
            )?
            .iter()
            .map(public_support)
            .collect())
    }

    fn count(&self, sql: &str) -> i64 {
        self.db.get(sql, p![]).ok().flatten().map_or(0, |r| r.int("n"))
    }

    /// note — объяснение нейронки; у решений, принятых человеком, его нет.
    pub fn resolve_report(&self, staff: &Row, report: &Row, action: &str, note: &str) -> R<()> {
        // у жалобы с категорией (проверка сообщений) бан вечный, а само сообщение удаляется
        let forever = action == "ban" && !report.is_null("category");
        if action == "ban" {
            let target = self.require_user(&report.val("target_id"))?;
            self.ban(staff, &target, false, forever)?;
        }
        if action == "delete_message" || forever {
            let message = match report.opt_int("message_id") {
                Some(id) if id != 0 => self.message_row(id)?,
                _ => None,
            };
            if let Some(message) = message {
                self.db.run("DELETE FROM messages WHERE id = ?", p![message.int("id")])?;
                self.remove_unused(&[message.opt_str("file_id").map(String::from)])?;
                if let Some(channel) = self.channel_row(message.int("channel_id"))? {
                    let last = self.last_message(message.int("channel_id"), 0)?;
                    self.to_channel(
                        &channel,
                        &json!({"t": "message_deleted", "channelId": message.int("channel_id"), "messageId": message.int("id"), "last": last}),
                        None,
                    )?;
                }
            }
        }
        if action == "delete_message" {
            if let Some(story) = report.opt_int("story_id").map(|id| self.story_row(id)).transpose()?.flatten() {
                self.drop_story(&story)?;
            }
        }
        if let (true, Some(id)) = (action == "delete_message" || forever, report.opt_int("comment_id")) {
            self.drop_comment(id)?;
        }
        self.db.run(
            "UPDATE reports SET status = 'closed', action = ?, resolved_by = ?, note = ? WHERE id = ?",
            p![action, staff.int("id"), note, report.int("id")],
        )?;
        self.admin_changed();
        Ok(())
    }
}

pub fn handle(ctx: &Arc<Ctx>, conn: &Arc<Conn>, t: &str, req: &Value) -> Option<R<Value>> {
    let uid = conn.user_id;
    Some(match t {
        "report" => (|| {
            let target = ctx.require_user(get(req, "userId"))?;
            check(target.int("id") != uid, "На себя пожаловаться нельзя")?;
            let reason = get(req, "reason").as_str();
            check(matches!(reason, Some("spam" | "insult" | "illegal" | "other")), "Выберите причину")?;
            let comment = get(req, "comment");
            let note = if comment.is_null() || comment == &json!("") { String::new() } else { body(comment, 500, "Комментарий: до 500 символов")? };
            let mut message: Option<Row> = None;
            let mut file_name: Option<String> = None;
            let mut sealed_text: Option<String> = None;
            let message_id = get(req, "messageId");
            if !message_id.is_null() {
                // Жаловаться можно только на то, что человек видит сам: копия уйдёт команде.
                let (m, _) = ctx.reachable_message(uid, message_id)?;
                check(m.int("user_id") == target.int("id"), "Это сообщение другого человека")?;
                // Зашифрованное сервер прочитать не может: текст присылает тот, кто жалуется, и проверить его нечем.
                if crate::model::sealed(&m) {
                    let quote = body(get(req, "quote"), 4000, "Обновите Loomagram, чтобы пожаловаться на это сообщение")?;
                    sealed_text = Some(format!("[зашифровано, со слов жалобщика] {quote}"));
                }
                if let (Some(fid), None) = (m.opt_str("file_id"), &sealed_text) {
                    file_name = ctx.db.get("SELECT name FROM files WHERE id = ?", p![fid])?.map(|f| f.str("name").to_string());
                }
                message = Some(m);
            }
            // История: команда увидит текст и сам файл, пока жалоба открыта.
            let story = match get(req, "storyId") {
                Value::Null => None,
                id => Some(ctx.visible_story(uid, id)?),
            };
            check(story.as_ref().map_or(true, |s| s.int("user_id") == target.int("id")), "Это история другого человека")?;
            let sid = story.as_ref().map(|s| s.int("id"));
            let remark = match get(req, "commentId") {
                Value::Null => None,
                id => Some(ctx.visible_comment(uid, id)?),
            };
            check(remark.as_ref().map_or(true, |c| c.int("user_id") == target.int("id")), "Это комментарий другого человека")?;
            let kid = remark.as_ref().map(|c| c.int("id"));
            let mid = message.as_ref().map(|m| m.int("id"));
            let same = ctx.db.get(
                "SELECT 1 AS x FROM reports WHERE status = 'open' AND reporter_id = ? AND target_id = ? AND message_id IS ? AND story_id IS ? AND comment_id IS ?",
                p![uid, target.int("id"), mid, sid, kid],
            )?;
            check(same.is_none(), "Такая жалоба уже отправлена")?;
            check_s(ctx.report_limit.hit(&uid.to_string()), "Слишком много жалоб. Попробуйте позже", 429)?;
            let text = sealed_text.clone().unwrap_or_else(|| message.as_ref().or(story.as_ref()).or(remark.as_ref()).map_or(String::new(), |m| m.str("text").to_string()));
            ctx.db.run(
                "INSERT INTO reports (reporter_id, target_id, message_id, text, file_name, reason, comment, created_at, unverified, story_id, comment_id)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                p![uid, target.int("id"), mid, text, file_name, reason.unwrap(), note, now_ms(), sealed_text.is_some(), sid, kid],
            )?;
            ctx.admin_changed();
            if let Some(a) = ctx.assistant.get() {
                a.kick();
            }
            Ok(empty())
        })(),

        "support_history" => ctx.support_thread(uid).map(|m| json!({"messages": m})),

        "support_send" => (|| {
            let message = body(get(req, "text"), MAX_SUPPORT, "Напишите от 1 до 2000 символов")?;
            check_s(ctx.support_limit.hit(&uid.to_string()), "Слишком часто. Подождите минуту", 429)?;
            let saved = ctx.save_support(uid, uid, &message)?;
            if let Some(a) = ctx.assistant.get() {
                a.kick();
            }
            Ok(saved)
        })(),

        "admin_overview" => (|| {
            ctx.require_staff(uid)?;
            let reports: Vec<Value> = ctx
                .db
                .all("SELECT * FROM reports ORDER BY status = 'open' DESC, id DESC LIMIT 200", p![])?
                .iter()
                .map(|r| {
                    let mut report = public_report(r);
                    if let Some(story) = r.opt_int("story_id").and_then(|id| ctx.story_row(id).ok().flatten()) {
                        let file = story.opt_str("file_id").and_then(|f| ctx.db.get("SELECT * FROM files WHERE id = ?", p![f]).ok().flatten());
                        report["storyFile"] = file.map_or(Value::Null, |f| Ctx::public_file(&f));
                    }
                    report
                })
                .collect();
            let tickets: Vec<Value> = ctx
                .db
                .all(
                    "SELECT t.user_id, t.status, m.text, m.from_id, m.created_at FROM support_tickets t
                     JOIN support_messages m ON m.id = (SELECT MAX(id) FROM support_messages WHERE user_id = t.user_id)
                     ORDER BY t.status = 'open' DESC, m.id DESC LIMIT 200",
                    p![],
                )?
                .iter()
                .map(|r| {
                    json!({
                        "userId": r.int("user_id"), "status": r.str("status"), "text": clip(r.str("text"), 200),
                        "createdAt": r.int("created_at"),
                        "waiting": r.str("status") == "open" && (r.int("from_id") == r.int("user_id") || r.str("text") == HANDOFF),
                    })
                })
                .collect();
            Ok(json!({
                "assistant": ctx.assistant.get().map_or(Value::Null, |a| a.status()),
                "stats": {
                    "users": ctx.count("SELECT COUNT(*) AS n FROM users"),
                    "online": ctx.hub.online_users(),
                    "banned": ctx.count("SELECT COUNT(*) AS n FROM users WHERE banned = 1"),
                    "chats": ctx.count("SELECT COUNT(*) AS n FROM channels WHERE type IS NOT NULL"),
                    "messages": ctx.count("SELECT COUNT(*) AS n FROM messages"),
                    "storage": ctx.count("SELECT COALESCE(SUM(size), 0) AS n FROM files"),
                },
                "reports": reports,
                "tickets": tickets,
            }))
        })(),

        "admin_report" => (|| {
            let staff = ctx.require_staff(uid)?;
            let action = get(req, "action").as_str();
            check(matches!(action, Some("dismiss" | "delete_message" | "ban")), "Неизвестное действие")?;
            let report = match as_id(get(req, "reportId")) {
                Some(id) => ctx.db.get("SELECT * FROM reports WHERE id = ?", p![id])?,
                None => None,
            };
            let report = report.filter(|r| r.str("status") == "open").ok_or_else(|| ApiError::new(404, "Жалоба уже закрыта или не найдена"))?;
            ctx.resolve_report(&staff, &report, action.unwrap(), "")?;
            Ok(empty())
        })(),

        "admin_thread" => (|| {
            ctx.require_staff(uid)?;
            let user = ctx.require_user(get(req, "userId"))?;
            Ok(json!({"messages": ctx.support_thread(user.int("id"))?}))
        })(),

        "admin_reply" => (|| {
            ctx.require_staff(uid)?;
            let user = ctx.require_user(get(req, "userId"))?;
            check(user.int("id") != uid, "Себе отвечать незачем")?;
            ctx.save_support(user.int("id"), uid, &body(get(req, "text"), MAX_SUPPORT, "Напишите от 1 до 2000 символов")?)
        })(),

        "admin_close" => (|| {
            ctx.require_staff(uid)?;
            let id = ctx.require_user(get(req, "userId"))?.int("id");
            ctx.db.run("UPDATE support_tickets SET status = 'closed' WHERE user_id = ?", p![id])?;
            ctx.db.run("DELETE FROM settings WHERE name = ?", p![format!("operator:{id}")])?; // снова отвечает нейронка
            ctx.admin_changed();
            Ok(empty())
        })(),

        "set_assistant" => (|| {
            check_s(ctx.user_row(uid)?.flag("is_owner"), "Это может только владелец сервера", 403)?;
            let a = ctx.assistant.get().ok_or_else(|| ApiError::new(400, "На этом сервере нейронка не подключена"))?;
            a.set_enabled(get(req, "value") == &json!(true))?;
            ctx.admin_changed();
            Ok(empty())
        })(),

        "set_admin" => (|| {
            check_s(ctx.user_row(uid)?.flag("is_owner"), "Это может только владелец сервера", 403)?;
            let user = ctx.require_user(get(req, "userId"))?;
            check(!user.flag("is_owner"), "Владелец и так главный")?;
            check(user.is_null("bot_owner"), "Бота нельзя сделать администратором")?;
            ctx.db.run("UPDATE users SET is_admin = ? WHERE id = ?", p![get(req, "value") == &json!(true), user.int("id")])?;
            ctx.hub.broadcast(&json!({"t": "user", "user": ctx.public_user(&ctx.user_row(user.int("id"))?)}));
            ctx.admin_changed();
            Ok(empty())
        })(),

        _ => return None,
    })
}

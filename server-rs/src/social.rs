//! Лента, комментарии и страницы людей. Страница — обычный канал с хозяином в page_of, поэтому посты,
//! подписки и реакции общие с каналами. Пост открытого канала виден всем, закрытого — только участникам.
use crate::app::Ctx;
use crate::db::{Db, Row};
use crate::hub::Conn;
use crate::p;
use crate::util::*;
use serde_json::{json, Value};
use std::sync::Arc;

const MAX_COMMENT: usize = 1000;
const COMMENTS_PAGE: i64 = 50;
const FEED_PAGE: i64 = 20;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const POPULAR_MS: i64 = 30 * DAY_MS;

const MEMBER: &str = "EXISTS (SELECT 1 FROM channel_members cm WHERE cm.channel_id = c.id AND cm.user_id = ?1)";

/// В ленту идут личные страницы и каналы, создатель которых это разрешил.
const IN_FEED: &str = "c.page_of IS NOT NULL";
/// Сколько свежих постов ранжируется во вкладке «Для вас».
const CANDIDATES: i64 = 500;

fn tags(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '#')).filter(|w| w.len() > 1 && w.starts_with('#'))
}

/// «Для вас» и «Клипы»: обсуждаемое и свежее выше, а страницы и хештеги, которые человек лайкал, комментировал и репостил, — ещё выше.
/// Уже просмотренное и своё уходит вниз.
fn rank(db: &Db, uid: i64, rows: Vec<Row>, now: i64) -> R<Vec<Row>> {
    let mine = db.all(
        "SELECT * FROM (SELECT m.channel_id, m.text_lower, 1 AS w FROM messages m
             WHERE m.id IN (SELECT message_id FROM reactions WHERE user_id = ?1) ORDER BY m.id DESC LIMIT 200)
         UNION ALL SELECT * FROM (SELECT m.channel_id, m.text_lower, 2 FROM messages m
             WHERE m.id IN (SELECT message_id FROM comments WHERE user_id = ?1) ORDER BY m.id DESC LIMIT 200)
         UNION ALL SELECT * FROM (SELECT o.channel_id, o.text_lower, 3 FROM messages p JOIN messages o ON o.id = p.repost_of
             WHERE p.user_id = ?1 ORDER BY p.id DESC LIMIT 200)",
        p![uid],
    )?;
    let mut channels = std::collections::HashMap::new();
    let mut liked = std::collections::HashMap::new();
    for row in &mine {
        *channels.entry(row.int("channel_id")).or_insert(0) += row.int("w");
        for tag in tags(row.str("text_lower")) {
            *liked.entry(tag.to_string()).or_insert(0) += row.int("w");
        }
    }
    // shortcut: только просмотры старше 10 минут, иначе порядок менялся бы во время листания и ролики выпадали бы из порций
    let seen: std::collections::HashSet<i64> = db
        .all("SELECT message_id FROM post_views WHERE user_id = ? AND at < ?", p![uid, now - 600_000])?
        .iter()
        .map(|r| r.int("message_id"))
        .collect();
    let mut scored: Vec<(f64, Row)> = rows
        .into_iter()
        .map(|m| {
            let channel = channels.get(&m.int("channel_id")).copied().unwrap_or(0).min(10) as f64;
            let same: i64 = tags(m.str("text_lower")).filter_map(|t| liked.get(t)).sum();
            let base = 1 + 2 * m.int("likes") + 3 * m.int("talk");
            let age = (now - m.int("created_at")).max(0) as f64 / DAY_MS as f64;
            let old = if m.int("user_id") == uid || seen.contains(&m.int("id")) { 0.1 } else { 1.0 };
            (old * base as f64 * (1.0 + 0.5 * channel + 0.3 * same.min(10) as f64) / (1.0 + age), m)
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.int("id").cmp(&a.1.int("id"))));
    Ok(scored.into_iter().map(|(_, m)| m).collect())
}

/// Страница ленты и курсор следующей. У «Для вас» и «Клипов» курсор — сколько уже показано, у остальных — номер последнего поста.
fn feed_rows(db: &Db, uid: i64, tab: &str, author: Option<i64>, query: &str, cursor: Option<i64>, now: i64) -> R<(Vec<Row>, Option<i64>)> {
    let filter = match tab {
        "following" => MEMBER.to_string(),
        "videos" => format!(
                "(c.private = 0 OR {MEMBER}) AND EXISTS (SELECT 1 FROM files f WHERE f.id = m.file_id AND f.mime LIKE 'video/%')
                 AND json_extract(IFNULL(m.extra, '{{}}'), '$.media') IS NULL AND m.repost_of IS NULL"
            ),
        "search" => format!("(c.private = 0 OR {MEMBER}) AND m.repost_of IS NULL AND instr(m.text_lower, ?6) > 0"),
        "page" => format!("c.page_of = ?2 AND (c.private = 0 OR {MEMBER})"),
        "popular" => "c.private = 0 AND m.created_at > ?4 AND m.repost_of IS NULL".to_string(),
        _ => return Err(ApiError::new(400, "Неизвестная вкладка ленты")),
    };
    let ranked = tab == "popular" || tab == "videos";
    let (before, offset) = if ranked { (i64::MAX, cursor.unwrap_or(0)) } else { (cursor.unwrap_or(i64::MAX), 0) };
    let shown = if tab == "page" { "1" } else { IN_FEED };
    let (limit, skip) = if ranked { (CANDIDATES, 0) } else { (FEED_PAGE + 1, 0) };
    // «?2 IS ?2 AND ?4 < ?5 AND ?6 IS ?6» всегда верно: так у всех вкладок одинаковое число параметров
    let mut rows = db.all(
        &format!(
            "SELECT m.*,
               (SELECT COUNT(DISTINCT user_id) FROM reactions WHERE message_id = m.id) AS likes,
               (SELECT COUNT(DISTINCT user_id) FROM comments WHERE message_id = m.id) AS talk
             FROM messages m JOIN channels c ON c.id = m.channel_id JOIN users a ON a.id = m.user_id
             WHERE c.type = 'channel' AND a.banned = 0 AND m.expires_at IS NULL AND m.id < ?3 AND ?2 IS ?2 AND ?4 < ?5 AND ?6 IS ?6 AND {shown} AND {filter}
               AND NOT EXISTS (SELECT 1 FROM blocks b WHERE (b.user_id = ?1 AND b.blocked_id IN (m.user_id, c.created_by))
                                                        OR (b.blocked_id = ?1 AND b.user_id IN (m.user_id, c.created_by)))
             ORDER BY m.id DESC LIMIT {limit} OFFSET {skip}"
        ),
        p![uid, author, before, now - POPULAR_MS, now, query],
    )?;
    if ranked {
        rows = rank(db, uid, rows, now)?.into_iter().skip(offset.max(0) as usize).collect();
    }
    let more = rows.len() as i64 > FEED_PAGE;
    rows.truncate(FEED_PAGE as usize);
    let next = match rows.last() {
        Some(_) if more && ranked => Some(offset + FEED_PAGE),
        Some(last) if more => Some(last.int("id")),
        _ => None,
    };
    Ok((rows, next))
}

fn public_comment(row: &Row) -> Value {
    json!({
        "id": row.int("id"), "messageId": row.int("message_id"), "channelId": row.int("channel_id"),
        "userId": row.int("user_id"), "text": row.str("text"), "createdAt": row.int("created_at"),
        "replyTo": row.val("reply_to"), "likes": row.int("likes"), "liked": row.flag("liked"),
    })
}

/// Комментарий глазами человека ?1.
const COMMENT: &str = "SELECT k.*, m.channel_id, (SELECT COUNT(*) FROM comment_likes l WHERE l.comment_id = k.id) AS likes,
    EXISTS (SELECT 1 FROM comment_likes l WHERE l.comment_id = k.id AND l.user_id = ?1) AS liked FROM comments k JOIN messages m ON m.id = k.message_id";

impl Ctx {
    /// Сообщение, на которое человек может ответить реакцией или голосом: из своего чата или открытый пост.
    pub fn reachable_message(&self, uid: i64, id: &Value) -> R<(Row, Row)> {
        self.require_message(uid, id).or_else(|e| self.require_post(uid, id).map_err(|_| e))
    }

    pub fn require_post(&self, uid: i64, id: &Value) -> R<(Row, Row)> {
        let missing = || ApiError::new(404, "Пост не найден");
        let post = self.message_row(as_id(id).ok_or_else(missing)?)?.ok_or_else(missing)?;
        let channel = self.channel_row(post.int("channel_id"))?.ok_or_else(missing)?;
        let open = channel.opt_str("type") == Some("channel") && (!channel.flag("private") || self.is_member(channel.int("id"), uid)?);
        let shut = match channel.opt_int("created_by") {
            Some(owner) => self.has_blocked(owner, uid)?,
            None => false,
        };
        if open && !shut {
            Ok((post, channel))
        } else {
            Err(missing())
        }
    }

    fn comment_count(&self, message_id: i64) -> R<i64> {
        Ok(self.db.get("SELECT COUNT(*) AS n FROM comments WHERE message_id = ?", p![message_id])?.map_or(0, |r| r.int("n")))
    }

    /// Число комментариев под постом канала; вне каналов комментариев нет.
    pub fn comments_of(&self, row: &Row) -> R<Value> {
        let channel = self.db.get("SELECT 1 AS x FROM channels WHERE id = ? AND type = 'channel'", p![row.int("channel_id")])?;
        Ok(if channel.is_some() { json!(self.comment_count(row.int("id"))?) } else { Value::Null })
    }

    fn comment_row(&self, uid: i64, id: &Value) -> R<Row> {
        let row = match as_id(id) {
            Some(id) => self.db.get(&format!("{COMMENT} WHERE k.id = ?2"), p![uid, id])?,
            None => None,
        };
        row.ok_or_else(|| ApiError::new(404, "Комментарий не найден"))
    }

    /// Комментарий, который человек видит сам: на другой пожаловаться нельзя.
    pub fn visible_comment(&self, uid: i64, id: &Value) -> R<Row> {
        let row = self.comment_row(uid, id)?;
        self.require_post(uid, &json!(row.int("message_id")))?;
        Ok(row)
    }

    pub fn drop_comment(&self, id: i64) -> R<i64> {
        let Ok(row) = self.comment_row(0, &json!(id)) else { return Ok(0) };
        self.db.run("DELETE FROM comments WHERE id = ?", p![id])?;
        let count = self.comment_count(row.int("message_id"))?;
        if let Some(channel) = self.channel_row(row.int("channel_id"))? {
            let event = json!({"t": "comment_deleted", "id": id, "messageId": row.int("message_id"), "channelId": row.int("channel_id"), "count": count});
            self.to_channel(&channel, &event, None)?;
        }
        Ok(count)
    }

    fn add_comment(&self, uid: i64, req: &Value) -> R<Value> {
        let (post, channel) = self.require_post(uid, get(req, "messageId"))?;
        let raw = get(req, "text").as_str().unwrap_or("");
        check(ulen(raw) <= MAX_COMMENT * 2, "Комментарий: до 1000 символов")?;
        let text = clean_text(raw);
        check((1..=MAX_COMMENT).contains(&ulen(&text)), "Комментарий: от 1 до 1000 символов")?;
        check_s(self.user_row(uid)?.flag("is_owner") || self.flood.hit(&uid.to_string()), "Слишком часто. Подождите несколько секунд", 429)?;
        // ветка одна: ответ на ответ встаёт под тот же первый комментарий, а уведомление получает тот, кому ответили
        let parent = match get(req, "replyTo") {
            Value::Null => None,
            id => Some(self.comment_row(uid, id)?).filter(|c| c.int("message_id") == post.int("id")),
        };
        check(parent.is_some() || get(req, "replyTo").is_null(), "Комментарий для ответа не найден")?;
        let root = parent.as_ref().map(|c| c.opt_int("reply_to").unwrap_or(c.int("id")));
        let (_, id) = self.db.run(
            "INSERT INTO comments (message_id, user_id, text, reply_to, created_at) VALUES (?, ?, ?, ?, ?)",
            p![post.int("id"), uid, &text, root, now_ms()],
        )?;
        let addressee = parent.map(|c| c.int("user_id"));
        if let Some(user) = addressee {
            self.notice(user, "reply", uid, Some(post.int("id")), Some(id))?;
        }
        if addressee != Some(post.int("user_id")) {
            self.notice(post.int("user_id"), "comment", uid, Some(post.int("id")), Some(id))?;
        }
        let comment = public_comment(&self.comment_row(uid, &json!(id))?);
        let count = self.comment_count(post.int("id"))?;
        self.to_channel(&channel, &json!({"t": "comment", "comment": comment, "count": count}), None)?;
        Ok(json!({"comment": comment, "count": count}))
    }

    pub fn views_of(&self, message_id: i64) -> R<i64> {
        Ok(self.db.get("SELECT COUNT(*) AS n FROM post_views WHERE message_id = ?", p![message_id])?.map_or(0, |r| r.int("n")))
    }

    /// Откуда репост: пост и канал, в котором он вышел.
    pub fn repost_of(&self, row: &Row) -> R<Value> {
        let Some(id) = row.opt_int("repost_of") else { return Ok(Value::Null) };
        let channel = self.db.get("SELECT c.* FROM channels c JOIN messages m ON m.channel_id = c.id WHERE m.id = ?", p![id])?;
        Ok(match channel {
            Some(c) => json!({"messageId": id, "channelId": c.int("id"), "name": self.channel_name(&c)?, "pageOf": c.val("page_of")}),
            None => Value::Null,
        })
    }

    /// Своя страница; если её ещё нет, создаётся.
    fn my_page(&self, uid: i64) -> R<Row> {
        if let Some(page) = self.page_of(uid)? {
            return Ok(page);
        }
        let name = self.user_row(uid)?.str("display_name").to_string();
        self.db.tx(|| {
            let (_, id) = self.db.run(
                "INSERT INTO channels (name, kind, type, created_by, created_at, private, page_of) VALUES (?, 'text', 'channel', ?, ?, 0, ?)",
                p![name, uid, now_ms(), uid],
            )?;
            self.db.run("INSERT INTO channel_members (channel_id, user_id) VALUES (?, ?)", p![id, uid])?;
            Ok(())
        })?;
        let page = self.page_of(uid)?.ok_or_else(|| ApiError::new(500, "Внутренняя ошибка сервера"))?;
        self.announce(&page, &[uid])?;
        Ok(page)
    }

    /// Репост — копия поста на своей странице со ссылкой на первоисточник: удалят его, исчезнет и она.
    fn repost(&self, uid: i64, id: &Value) -> R<Value> {
        let (mut post, mut channel) = self.require_post(uid, id)?;
        if let Some(root) = post.opt_int("repost_of") {
            (post, channel) = self.require_post(uid, &json!(root))?;
        }
        let root = post.int("id");
        check_s(!channel.flag("private"), "Канал закрытый: его постами делиться нельзя", 403)?;
        check_s(!channel.is_null("page_of"), "Постами каналов делиться в ленте нельзя", 403)?;
        check(post.is_null("expires_at"), "Исчезающим постом поделиться нельзя")?;
        let extra: Value = post.opt_str("extra").and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null);
        check(extra["poll"].is_null(), "Опросом поделиться нельзя: голоса остались бы у автора")?;
        let page = self.my_page(uid)?;
        check(channel.int("id") != page.int("id"), "Этот пост и так на вашей странице")?;
        let same = self.db.get("SELECT 1 AS x FROM messages WHERE channel_id = ? AND repost_of = ?", p![page.int("id"), root])?;
        check(same.is_none(), "Вы уже поделились этим постом")?;
        check_s(self.user_row(uid)?.flag("is_owner") || self.flood.hit(&uid.to_string()), "Слишком часто. Подождите несколько секунд", 429)?;
        let (_, copy) = self.db.run(
            "INSERT INTO messages (channel_id, user_id, text, text_lower, created_at, file_id, forwarded_from, extra, repost_of) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            p![
                page.int("id"),
                uid,
                post.str("text"),
                post.str("text_lower"),
                now_ms(),
                post.opt_str("file_id").map(String::from),
                post.int("user_id"),
                post.opt_str("extra").map(String::from),
                root
            ],
        )?;
        let row = self.message_row(copy)?.ok_or_else(|| ApiError::new(500, "Внутренняя ошибка сервера"))?;
        let message = self.public_message(&row)?;
        self.to_channel(&page, &json!({"t": "message", "message": message}), None)?;
        self.push_message(&page, &message)?;
        self.notice(post.int("user_id"), "repost", uid, Some(root), None)?;
        Ok(json!({"message": message}))
    }

    /// Кого почитать: страницы людей, где есть посты и на которые человек ещё не подписан.
    fn suggest(&self, uid: i64) -> R<Vec<Value>> {
        let rows = self.db.all(
            &format!(
                "SELECT c.*, a.status AS about, (SELECT COUNT(*) FROM channel_members x WHERE x.channel_id = c.id) AS readers,
                    (SELECT MAX(id) FROM messages m WHERE m.channel_id = c.id) AS latest
                 FROM channels c JOIN users a ON a.id = c.created_by
                 WHERE c.type = 'channel' AND c.private = 0 AND a.banned = 0 AND latest IS NOT NULL AND {IN_FEED} AND c.created_by != ?1 AND NOT {MEMBER}
                   AND NOT EXISTS (SELECT 1 FROM blocks b WHERE (b.user_id = ?1 AND b.blocked_id = c.created_by) OR (b.blocked_id = ?1 AND b.user_id = c.created_by))
                 ORDER BY readers DESC, latest DESC LIMIT 8"
            ),
            p![uid],
        )?;
        rows.iter()
            .map(|c| {
                let mut brief = self.brief(c, uid)?;
                brief["about"] = if c.is_null("page_of") { json!("") } else { c.val("about") };
                Ok(brief)
            })
            .collect()
    }

    fn like_comment(&self, uid: i64, id: &Value) -> R<Value> {
        let row = self.visible_comment(uid, id)?;
        let cid = row.int("id");
        let (removed, _) = self.db.run("DELETE FROM comment_likes WHERE comment_id = ? AND user_id = ?", p![cid, uid])?;
        if removed == 0 {
            self.db.run("INSERT INTO comment_likes (comment_id, user_id) VALUES (?, ?)", p![cid, uid])?;
            self.notice(row.int("user_id"), "comment_like", uid, Some(row.int("message_id")), Some(cid))?;
        } else {
            self.unnotice("comment_like", uid, Some(row.int("message_id")), Some(cid))?;
        }
        let comment = public_comment(&self.comment_row(uid, &json!(cid))?);
        if let Some(channel) = self.channel_row(row.int("channel_id"))? {
            let event = json!({"t": "comment_likes", "id": cid, "messageId": row.int("message_id"), "likes": comment["likes"]});
            self.to_channel(&channel, &event, Some(uid))?;
        }
        Ok(json!({"comment": comment}))
    }

    fn brief(&self, channel: &Row, uid: i64) -> R<Value> {
        let id = channel.int("id");
        Ok(json!({
            "id": id, "name": self.channel_name(channel)?, "kind": "channel", "pageOf": channel.val("page_of"), "ownerId": channel.val("created_by"),
            "count": self.member_ids(id)?.len(), "joined": self.is_member(id, uid)?,
        }))
    }

    /// Название страницы человека — всегда его нынешнее имя.
    pub fn channel_name(&self, channel: &Row) -> R<String> {
        let owner = channel.opt_int("page_of").map(|id| self.user_row_opt(id)).transpose()?.flatten();
        Ok(owner.map_or_else(|| channel.str("name").to_string(), |u| u.str("display_name").to_string()))
    }

    fn page_of(&self, user_id: i64) -> R<Option<Row>> {
        self.db.get("SELECT * FROM channels WHERE page_of = ?", p![user_id])
    }

    fn feed(&self, uid: i64, req: &Value) -> R<Value> {
        let cursor = get(req, "cursor");
        check(cursor.is_null() || as_id(cursor).is_some(), "Неверный параметр cursor")?;
        let tab = get(req, "tab").as_str().unwrap_or("");
        let query = get(req, "q").as_str().unwrap_or("").trim().to_lowercase();
        check(tab != "search" || (2..=100).contains(&ulen(&query)), "Введите от 2 до 100 символов")?;
        let (rows, next) = feed_rows(&self.db, uid, tab, as_id(get(req, "userId")), &query, as_id(cursor), now_ms())?;
        let mut posts = Vec::new();
        for row in &rows {
            if let Some(channel) = self.channel_row(row.int("channel_id"))? {
                posts.push(json!({"message": self.public_message(row)?, "channel": self.brief(&channel, uid)?}));
            }
        }
        Ok(json!({"posts": posts, "next": next}))
    }
}

pub fn handle(ctx: &Arc<Ctx>, conn: &Arc<Conn>, t: &str, req: &Value) -> Option<R<Value>> {
    let uid = conn.user_id;
    Some(match t {
        "comments" => (|| {
            let (post, _) = ctx.require_post(uid, get(req, "messageId"))?;
            let before = get(req, "before");
            check(before.is_null() || as_id(before).is_some(), "Неверный параметр before")?;
            let rows = ctx.db.all(
                &format!("{COMMENT} WHERE k.message_id = ?2 AND k.id < ?3 ORDER BY k.id DESC LIMIT ?4"),
                p![uid, post.int("id"), as_id(before).unwrap_or(i64::MAX), COMMENTS_PAGE + 1],
            )?;
            let list: Vec<Value> = rows.iter().take(COMMENTS_PAGE as usize).rev().map(public_comment).collect();
            Ok(json!({"comments": list, "hasMore": rows.len() as i64 > COMMENTS_PAGE}))
        })(),
        "comment_add" => ctx.add_comment(uid, req),
        "comment_delete" => (|| {
            let row = ctx.visible_comment(uid, get(req, "id"))?;
            let channel = ctx.channel_row(row.int("channel_id"))?.ok_or_else(|| ApiError::new(404, "Канал не найден"))?;
            check_s(row.int("user_id") == uid || ctx.can_manage(&channel, uid)?, "Недостаточно прав", 403)?;
            Ok(json!({"count": ctx.drop_comment(row.int("id"))?}))
        })(),
        "comment_like" => ctx.like_comment(uid, get(req, "id")),
        "feed" => ctx.feed(uid, req),
        "suggest" => ctx.suggest(uid).map(|items| json!({"items": items})),
        "repost" => ctx.repost(uid, get(req, "messageId")),
        // Посты, которые человек действительно увидел на экране.
        "viewed" => (|| {
            for id in get(req, "ids").as_array().into_iter().flatten().take(50) {
                if let Ok((post, _)) = ctx.require_post(uid, id) {
                    if post.int("user_id") != uid {
                        ctx.db.run("INSERT OR IGNORE INTO post_views (message_id, user_id, at) VALUES (?, ?, ?)", p![post.int("id"), uid, now_ms()])?;
                    }
                }
            }
            Ok(empty())
        })(),
        "post" => (|| {
            let (post, channel) = ctx.require_post(uid, get(req, "messageId"))?;
            Ok(json!({"post": {"message": ctx.public_message(&post)?, "channel": ctx.brief(&channel, uid)?}}))
        })(),
        "page_info" => (|| {
            let user = as_id(get(req, "userId")).ok_or_else(|| ApiError::new(404, "Пользователь не найден"))?;
            ctx.user_row(user)?;
            let Some(page) = ctx.page_of(user)? else { return Ok(json!({"page": null, "posts": 0})) };
            let posts = ctx.db.get("SELECT COUNT(*) AS n FROM messages WHERE channel_id = ?", p![page.int("id")])?.map_or(0, |r| r.int("n"));
            Ok(json!({"page": ctx.brief(&page, uid)?, "posts": posts}))
        })(),
        "page_create" => (|| {
            let page = ctx.my_page(uid)?;
            Ok(json!({"channel": ctx.public_channel(&page, uid)?}))
        })(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feed_shows_only_what_the_person_may_see() {
        let dir = std::env::temp_dir().join(format!("lg-social-{}", now_ms()));
        let db = crate::db::open(&dir).unwrap();
        let now = 100 * DAY_MS;
        for name in ["author", "reader", "blocker", "banned"] {
            db.run(
                "INSERT INTO users (username, username_lower, display_name, pass_salt, pass_hash, color, created_at) VALUES (?, ?, ?, x'', x'', '#fff', 0)",
                p![name, name, name],
            )
            .unwrap();
        }
        db.run("UPDATE users SET banned = 1 WHERE id = 4", p![]).unwrap();
        db.run("INSERT INTO blocks (user_id, blocked_id) VALUES (3, 2)", p![]).unwrap();
        // 1 открытый автора, 2 закрытый автора, 3 группа, 4 канал заблокировавшего читателя, 5 страница автора, 6 канал забаненного
        for (kind, owner, private, page) in
            [("channel", 1, 0, None), ("channel", 1, 1, None), ("group", 1, 0, None), ("channel", 3, 0, None), ("channel", 1, 0, Some(1i64)), ("channel", 4, 0, None)]
        {
            let id = db
                .run("INSERT INTO channels (name, kind, type, created_by, created_at, private, page_of) VALUES ('x', 'text', ?, ?, 0, ?, ?)", p![kind, owner, private, page])
                .unwrap()
                .1;
            db.run("INSERT INTO messages (channel_id, user_id, text, text_lower, created_at) VALUES (?, ?, 'x', 'x', ?)", p![id, owner, now - 1]).unwrap();
        }
        // в ленте только страницы: каналы 1-4 и 6 делаем страницами, 7 остаётся обычным каналом
        for id in [1i64, 2, 3, 4, 6] {
            let name = format!("p{id}");
            db.run("INSERT INTO users (id, username, username_lower, display_name, pass_salt, pass_hash, color, created_at) VALUES (?, ?, ?, ?, x'', x'', '#fff', 0)", p![10 + id, name.clone(), name.clone(), name]).unwrap();
            db.run("UPDATE channels SET page_of = ? WHERE id = ?", p![10 + id, id]).unwrap();
        }
        db.run("INSERT INTO channels (name, kind, type, created_by, created_at, private) VALUES ('x', 'text', 'channel', 1, 0, 0)", p![]).unwrap();
        db.run("INSERT INTO messages (channel_id, user_id, text, text_lower, created_at) VALUES (7, 1, 'x', 'x', ?)", p![now - 1]).unwrap();
        let ids = |uid: i64, tab: &str, author: Option<i64>| -> Vec<i64> {
            feed_rows(&db, uid, tab, author, "x", None, now).unwrap().0.iter().map(|r| r.int("id")).collect()
        };
        assert_eq!(ids(2, "popular", None), vec![5, 1], "закрытое, группы, заблокировавшие и забаненные не видны");
        assert_eq!(ids(2, "following", None), Vec::<i64>::new());
        db.run("INSERT INTO channel_members (channel_id, user_id) VALUES (2, 2)", p![]).unwrap();
        assert_eq!(ids(2, "following", None), vec![2], "участнику закрытый канал виден");
        assert_eq!(ids(2, "page", Some(1)), vec![5]);
        assert_eq!(ids(2, "search", None), vec![5, 2, 1], "поиск не выдаёт группы и чужое закрытое");
        assert_eq!(ids(2, "videos", None), Vec::<i64>::new());
        db.run("INSERT INTO files (id, user_id, name, size, mime, created_at) VALUES ('v', 1, 'v', 1, 'video/mp4', 0)", p![]).unwrap();
        db.run("UPDATE messages SET file_id = 'v' WHERE id = 1", p![]).unwrap();
        assert_eq!(ids(2, "videos", None), vec![1]);
        db.run("UPDATE messages SET file_id = 'v' WHERE id = 5", p![]).unwrap();
        assert_eq!(ids(2, "videos", None), vec![5, 1]);
        db.run("INSERT INTO post_views (message_id, user_id, at) VALUES (5, 2, 0)", p![]).unwrap();
        assert_eq!(ids(2, "videos", None), vec![1, 5], "просмотренный ролик уходит вниз");
        db.run("DELETE FROM post_views", p![]).unwrap();
        db.run("UPDATE messages SET file_id = NULL WHERE id = 5", p![]).unwrap();
        db.run("INSERT INTO comments (message_id, user_id, text, created_at) VALUES (1, 2, 'да', 0)", p![]).unwrap();
        assert_eq!(ids(2, "popular", None), vec![1, 5], "обсуждаемое выше свежего");
        db.run("UPDATE channels SET page_of = NULL WHERE id = 1", p![]).unwrap();
        assert_eq!(ids(2, "popular", None), vec![5], "канал без страницы в ленту не попадает");
        db.run("UPDATE channels SET page_of = 11 WHERE id = 1", p![]).unwrap();
        db.run("DELETE FROM reactions", p![]).unwrap();
        db.run("DELETE FROM comments", p![]).unwrap();
        // лайк поднимает весь канал: у постов 100 и 101 иначе всё поровну
        db.run("INSERT INTO messages (id, channel_id, user_id, text, text_lower, created_at) VALUES (100, 5, 1, 'x', 'x', ?), (101, 1, 1, 'x', 'x', ?)", p![now - 1, now - 1]).unwrap();
        let above = || { let list = ids(2, "popular", None); list.iter().position(|&i| i == 100) < list.iter().position(|&i| i == 101) };
        assert!(!above(), "без лайков свежий выше");
        db.run("INSERT INTO reactions (message_id, user_id, emoji, created_at) VALUES (5, 2, 'x', 0)", p![]).unwrap();
        assert!(above(), "понравившийся канал выше");
        db.run("DELETE FROM messages WHERE id IN (100, 101)", p![]).unwrap();
        db.run("DELETE FROM reactions WHERE message_id = 5", p![]).unwrap();
        assert!(feed_rows(&db, 2, "нет такой", None, "", None, now).is_err());

        for _ in 0..FEED_PAGE + 5 {
            db.run("INSERT INTO messages (channel_id, user_id, text, text_lower, created_at) VALUES (1, 1, 'x', 'x', ?)", p![now - 1]).unwrap();
        }
        db.run("INSERT INTO channel_members (channel_id, user_id) VALUES (1, 2)", p![]).unwrap();
        for tab in ["popular", "following"] {
            let (mut seen, mut cursor) = (vec![], None);
            loop {
                let (rows, next) = feed_rows(&db, 2, tab, None, "", cursor, now).unwrap();
                seen.extend(rows.iter().map(|r| r.int("id")));
                cursor = next;
                if next.is_none() {
                    break;
                }
            }
            seen.sort();
            seen.dedup();
            assert_eq!(seen.len() as i64, FEED_PAGE + 7, "{tab}: при листании ничего не теряется и не повторяется");
        }
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }
}

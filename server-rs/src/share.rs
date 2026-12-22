//! Ссылки для тех, кого в Loomagram ещё нет: пост или страница человека открываются в браузере без входа.
//! В адресе короткая подпись: перебором номеров чужие посты не прочитать, открывается только то, чем поделились.
use crate::app::Ctx;
use crate::db::Row;
use crate::hub::Conn;
use crate::p;
use crate::util::*;
use serde_json::{json, Value};
use std::sync::Arc;

const SHOWN: i64 = 6;

fn esc(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// Веб-версия живёт на web.<домен>, а сайт и ссылки — на самом домене.
fn app_url(host: &str, query: &str) -> String {
    let bare = host.split(':').next().unwrap_or("");
    let public = bare.contains('.') && !bare.ends_with(".localhost") && bare.parse::<std::net::IpAddr>().is_err();
    if !public || host.starts_with("web.") {
        return format!("/?{query}");
    }
    let base = ["api.", "files.", "calls.", "www."].iter().find_map(|p| host.strip_prefix(p)).unwrap_or(host);
    format!("https://web.{base}/?{query}")
}

impl Ctx {
    fn share_mark(&self, what: &str, id: i64) -> R<String> {
        let secret = match self.setting("share_key") {
            Some(s) => s,
            None => {
                let s = random_hex(16);
                self.set_setting("share_key", &s)?;
                s
            }
        };
        Ok(sha256_hex(&format!("{secret}:{what}:{id}"))[..10].to_string())
    }

    fn share_path(&self, what: &str, id: i64) -> R<String> {
        Ok(format!("/{what}/{id}-{}", self.share_mark(what, id)?))
    }

    /// Пост, который можно показать всему интернету: из открытого канала незаблокированного человека.
    fn open_posts(&self, filter: &str, id: i64) -> R<Vec<Row>> {
        self.db.all(
            &format!(
                "SELECT m.* FROM messages m JOIN channels c ON c.id = m.channel_id JOIN users a ON a.id = m.user_id
                 WHERE c.type = 'channel' AND c.private = 0 AND a.banned = 0 AND m.expires_at IS NULL AND {filter} ORDER BY m.id DESC LIMIT {SHOWN}"
            ),
            p![id],
        )
    }

    fn post_html(&self, row: &Row) -> R<(String, String, String, Option<String>)> {
        let channel = self.channel_row(row.int("channel_id"))?.ok_or_else(|| ApiError::new(404, "Пост не найден"))?;
        let name = self.channel_name(&channel)?;
        let message = self.public_message(row)?;
        let text = message["text"].as_str().unwrap_or("").to_string();
        let file = &message["file"];
        let (id, mime) = (file["id"].as_str().unwrap_or(""), file["mime"].as_str().unwrap_or(""));
        let picture = mime.starts_with("image/").then(|| format!("/files/{id}"));
        let media = match &picture {
            Some(src) => format!("<img src=\"{}\" alt=\"\">", esc(src)),
            None if mime.starts_with("video/") => format!("<video src=\"/files/{}\" controls playsinline preload=\"metadata\"></video>", esc(id)),
            None => String::new(),
        };
        let likes: usize = message["reactions"].as_array().map_or(0, |l| l.iter().map(|r| r["userIds"].as_array().map_or(0, Vec::len)).sum());
        let html = format!(
            "<article><h2>{}</h2>{}{media}<p class=\"counts\">Реакции: {likes} · Комментарии: {}</p></article>",
            esc(&name),
            if text.is_empty() { String::new() } else { format!("<p class=\"text\">{}</p>", esc(&text)) },
            message["comments"].as_i64().unwrap_or(0)
        );
        Ok((name, text, html, picture))
    }

    /// Страница по ссылке. None — такого адреса нет или пост больше не открыт.
    pub fn share_page(&self, host: &str, pathname: &str) -> R<Option<String>> {
        let mut parts = pathname.trim_start_matches('/').splitn(2, '/');
        let (what, rest) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let Some((id, mark)) = rest.split_once('-') else { return Ok(None) };
        let Ok(id) = id.parse::<i64>() else { return Ok(None) };
        if !matches!(what, "p" | "u") || !safe_equal(mark, &self.share_mark(what, id)?) {
            return Ok(None);
        }
        let (title, about, body, picture, query) = if what == "p" {
            let Some(row) = self.open_posts("m.id = ?1", id)?.into_iter().next() else { return Ok(None) };
            let (name, text, html, picture) = self.post_html(&row)?;
            (name, text, html, picture, format!("post={id}"))
        } else {
            let Some(user) = self.user_row_opt(id)?.filter(|u| !u.flag("banned")) else { return Ok(None) };
            let name = user.str("display_name").to_string();
            let mut html = format!("<article class=\"who\"><h1>{}</h1><p class=\"counts\">@{}</p>", esc(&name), esc(user.str("username")));
            if !user.str("status").is_empty() {
                html += &format!("<p class=\"text\">{}</p>", esc(user.str("status")));
            }
            html += "</article>";
            for row in self.open_posts("c.page_of = ?1", id)? {
                html += &self.post_html(&row)?.2;
            }
            let picture = user.opt_str("avatar_file_id").map(|f| format!("/files/{f}"));
            (name, user.str("status").to_string(), html, picture, format!("user={id}"))
        };
        let image = picture.map_or(String::new(), |p| format!("<meta property=\"og:image\" content=\"https://{}{}\">", esc(host), esc(&p)));
        Ok(Some(format!(
            "<!DOCTYPE html><html lang=\"ru\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
             <title>{t} — Loomagram</title><meta name=\"robots\" content=\"noindex\"><meta property=\"og:title\" content=\"{t}\"><meta property=\"og:site_name\" content=\"Loomagram\">\
             <meta property=\"og:description\" content=\"{d}\">{image}<link rel=\"icon\" href=\"/phone/icon.png\"><style>{STYLE}</style></head><body>\
             <header><a href=\"/\">Loomagram</a><a class=\"go\" href=\"{url}\">Открыть</a></header><main>{body}\
             <section class=\"join\"><h2>Хотите ответить?</h2><p>Комментарии, реакции и подписки — в Loomagram. Работает прямо в браузере.</p><a class=\"go\" href=\"{url}\">Открыть в Loomagram</a></section></main></body></html>",
            t = esc(&title),
            d = esc(&clip(if about.is_empty() { "Пост в Loomagram" } else { &about }, 180)),
            url = esc(&app_url(host, &query)),
        )))
    }

    /// Приглашение друга: сразу в веб-версию, имя пригласившего едет в адресе.
    pub fn invite_target(&self, host: &str, name: &str) -> Option<String> {
        let ok = !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '-'));
        ok.then(|| app_url(host, &format!("ref={}", urlencoding::encode(name))))
    }
}

const STYLE: &str = "*{box-sizing:border-box}body{margin:0;background:#0f1012;color:#ececee;font:16px/1.5 'Segoe UI',system-ui,sans-serif}\
header{display:flex;align-items:center;justify-content:space-between;height:56px;padding:0 16px;border-bottom:1px solid #26282d;background:#121316}\
header a:first-child{color:#ececee;font-weight:600;text-decoration:none}main{max-width:600px;margin:0 auto;padding:0 16px 48px}\
article{padding:24px 0;border-bottom:1px solid #26282d}h1{font-size:20px;margin:0}h2{font-size:16px;margin:0 0 8px}\
.text{margin:0 0 12px;white-space:pre-wrap;overflow-wrap:anywhere}img,video{display:block;max-width:100%;max-height:640px;border-radius:8px}\
.counts{margin:12px 0 0;color:#868a93;font-size:14px}.who .counts{margin:4px 0 12px}.join{padding:32px 0}.join p{margin:0 0 16px;color:#b8bbc2}\
.go{display:inline-block;padding:7px 14px;border-radius:6px;background:#4a769f;color:#fff;font-size:14px;text-decoration:none}\
@media(prefers-color-scheme:light){body{background:#fafafb;color:#17181a}header{background:#fff;border-color:#e2e3e6}header a:first-child{color:#17181a}article{border-color:#e2e3e6}.counts{color:#676b73}.join p{color:#45484e}.go{background:#3f6c96}}";

pub fn handle(ctx: &Arc<Ctx>, conn: &Arc<Conn>, t: &str, req: &Value) -> Option<R<Value>> {
    if t != "share" {
        return None;
    }
    Some((|| {
        if let Some(user) = as_id(get(req, "userId")) {
            ctx.user_row(user)?;
            return Ok(json!({"path": ctx.share_path("u", user)?}));
        }
        let (post, channel) = ctx.require_post(conn.user_id, get(req, "messageId"))?;
        check(!channel.flag("private"), "Канал закрытый: его посты видят только участники")?;
        Ok(json!({"path": ctx.share_path("p", post.int("id"))?}))
    })())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_lead_to_the_web_version() {
        assert_eq!(app_url("loomagram.site", "post=1"), "https://web.loomagram.site/?post=1");
        assert_eq!(app_url("api.loomagram.site", "post=1"), "https://web.loomagram.site/?post=1");
        for local in ["web.loomagram.site", "127.0.0.1:47831", "web.localhost:47831", "localhost"] {
            assert_eq!(app_url(local, "a=b"), "/?a=b", "{local}");
        }
        assert_eq!(esc("<img onerror='x'>\"&"), "&lt;img onerror=&#39;x&#39;&gt;&quot;&amp;");
    }
}

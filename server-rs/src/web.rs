//! Веб-версия: сервер раздаёт тот же интерфейс, что и в программе, плюс мост для браузера.
//! На адресе web.* браузер получает программу, на основном адресе — сайт со скачиванием.
//! Проверкам и туннелю на «/» отвечает {"status":"ok"}. Поддомены api., calls., files. — тот же сервер.
use crate::app::Ctx;
use axum::body::Body;
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::Response;
use std::path::{Path, PathBuf};

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "wasm" => "application/wasm",
        "js" => "text/javascript; charset=utf-8",
        "mp3" => "audio/mpeg",
        "css" => "text/css; charset=utf-8",
        "png" => "image/png",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "json" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json; charset=utf-8",
        "woff2" => "font/woff2",
        "ico" => "image/x-icon",
        _ => "application/octet-stream",
    }
}

fn build_index(renderer: &Path) -> Vec<u8> {
    let mut html = std::fs::read_to_string(renderer.join("index.html")).unwrap_or_default();
    let mut swap = |from: &str, to: &str| {
        if html.contains(from) {
            html = html.replacen(from, to, 1);
        } else {
            eprintln!("[loomagram] веб-версия: в index.html нет «{from}»");
        }
    };
    swap(
        "initial-scale=1\"",
        "initial-scale=1, maximum-scale=1, viewport-fit=cover\">\n  <link rel=\"manifest\" href=\"/manifest.webmanifest\">\n  <meta name=\"theme-color\" content=\"#0b0b0c\">\n  <link rel=\"apple-touch-icon\" href=\"/phone/icon.png\">\n  <link rel=\"icon\" href=\"/phone/icon.png\">\n  <meta name=\"apple-mobile-web-app-capable\" content=\"yes\">\n  <meta name=\"mobile-web-app-capable\" content=\"yes\">\n  <meta name=\"apple-mobile-web-app-status-bar-style\" content=\"black-translucent\">\n  <meta name=\"apple-mobile-web-app-title\" content=\"Loomagram\"",
    );
    swap(
        "<link rel=\"stylesheet\" href=\"css/mono.css\">",
        "<link rel=\"stylesheet\" href=\"css/mono.css\">\n  <link rel=\"stylesheet\" href=\"phone/phone.css\">",
    );
    swap(
        "<script src=\"js/util.js\"></script>",
        "<script src=\"phone/ios.js\"></script>\n  <script src=\"phone/web-bridge.js\"></script>\n  <script src=\"js/util.js\"></script>",
    );
    swap("<script src=\"js/app.js\"></script>", "<script src=\"js/app.js\"></script>\n  <script src=\"phone/phone.js\"></script>");
    html.into_bytes()
}

/// Файл из папки, только внутри неё (как path.posix.normalize в Node: «..» выше корня не уходит).
fn inside(base: &Path, relative: &str) -> Option<PathBuf> {
    let mut parts: Vec<&str> = Vec::new();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p if p.contains('\\') || p.contains(':') => return None,
            p => parts.push(p),
        }
    }
    let mut file = base.to_path_buf();
    for p in parts {
        file.push(p);
    }
    file.is_file().then_some(file)
}

/// Политика безопасности страницы. Выполняются только скрипты с этого же сайта и те встроенные, что лежат в самой
/// странице на сервере (по их отпечатку). Внедрённый кем-то тег `<script>` или обработчик вроде `onerror=` браузер
/// не запустит, а отправить данные на чужой адрес странице некуда.
fn csp(html: &str) -> String {
    use base64::Engine;
    use sha2::{Digest, Sha256};
    static INLINE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?s)<script(\s[^>]*)?>(.*?)</script>").unwrap());
    let mut scripts = String::from("'self' 'wasm-unsafe-eval'");
    // браузер перед расчётом отпечатка заменяет CRLF на LF
    let html = html.replace("\r\n", "\n");
    for c in INLINE.captures_iter(&html) {
        let attributes = c.get(1).map_or("", |m| m.as_str());
        let body = c.get(2).map_or("", |m| m.as_str());
        if !attributes.contains("src=") && !body.is_empty() {
            let hash = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(body.as_bytes()));
            scripts.push_str(&format!(" 'sha256-{hash}'"));
        }
    }
    // виджеты эфира берут события у TikFinity на том же компьютере; другим страницам туда нельзя
    let local = if html.contains("new WebSocket('ws://localhost:21213/')") { " ws://localhost:21213" } else { "" };
    format!(
        "default-src 'self'; script-src {scripts}; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; \
         media-src 'self' blob: data: https:; connect-src 'self' wss:{local}; font-src 'self' data:; worker-src 'self' blob:; \
         object-src 'none'; frame-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'"
    )
}

pub fn send(method: &Method, status: StatusCode, body: Vec<u8>, kind: &str, cache: &str) -> Response {
    let len = body.len();
    let policy = if kind.starts_with("text/html") { csp(&String::from_utf8_lossy(&body)) } else { "default-src 'none'; frame-ancestors 'none'".to_string() };
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, kind)
        .header(header::CONTENT_LENGTH, len)
        .header(header::CACHE_CONTROL, cache)
        .header("X-Content-Type-Options", "nosniff")
        // страницу нельзя встроить в чужой сайт (кликджекинг), а адрес с ключом не уходит на сторонние сайты
        .header("X-Frame-Options", "DENY")
        .header("Content-Security-Policy", policy)
        .header("Cross-Origin-Opener-Policy", "same-origin")
        .header("Permissions-Policy", "camera=(self), microphone=(self), display-capture=(self), geolocation=(), payment=(), usb=(), serial=(), bluetooth=()")
        .header("Referrer-Policy", "no-referrer")
        .header("Strict-Transport-Security", "max-age=31536000")
        .body(if method == Method::HEAD { Body::empty() } else { Body::from(body) })
        .unwrap()
}

impl Ctx {
    /// Some(ответ), если запрос — к веб-версии или сайту.
    pub fn serve_web(&self, method: &Method, headers: &HeaderMap, pathname: &str) -> Option<Response> {
        if method != Method::GET && method != Method::HEAD {
            return None;
        }
        let renderer = self.assets.join("renderer");
        let web = self.assets.join("web");
        let site = web.join("site");
        let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("").to_lowercase();
        let app_host = host.starts_with("web.");
        let accept = headers.get(header::ACCEPT).and_then(|h| h.to_str().ok()).unwrap_or("");
        if pathname == "/" || pathname == "/index.html" {
            if pathname == "/" && !accept.contains("text/html") {
                return None; // это проверка, не браузер
            }
            let html = if app_host {
                self.web_index.get_or_init(|| build_index(&renderer))
            } else {
                self.site_index.get_or_init(|| std::fs::read(site.join("index.html")).unwrap_or_default())
            };
            return Some(send(method, StatusCode::OK, html.clone(), "text/html; charset=utf-8", "private, no-cache"));
        }
        if pathname == "/web.json" {
            // код доступа и так есть в каждой раздаваемой программе: веб-версии он нужен для входа
            let body = serde_json::json!({"accessToken": self.identity.access_token, "publicKey": self.identity.public_key}).to_string().into_bytes();
            return Some(send(method, StatusCode::OK, body, "application/json; charset=utf-8", "no-store"));
        }
        // веб-версия на Rust: пока рядом со старой, по своему адресу
        if pathname == "/rust" {
            return Some(Response::builder().status(StatusCode::MOVED_PERMANENTLY).header(header::LOCATION, "/rust/").body(Body::empty()).unwrap());
        }
        if let Some(rest) = pathname.strip_prefix("/rust/") {
            let file = inside(&self.assets.join("webapp"), if rest.is_empty() { "index.html" } else { rest })?;
            let bytes = std::fs::read(&file).ok()?;
            return Some(send(method, StatusCode::OK, bytes, content_type(&file), "private, no-cache"));
        }
        if pathname == "/overlay" || pathname == "/overlay/" {
            let bytes = std::fs::read(web.join("overlay").join("index.html")).ok()?;
            return Some(send(method, StatusCode::OK, bytes, "text/html; charset=utf-8", "no-store"));
        }
        // служебный скрипт уведомлений обязан лежать в корне: иначе браузер не даст ему весь сайт
        if pathname == "/sw.js" {
            let bytes = std::fs::read(web.join("sw.js")).ok()?;
            return Some(send(method, StatusCode::OK, bytes, "text/javascript; charset=utf-8", "no-cache"));
        }
        let pathname = if pathname == "/manifest.webmanifest" { "/phone/manifest.webmanifest" } else { pathname };
        let file = if let Some(rest) = pathname.strip_prefix("/site/") {
            inside(&site, rest)
        } else if let Some(rest) = pathname.strip_prefix("/overlay/") {
            inside(&web.join("overlay"), rest)
        } else if let Some(rest) = pathname.strip_prefix("/phone/") {
            inside(&web, rest)
        } else if ["/css/", "/js/", "/fonts/", "/img/"].iter().any(|p| pathname.starts_with(p)) {
            inside(&renderer, &pathname[1..])
        } else {
            None
        }?;
        let bytes = std::fs::read(&file).ok()?;
        Some(send(method, StatusCode::OK, bytes, content_type(&file), "private, no-cache"))
    }
}

#[cfg(test)]
mod csp_tests {
    use super::csp;

    #[test]
    fn only_the_pages_own_scripts_are_allowed() {
        let policy = csp("<script src=\"js/a.js\"></script><script>let a = 1;</script>");
        assert!(policy.contains("script-src 'self' 'wasm-unsafe-eval' 'sha256-"));
        assert_eq!(policy.matches("sha256-").count(), 1);
        assert!(!policy.contains("unsafe-inline' 'sha") && !policy.split("script-src").nth(1).unwrap().split(';').next().unwrap().contains("unsafe-inline"));
        assert_eq!(csp("<script>a()\r\nb()</script>"), csp("<script>a()\nb()</script>"));
    }
}

#[cfg(test)]
mod widget_csp_tests {
    #[test]
    fn only_stream_widgets_may_reach_tikfinity() {
        assert!(super::csp("<script>new WebSocket('ws://localhost:21213/')</script>").contains("connect-src 'self' wss: ws://localhost:21213;"));
        assert!(super::csp("<p>обычная страница</p>").contains("connect-src 'self' wss:; "));
    }
}

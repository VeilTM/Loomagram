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

fn send(method: &Method, status: StatusCode, body: Vec<u8>, kind: &str, cache: &str) -> Response {
    let len = body.len();
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, kind)
        .header(header::CONTENT_LENGTH, len)
        .header(header::CACHE_CONTROL, cache)
        .header("X-Content-Type-Options", "nosniff")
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

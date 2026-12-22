//! HTTP: вход по почте, загрузка и выдача файлов, веб-версия, проверка «жив ли сервер».
use crate::app::Ctx;
use crate::util::*;
use axum::body::Body;
use axum::extract::{ConnectInfo, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

const MAX_JSON: usize = 16 * 1024;
const JSON_TIMEOUT: Duration = Duration::from_secs(15);
static NONCE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[0-9a-fA-F]{64}$").unwrap());

pub fn send_json(status: u16, value: &Value) -> Response {
    let body = value.to_string();
    Response::builder()
        .status(StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR))
        .header(header::CONTENT_TYPE, "application/json; charset=utf-8")
        .header(header::CONTENT_LENGTH, body.len())
        .header(header::CACHE_CONTROL, "no-store")
        .header("X-Content-Type-Options", "nosniff")
        .body(Body::from(body))
        .unwrap()
}

/// Cloudflare сообщает, по какому протоколу пришёл человек. Без этого заголовка (домашняя сеть) не трогаем.
fn is_plain_http(headers: &HeaderMap) -> bool {
    headers.get("cf-visitor").and_then(|h| h.to_str().ok()).map_or(false, |v| v.contains("\"scheme\":\"http\""))
}

fn is_loopback(addr: &SocketAddr) -> bool {
    match addr.ip() {
        std::net::IpAddr::V4(v) => v.is_loopback(),
        std::net::IpAddr::V6(v) => v.is_loopback() || v.to_ipv4_mapped().map_or(false, |m| m.is_loopback()),
    }
}

/// Адрес клиента; заголовку туннеля верим только с loopback-сокета.
pub fn client_ip(addr: &SocketAddr, headers: &HeaderMap) -> String {
    if is_loopback(addr) {
        if let Some(f) = headers.get("cf-connecting-ip").and_then(|h| h.to_str().ok()) {
            if f.parse::<std::net::IpAddr>().is_ok() {
                return f.to_string();
            }
        }
    }
    addr.ip().to_string()
}

/// Запрос с самого ПК хоста: loopback и без следов туннеля или прокси.
pub fn is_local(addr: &SocketAddr, headers: &HeaderMap) -> bool {
    is_loopback(addr) && !headers.contains_key("cf-connecting-ip") && !headers.contains_key("x-forwarded-for")
}

async fn read_json(body: Body) -> R<Value> {
    let bytes = tokio::time::timeout(JSON_TIMEOUT, axum::body::to_bytes(body, MAX_JSON))
        .await
        .map_err(|_| ApiError::new(400, "Запрос прерван"))?
        .map_err(|_| ApiError::new(413, "Слишком большой запрос"))?;
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(v) if v.is_object() => Ok(v),
        _ => Err(ApiError::new(400, "Неверный формат запроса")),
    }
}

async fn route(ctx: &Arc<Ctx>, addr: SocketAddr, method: Method, uri: Uri, headers: HeaderMap, body: Body) -> R<Response> {
    let raw = uri.path_and_query().map(|p| p.as_str()).unwrap_or("/");
    let target = format!("/{}", raw.trim_start_matches('/'));
    let url = url_parts(&target);
    let pathname = url.0.as_str();

    if method == Method::OPTIONS {
        return Ok(Response::builder()
            .status(204)
            .header("Access-Control-Allow-Methods", "GET, HEAD, POST, OPTIONS")
            .header("Access-Control-Allow-Headers", "Authorization, Content-Type, X-File-Name, Range")
            .header("Access-Control-Max-Age", "86400")
            .body(Body::empty())
            .unwrap());
    }

    // Зашедших через Cloudflare по незащищённому http отправляем на https: иначе вход и токен шли бы открытым текстом.
    if matches!(method, Method::GET | Method::HEAD) && is_plain_http(&headers) {
        if let Some(host) = headers.get(header::HOST).and_then(|h| h.to_str().ok()) {
            return Ok(Response::builder().status(301).header(header::LOCATION, format!("https://{host}{target}")).body(Body::empty()).map_err(|_| ApiError::new(400, "Неверный адрес"))?);
        }
    }

    // Браузер получает веб-версию; проверки «жив ли сервер» — {"status":"ok"}.
    if let Some(r) = ctx.serve_web(&method, &headers, pathname) {
        return Ok(r);
    }
    if (method == Method::GET || method == Method::HEAD) && (pathname == "/" || pathname == "/health") {
        return Ok(send_json(200, &json!({"status": "ok"})));
    }
    let ip = client_ip(&addr, &headers);

    if method == Method::GET && pathname == "/api/hello" {
        check_s(ctx.hellos.hit(&ip), "Слишком много запросов", 429)?;
        let nonce = url.1.iter().find(|(k, _)| k == "nonce").map(|(_, v)| v.as_str()).unwrap_or("");
        check(NONCE.is_match(nonce), "Неверный nonce")?;
        let sig = ctx.identity.sign_hello(nonce);
        return Ok(send_json(200, &json!({"app": "vibegram", "version": 1, "sig": sig})));
    }
    if method == Method::POST && matches!(pathname, "/api/code" | "/api/login" | "/api/register") {
        // /api/register зовут только прежние программы: login ответит им «обновите»
        let local = is_local(&addr, &headers);
        let request = read_json(body).await?;
        if pathname == "/api/code" {
            let (email, code) = ctx.code_prepare(&request, &ip, local)?;
            if !ctx.mail_configured() {
                ctx.code_failed(&email, &code);
                return Err(ApiError::new(503, "На сервере не настроена почта для писем с кодом"));
            }
            if let Err(error) = ctx.send_code(&email, &code).await {
                ctx.code_failed(&email, &code);
                eprintln!("[loomagram] mail {error}");
                return Err(ApiError::new(503, "Не получилось отправить письмо. Попробуйте ещё раз")); // не 502: его туннель подменяет своей страницей
            }
            return Ok(send_json(200, &json!({"ok": true})));
        }
        return Ok(send_json(200, &ctx.login(request, ip, local).await?));
    }
    // Монитор в меню сервера: только с самого компьютера (не через туннель) и только числа.
    if method == Method::GET && pathname == "/local/stats" {
        check_s(is_local(&addr, &headers), "Нет доступа", 403)?;
        let _g = ctx.lock();
        return Ok(send_json(200, &crate::monitor::snapshot(ctx)?));
    }
    if method == Method::POST && pathname == "/api/logout" {
        check_s(ctx.hellos.hit(&ip), "Слишком много запросов", 429)?;
        let request = read_json(body).await?;
        let _g = ctx.lock();
        ctx.drop_session(request["token"].as_str().unwrap_or(""))?;
        return Ok(send_json(200, &json!({"ok": true})));
    }
    // Настройки виджетов видны на эфире, поэтому читаются без ключа; менять их можно только с ключом (/overlay/widgets).
    if method == Method::GET && pathname == "/overlay/config" {
        let _g = ctx.lock();
        return Ok(send_json(200, &crate::promo::widgets(&ctx.db)?));
    }
    // Оверлей для эфира: состояние слива промокода и розыгрыша, кнопки управления, участники из чата. Ключ в адресе знает только владелец.
    if matches!(method, Method::GET | Method::POST) && matches!(pathname, "/overlay/state" | "/overlay/drop" | "/overlay/raffle" | "/overlay/enter" | "/overlay/widgets") {
        let param = |name: &str| url.1.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
        let wanted = crate::promo::overlay_key(&ctx.db)?;
        use subtle::ConstantTimeEq;
        // с верным ключом лимита нет: оверлей опрашивает сервер каждую секунду; ошибки с неверным ключом считаются
        if !bool::from(param("key").unwrap_or_default().as_bytes().ct_eq(wanted.as_bytes())) {
            check_s(ctx.hellos.hit(&ip), "Слишком много запросов", 429)?;
            return Err(ApiError::new(403, "Нет доступа"));
        }
        let now = now_ms();
        let _g = ctx.lock();
        return match pathname {
            "/overlay/state" => Ok(send_json(200, &crate::promo::state(&ctx.db, now)?)),
            "/overlay/widgets" => Ok(send_json(200, &crate::promo::save_widgets(&ctx.db, param)?)),
            "/overlay/drop" if param("action").as_deref() == Some("stop") => {
                crate::promo::stop_drop(&ctx.db, now)?;
                Ok(send_json(200, &json!({"ok": true})))
            }
            "/overlay/drop" => {
                let seconds = param("seconds").and_then(|v| v.parse().ok()).unwrap_or(30);
                let started = crate::promo::launch_drop(&ctx.db, param("code").as_deref(), seconds, now)?;
                Ok(send_json(200, &json!({"ok": true, "drop": started})))
            }
            "/overlay/raffle" => {
                let winner = crate::raffle::control(&ctx.db, param("action").as_deref().unwrap_or(""), now)?;
                if let Some(user) = winner {
                    let _ = ctx.announce_user(user);
                }
                Ok(send_json(200, &json!({"ok": true, "raffle": crate::raffle::state(&ctx.db, now)?})))
            }
            _ => Ok(send_json(200, &crate::raffle::enter(&ctx.db, param("nick").as_deref().unwrap_or(""), param("from").as_deref().unwrap_or(""), now)?)),
        };
    }
    // Телефон владельца пересылает сюда уведомление банка о переводе; ключ в адресе знает только владелец.
    if method == Method::POST && pathname == "/pay/hook" {
        check_s(ctx.hellos.hit(&ip), "Слишком много запросов", 429)?;
        let given = url.1.iter().find(|(k, _)| k == "key").map(|(_, v)| v.as_str()).unwrap_or("");
        let wanted = ctx.setting("hook_key").unwrap_or_default();
        use subtle::ConstantTimeEq;
        check_s(!wanted.is_empty() && bool::from(given.as_bytes().ct_eq(wanted.as_bytes())), "Нет доступа", 403)?;
        let bytes = tokio::time::timeout(JSON_TIMEOUT, axum::body::to_bytes(body, 8 * 1024))
            .await
            .map_err(|_| ApiError::new(400, "Запрос прерван"))?
            .map_err(|_| ApiError::new(413, "Слишком большой запрос"))?;
        let raw = String::from_utf8_lossy(&bytes).to_string();
        // допускаем и просто текст, и JSON с полем text/message/body
        let text = serde_json::from_str::<Value>(&raw)
            .ok()
            .and_then(|v| ["text", "message", "body", "content"].iter().find_map(|k| v[*k].as_str().map(String::from)))
            .unwrap_or(raw);
        let _g = ctx.lock();
        return Ok(send_json(200, &json!({"ok": true, "result": ctx.take_transfer(&text)})));
    }
    // Приглашение и ссылки на посты: открываются без входа.
    if matches!(method, Method::GET | Method::HEAD) && ["/p/", "/u/", "/i/"].iter().any(|p| pathname.starts_with(p)) {
        check_s(ctx.shares.hit(&ip), "Слишком много запросов", 429)?;
        let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("").to_lowercase();
        if let Some(name) = pathname.strip_prefix("/i/") {
            let name = urlencoding::decode(name).map(|n| n.into_owned()).unwrap_or_default();
            let target = ctx.invite_target(&host, &name).ok_or_else(|| ApiError::new(404, "Приглашение не найдено"))?;
            return Ok(Response::builder().status(302).header(header::LOCATION, target).header(header::CACHE_CONTROL, "no-store").body(Body::empty()).unwrap());
        }
        let page = {
            let _g = ctx.lock();
            ctx.share_page(&host, pathname)?
        };
        let (status, html) = match page {
            Some(html) => (StatusCode::OK, html),
            None => (StatusCode::NOT_FOUND, "<!DOCTYPE html><html lang=\"ru\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>Loomagram</title><body style=\"font:16px/1.5 system-ui;max-width:600px;margin:48px auto;padding:0 16px\"><h1 style=\"font-size:20px\">Пост не найден</h1><p>Его удалили или ссылка неполная.</p><p><a href=\"/\">На главную</a></p>".to_string()),
        };
        return Ok(crate::web::send(&method, status, html.into_bytes(), "text/html; charset=utf-8", "no-store"));
    }
    // Фоновая служба Android слушает здесь уведомления, пока приложение закрыто.
    if method == Method::GET && pathname == "/api/push/stream" {
        check_s(ctx.shares.hit(&ip), "Слишком много запросов", 429)?;
        let token = headers.get(header::AUTHORIZATION).and_then(|h| h.to_str().ok()).and_then(|h| h.strip_prefix("Bearer ")).unwrap_or("");
        let user = {
            let _g = ctx.lock();
            ctx.session_user(token)?.filter(|u| !u.flag("banned"))
        };
        let user = user.ok_or_else(|| ApiError::new(401, "Требуется вход"))?;
        return Ok(Response::builder()
            .header(header::CONTENT_TYPE, "application/x-ndjson; charset=utf-8")
            .header(header::CACHE_CONTROL, "no-store, no-transform")
            .body(crate::push::stream(ctx, user.int("id")))
            .unwrap());
    }
    if method == Method::POST && pathname == "/api/upload" {
        let token = headers
            .get(header::AUTHORIZATION)
            .and_then(|h| h.to_str().ok())
            .and_then(|h| h.strip_prefix("Bearer "))
            .filter(|t| !t.is_empty() && !t.contains(char::is_whitespace))
            .map(String::from);
        let user = {
            let _g = ctx.lock();
            match token {
                Some(t) => ctx.session_user(&t)?,
                None => None,
            }
        };
        let user = user.ok_or_else(|| ApiError::new(401, "Требуется вход"))?;
        return Ok(send_json(200, &ctx.upload(user, &headers, body).await?));
    }
    if (method == Method::GET || method == Method::HEAD) && pathname.starts_with("/files/") {
        return ctx.download(&method, &headers, &pathname["/files/".len()..]).await;
    }
    Err(ApiError::new(404, "Не найдено"))
}

/// (путь, параметры запроса)
fn url_parts(target: &str) -> (String, Vec<(String, String)>) {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let params = query
        .split('&')
        .filter(|s| !s.is_empty())
        .map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            let dec = |s: &str| urlencoding::decode(&s.replace('+', " ")).map(|c| c.into_owned()).unwrap_or_default();
            (dec(k), dec(v))
        })
        .collect();
    (path.to_string(), params)
}

pub async fn handle(
    State(ctx): State<Arc<Ctx>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    request: Request<Body>,
) -> Response {
    let (parts, body) = request.into_parts();
    let mut response = match route(&ctx, addr, parts.method, parts.uri, parts.headers, body).await {
        Ok(r) => r,
        Err(error) => {
            let message = if error.status >= 500 && error.message.is_empty() { "Внутренняя ошибка сервера".into() } else { error.message };
            send_json(error.status, &json!({"error": message})).into_response()
        }
    };
    let h = response.headers_mut();
    h.insert("Access-Control-Allow-Origin", HeaderValue::from_static("*"));
    h.insert(
        "Access-Control-Expose-Headers",
        HeaderValue::from_static("Accept-Ranges, Content-Disposition, Content-Length, Content-Range"),
    );
    response
}

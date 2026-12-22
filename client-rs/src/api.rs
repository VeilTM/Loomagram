//! HTTP-часть протокола: проверка сервера, вход по коду из письма, файлы.
use crate::invite;
use once_cell::sync::Lazy;
use rand::RngCore;
use serde_json::{json, Value};
use std::time::Duration;

static HTTP: Lazy<reqwest::Client> = Lazy::new(|| {
    #[cfg(target_arch = "wasm32")]
    return reqwest::Client::new();
    #[cfg(not(target_arch = "wasm32"))]
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .user_agent("Loomagram-desktop")
        .build()
        .expect("http")
});

pub fn base(url: &str) -> String {
    url.trim().trim_end_matches('/').to_string()
}

/// Понятная причина, если вместо ответа сервера пришла страница-заглушка (туннель или сервер выключены).
fn down(status: u16) -> String {
    match status {
        530 | 502 | 503 | 504 | 521 | 522 | 523 | 524 => {
            "Сервер сейчас недоступен: он выключен или не подключён к интернету. Включите его на компьютере сервера и попробуйте снова.".into()
        }
        404 => "По этому адресу нет сервера Loomagram. Проверьте адрес.".into(),
        _ => format!("Сервер ответил не так, как ожидалось (код {status})."),
    }
}

pub fn ws_url(url: &str) -> String {
    let url = base(url);
    format!("{}/ws", if let Some(rest) = url.strip_prefix("https://") { format!("wss://{rest}") } else { format!("ws://{}", url.trim_start_matches("http://")) })
}

/// Адрес годен, только если сервер подписал наш случайный nonce ключом из приглашения.
pub async fn probe(url: &str, public_key: &str) -> Result<(), String> {
    let mut raw = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut raw);
    let nonce = hex::encode(raw);
    let res = HTTP
        .get(format!("{}/api/hello?nonce={nonce}", base(url)))
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .map_err(|_| format!("Сервер {} сейчас не отвечает. Проверьте, что он включён.", base(url)))?;
    let status = res.status().as_u16();
    let body: Value = res.json().await.map_err(|_| down(status))?;
    let sig = body.get("sig").and_then(Value::as_str).unwrap_or("");
    if body.get("app").and_then(Value::as_str) != Some("vibegram") || !invite::verify_hello(public_key, &nonce, sig) {
        return Err("По этому адресу отвечает другой сервер: ключ из приглашения не совпал".into());
    }
    Ok(())
}

async fn post(url: &str, route: &str, body: Value) -> Result<Value, String> {
    let res = HTTP
        .post(format!("{}{route}", base(url)))
        .timeout(Duration::from_secs(20))
        .json(&body)
        .send()
        .await
        .map_err(|_| "Нет связи с сервером".to_string())?;
    let ok = res.status().is_success();
    let status = res.status().as_u16();
    let value: Value = res.json().await.map_err(|_| down(status))?;
    if ok {
        Ok(value)
    } else {
        Err(value.get("error").and_then(Value::as_str).unwrap_or("Ошибка сервера").to_string())
    }
}

/// Выход: сервер забывает токен. Ошибки не важны — локально мы выходим в любом случае.
pub async fn logout(url: &str, token: &str) {
    let _ = post(url, "/api/logout", json!({ "token": token })).await;
}

pub async fn send_code(url: &str, access_token: &str, email: &str) -> Result<(), String> {
    post(url, "/api/code", json!({ "email": email, "accessToken": access_token })).await.map(|_| ())
}

pub enum Login {
    Done { token: String },
    NeedName,
}

pub async fn login(url: &str, access_token: &str, email: &str, code: &str, username: Option<&str>) -> Result<Login, String> {
    let mut body = json!({ "email": email, "code": code, "accessToken": access_token, "device": crate::ui_packs::device() });
    if let Some(name) = username.filter(|n| !n.is_empty()) {
        body["username"] = json!(name);
    }
    let res = post(url, "/api/login", body).await?;
    if res.get("needName").and_then(Value::as_bool) == Some(true) {
        return Ok(Login::NeedName);
    }
    res.get("token").and_then(Value::as_str).map(|t| Login::Done { token: t.into() }).ok_or_else(|| "Сервер не вернул токен".into())
}

pub async fn upload(url: &str, token: &str, name: &str, mime: &str, bytes: Vec<u8>) -> Result<Value, String> {
    let res = HTTP
        .post(format!("{}/api/upload", base(url)))
        .timeout(Duration::from_secs(600))
        .bearer_auth(token)
        .header("X-File-Name", urlencoding::encode(name).to_string())
        .header("Content-Type", if mime.is_empty() { "application/octet-stream" } else { mime })
        .body(bytes)
        .send()
        .await
        .map_err(|_| "Не удалось загрузить файл".to_string())?;
    let ok = res.status().is_success();
    let status = res.status().as_u16();
    let value: Value = res.json().await.map_err(|_| down(status))?;
    if !ok {
        return Err(value.get("error").and_then(Value::as_str).unwrap_or("Файл не принят").to_string());
    }
    value.get("file").cloned().ok_or_else(|| "Сервер не вернул файл".into())
}

pub async fn download(url: &str, file_id: &str) -> Result<Vec<u8>, String> {
    if file_id.len() != 32 || !file_id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Неверный файл".into());
    }
    let res = HTTP
        .get(format!("{}/files/{file_id}", base(url)))
        .timeout(Duration::from_secs(600))
        .send()
        .await
        .map_err(|_| "Не удалось скачать файл".to_string())?;
    if !res.status().is_success() {
        return Err("Файл не найден".into());
    }
    res.bytes().await.map(|b| b.to_vec()).map_err(|_| "Файл скачался не полностью".into())
}

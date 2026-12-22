//! Уведомления, когда приложение закрыто: Web Push в браузер (RFC 8291 и 8292) и поток для фоновой службы Android.
//! Тому, кто прямо сейчас смотрит в открытую программу, ничего не шлём.
use crate::app::Ctx;
use crate::hub::Conn;
use crate::p;
use crate::util::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use hkdf::Hkdf;
use p256::ecdsa::{signature::Signer, Signature, SigningKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::{PublicKey, SecretKey};
use serde_json::{json, Value};
use sha2::Sha256;
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;

const MAX_SUBS: i64 = 10;
/// Адрес присылает клиент, а стучится по нему сервер: пускаем только к настоящим службам пушей.
const SERVICES: [&str; 4] = ["fcm.googleapis.com", ".push.services.mozilla.com", ".push.apple.com", ".notify.windows.com"];

fn service_origin(endpoint: &str) -> Option<String> {
    let host = endpoint.strip_prefix("https://")?.split(['/', '?', '#']).next()?;
    let plain = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    let known = SERVICES.iter().any(|s| if s.starts_with('.') { host.ends_with(s) } else { host == *s });
    (plain && known && endpoint.len() <= 1000).then(|| format!("https://{host}"))
}

/// Тело уведомления, которое прочтёт только браузер получателя.
fn encrypt(text: &[u8], their_key: &[u8], auth: &[u8], ours: &SecretKey, salt: &[u8; 16]) -> Option<Vec<u8>> {
    use aes_gcm::{aead::Aead, Aes128Gcm, KeyInit};
    let theirs = PublicKey::from_sec1_bytes(their_key).ok()?;
    let our_key = ours.public_key().to_encoded_point(false);
    let shared = p256::ecdh::diffie_hellman(ours.to_nonzero_scalar(), theirs.as_affine());
    let mut info = b"WebPush: info\0".to_vec();
    info.extend_from_slice(their_key);
    info.extend_from_slice(our_key.as_bytes());
    let (mut seed, mut key, mut nonce) = ([0u8; 32], [0u8; 16], [0u8; 12]);
    Hkdf::<Sha256>::new(Some(auth), shared.raw_secret_bytes()).expand(&info, &mut seed).ok()?;
    let derived = Hkdf::<Sha256>::new(Some(salt), &seed);
    derived.expand(b"Content-Encoding: aes128gcm\0", &mut key).ok()?;
    derived.expand(b"Content-Encoding: nonce\0", &mut nonce).ok()?;
    let sealed = Aes128Gcm::new_from_slice(&key).ok()?.encrypt(&nonce.into(), [text, &[2]].concat().as_slice()).ok()?;
    Some([salt.as_slice(), &4096u32.to_be_bytes(), &[65], our_key.as_bytes(), &sealed].concat())
}

impl Ctx {
    /// Ключ, по которому службы пушей узнают этот сервер. Создаётся один раз: со сменой все подписки пропадут.
    fn push_key(&self) -> R<SecretKey> {
        if let Some(key) = self.setting("push_key").and_then(|k| B64.decode(k).ok()).and_then(|b| SecretKey::from_slice(&b).ok()) {
            return Ok(key);
        }
        let key = SecretKey::random(&mut rand::rngs::OsRng);
        self.set_setting("push_key", &B64.encode(key.to_bytes()))?;
        Ok(key)
    }

    /// Уведомить человека, если он сейчас не смотрит в программу.
    pub fn push_user(&self, user_id: i64, title: &str, body: &str, tag: &str, url: &str) {
        if self.hub.is_active(user_id) {
            return;
        }
        if let Some(queue) = self.push_queue.get() {
            let _ = queue.send((user_id, json!({"title": clip(title, 80), "body": clip(body, 180), "tag": tag, "url": url})));
        }
    }

    /// Новое сообщение — всем в чате, кроме автора и тех, кто отключил звук (но упоминание пройдёт).
    pub fn push_message(&self, channel: &crate::db::Row, message: &Value) -> R<()> {
        let (id, author) = (channel.int("id"), message["userId"].as_i64().unwrap_or(0));
        let name = self.user_row(author)?.str("display_name").to_string();
        let text = message["text"].as_str().unwrap_or("");
        let kind = |k: &str| !message[k].is_null();
        // зашифрованное сервер прочитать не может, поэтому в личке только «Новое сообщение»
        let what = if kind("enc") {
            "Новое сообщение".to_string()
        } else if !text.is_empty() {
            text.to_string()
        } else if kind("poll") {
            "Опрос".into()
        } else if kind("sticker") {
            "Стикер".into()
        } else {
            match (message["media"].as_str(), message["file"]["mime"].as_str().unwrap_or("")) {
                (Some("voice"), _) => "Голосовое сообщение".into(),
                (Some(_), _) => "Кружок".into(),
                (_, mime) if mime.starts_with("image/") => "Фото".into(),
                (_, mime) if mime.starts_with("video/") => "Видео".into(),
                _ => "Файл".into(),
            }
        };
        let (title, body) = match (channel.str("kind"), channel.opt_str("type")) {
            ("dm", _) => (name, what),
            (_, Some("channel")) => (self.channel_name(channel)?, what),
            _ => (channel.str("name").to_string(), format!("{name}: {what}")),
        };
        for user in self.member_ids(id)? {
            if user == author || self.hub.is_active(user) {
                continue;
            }
            let muted = self.db.get("SELECT 1 AS x FROM chat_prefs WHERE user_id = ? AND channel_id = ? AND muted = 1", p![user, id])?.is_some();
            if !muted || Self::mentioned(text, self.user_row(user)?.str("username")) {
                self.push_user(user, &title, &body, &format!("chat-{id}"), &format!("/?chat={id}"));
            }
        }
        Ok(())
    }
}

pub fn handle(ctx: &Arc<Ctx>, conn: &Arc<Conn>, t: &str, req: &Value) -> Option<R<Value>> {
    let uid = conn.user_id;
    Some(match t {
        "active" => {
            conn.active.store(get(req, "value") == &json!(true), std::sync::atomic::Ordering::Relaxed);
            Ok(empty())
        }
        "push_key" => ctx.push_key().map(|k| json!({"key": B64.encode(k.public_key().to_encoded_point(false).as_bytes())})),
        "push_add" => (|| {
            let text = |k: &str| get(req, k).as_str().unwrap_or("");
            check(service_origin(text("endpoint")).is_some(), "Этот браузер использует незнакомую службу уведомлений")?;
            let key = B64.decode(text("p256dh").trim_end_matches('=')).unwrap_or_default();
            let auth = B64.decode(text("auth").trim_end_matches('=')).unwrap_or_default();
            check(PublicKey::from_sec1_bytes(&key).is_ok() && key.len() == 65 && auth.len() == 16, "Неверный ключ уведомлений")?;
            // на одном браузере может войти другой человек: подписка переходит к нему
            ctx.db.run(
                "INSERT OR REPLACE INTO push_subs (endpoint, user_id, p256dh, auth, created_at, session) VALUES (?, ?, ?, ?, ?, ?)",
                p![text("endpoint"), uid, B64.encode(key), B64.encode(auth), now_ms(), &conn.session],
            )?;
            ctx.db.run(
                "DELETE FROM push_subs WHERE user_id = ?1 AND endpoint NOT IN (SELECT endpoint FROM push_subs WHERE user_id = ?1 ORDER BY created_at DESC LIMIT ?2)",
                p![uid, MAX_SUBS],
            )?;
            Ok(empty())
        })(),
        "push_remove" => ctx.db.run("DELETE FROM push_subs WHERE user_id = ? AND endpoint = ?", p![uid, get(req, "endpoint").as_str().unwrap_or("")]).map(|_| empty()),
        _ => return None,
    })
}

/// Очередь: запросы к службам пушей не должны держать замок базы.
pub fn start(ctx: &Arc<Ctx>) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(i64, Value)>();
    if ctx.push_queue.set(tx).is_err() {
        return;
    }
    let ctx = ctx.clone();
    tokio::spawn(async move {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_default();
        while let Some((user, payload)) = rx.recv().await {
            let text = payload.to_string();
            if let Some(list) = ctx.push_streams.lock().unwrap().get_mut(&user) {
                list.retain(|s| s.send(text.clone()).is_ok());
            }
            let (subs, key) = {
                let _g = ctx.lock();
                let subs = ctx.db.all("SELECT s.* FROM push_subs s JOIN users u ON u.id = s.user_id WHERE s.user_id = ? AND u.banned = 0", p![user]).unwrap_or_default();
                if subs.is_empty() {
                    continue;
                }
                match ctx.push_key() {
                    Ok(key) => (subs, key),
                    Err(_) => continue,
                }
            };
            for sub in subs {
                let endpoint = sub.str("endpoint").to_string();
                let Some(request) = web_push(&client, &endpoint, sub.str("p256dh"), sub.str("auth"), &key, text.as_bytes()) else { continue };
                let ctx = ctx.clone();
                tokio::spawn(async move {
                    match request.send().await.map(|r| r.status().as_u16()) {
                        Ok(404 | 410) => {
                            // человек отозвал разрешение или удалил приложение
                            let _g = ctx.lock();
                            let _ = ctx.db.run("DELETE FROM push_subs WHERE endpoint = ?", p![endpoint]);
                        }
                        Ok(200..=299) => {}
                        Ok(code) => eprintln!("[loomagram] пуш не принят: {code}"),
                        Err(error) => eprintln!("[loomagram] пуш не ушёл: {}", error.without_url()),
                    }
                });
            }
        }
    });
}

fn web_push(client: &reqwest::Client, endpoint: &str, their_key: &str, auth: &str, key: &SecretKey, text: &[u8]) -> Option<reqwest::RequestBuilder> {
    let origin = service_origin(endpoint)?;
    let mut salt = [0u8; 16];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut salt);
    let body = encrypt(text, &B64.decode(their_key).ok()?, &B64.decode(auth).ok()?, &SecretKey::random(&mut rand::rngs::OsRng), &salt)?;
    let claims = json!({"aud": origin, "exp": now_ms() / 1000 + 12 * 3600, "sub": "https://loomagram.site"});
    let unsigned = format!("{}.{}", B64.encode(r#"{"typ":"JWT","alg":"ES256"}"#), B64.encode(claims.to_string()));
    let signature: Signature = SigningKey::from(key).sign(unsigned.as_bytes());
    let public = B64.encode(key.public_key().to_encoded_point(false).as_bytes());
    Some(
        client
            .post(endpoint)
            .header("TTL", "86400")
            .header("Urgency", "high")
            .header("Content-Encoding", "aes128gcm")
            .header("Authorization", format!("vapid t={unsigned}.{}, k={public}", B64.encode(signature.to_bytes())))
            .body(body),
    )
}

/// Поток для службы Android: строка JSON на уведомление, пустая строка раз в 80 секунд, чтобы туннель не закрыл соединение.
pub fn stream(ctx: &Arc<Ctx>, user_id: i64) -> axum::body::Body {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let mut streams = ctx.push_streams.lock().unwrap();
    let list: &mut Vec<UnboundedSender<String>> = streams.entry(user_id).or_default();
    list.retain(|s| !s.is_closed());
    if list.len() >= MAX_SUBS as usize {
        list.remove(0);
    }
    list.push(tx);
    let lines = futures_util::stream::unfold((rx, true), |(mut rx, first)| async move {
        let line = if first {
            String::new()
        } else {
            match tokio::time::timeout(std::time::Duration::from_secs(80), rx.recv()).await {
                Ok(Some(line)) => line,
                Ok(None) => return None,
                Err(_) => String::new(),
            }
        };
        Some((Ok::<_, std::io::Error>(bytes::Bytes::from(line + "\n")), (rx, false)))
    });
    axum::body::Body::from_stream(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_matches_the_example_from_rfc_8291() {
        let d = |s: &str| B64.decode(s).unwrap();
        let body = encrypt(
            b"When I grow up, I want to be a watermelon",
            &d("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4"),
            &d("BTBZMqHH6r4Tts7J_aSIgg"),
            &SecretKey::from_slice(&d("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw")).unwrap(),
            &d("DGv6ra1nlYgDCS1FRnbzlw").try_into().unwrap(),
        );
        assert_eq!(
            B64.encode(body.unwrap()),
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
        );
    }

    #[test]
    fn server_knocks_only_on_real_push_services() {
        for ok in ["https://fcm.googleapis.com/fcm/send/abc", "https://web.push.apple.com/QE", "https://updates.push.services.mozilla.com/wpush/v2/x"] {
            assert!(service_origin(ok).is_some(), "{ok}");
        }
        for bad in ["http://fcm.googleapis.com/x", "https://127.0.0.1/x", "https://fcm.googleapis.com.evil.ru/x", "https://evil.ru/?.push.apple.com", "https://a@web.push.apple.com/x", "https://evilpush.apple.com:22/", ""] {
            assert!(service_origin(bad).is_none(), "{bad}");
        }
    }
}

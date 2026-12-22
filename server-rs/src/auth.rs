//! Вход только по почте: сервер шлёт код, по коду пускает. Паролей у новых аккаунтов нет;
//! прежний пароль нужен один раз — чтобы привязать к почте аккаунт прошлой версии.
use crate::app::{CodeEntry, Ctx};
use crate::p;
use crate::util::*;
use once_cell::sync::Lazy;
use rand::Rng;
use regex::Regex;
use serde_json::{json, Value};
use std::sync::Arc;

static EMAIL: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"^[^\s@<>()\[\]",;:\\]+@[^\s@<>()\[\]",;:\\]+\.[^\s@<>()\[\]",;:\\.]{2,}$"#).unwrap());
const COLORS: [&str; 8] = ["#e17076", "#7bc862", "#e5ca77", "#65aadd", "#a695e7", "#ee7aae", "#6ec9cb", "#faa774"];
const MAX_SESSIONS: i64 = 50;
/// Вход действует полгода: забытая на чужом компьютере или украденная сессия не живёт вечно.
const SESSION_TTL: i64 = 180 * 24 * 60 * 60 * 1000;
const CODE_TTL: i64 = 10 * 60 * 1000;
const RESEND_AFTER: i64 = 60 * 1000;
const CODE_TRIES: u32 = 5;
const BANNED: &str = "Вы заблокированы на этом сервере";
const TOO_MANY: &str = "Слишком много попыток. Подождите несколько минут";

pub fn token_hash(token: &str) -> String {
    sha256_hex(token)
}

fn normalize_email(value: &Value) -> R<String> {
    let email = match value.as_str() {
        Some(s) if ulen(s) <= 300 => s.trim().to_lowercase(),
        _ => String::new(),
    };
    check(ulen(&email) <= 254 && EMAIL.is_match(&email), "Проверьте адрес почты")?;
    Ok(email)
}

fn scrypt_hash(password: &str, salt: &[u8]) -> Vec<u8> {
    let params = scrypt::Params::new(14, 8, 1, 64).expect("scrypt params");
    let mut out = vec![0u8; 64];
    scrypt::scrypt(password.as_bytes(), salt, &params, &mut out).expect("scrypt");
    out
}

impl Ctx {
    /// Лимиты и код приглашения до любой дорогой работы.
    fn auth_guard(&self, body: &Value, ip: &str) -> R<String> {
        check_s(!self.failures.blocked(ip), TOO_MANY, 429)?;
        check_s(self.attempts.hit(ip), TOO_MANY, 429)?;
        let ok = body.get("accessToken").and_then(Value::as_str).map_or(false, |t| safe_equal(t, &self.identity.access_token));
        if !ok {
            self.failures.hit(ip);
            return Err(ApiError::new(403, "Неверный код доступа. Запросите новое приглашение"));
        }
        check(body.get("email").is_some(), "Вход теперь по почте. Обновите Loomagram")?;
        normalize_email(&body["email"])
    }

    pub fn create_session(&self, user_id: i64) -> R<String> {
        let token = random_hex(32);
        self.db.run(
            "INSERT INTO sessions (token_hash, user_id, created_at) VALUES (?, ?, ?)",
            p![token_hash(&token), user_id, now_ms()],
        )?;
        self.db.run(
            "DELETE FROM sessions WHERE user_id = ? AND rowid NOT IN
               (SELECT rowid FROM sessions WHERE user_id = ? ORDER BY created_at DESC, rowid DESC LIMIT ?)",
            p![user_id, user_id, MAX_SESSIONS],
        )?;
        Ok(token)
    }

    /// Выход: токен перестаёт действовать на сервере, украденная копия больше не пустит.
    pub fn drop_session(&self, token: &str) -> R<()> {
        if token.len() == 64 {
            self.db.run("DELETE FROM sessions WHERE token_hash = ?", p![token_hash(token)])?;
        }
        Ok(())
    }

    /// Строка пользователя по токену сессии.
    pub fn session_user(&self, token: &str) -> R<Option<crate::db::Row>> {
        if token.len() != 64 || !token.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')) {
            return Ok(None);
        }
        let oldest = now_ms() - SESSION_TTL;
        self.db.get("SELECT u.* FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.token_hash = ? AND s.created_at > ?", p![token_hash(token), oldest])
    }

    /// Первая половина запроса кода: проверки и сам код. Письмо отправляется отдельно, без замка.
    pub fn code_prepare(&self, body: &Value, ip: &str, local: bool) -> R<(String, String)> {
        let _g = self.lock();
        let email = self.auth_guard(body, ip)?;
        let now = now_ms();
        let mut codes = self.codes.lock().unwrap();
        if let Some(prev) = codes.get(&email) {
            check_s(now - prev.sent_at >= RESEND_AFTER, "Код уже отправлен. Новый можно запросить через минуту", 429)?;
        }
        check_s(local || self.mail_by_ip.hit(ip), TOO_MANY, 429)?;
        check_s(self.mail_by_address.hit(&email), "На этот адрес уже отправлено много писем. Попробуйте через час", 429)?;
        check_s(self.mail_total.hit("all"), "Сервер сегодня отправил слишком много писем. Попробуйте завтра", 429)?;
        codes.retain(|_, e| now - e.sent_at <= CODE_TTL);
        let code = format!("{:06}", rand::thread_rng().gen_range(0..1_000_000));
        // сразу: параллельный запрос не должен отправить второе письмо
        codes.insert(email.clone(), CodeEntry { code: code.clone(), sent_at: now, tries: 0 });
        Ok((email, code))
    }

    pub fn code_failed(&self, email: &str, code: &str) {
        let mut codes = self.codes.lock().unwrap();
        if codes.get(email).map_or(false, |e| e.code == code) {
            codes.remove(email);
        }
    }

    fn check_code(&self, email: &str, code: &Value, ip: &str) -> R<()> {
        let mut codes = self.codes.lock().unwrap();
        let fresh = codes.get(email).map_or(false, |e| now_ms() - e.sent_at <= CODE_TTL);
        check_s(fresh, "Код устарел. Запросите новый", 401)?;
        let entry = codes.get_mut(email).unwrap();
        let ok = code.as_str().map_or(false, |c| safe_equal(c, &entry.code));
        if !ok {
            self.failures.hit(ip);
            entry.tries += 1;
            if entry.tries >= CODE_TRIES {
                crate::notify::push("🛡 Подбор кода входа", "Кто-то пять раз ввёл неверный код. Этот код больше не действует.");
                codes.remove(email);
            }
            return Err(ApiError::new(401, "Неверный код"));
        }
        Ok(())
    }

    fn by_email(&self, email: &str) -> R<Option<crate::db::Row>> {
        self.db.get("SELECT * FROM users WHERE email = ?", p![email])
    }

    fn create_account(&self, body: &Value, email: &str, ip: &str, local: bool) -> R<crate::db::Row> {
        if !local {
            check_s(self.db.get("SELECT 1 AS x FROM banned_ips WHERE ip = ?", p![ip])?.is_none(), BANNED, 403)?;
        }
        let username = check_username(get(body, "username"))?;
        let display_name = match body.get("displayName") {
            None => username.clone(),
            Some(v) => clean_name(v, 32, "Имя: от 1 до 32 символов")?,
        };
        let lower = username.to_lowercase();
        check_s(self.db.get("SELECT 1 AS x FROM users WHERE username_lower = ?", p![&lower])?.is_none(), "Этот юзернейм уже занят", 409)?;
        // Считаем только дошедшие до создания аккаунты: опечатка в имени лимит не тратит.
        if !local {
            check_s(self.signups.hit(ip), "С вашего адреса уже создано слишком много аккаунтов. Попробуйте завтра", 429)?;
        }
        let color = COLORS[rand::thread_rng().gen_range(0..COLORS.len())];
        // Владельцем может стать только тот, кто регистрируется на самом ПК сервера.
        let (_, id) = self.db.run(
            "INSERT INTO users (username, username_lower, display_name, email, pass_salt, pass_hash, color, is_owner, reg_ip, created_at)
             VALUES (?, ?, ?, ?, x'', x'', ?, (? AND NOT EXISTS (SELECT 1 FROM users WHERE is_owner = 1)), ?, ?)",
            p![username, lower, display_name, email, color, local, if local { None } else { Some(ip.to_string()) }, now_ms()],
        )?;
        self.remember_inviter(id, ip, get(body, "ref"))?;
        let row = self.user_row(id)?;
        crate::notify::push("👤 Новый человек", format!("@{}", row.str("username")));
        self.hub.broadcast(&json!({"t": "user", "user": self.public_user(&row)}));
        Ok(row)
    }

    pub async fn login(self: &Arc<Self>, body: Value, ip: String, local: bool) -> R<Value> {
        // Хеш пароля (только для старых аккаунтов) считается вне замка, остальное — под ним.
        let (email, existing) = {
            let _g = self.lock();
            let email = self.auth_guard(&body, &ip)?;
            self.check_code(&email, get(&body, "code"), &ip)?;
            let existing = self.by_email(&email)?;
            (email, existing)
        };
        let row = match existing {
            Some(row) => row,
            None if body.get("oldUsername").is_some() => self.link_account(&body, &email, &ip).await?,
            None if body.get("username").is_some() => {
                let _g = self.lock();
                self.create_account(&body, &email, &ip, local)?
            }
            None => return Ok(json!({"needName": true})), // код остаётся годным, пока не выбрано имя
        };
        let _g = self.lock();
        check_s(!row.flag("banned"), BANNED, 403)?;
        self.codes.lock().unwrap().remove(&email);
        let token = self.create_session(row.int("id"))?;
        self.db.run("UPDATE sessions SET device = ?, seen_at = ? WHERE token_hash = ?", p![crate::account::device_name(get(&body, "device")), now_ms(), token_hash(&token)])?;
        Ok(json!({"token": token, "user": self.public_user(&row)}))
    }

    /// Аккаунт прошлой версии (без почты) по его имени и паролю.
    async fn link_account(self: &Arc<Self>, body: &Value, email: &str, ip: &str) -> R<crate::db::Row> {
        let old_user = body.get("oldUsername").and_then(Value::as_str);
        let old_pass = body.get("oldPassword").and_then(Value::as_str);
        check(old_user.map_or(false, |u| ulen(u) <= 64) && old_pass.map_or(false, |p| ulen(p) <= 128), "Введите прежние имя и пароль")?;
        let (old_user, old_pass) = (old_user.unwrap().to_string(), old_pass.unwrap().to_string());
        let (row, salt, stored) = {
            let _g = self.lock();
            let lower = old_user.to_lowercase();
            let row = self.db.get("SELECT * FROM users WHERE username_lower = ? AND email IS NULL", p![lower])?;
            let salt = match &row {
                Some(r) => self.db.blob("SELECT pass_salt FROM users WHERE id = ?", p![r.int("id")])?.unwrap_or_default(),
                None => self.dummy_salt.to_vec(),
            };
            let stored = match &row {
                Some(r) => self.db.blob("SELECT pass_hash FROM users WHERE id = ?", p![r.int("id")])?.unwrap_or_default(),
                None => vec![],
            };
            (row, salt, stored)
        };
        // Для несуществующего пользователя тоже считаем scrypt, чтобы время ответа не выдавало имена.
        let hash = tokio::task::spawn_blocking(move || scrypt_hash(&old_pass, &salt))
            .await
            .map_err(|_| ApiError::new(500, "Внутренняя ошибка сервера"))?;
        let matches = row.is_some() && stored.len() == hash.len() && {
            use subtle::ConstantTimeEq;
            bool::from(stored.ct_eq(&hash))
        };
        let _g = self.lock();
        if !matches {
            self.failures.hit(ip);
            return Err(ApiError::new(401, "Неверное прежнее имя или пароль"));
        }
        let row = row.unwrap();
        check_s(!row.flag("banned"), BANNED, 403)?;
        // Пока считался хеш, почту или аккаунт могли занять.
        check_s(self.by_email(email)?.is_none(), "Эта почта уже привязана", 409)?;
        let (changes, _) = self.db.run("UPDATE users SET email = ? WHERE id = ? AND email IS NULL", p![email, row.int("id")])?;
        check_s(changes == 1, "Этот аккаунт уже привязан к почте", 409)?;
        self.user_row(row.int("id"))
    }
}

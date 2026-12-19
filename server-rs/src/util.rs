//! Общие помощники: ошибки API, проверки, очистка текста, лимиты.
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use unicode_normalization::UnicodeNormalization;

/// Ожидаемая ошибка: текст показывается человеку, status уходит в HTTP.
#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: u16,
    pub message: String,
}

impl ApiError {
    pub fn new(status: u16, message: impl Into<String>) -> Self {
        ApiError { status, message: message.into() }
    }
}

impl From<rusqlite::Error> for ApiError {
    fn from(error: rusqlite::Error) -> Self {
        eprintln!("[loomagram] sqlite: {error}");
        ApiError::new(500, "Внутренняя ошибка сервера")
    }
}

impl From<std::io::Error> for ApiError {
    fn from(error: std::io::Error) -> Self {
        eprintln!("[loomagram] io: {error}");
        ApiError::new(500, "Внутренняя ошибка сервера")
    }
}

pub type R<T> = Result<T, ApiError>;

pub fn check(condition: bool, message: &str) -> R<()> {
    check_s(condition, message, 400)
}

pub fn check_s(condition: bool, message: &str, status: u16) -> R<()> {
    if condition { Ok(()) } else { Err(ApiError::new(status, message)) }
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Целое число из JSON: как Number.isSafeInteger в JS (5 и 5.0 — одно и то же).
pub fn as_int(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                return (i.abs() <= 9_007_199_254_740_991).then_some(i);
            }
            let f = n.as_f64()?;
            (f.fract() == 0.0 && f.abs() <= 9_007_199_254_740_991.0).then_some(f as i64)
        }
        _ => None,
    }
}

/// isId: целое больше нуля.
pub fn as_id(value: &Value) -> Option<i64> {
    as_int(value).filter(|i| *i > 0)
}

pub fn get<'a>(req: &'a Value, key: &str) -> &'a Value {
    req.get(key).unwrap_or(&Value::Null)
}

pub fn is_nullish(value: &Value) -> bool {
    value.is_null()
}

/// Длина в единицах UTF-16, как у String.length в JS: на ней построены лимиты протокола.
pub fn ulen(text: &str) -> usize {
    text.encode_utf16().count()
}

/// slice(0, max) по единицам UTF-16, не разрезая символ.
pub fn clip(text: &str, max: usize) -> String {
    let mut units = 0;
    let mut out = String::new();
    for c in text.chars() {
        units += c.len_utf16();
        if units > max {
            break;
        }
        out.push(c);
    }
    out
}

fn is_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{FEFF}'
}

/// Приводит пользовательскую строку к безопасному для БД и JSON виду.
pub fn clean_text(value: &str) -> String {
    let normalized: String = value.nfc().collect();
    let unified = normalized.replace("\r\n", "\n").replace('\r', "\n");
    let stripped: String = unified
        .chars()
        .filter(|c| !matches!(*c, '\u{0}'..='\u{8}' | '\u{B}'..='\u{1F}' | '\u{7F}'))
        .collect();
    stripped.trim_matches(is_space).to_string()
}

fn collapse_spaces(text: &str) -> String {
    let mut out = String::new();
    let mut last_space = false;
    for c in text.chars() {
        if is_space(c) {
            if !last_space {
                out.push(' ');
            }
            last_space = true;
        } else {
            out.push(c);
            last_space = false;
        }
    }
    out.trim_matches(is_space).to_string()
}

/// Убирает из имён и названий HTML-теги и невидимые знаки, которыми подделывают чужое имя (разворот строки,
/// пробелы нулевой ширины). Интерфейс и так показывает имена обычным текстом, это защита на случай, если имя
/// попадёт туда, где разметку разбирают.
pub fn defang(text: &str) -> String {
    static TAG: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"</?[A-Za-z!][^<>]*>").unwrap());
    let no_tags = TAG.replace_all(text, "");
    let mut out = String::new();
    let mut chars = no_tags.chars().peekable();
    while let Some(c) = chars.next() {
        if matches!(c, '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}') {
            continue;
        }
        // незакрытый тег: «<img src=x» без «>» тоже не должен начинаться как тег
        if c == '<' && chars.peek().map_or(false, |n| n.is_ascii_alphabetic() || *n == '/' || *n == '!') {
            continue;
        }
        out.push(c);
    }
    out
}

/// Однострочное имя длиной 1..max.
pub fn clean_name(value: &Value, max: usize, message: &str) -> R<String> {
    let text = value.as_str().ok_or_else(|| ApiError::new(400, message))?;
    check(ulen(text) <= max * 4, message)?;
    let name = collapse_spaces(&defang(&clean_text(text)));
    check(ulen(&name) >= 1 && ulen(&name) <= max, message)?;
    Ok(name)
}

pub fn clean_name_str(value: &str, max: usize, message: &str) -> R<String> {
    clean_name(&Value::String(value.to_string()), max, message)
}

pub fn collapse(text: &str) -> String {
    collapse_spaces(text)
}

pub fn check_username(value: &Value) -> R<String> {
    let username: String = value.as_str().map(|s| s.nfc().collect()).unwrap_or_default();
    let n = ulen(&username);
    let ok = (3..=24).contains(&n)
        && username.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '_' | '.' | '-')
                || matches!(c, 'а'..='я' | 'А'..='Я' | 'ё' | 'Ё')
        });
    check(ok, "Юзернейм: 3–24 символа, буквы, цифры и _ . -")?;
    Ok(username)
}

pub fn random_hex(bytes: usize) -> String {
    use rand::RngCore;
    let mut buf = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

pub fn sha256_hex(text: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// Сравнение секретов за постоянное время.
pub fn safe_equal(a: &str, b: &str) -> bool {
    use sha2::{Digest, Sha256};
    use subtle::ConstantTimeEq;
    let x = Sha256::digest(a.as_bytes());
    let y = Sha256::digest(b.as_bytes());
    x.ct_eq(&y).into()
}

/// Счётчик событий в фиксированном окне по ключу.
pub struct RateLimiter {
    limit: u32,
    window_ms: i64,
    entries: Mutex<HashMap<String, (u32, i64)>>,
}

impl RateLimiter {
    pub fn new(limit: u32, window_ms: i64) -> Self {
        RateLimiter { limit, window_ms, entries: Mutex::new(HashMap::new()) }
    }

    fn entry<'a>(&self, map: &'a mut HashMap<String, (u32, i64)>, key: &str) -> &'a mut (u32, i64) {
        let now = now_ms();
        let expired = map.get(key).map_or(true, |e| e.1 <= now);
        if expired {
            if map.len() >= 5000 {
                map.retain(|_, e| e.1 > now);
                while map.len() >= 5000 {
                    let first = map.keys().next().cloned();
                    match first {
                        Some(k) => { map.remove(&k); }
                        None => break,
                    }
                }
            }
            map.insert(key.to_string(), (0, now + self.window_ms));
        }
        map.get_mut(key).unwrap()
    }

    pub fn blocked(&self, key: &str) -> bool {
        let mut map = self.entries.lock().unwrap();
        self.entry(&mut map, key).0 >= self.limit
    }

    /// Учитывает событие; false, если лимит превышен.
    pub fn hit(&self, key: &str) -> bool {
        let mut map = self.entries.lock().unwrap();
        let e = self.entry(&mut map, key);
        e.0 += 1;
        e.0 <= self.limit
    }
}

/// Token bucket для кадров одного соединения.
pub struct TokenBucket {
    capacity: f64,
    per_second: f64,
    tokens: f64,
    last: Instant,
}

impl TokenBucket {
    pub fn new(capacity: f64, per_second: f64) -> Self {
        TokenBucket { capacity, per_second, tokens: capacity, last: Instant::now() }
    }

    pub fn take(&mut self, cost: f64) -> bool {
        let now = Instant::now();
        let gained = now.duration_since(self.last).as_secs_f64() * self.per_second;
        self.tokens = (self.tokens + gained).min(self.capacity);
        self.last = now;
        if self.tokens < cost {
            return false;
        }
        self.tokens -= cost;
        true
    }
}

pub fn obj(pairs: Vec<(&str, Value)>) -> Value {
    let mut map = Map::new();
    for (k, v) in pairs {
        map.insert(k.to_string(), v);
    }
    Value::Object(map)
}

pub fn empty() -> Value {
    Value::Object(Map::new())
}

#[cfg(test)]
mod defang_tests {
    use super::*;

    #[test]
    fn markup_and_spoofing_are_removed_from_names() {
        assert_eq!(defang("<b>СТАТУС</b>"), "СТАТУС");
        assert_eq!(defang("<img src=x onerror=alert(1)>Крикс"), "Крикс");
        assert_eq!(defang("<<b>b>"), "b>");
        assert_eq!(defang("<img src=x"), "img src=x");
        assert_eq!(defang("я <3 чай, 2<5"), "я <3 чай, 2<5");
        assert_eq!(defang("adm\u{202E}nim\u{200B}"), "admnim");
        assert!(clean_name_str("<b></b>", 32, "пусто").is_err());
    }
}

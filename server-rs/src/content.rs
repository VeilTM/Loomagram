//! Что ещё, кроме текста и файла, может нести сообщение: всё проверяется здесь.
use crate::db::Row;
use crate::util::*;
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Map, Value};

static STICKER: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[a-z]{2,20}$").unwrap());
static HTTP: Lazy<Regex> = Lazy::new(|| Regex::new(r"^https?://").unwrap());
pub const TTL: [i64; 5] = [5, 60, 3600, 86400, 604800];

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map_or(true, |f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

pub fn falsy(v: &Value) -> bool {
    !truthy(v)
}

fn stringify(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn clip_line(value: &Value, max: usize) -> String {
    let text = collapse(&clean_text(&stringify(value)));
    clip(&text, max)
}

/// Предпросмотр собирает программа отправителя, поэтому подписать можно только ссылку из самого сообщения.
fn preview(value: &Value, text: &str) -> Option<Value> {
    let url = value.get("url")?.as_str()?;
    if ulen(url) > 500 || !HTTP.is_match(url) || !text.contains(url) {
        return None;
    }
    let title = clip_line(get(value, "title"), 140);
    if title.is_empty() {
        return None;
    }
    Some(json!({"url": url, "title": title, "description": clip_line(get(value, "description"), 240)}))
}

fn poll(value: &Value) -> R<Value> {
    let options = value.get("options").and_then(Value::as_array);
    check(value.is_object() && options.is_some(), "Неверный опрос")?;
    let options = options.unwrap();
    let question = clean_name(get(value, "question"), 200, "Вопрос: от 1 до 200 символов")?;
    check(options.len() >= 2 && options.len() <= 10, "В опросе от 2 до 10 вариантов")?;
    let mut cleaned = Vec::new();
    for o in options {
        cleaned.push(Value::String(clean_name(o, 80, "Вариант: от 1 до 80 символов")?));
    }
    Ok(json!({"question": question, "options": cleaned, "multi": get(value, "multi") == &json!(true)}))
}

/// -> {media?, duration?, sticker?, poll?, preview?}
pub fn extra_of(request: &Value, text: &str, file: Option<&Row>) -> R<Map<String, Value>> {
    let mut extra = Map::new();
    let media = get(request, "media");
    if !media.is_null() {
        let (prefix, max) = match media.as_str() {
            Some("voice") => ("audio/", 15 * 60),
            Some("circle") => ("video/", 60),
            _ => ("", -1),
        };
        check(max >= 0 && file.map_or(false, |f| f.str("mime").starts_with(prefix)), "Неверное вложение")?;
        let duration = as_int(get(request, "duration"));
        check(duration.map_or(false, |d| d >= 0 && d <= max), "Слишком длинная запись")?;
        extra.insert("media".into(), media.clone());
        extra.insert("duration".into(), json!(duration.unwrap()));
    }
    let sticker = get(request, "sticker");
    if !sticker.is_null() {
        check(sticker.as_str().map_or(false, |s| STICKER.is_match(s) || crate::packs::file_of(s).is_some()), "Неизвестный стикер")?;
        extra.insert("sticker".into(), sticker.clone());
    }
    let p = get(request, "poll");
    if !p.is_null() {
        extra.insert("poll".into(), poll(p)?);
    }
    if let Some(card) = preview(get(request, "preview"), text) {
        extra.insert("preview".into(), card);
    }
    Ok(extra)
}

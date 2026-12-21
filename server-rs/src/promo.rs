//! Промокоды для эфира. Владелец заранее заводит коды (подарок или галочка, сколько человек успеет). На стриме он нажимает
//! кнопку: сервер запускает «слив» с отсчётом, оверлей в TikTok LIVE Studio показывает секунды, а в момент отсчёта 0 открывает
//! код. До этого момента ввести код нельзя, поэтому выигрывают самые быстрые зрители. Всё хранится в базе сервера.
use crate::app::Ctx;
use crate::db::Db;
use crate::hub::Conn;
use crate::p;
use crate::util::*;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Сколько минут после открытия кода его можно вводить, если подарки ещё остались.
pub const OPEN_MINUTES: i64 = 30;
/// Сколько миллисекунд после конца слива оверлей ещё показывает итог.
const RESULT_MS: i64 = 25_000;
const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
/// Столько неверных попыток подряд разрешено человеку, потом пауза.
const MAX_MISSES: u32 = 8;
const LOCK_MS: i64 = 5 * 60_000;

static MISSES: once_cell::sync::Lazy<Mutex<HashMap<i64, (u32, i64)>>> = once_cell::sync::Lazy::new(|| Mutex::new(HashMap::new()));

/// Приводит ввод к виду кода: заглавные латинские буквы и цифры, дефис; пробелы и регистр не важны.
pub fn normalize(raw: &str) -> String {
    raw.trim().chars().filter(|c| !c.is_whitespace()).map(|c| c.to_ascii_uppercase()).filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect()
}

fn random_code() -> String {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    let part = |n: usize, rng: &mut rand::rngs::ThreadRng| (0..n).map(|_| ALPHABET[rng.gen_range(0..ALPHABET.len())] as char).collect::<String>();
    format!("{}-{}", part(4, &mut rng), part(4, &mut rng))
}

/// Заводит код. `code` пустой — придумать самому.
pub fn add_code(db: &Db, code: Option<&str>, kind: &str, item: &str, uses: i64) -> R<String> {
    check(uses >= 1 && uses <= 1000, "Сколько человек: от 1 до 1000")?;
    match kind {
        "badge" => {}
        "gift" => check(crate::shop::gift(item).is_some(), "Нет такого подарка")?,
        _ => return Err(ApiError::new(400, "Выдавать можно подарок (gift) или галочку (badge)")),
    }
    let code = match code.map(normalize).filter(|c| !c.is_empty()) {
        Some(c) => c,
        None => random_code(),
    };
    check(code.len() >= 4 && code.len() <= 24, "Код: от 4 до 24 знаков")?;
    let item = if kind == "badge" { "badge" } else { item };
    db.run("INSERT INTO promo_codes (code, kind, item, uses, left, created_at) VALUES (?, ?, ?, ?, ?, ?)", p![code.as_str(), kind, item, uses, uses, now_ms()])
        .map_err(|_| ApiError::new(409, "Такой код уже есть"))?;
    Ok(code)
}

pub fn delete_code(db: &Db, code: &str) -> R<()> {
    let code = normalize(code);
    let moved = db.run("DELETE FROM promo_codes WHERE code = ?", p![code.as_str()])?;
    check(moved.0 == 1, "Нет такого кода")?;
    db.run("DELETE FROM promo_drops WHERE code = ?", p![code.as_str()])?;
    db.run("DELETE FROM promo_used WHERE code = ?", p![code.as_str()])?;
    Ok(())
}

fn reward_name(kind: &str, item: &str) -> String {
    if kind == "badge" {
        return "Галочка на месяц".into();
    }
    crate::shop::gift(item).map_or_else(|| item.to_string(), |g| g.name.to_string())
}

/// Запускает слив: код откроется через `seconds` секунд. Без `code` берётся самый старый код, который ещё не сливали.
pub fn launch_drop(db: &Db, code: Option<&str>, seconds: i64, now: i64) -> R<Value> {
    check(seconds >= 0 && seconds <= 3600, "Отсчёт: от 0 до 3600 секунд")?;
    let row = match code.map(normalize).filter(|c| !c.is_empty()) {
        Some(c) => db.get("SELECT * FROM promo_codes WHERE code = ?", p![c.as_str()])?.ok_or_else(|| ApiError::new(404, "Нет такого кода"))?,
        None => db
            .get("SELECT * FROM promo_codes WHERE left > 0 AND code NOT IN (SELECT code FROM promo_drops) ORDER BY created_at, rowid LIMIT 1", p![])?
            .ok_or_else(|| ApiError::new(404, "Нет неслитых кодов: заведите новый в меню сервера"))?,
    };
    check(row.int("left") > 0, "Этот код уже разобрали")?;
    let reveal = now + seconds * 1000;
    db.run("INSERT INTO promo_drops (code, starts_at, reveal_at, ends_at) VALUES (?, ?, ?, ?)", p![row.str("code"), now, reveal, reveal + OPEN_MINUTES * 60_000])?;
    Ok(json!({"code": row.str("code"), "revealAt": reveal, "reward": reward_name(row.str("kind"), row.str("item"))}))
}

/// Остановить слив: отсчёт или окно ввода гаснет, а код с остатком мест снова ждёт следующего слива.
pub fn stop_drop(db: &Db, now: i64) -> R<()> {
    let gone = db.run("DELETE FROM promo_drops WHERE ends_at > ? AND code IN (SELECT code FROM promo_codes WHERE left > 0)", p![now])?;
    check(gone.0 > 0, "Сейчас ничего не сливается")
}

/// Что показывает оверлей: последний слив с отсчётом, кодом (только после открытия) и теми, кто успел.
pub fn state(db: &Db, now: i64) -> R<Value> {
    let mut v = drop_state(db, now)?;
    v["raffle"] = crate::raffle::state(db, now)?;
    Ok(v)
}

fn drop_state(db: &Db, now: i64) -> R<Value> {
    let Some(d) = db.get("SELECT * FROM promo_drops ORDER BY id DESC LIMIT 1", p![])? else { return Ok(json!({"now": now, "drop": null})) };
    let Some(c) = db.get("SELECT * FROM promo_codes WHERE code = ?", p![d.str("code")])? else { return Ok(json!({"now": now, "drop": null})) };
    let (reveal, ends, left) = (d.int("reveal_at"), d.int("ends_at"), c.int("left"));
    let closed_at = if left <= 0 {
        db.get("SELECT MAX(created_at) AS t FROM promo_used WHERE code = ?", p![d.str("code")])?.and_then(|r| r.opt_int("t")).unwrap_or(reveal)
    } else {
        ends
    };
    let phase = if now < reveal {
        "countdown"
    } else if left > 0 && now < ends {
        "open"
    } else {
        "closed"
    };
    if phase == "closed" && now > closed_at.max(reveal) + RESULT_MS {
        return Ok(json!({"now": now, "drop": null}));
    }
    let winners: Vec<Value> = db
        .all(
            "SELECT u.display_name AS name, u.username AS username FROM promo_used pu JOIN users u ON u.id = pu.user_id WHERE pu.code = ? ORDER BY pu.created_at, pu.rowid LIMIT 12",
            p![d.str("code")],
        )?
        .iter()
        .map(|r| json!({"name": r.str("name"), "username": r.str("username")}))
        .collect();
    let color = crate::shop::gift(c.str("item")).map_or("#b57cff", |g| g.color);
    Ok(json!({
        "now": now,
        "drop": {
            "id": d.int("id"), "phase": phase, "revealAt": reveal, "endsAt": ends,
            "code": if now >= reveal { c.str("code") } else { "" },
            "reward": {"kind": c.str("kind"), "item": c.str("item"), "name": reward_name(c.str("kind"), c.str("item")), "color": color},
            "uses": c.int("uses"), "left": left, "winners": winners,
        }
    }))
}

fn miss(user: i64, now: i64) -> ApiError {
    let mut map = MISSES.lock().unwrap();
    let e = map.entry(user).or_insert((0, now));
    if now - e.1 > LOCK_MS {
        *e = (0, now);
    }
    e.0 += 1;
    e.1 = now;
    ApiError::new(400, "Такого кода нет или он ещё не открыт")
}

fn locked(user: i64, now: i64) -> bool {
    let map = MISSES.lock().unwrap();
    map.get(&user).map_or(false, |(n, at)| *n >= MAX_MISSES && now - at <= LOCK_MS)
}

/// Человек вводит код: подарок получает только тот, кто успел до исчерпания и ввёл после открытия.
pub fn redeem_row(db: &Db, user: i64, raw: &str, now: i64) -> R<Value> {
    check_s(!locked(user, now), "Слишком много неверных кодов. Подождите пять минут", 429)?;
    let code = normalize(raw);
    if code.is_empty() {
        return Err(miss(user, now));
    }
    let result = db.tx(|| {
        let Some(c) = db.get("SELECT * FROM promo_codes WHERE code = ?", p![code.as_str()])? else { return Err(miss(user, now)) };
        // код считается существующим только после открытия: так до слива его нельзя ни угадать, ни проверить
        let open = db.get("SELECT id FROM promo_drops WHERE code = ? AND reveal_at <= ? AND ends_at > ? LIMIT 1", p![code.as_str(), now, now])?;
        if open.is_none() {
            let was = db.get("SELECT id FROM promo_drops WHERE code = ? AND reveal_at <= ?", p![code.as_str(), now])?;
            return Err(if was.is_some() { ApiError::new(410, "Время этого кода вышло") } else { miss(user, now) });
        }
        check_s(db.get("SELECT 1 AS x FROM promo_used WHERE code = ? AND user_id = ?", p![code.as_str(), user])?.is_none(), "Вы уже ввели этот код", 409)?;
        let taken = db.run("UPDATE promo_codes SET left = left - 1 WHERE code = ? AND left > 0", p![code.as_str()])?;
        check_s(taken.0 == 1, "Опоздали: код уже разобрали", 410)?;
        db.run("INSERT INTO promo_used (code, user_id, created_at) VALUES (?, ?, ?)", p![code.as_str(), user, now])?;
        crate::shop::grant_row(db, user, None, c.str("kind"), c.str("item"))?;
        Ok(json!({"kind": c.str("kind"), "item": c.str("item"), "name": reward_name(c.str("kind"), c.str("item")), "left": c.int("left") - 1}))
    });
    if let Ok(got) = &result {
        if got["left"].as_i64() == Some(0) {
            crate::notify::push("🎟 Промокод разобран", format!("{}: все места заняты", got["name"].as_str().unwrap_or("")));
        }
        MISSES.lock().unwrap().remove(&user);
    }
    result
}

/// Ключ оверлея: знает только владелец, без него нельзя ни смотреть состояние, ни запускать слив.
pub fn overlay_key(db: &Db) -> R<String> {
    if let Some(r) = db.get("SELECT value FROM settings WHERE name = 'overlay_key'", p![])? {
        return Ok(r.str("value").to_string());
    }
    let key = random_hex(12);
    db.run("INSERT OR REPLACE INTO settings (name, value) VALUES ('overlay_key', ?)", p![key.as_str()])?;
    Ok(key)
}

pub fn print_list(db: &Db) -> Result<(), String> {
    let rows = db.all("SELECT * FROM promo_codes ORDER BY created_at, rowid", p![]).map_err(|e| e.message)?;
    if rows.is_empty() {
        println!("Промокодов пока нет.");
    }
    for r in rows {
        let dropped = db.get("SELECT id FROM promo_drops WHERE code = ?", p![r.str("code")]).ok().flatten().is_some();
        println!("{:<12} {:<22} осталось {} из {}  {}", r.str("code"), reward_name(r.str("kind"), r.str("item")), r.int("left"), r.int("uses"), if dropped { "слит" } else { "ждёт слива" });
    }
    Ok(())
}

/// Запрос из приложения: ввести промокод.
pub fn handle(ctx: &Arc<Ctx>, conn: &Arc<Conn>, t: &str, req: &Value) -> Option<R<Value>> {
    if t != "redeem" {
        return None;
    }
    Some((|| {
        let got = redeem_row(&ctx.db, conn.user_id, get(req, "code").as_str().unwrap_or(""), now_ms())?;
        let _ = ctx.announce_user(conn.user_id);
        Ok(got)
    })())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_normalized() {
        assert_eq!(normalize("  prizma-7k3f "), "PRIZMA-7K3F");
        assert_eq!(normalize("a b\tc!"), "ABC");
        let c = random_code();
        assert_eq!(c.len(), 9);
        assert!(c.chars().all(|ch| ch == '-' || ALPHABET.contains(&(ch as u8))));
    }

    #[test]
    fn only_the_fastest_get_the_gift_and_only_after_the_reveal() {
        let dir = std::env::temp_dir().join(format!("lg-promo-{}", now_ms()));
        let db = crate::db::open(&dir).unwrap();
        for (i, name) in ["a", "b", "c"].iter().enumerate() {
            db.run("INSERT INTO users (id, username, username_lower, display_name, pass_salt, pass_hash, color, created_at) VALUES (?, ?, ?, ?, x'00', x'00', '#fff', 0)", p![i as i64 + 1, *name, *name, name.to_uppercase()]).unwrap();
        }
        let code = add_code(&db, Some("prizma-test"), "gift", "prizma", 2).unwrap();
        assert_eq!(code, "PRIZMA-TEST");
        assert!(add_code(&db, Some("prizma-test"), "gift", "prizma", 1).is_err(), "дубликат");
        assert!(add_code(&db, None, "gift", "нет", 1).is_err(), "неизвестный подарок");

        let now = 1_000_000;
        // до запуска слива код «не существует»
        assert!(redeem_row(&db, 1, "PRIZMA-TEST", now).is_err());
        let drop = launch_drop(&db, None, 30, now).unwrap();
        assert_eq!(drop["revealAt"], now + 30_000);
        assert_eq!(state(&db, now + 1000).unwrap()["drop"]["phase"], "countdown");
        assert_eq!(state(&db, now + 1000).unwrap()["drop"]["code"], "", "код не виден до открытия");
        // отсчёт ещё идёт
        assert!(redeem_row(&db, 1, "PRIZMA-TEST", now + 29_000).is_err());
        let t = now + 31_000;
        assert_eq!(state(&db, t).unwrap()["drop"]["code"], "PRIZMA-TEST");
        assert_eq!(redeem_row(&db, 1, " prizma-test ", t).unwrap()["left"], 1);
        assert_eq!(redeem_row(&db, 1, "PRIZMA-TEST", t).unwrap_err().status, 409, "второй раз тем же человеком");
        assert_eq!(redeem_row(&db, 2, "PRIZMA-TEST", t + 500).unwrap()["left"], 0);
        assert_eq!(redeem_row(&db, 3, "PRIZMA-TEST", t + 900).unwrap_err().status, 410, "опоздал");
        let owned = db.get("SELECT COUNT(*) AS n FROM gifts_owned WHERE gift = 'prizma'", p![]).unwrap().unwrap().int("n");
        assert_eq!(owned, 2);
        let st = state(&db, t + 1000).unwrap();
        assert_eq!(st["drop"]["phase"], "closed");
        assert_eq!(st["drop"]["winners"].as_array().unwrap().len(), 2);
        assert!(state(&db, t + 120_000).unwrap()["drop"].is_null(), "итог гаснет");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stopped_drop_keeps_the_code_for_later() {
        let dir = std::env::temp_dir().join(format!("lg-stop-{}", now_ms()));
        let db = crate::db::open(&dir).unwrap();
        add_code(&db, Some("prizma-stop"), "gift", "prizma", 2).unwrap();
        assert!(stop_drop(&db, 1000).is_err(), "останавливать нечего");
        launch_drop(&db, None, 30, 1000).unwrap();
        stop_drop(&db, 2000).unwrap();
        assert!(state(&db, 3000).unwrap()["drop"].is_null());
        assert_eq!(launch_drop(&db, None, 30, 4000).unwrap()["code"], "PRIZMA-STOP");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn too_many_wrong_codes_lock_the_user_for_a_while() {
        let user = 9_999_001;
        let now = 5_000_000;
        for _ in 0..MAX_MISSES {
            let _ = miss(user, now);
        }
        assert!(locked(user, now + 1000));
        assert!(!locked(user, now + LOCK_MS + 1000));
        MISSES.lock().unwrap().remove(&user);
    }
}

/// Настройки виджетов эфира с пульта: цель по лайкам, характеристики ПК и как часто меняется блок «подарки ⇄ ПК».
const WIDGET_NUMBERS: [(&str, i64, i64, i64); 3] = [("goal", 1000, 10, 1_000_000), ("swap", 10, 0, 600), ("mute", 0, 0, 1)];
const WIDGET_TEXTS: [&str; 4] = ["cpu", "gpu", "ram", "os"];

pub fn widgets(db: &Db) -> R<Value> {
    let stored = db.get("SELECT value FROM settings WHERE name = 'widgets'", p![])?.map(|r| r.str("value").to_string());
    let mut config: Value = stored.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| json!({}));
    for (name, default, _, _) in WIDGET_NUMBERS {
        if !config[name].is_i64() {
            config[name] = json!(default);
        }
    }
    Ok(config)
}

/// Меняются только присланные поля; числа зажимаются в разумные границы, строки обрезаются.
pub fn save_widgets(db: &Db, param: impl Fn(&str) -> Option<String>) -> R<Value> {
    let mut config = widgets(db)?;
    for (name, _, min, max) in WIDGET_NUMBERS {
        if let Some(number) = param(name).and_then(|v| v.trim().parse::<i64>().ok()) {
            config[name] = json!(number.clamp(min, max));
        }
    }
    for name in WIDGET_TEXTS {
        if let Some(text) = param(name) {
            config[name] = json!(text.trim().chars().take(40).collect::<String>());
        }
    }
    // «сбросить» — это отметка времени: виджет на эфире видит, что она сменилась, и обнуляет свой счётчик
    let reset = param("reset").unwrap_or_default();
    for (name, kind) in [("resetLikes", "likes"), ("resetGifts", "gifts")] {
        if reset == kind || reset == "all" {
            config[name] = json!(crate::util::now_ms());
        }
    }
    db.run("INSERT OR REPLACE INTO settings (name, value) VALUES ('widgets', ?)", p![config.to_string()])?;
    Ok(config)
}

#[cfg(test)]
mod widget_tests {
    use super::*;

    #[test]
    fn widget_settings_are_clamped_and_kept() {
        let dir = std::env::temp_dir().join(format!("lg-widgets-{}", std::process::id()));
        let db = crate::db::open(&dir).unwrap();
        db.run("DELETE FROM settings WHERE name = 'widgets'", p![]).unwrap();
        assert_eq!(widgets(&db).unwrap()["goal"], 1000);
        let saved = save_widgets(&db, |n| match n { "goal" => Some("5".into()), "cpu" => Some(format!("  {}  ", "я".repeat(60))), _ => None }).unwrap();
        assert_eq!(saved["goal"], 10);
        assert_eq!(saved["swap"], 10);
        assert_eq!(saved["cpu"].as_str().unwrap().chars().count(), 40);
        assert_eq!(widgets(&db).unwrap(), saved);
        let reset = save_widgets(&db, |n| (n == "reset").then(|| "likes".into())).unwrap();
        assert!(reset["resetLikes"].as_i64().unwrap() > 0);
        assert!(reset["resetGifts"].is_null());
        assert_eq!(reset["goal"], 10);
    }
}

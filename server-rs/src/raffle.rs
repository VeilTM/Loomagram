//! Розыгрыш подарков во время эфира. Каждые N минут (по умолчанию 30) идёт раунд: зрители пишут в чате TikTok
//! «!подарок @ник» (ник из Loomagram), скрипт-мост читает чат через TikFinity и присылает сюда участников.
//! Когда таймер дошёл до нуля, сервер выбирает случайного участника и выдаёт ему подарок. Владелец может
//! разыграть сразу (skip), отменить текущий раунд без победителя (cancel) или выключить розыгрыши совсем (stop).
use crate::app::Ctx;
use crate::db::Db;
use crate::p;
use crate::util::*;
use rand::seq::SliceRandom;
use serde_json::{json, Value};
use std::sync::Arc;

pub const DEFAULT_MINUTES: i64 = 30;
/// Один и тот же человек не выигрывает чаще, чем раз в столько времени.
const WIN_COOLDOWN_MS: i64 = 2 * 3_600_000;
/// Сколько миллисекунд оверлей показывает итог раунда.
const RESULT_SHOW_MS: i64 = 25_000;

fn setting(db: &Db, name: &str) -> Option<String> {
    db.get("SELECT value FROM settings WHERE name = ?", p![name]).ok().flatten().map(|r| r.str("value").to_string())
}

fn set_setting(db: &Db, name: &str, value: &str) -> R<()> {
    db.run("INSERT OR REPLACE INTO settings (name, value) VALUES (?, ?)", p![name, value])?;
    Ok(())
}

pub struct Config {
    pub on: bool,
    pub minutes: i64,
    pub gift: String,
}

pub fn config(db: &Db) -> Config {
    Config {
        on: setting(db, "raffle_on").as_deref() == Some("1"),
        minutes: setting(db, "raffle_minutes").and_then(|v| v.parse().ok()).filter(|m: &i64| (1..=720).contains(m)).unwrap_or(DEFAULT_MINUTES),
        gift: setting(db, "raffle_gift").filter(|g| crate::shop::gift(g).is_some()).unwrap_or_else(|| "iskra".into()),
    }
}

/// Настройки из меню сервера: сколько минут между раундами и какой подарок разыгрывается.
pub fn configure(db: &Db, minutes: Option<i64>, gift: Option<&str>) -> R<()> {
    if let Some(m) = minutes {
        check((1..=720).contains(&m), "Минуты: от 1 до 720")?;
        set_setting(db, "raffle_minutes", &m.to_string())?;
    }
    if let Some(g) = gift {
        check(crate::shop::gift(g).is_some(), "Нет такого подарка")?;
        set_setting(db, "raffle_gift", g)?;
    }
    Ok(())
}

fn open_round(db: &Db) -> R<Option<crate::db::Row>> {
    db.get("SELECT * FROM raffle_rounds WHERE status = 'open' ORDER BY id DESC LIMIT 1", p![])
}

fn new_round(db: &Db, now: i64, minutes: i64) -> R<()> {
    let cfg = config(db);
    db.run("INSERT INTO raffle_rounds (started_at, ends_at, status, gift) VALUES (?, ?, 'open', ?)", p![now, now + minutes * 60_000, cfg.gift.as_str()])?;
    Ok(())
}

/// Закрывает раунд: выбирает победителя (если он есть) и выдаёт подарок. Возвращает id победителя.
fn finish(db: &Db, round: &crate::db::Row, now: i64) -> R<Option<i64>> {
    let id = round.int("id");
    let entries = db.all(
        "SELECT e.user_id AS uid FROM raffle_entries e JOIN users u ON u.id = e.user_id
         WHERE e.round_id = ? AND u.bot_owner IS NULL AND u.banned = 0
           AND e.user_id NOT IN (SELECT winner_id FROM raffle_rounds WHERE status = 'drawn' AND drawn_at > ?)",
        p![id, now - WIN_COOLDOWN_MS],
    )?;
    let ids: Vec<i64> = entries.iter().map(|r| r.int("uid")).collect();
    let winner = ids.choose(&mut rand::thread_rng()).copied();
    let Some(user) = winner else {
        db.run("UPDATE raffle_rounds SET status = 'empty', drawn_at = ? WHERE id = ?", p![now, id])?;
        return Ok(None);
    };
    match crate::shop::grant_row(db, user, None, "gift", round.str("gift")) {
        Ok(()) => {
            db.run("UPDATE raffle_rounds SET status = 'drawn', winner_id = ?, drawn_at = ? WHERE id = ?", p![user, now, id])?;
            if let Some(winner) = db.get("SELECT username FROM users WHERE id = ?", p![user])? {
                crate::notify::push("🎁 Розыгрыш", format!("@{} получает: {}", winner.str("username"), crate::notify::what("gift", round.str("gift"))));
            }
            Ok(Some(user))
        }
        // подарок закончился или сломался: раунд закрывается без победителя
        Err(_) => {
            db.run("UPDATE raffle_rounds SET status = 'empty', drawn_at = ? WHERE id = ?", p![now, id])?;
            Ok(None)
        }
    }
}

/// Раз в пару секунд: если время раунда вышло, разыграть и начать следующий. Возвращает победителя, чтобы его оповестить.
pub fn advance(db: &Db, now: i64) -> R<Option<i64>> {
    let cfg = config(db);
    if !cfg.on {
        return Ok(None);
    }
    db.tx(|| match open_round(db)? {
        None => {
            new_round(db, now, cfg.minutes)?;
            Ok(None)
        }
        Some(r) if now >= r.int("ends_at") => {
            let winner = finish(db, &r, now)?;
            new_round(db, now, cfg.minutes)?;
            Ok(winner)
        }
        Some(_) => Ok(None),
    })
}

/// Кнопки владельца: start, stop, skip (разыграть сейчас), cancel (отменить раунд без победителя).
pub fn control(db: &Db, action: &str, now: i64) -> R<Option<i64>> {
    let cfg = config(db);
    match action {
        "start" => {
            set_setting(db, "raffle_on", "1")?;
            db.tx(|| {
                if open_round(db)?.is_none() {
                    new_round(db, now, cfg.minutes)?;
                }
                Ok(None)
            })
        }
        "stop" => {
            set_setting(db, "raffle_on", "0")?;
            db.tx(|| {
                if let Some(r) = open_round(db)? {
                    db.run("UPDATE raffle_rounds SET status = 'cancelled', drawn_at = ? WHERE id = ?", p![now, r.int("id")])?;
                }
                Ok(None)
            })
        }
        "skip" => {
            check(cfg.on, "Розыгрыши выключены")?;
            db.tx(|| {
                let r = open_round(db)?.ok_or_else(|| ApiError::new(409, "Сейчас нет раунда"))?;
                let winner = finish(db, &r, now)?;
                new_round(db, now, cfg.minutes)?;
                Ok(winner)
            })
        }
        "cancel" => {
            check(cfg.on, "Розыгрыши выключены")?;
            db.tx(|| {
                if let Some(r) = open_round(db)? {
                    db.run("UPDATE raffle_rounds SET status = 'cancelled', drawn_at = ? WHERE id = ?", p![now, r.int("id")])?;
                }
                new_round(db, now, cfg.minutes)?;
                Ok(None)
            })
        }
        _ => Err(ApiError::new(400, "Действие: start, stop, skip или cancel")),
    }
}

/// Участник из чата TikTok: `nick` — ник в Loomagram, `from` — кто написал в TikTok (один человек: одна заявка за раунд).
pub fn enter(db: &Db, nick: &str, from: &str, now: i64) -> R<Value> {
    let cfg = config(db);
    check_s(cfg.on, "Розыгрыш сейчас выключен", 409)?;
    let nick = nick.trim().trim_start_matches('@').to_lowercase();
    check(!nick.is_empty() && nick.len() <= 32, "Нужен ник из Loomagram")?;
    db.tx(|| {
        let round = open_round(db)?.ok_or_else(|| ApiError::new(409, "Сейчас нет раунда"))?;
        let user = db.get("SELECT id, banned, bot_owner, display_name FROM users WHERE username_lower = ?", p![nick.as_str()])?.ok_or_else(|| ApiError::new(404, "В Loomagram нет такого ника"))?;
        check_s(user.int("banned") == 0 && user.is_null("bot_owner"), "Этому аккаунту нельзя участвовать", 403)?;
        let rid = round.int("id");
        let from = from.trim().to_lowercase();
        if !from.is_empty() {
            let used = db.get("SELECT user_id FROM raffle_entries WHERE round_id = ? AND source = ?", p![rid, from.as_str()])?;
            if let Some(u) = used {
                // тот же зритель может поправить ник: заявка переносится на новый
                db.run("DELETE FROM raffle_entries WHERE round_id = ? AND user_id = ?", p![rid, u.int("user_id")])?;
            }
        }
        let added = db.run("INSERT OR IGNORE INTO raffle_entries (round_id, user_id, source, created_at) VALUES (?, ?, ?, ?)", p![rid, user.int("id"), from.as_str(), now])?;
        let total = db.get("SELECT COUNT(*) AS n FROM raffle_entries WHERE round_id = ?", p![rid])?.map_or(0, |r| r.int("n"));
        Ok(json!({"ok": true, "new": added.0 == 1, "name": user.str("display_name"), "entries": total}))
    })
}

/// Для оверлея и страницы управления.
pub fn state(db: &Db, now: i64) -> R<Value> {
    let cfg = config(db);
    let gift = crate::shop::gift(&cfg.gift);
    let round = open_round(db)?.map(|r| {
        let n = db.get("SELECT COUNT(*) AS n FROM raffle_entries WHERE round_id = ?", p![r.int("id")]).ok().flatten().map_or(0, |x| x.int("n"));
        json!({"startedAt": r.int("started_at"), "endsAt": r.int("ends_at"), "entries": n})
    });
    let last = db.get("SELECT * FROM raffle_rounds WHERE status != 'open' ORDER BY id DESC LIMIT 1", p![])?.filter(|r| now - r.opt_int("drawn_at").unwrap_or(0) < RESULT_SHOW_MS).map(|r| {
        let winner = r.opt_int("winner_id").and_then(|id| db.get("SELECT display_name, username FROM users WHERE id = ?", p![id]).ok().flatten()).map(|u| json!({"name": u.str("display_name"), "username": u.str("username")}));
        json!({"id": r.int("id"), "status": r.str("status"), "winner": winner, "at": r.opt_int("drawn_at").unwrap_or(0)})
    });
    Ok(json!({
        "on": cfg.on, "minutes": cfg.minutes,
        "gift": {"id": cfg.gift, "name": gift.map_or("", |g| g.name), "color": gift.map_or("#b57cff", |g| g.color)},
        "round": round, "last": last,
    }))
}

pub fn print_status(db: &Db) -> Result<(), String> {
    let cfg = config(db);
    let st = state(db, now_ms()).map_err(|e| e.message)?;
    println!("Розыгрыш: {}", if cfg.on { "включён" } else { "выключен" });
    println!("Каждые {} мин, подарок: {}", cfg.minutes, st["gift"]["name"].as_str().unwrap_or(""));
    if let Some(r) = st["round"].as_object() {
        let left = (r["endsAt"].as_i64().unwrap_or(0) - now_ms()).max(0) / 1000;
        println!("Текущий раунд: участников {}, до розыгрыша {}:{:02}", r["entries"], left / 60, left % 60);
    }
    Ok(())
}

/// Фон: раз в две секунды проверяет, не пора ли разыграть подарок.
pub async fn run(ctx: Arc<Ctx>) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let result = {
            let _g = ctx.lock();
            advance(&ctx.db, now_ms())
        };
        match result {
            Ok(Some(winner)) => {
                let _ = ctx.announce_user(winner);
            }
            Ok(None) => {}
            Err(e) => eprintln!("[loomagram] розыгрыш: {}", e.message),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_db(tag: &str) -> (Db, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("lg-raffle-{tag}-{}", now_ms()));
        let db = crate::db::open(&dir).unwrap();
        for (i, name) in ["alina", "maxim", "dima"].iter().enumerate() {
            db.run("INSERT INTO users (id, username, username_lower, display_name, pass_salt, pass_hash, color, created_at) VALUES (?, ?, ?, ?, x'00', x'00', '#fff', 0)", p![i as i64 + 1, *name, *name, name.to_uppercase()]).unwrap();
        }
        (db, dir)
    }

    #[test]
    fn round_draws_a_random_entrant_and_gives_the_gift() {
        let (db, dir) = make_db("draw");
        let now = 10_000_000;
        assert!(enter(&db, "alina", "tt1", now).is_err(), "пока выключено");
        control(&db, "start", now).unwrap();
        assert!(enter(&db, "@nobody", "tt0", now).is_err(), "нет такого ника");
        assert_eq!(enter(&db, "@ALINA", "tt1", now).unwrap()["entries"], 1);
        // тот же зритель с другим ником: заявка переносится, а не удваивается
        assert_eq!(enter(&db, "maxim", "tt1", now).unwrap()["entries"], 1);
        assert_eq!(enter(&db, "dima", "tt2", now).unwrap()["entries"], 2);
        assert!(advance(&db, now + 60_000).unwrap().is_none(), "время ещё не вышло");
        let winner = advance(&db, now + 31 * 60_000).unwrap().expect("победитель");
        assert!(winner == 2 || winner == 3, "победил участник: {winner}");
        let n = db.get("SELECT COUNT(*) AS n FROM gifts_owned WHERE owner_id = ? AND gift = 'iskra'", p![winner]).unwrap().unwrap().int("n");
        assert_eq!(n, 1);
        // следующий раунд уже идёт
        assert!(state(&db, now + 31 * 60_000).unwrap()["round"]["endsAt"].as_i64().unwrap() > now + 31 * 60_000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn skip_cancel_and_stop_work() {
        let (db, dir) = make_db("ctl");
        let now = 20_000_000;
        control(&db, "start", now).unwrap();
        enter(&db, "alina", "a", now).unwrap();
        // отмена: победителя нет, заявки сброшены, таймер идёт заново
        assert!(control(&db, "cancel", now + 1000).unwrap().is_none());
        assert_eq!(state(&db, now + 1000).unwrap()["round"]["entries"], 0);
        assert_eq!(state(&db, now + 2000).unwrap()["last"]["status"], "cancelled");
        enter(&db, "maxim", "b", now + 2000).unwrap();
        // «пропустить» разыгрывает сразу
        assert_eq!(control(&db, "skip", now + 3000).unwrap(), Some(2));
        assert_eq!(state(&db, now + 3500).unwrap()["last"]["winner"]["username"], "maxim");
        // победитель не выигрывает чаще раза в два часа: в пустом раунде победителя нет
        enter(&db, "maxim", "c", now + 4000).unwrap();
        assert!(control(&db, "skip", now + 5000).unwrap().is_none());
        assert_eq!(state(&db, now + 5500).unwrap()["last"]["status"], "empty");
        control(&db, "stop", now + 6000).unwrap();
        assert_eq!(state(&db, now + 6000).unwrap()["on"], false);
        assert!(state(&db, now + 6000).unwrap()["round"].is_null());
        assert!(control(&db, "skip", now + 7000).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

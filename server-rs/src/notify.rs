//! Уведомления владельцу на телефон через ntfy.sh и фоновый присмотр за сервером: суточная копия и место на диске.
//! Канал длинный и случайный: кто его знает, тот читает. Поэтому в текстах только ник и что случилось.
use crate::app::Ctx;
use crate::db::Db;
use crate::p;
use crate::util::now_ms;
use once_cell::sync::OnceCell;
use serde_json::json;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

const SERVER: &str = "https://ntfy.sh/";
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// Одно и то же уведомление не чаще раза в десять минут, всего не больше тридцати в час.
const REPEAT_MS: i64 = 10 * 60_000;
const PER_HOUR: usize = 30;

static SENDER: OnceCell<UnboundedSender<(String, String)>> = OnceCell::new();

/// Поставить уведомление в очередь. Не ждёт и не ошибается: вне работающего сервера ничего не делает.
pub fn push(title: &str, text: impl Into<String>) {
    if let Some(sender) = SENDER.get() {
        let _ = sender.send((title.to_string(), text.into()));
    }
}

/// «подарок „Искра“» или «галочка на месяц».
pub fn what(kind: &str, item: &str) -> String {
    if kind == "badge" {
        return "галочка на месяц".into();
    }
    crate::shop::gift(item).map_or_else(|| item.to_string(), |g| format!("подарок «{}»", g.name))
}

pub fn setting(db: &Db, name: &str) -> Option<String> {
    db.get("SELECT value FROM settings WHERE name = ?", p![name]).ok().flatten().map(|r| r.str("value").to_string())
}

pub fn set_setting(db: &Db, name: &str, value: &str) {
    let _ = db.run("INSERT OR REPLACE INTO settings (name, value) VALUES (?, ?)", p![name, value]);
}

pub fn enabled(db: &Db) -> bool {
    setting(db, "ntfy_on").as_deref() == Some("1")
}

/// Канал создаётся один раз и остаётся: телефон подписывается на него.
pub fn topic(db: &Db) -> String {
    match setting(db, "ntfy_topic") {
        Some(t) if !t.is_empty() => t,
        _ => {
            let made = format!("loomagram-{}", crate::util::random_hex(12));
            set_setting(db, "ntfy_topic", &made);
            made
        }
    }
}

pub async fn send(client: &reqwest::Client, topic: &str, title: &str, text: &str) -> Result<(), String> {
    let body = json!({ "topic": topic, "title": title, "message": text });
    let answer = client.post(SERVER).json(&body).send().await.map_err(|e| format!("ntfy.sh недоступен: {e}"))?;
    answer.error_for_status().map(|_| ()).map_err(|e| format!("ntfy.sh отказал: {e}"))
}

pub fn client() -> reqwest::Client {
    reqwest::Client::builder().timeout(std::time::Duration::from_secs(15)).build().expect("http client")
}

/// Пропускать ли уведомление: защита телефона от потока одинаковых сообщений.
struct Throttle {
    last: HashMap<String, i64>,
    sent: VecDeque<i64>,
}

impl Throttle {
    fn new() -> Self {
        Throttle { last: HashMap::new(), sent: VecDeque::new() }
    }

    fn allow(&mut self, key: &str, now: i64) -> bool {
        while self.sent.front().map_or(false, |t| now - t > 3_600_000) {
            self.sent.pop_front();
        }
        self.last.retain(|_, t| now - *t < REPEAT_MS);
        if self.sent.len() >= PER_HOUR || self.last.contains_key(key) {
            return false;
        }
        self.last.insert(key.to_string(), now);
        self.sent.push_back(now);
        true
    }
}

/// Запускается вместе с сервером: разбирает очередь уведомлений и раз в десять минут присматривает за сервером.
pub fn start(ctx: Arc<Ctx>, db_dir: PathBuf) {
    let (sender, mut queue) = unbounded_channel::<(String, String)>();
    let _ = SENDER.set(sender);
    let worker = ctx.clone();
    tokio::spawn(async move {
        let client = client();
        let mut throttle = Throttle::new();
        while let Some((title, text)) = queue.recv().await {
            if !enabled(&worker.db) || !throttle.allow(&format!("{title}|{text}"), now_ms()) {
                continue;
            }
            if let Err(e) = send(&client, &topic(&worker.db), &title, &text).await {
                eprintln!("[loomagram] уведомление: {e}");
            }
        }
    });
    tokio::spawn(async move {
        let mut low = false;
        let mut failed_at = 0i64;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(600)).await;
            let now = now_ms();
            // суточная копия
            let due = setting(&ctx.db, "auto_backup").as_deref() != Some("0")
                && now - setting(&ctx.db, "last_backup").and_then(|v| v.parse().ok()).unwrap_or(0i64) > DAY_MS
                && now - failed_at > DAY_MS;
            if due {
                let (job, dir) = (ctx.clone(), db_dir.clone());
                let target = auto_backup_dir(&db_dir);
                let done = tokio::task::spawn_blocking(move || crate::backup(&job.db, &dir, &target)).await;
                if !matches!(done, Ok(Ok(()))) {
                    failed_at = now;
                    push("Копия не удалась", "Суточная копия данных не создалась. Откройте меню сервера, пункт 11.");
                }
            }
            // суточный отчёт
            if setting(&ctx.db, "report").as_deref() != Some("0") && now - setting(&ctx.db, "last_report").and_then(|v| v.parse().ok()).unwrap_or(0i64) > DAY_MS {
                if setting(&ctx.db, "last_report").is_some() {
                    push("📊 Отчёт за сутки", daily_report(&ctx.db, now, ctx.hub.online_users()));
                }
                set_setting(&ctx.db, "last_report", &now.to_string());
            }
            // место на диске: сообщаем один раз, пока не освободят
            if let Some((_, percent)) = disk_free(&db_dir) {
                if percent < 10 && !low {
                    push("Мало места", format!("На диске сервера свободно {percent}%."));
                }
                low = percent < 10;
            }
        }
    });
}

/// Что случилось за сутки: только числа.
pub fn daily_report(db: &Db, now: i64, online: usize) -> String {
    let since = now - DAY_MS;
    let count = |sql: &str| db.get(sql, p![since]).ok().flatten().map_or(0, |r| r.int("n"));
    format!(
        "Новых людей: {}. Сообщений: {}. Подарков выдано: {}. Сейчас онлайн: {online}.",
        count("SELECT COUNT(*) AS n FROM users WHERE bot_owner IS NULL AND created_at > ?"),
        count("SELECT COUNT(*) AS n FROM messages WHERE created_at > ?"),
        count("SELECT COUNT(*) AS n FROM gifts_owned WHERE created_at > ?"),
    )
}

/// Отдельная папка: автокопии сами удаляют только свои старые, ручные не трогают.
pub fn auto_backup_dir(db_dir: &Path) -> PathBuf {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && cfg!(target_os = "linux") => PathBuf::from(home).join("loomagram-backups").join("auto"),
        _ => db_dir.join("backups-auto"),
    }
}

/// Свободное место на диске с данными: (гигабайты, проценты). Только там, где есть `df`.
pub fn disk_free(dir: &Path) -> Option<(f64, i64)> {
    let out = std::process::Command::new("df").arg("-Pk").arg(dir).output().ok()?;
    parse_df(&String::from_utf8_lossy(&out.stdout))
}

fn parse_df(text: &str) -> Option<(f64, i64)> {
    let fields: Vec<&str> = text.lines().nth(1)?.split_whitespace().collect();
    let total: f64 = fields.get(1)?.parse().ok()?;
    let free: f64 = fields.get(3)?.parse().ok()?;
    (total > 0.0).then(|| (free / 1_048_576.0, (free * 100.0 / total).round() as i64))
}

/// `notify status|on|off|test` — для меню.
pub async fn command(db: &Db, args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("on") => {
            set_setting(db, "ntfy_on", "1");
            let topic = topic(db);
            println!("Уведомления включены. Канал: {topic}");
        }
        Some("off") => {
            set_setting(db, "ntfy_on", "0");
            println!("Уведомления выключены.");
        }
        Some("test") => {
            send(&client(), &topic(db), "Loomagram", "Пробное уведомление: всё работает.").await?;
            println!("Пробное уведомление отправлено. Оно должно прийти на телефон за несколько секунд.");
        }
        Some("report") => {
            let on = args.get(1).map(String::as_str) != Some("off");
            set_setting(db, "report", if on { "1" } else { "0" });
            println!("Суточный отчёт {}.", if on { "включён" } else { "выключен" });
        }
        _ => {
            println!("Уведомления: {}", if enabled(db) { "включены" } else { "выключены" });
            println!("Суточный отчёт: {}", if setting(db, "report").as_deref() != Some("0") { "включён" } else { "выключен" });
            println!("1. Поставьте на телефон приложение ntfy (Google Play, App Store или ntfy.sh).");
            println!("2. Нажмите «+» и подпишитесь на канал:\n\n   {}\n", topic(db));
            println!("Название канала никому не показывайте: кто его знает, тот читает уведомления.");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats_and_floods_are_held_back() {
        let mut t = Throttle::new();
        assert!(t.allow("a", 1_000));
        assert!(!t.allow("a", 2_000), "повтор");
        assert!(t.allow("a", 1_000 + REPEAT_MS + 1), "через десять минут снова можно");
        let mut t = Throttle::new();
        for i in 0..PER_HOUR {
            assert!(t.allow(&i.to_string(), 1_000));
        }
        assert!(!t.allow("лишнее", 2_000), "больше тридцати в час нельзя");
        assert!(t.allow("позже", 3_700_000));
    }

    #[test]
    fn report_counts_the_last_day() {
        let dir = std::env::temp_dir().join(format!("lg-report-{}", now_ms()));
        let db = crate::db::open(&dir).unwrap();
        db.run("INSERT INTO users (username, username_lower, display_name, pass_salt, pass_hash, color, created_at) VALUES ('a','a','A',x'00',x'00','#fff', ?)", p![now_ms()]).unwrap();
        let text = daily_report(&db, now_ms() + 1000, 3);
        assert!(text.starts_with("Новых людей: 1. Сообщений: 0."), "{text}");
        assert!(text.ends_with("Сейчас онлайн: 3."));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn df_output_is_read() {
        let out = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda1 104857600 94371840 10485760 90% /\n";
        let (gb, percent) = parse_df(out).unwrap();
        assert!((gb - 10.0).abs() < 0.01);
        assert_eq!(percent, 10);
        assert!(parse_df("мусор").is_none());
    }
}

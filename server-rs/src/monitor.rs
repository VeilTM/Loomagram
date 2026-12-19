//! Живая статистика для пункта меню «Монитор»: сервер отдаёт числа по /local/stats (только своему компьютеру),
//! а меню раз в секунду перерисовывает экран с полосками и графиками за последнюю минуту.
use crate::app::Ctx;
use crate::p;
use crate::ui;
use crate::util::{now_ms, R};
use once_cell::sync::Lazy;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

static STARTED: Lazy<i64> = Lazy::new(now_ms);
/// (тики процессора процесса, когда измерены) — для расчёта загрузки между двумя опросами.
static CPU: Lazy<Mutex<(u64, i64)>> = Lazy::new(|| Mutex::new((0, 0)));

pub fn mark_started() {
    Lazy::force(&STARTED);
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// Значение в килобайтах из строки вида «Name:   123 kB».
fn kb(text: &str, name: &str) -> Option<u64> {
    text.lines().find(|l| l.starts_with(name))?.split_whitespace().nth(1)?.parse().ok()
}

/// utime + stime из /proc/self/stat (после имени в скобках это 12-е и 13-е поля).
fn cpu_ticks(stat: &str) -> Option<u64> {
    let rest = &stat[stat.rfind(')')? + 2..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    Some(fields.get(11)?.parse::<u64>().ok()? + fields.get(12)?.parse::<u64>().ok()?)
}

/// Процентов одного ядра с прошлого опроса (тик процессора в Linux — 1/100 секунды).
fn cpu_percent(now: i64) -> Option<f64> {
    let ticks = cpu_ticks(&read("/proc/self/stat"))?;
    let mut last = CPU.lock().unwrap();
    let (before, at) = *last;
    *last = (ticks, now);
    (at > 0 && now > at).then(|| (ticks.saturating_sub(before)) as f64 * 1000.0 / (now - at) as f64)
}

pub fn snapshot(ctx: &Arc<Ctx>) -> R<Value> {
    let now = now_ms();
    let count = |sql: &str, since: i64| -> R<i64> { Ok(ctx.db.get(sql, p![since])?.map_or(0, |r| r.int("n"))) };
    let (connections, talking) = ctx.hub.totals();
    let memory = read("/proc/meminfo");
    let raffle = crate::raffle::state(&ctx.db, now)?;
    Ok(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "uptime": (now - *STARTED) / 1000,
        "online": ctx.hub.online_users(),
        "connections": connections,
        "talking": talking,
        "users": count("SELECT COUNT(*) AS n FROM users WHERE bot_owner IS NULL AND created_at >= ?", 0)?,
        "newToday": count("SELECT COUNT(*) AS n FROM users WHERE bot_owner IS NULL AND created_at > ?", now - 86_400_000)?,
        "perMinute": count("SELECT COUNT(*) AS n FROM messages WHERE created_at > ?", now - 60_000)?,
        "today": count("SELECT COUNT(*) AS n FROM messages WHERE created_at > ?", now - 86_400_000)?,
        "filesBytes": count("SELECT COALESCE(SUM(size), 0) AS n FROM files WHERE created_at >= ?", 0)?,
        "rssKb": kb(&read("/proc/self/status"), "VmRSS:"),
        "memTotalKb": kb(&memory, "MemTotal:"),
        "memFreeKb": kb(&memory, "MemAvailable:"),
        "cpu": cpu_percent(now),
        "load": read("/proc/loadavg").split_whitespace().next(),
        "raffle": raffle,
        "now": now,
    }))
}

/// Последняя минута для графиков.
#[derive(Default)]
pub struct History {
    online: VecDeque<i64>,
    messages: VecDeque<i64>,
}

impl History {
    pub fn push(&mut self, stats: &Value) {
        for (series, name) in [(&mut self.online, "online"), (&mut self.messages, "perMinute")] {
            series.push_back(stats[name].as_i64().unwrap_or(0));
            while series.len() > 60 {
                series.pop_front();
            }
        }
    }
}

fn spark(values: &VecDeque<i64>, width: usize) -> String {
    const LEVELS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let top = values.iter().copied().max().unwrap_or(0).max(1);
    values.iter().skip(values.len().saturating_sub(width)).map(|v| LEVELS[((*v).max(0) * 7 / top) as usize]).collect()
}

fn bar(share: f64, width: usize) -> (String, String) {
    let filled = (share.clamp(0.0, 1.0) * width as f64).round() as usize;
    ("█".repeat(filled), "░".repeat(width - filled))
}

fn duration(seconds: i64) -> String {
    let (days, hours, minutes) = (seconds / 86400, seconds / 3600 % 24, seconds / 60 % 60);
    match (days, hours) {
        (0, 0) => format!("{minutes} мин {} с", seconds % 60),
        (0, _) => format!("{hours} ч {minutes} мин"),
        _ => format!("{days} дн {hours} ч"),
    }
}

/// Экран монитора целиком.
pub fn render(stats: &Value, history: &History, width: usize) -> String {
    let title = ui::paint("1;38;5;141", "∞ LOOMAGRAM · МОНИТОР");
    if !stats.is_object() {
        return format!("\n  {title}\n\n  {}\n", ui::paint(ui::RED, "● сервер не отвечает"));
    }
    let n = |name: &str| stats[name].as_i64().unwrap_or(0);
    let size = if width < 60 { 14 } else { 30 };
    let row = |label: &str, value: String| format!("  {} {value}\n", ui::paint(ui::DIM, &format!("{label:<11}")));
    let meter = |label: &str, share: f64, text: String| {
        let color = if share > 0.85 { ui::RED } else if share > 0.6 { ui::AMBER } else { ui::GREEN };
        let (full, empty) = bar(share, size);
        row(label, format!("{}{} {text}", ui::paint(color, &full), ui::paint(ui::DIM, &empty)))
    };
    let mut out = format!("\n  {title}   {} {}\n\n", ui::paint(ui::GREEN, "● работает"), ui::paint(ui::DIM, &format!("v{}", stats["version"].as_str().unwrap_or(""))));
    out += &row("аптайм", duration(n("uptime")));
    out += &row("онлайн", format!("{}  {}", ui::paint(ui::BOLD, &n("online").to_string()), ui::paint(ui::DIM, &format!("соединений {}, в звонках {}", n("connections"), n("talking")))));
    out += &row("", ui::paint(ui::BLUE, &spark(&history.online, size)));
    out += &row("сообщений", format!("{}  {}", ui::paint(ui::BOLD, &format!("{}/мин", n("perMinute"))), ui::paint(ui::DIM, &format!("за сутки {}", n("today")))));
    out += &row("", ui::paint(ui::VIOLET, &spark(&history.messages, size)));
    out += &row("людей", format!("{}  {}", ui::paint(ui::BOLD, &n("users").to_string()), ui::paint(ui::DIM, &format!("новых за сутки {}", n("newToday")))));
    out += &row("файлы", format!("{:.1} МБ", n("filesBytes") as f64 / 1_048_576.0));
    out += "\n";
    if let Some(cpu) = stats["cpu"].as_f64() {
        out += &meter("процессор", cpu / 100.0, format!("{cpu:.1}%  нагрузка {}", stats["load"].as_str().unwrap_or("—")));
    }
    let (total, free) = (n("memTotalKb"), n("memFreeKb"));
    if total > 0 {
        out += &meter("память", (total - free) as f64 / total as f64, format!("{:.1} из {:.1} ГБ", (total - free) as f64 / 1_048_576.0, total as f64 / 1_048_576.0));
        out += &row("сервер", format!("занимает {:.0} МБ", n("rssKb") as f64 / 1024.0));
    }
    let raffle = &stats["raffle"];
    out += "\n";
    out += &row(
        "розыгрыш",
        match raffle["round"]["endsAt"].as_i64() {
            Some(end) => {
                let left = (end - n("now")).max(0) / 1000;
                format!("{}  {}", ui::paint(ui::AMBER, &format!("{}:{:02}", left / 60, left % 60)), ui::paint(ui::DIM, &format!("участников {}", raffle["round"]["entries"].as_i64().unwrap_or(0))))
            }
            None => ui::paint(ui::DIM, "выключен"),
        },
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proc_files_are_read() {
        assert_eq!(cpu_ticks("123 (loom a) S 1 1 1 0 -1 4194560 100 0 0 0 250 50 0 0 20 0"), Some(300));
        assert_eq!(kb("VmPeak:  10 kB\nVmRSS:\t 2048 kB\n", "VmRSS:"), Some(2048));
        assert_eq!(cpu_ticks("мусор"), None);
    }

    #[test]
    fn screen_is_drawn_and_graphs_keep_a_minute() {
        let stats = json!({"version": "1.17.0", "uptime": 3700, "online": 3, "perMinute": 5, "memTotalKb": 1000, "memFreeKb": 400, "cpu": 12.5, "now": 1000, "raffle": {"round": {"endsAt": 61000, "entries": 2}}});
        let mut history = History::default();
        for _ in 0..100 {
            history.push(&stats);
        }
        assert_eq!(history.online.len(), 60);
        let screen = render(&stats, &history, 100);
        for part in ["МОНИТОР", "1 ч 1 мин", "5/мин", "12.5%", "1:00", "участников 2"] {
            assert!(screen.contains(part), "нет «{part}» в\n{screen}");
        }
        assert!(render(&Value::Null, &history, 100).contains("не отвечает"));
        assert_eq!(duration(5), "0 мин 5 с");
    }
}

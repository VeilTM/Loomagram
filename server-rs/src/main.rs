//! Сервер Loomagram на Rust: тот же протокол и та же база, что у сервера на Node.
mod account;
mod app;
mod assistant;
mod auth;
mod content;
mod db;
mod escrow;
mod files;
mod handlers;
mod http;
mod hub;
mod identity;
mod mail;
mod menu;
mod monitor;
mod model;
mod notices;
mod notify;
mod promo;
mod raffle;
mod shop;
mod packs;
mod push;
mod share;
mod social;
mod stories;
mod ui;
mod util;
mod voice;
mod web;
mod ws;

use axum::routing::get;
use axum::Router;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

const PREFERRED_PORT: u16 = 47600;

/// Папка данных: она живёт отдельно от программы, обновление и удаление пакета её не трогают.
fn data_dir() -> PathBuf {
    for name in ["LOOMAGRAM_DATA", "VIBEGRAM_DATA"] {
        if let Ok(v) = std::env::var(name) {
            if !v.is_empty() {
                return PathBuf::from(v);
            }
        }
    }
    if cfg!(windows) {
        let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
        return PathBuf::from(base).join("vibegram-server");
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".config").join("vibegram-server")
}

/// Папка с интерфейсом (renderer и web): рядом с программой или из LOOMAGRAM_ASSETS.
fn assets_dir() -> PathBuf {
    if let Ok(v) = std::env::var("LOOMAGRAM_ASSETS") {
        if !v.is_empty() {
            return PathBuf::from(v);
        }
    }
    let exe = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)).unwrap_or_default();
    for candidate in [exe.join("assets"), PathBuf::from("/usr/share/loomagram-server/assets"), exe.join("..").join("src")] {
        if candidate.join("renderer").is_dir() {
            return candidate;
        }
    }
    exe.join("assets")
}

fn port_from(data: &std::path::Path) -> Option<u16> {
    for name in ["LOOMAGRAM_PORT", "VIBEGRAM_PORT"] {
        if let Some(p) = std::env::var(name).ok().and_then(|v| v.parse::<u16>().ok()) {
            return Some(p);
        }
    }
    let text = std::fs::read_to_string(data.join("server-address.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.get("port").and_then(|p| p.as_u64()).and_then(|p| u16::try_from(p).ok())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate()).expect("signal");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[tokio::main]
async fn main() {
    if let Err(message) = run().await {
        eprintln!("[loomagram] {message}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let data = data_dir();
    std::fs::create_dir_all(&data).map_err(|e| format!("Не удалось создать папку данных {}: {e}", data.display()))?;
    let identity = identity::Identity::load(&data)?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Меню открывается до базы данных: оно может работать от root и не должно создавать в базе чужие файлы.
    use std::io::IsTerminal;
    let want_menu = args.first().map(String::as_str) == Some("menu")
        || (args.is_empty() && cfg!(target_os = "linux") && std::io::stdin().is_terminal() && std::io::stdout().is_terminal());
    if want_menu {
        menu::run(&data, &identity.invite, env!("CARGO_PKG_VERSION")).await;
        return Ok(());
    }
    // Двойной щелчок по программе в Windows: если почта ещё не настроена, сначала короткий мастер настройки.
    if args.is_empty() && std::io::stdin().is_terminal() && !menu::configured(&data) {
        menu::first_run(&data, &identity.invite).await;
    }
    let db_dir = data.join("server");
    let database = db::open(&db_dir).map_err(|e| e.message)?;
    match args.first().map(String::as_str) {
        Some("invite") => {
            println!("{}", identity.invite);
            return Ok(());
        }
        Some("backup") => {
            let target = args.get(1).ok_or("Использование: loomagram-server backup <папка>")?;
            return backup(&database, &db_dir, std::path::Path::new(target));
        }
        Some("header") => return menu::print_header(&database, &db_dir),
        Some("notify") => return notify::command(&database, &args[1..]).await,
        Some("autobackup") => {
            let on = args.get(1).map(String::as_str) != Some("off");
            notify::set_setting(&database, "auto_backup", if on { "1" } else { "0" });
            println!("Автокопия {}.", if on { "включена" } else { "выключена" });
            return Ok(());
        }
        Some("pay") => return menu::pay_setup(&database),
        Some("paid") => {
            let rub = args.get(2).and_then(|v| v.parse().ok()).ok_or("Использование: loomagram-server paid <юзернейм> <рубли>")?;
            return menu::paid(&database, args.get(1).ok_or("Нужен юзернейм")?, rub);
        }
        Some("transfers") => return menu::print_transfers(&database),
        Some("promo") => return menu::promo_command(&database, &args[1..]),
        Some("overlay") => return menu::print_overlay(&database),
        Some("raffle") => return menu::raffle_command(&database, &args[1..]),
        Some("stats") => return menu::print_stats(&database),
        Some("users") => return menu::print_users(&database),
        Some("admin") => {
            let usage = "Использование: loomagram-server admin <юзернейм> on|off";
            let value = match args.get(2).map(String::as_str) {
                Some("on") => true,
                Some("off") => false,
                _ => return Err(usage.into()),
            };
            return menu::set_admin(&database, args.get(1).ok_or(usage)?, value);
        }
        Some("owner") => return menu::set_owner(&database, args.get(1).ok_or("Использование: loomagram-server owner <юзернейм>")?),
        Some("delete") => {
            let usage = "Использование: loomagram-server delete <юзернейм> yes (вернуть аккаунт будет нельзя)";
            if args.get(2).map(String::as_str) != Some("yes") {
                return Err(usage.into());
            }
            return menu::delete_user(&database, &db_dir.join("files"), args.get(1).ok_or(usage)?);
        }
        Some("--version") | Some("version") => {
            println!("loomagram-server {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        _ => {}
    }
    let ctx = Arc::new(app::Ctx::new(database, data.clone(), db_dir.clone(), assets_dir(), identity));
    ctx.files_init();

    let llm = std::env::var("LOOMAGRAM_LLM")
        .or_else(|_| std::env::var("VIBEGRAM_LLM"))
        .unwrap_or_else(|_| "http://127.0.0.1:1235".into()); // LM Studio на этом же ПК
    push::start(&ctx);
    tokio::spawn(shop::run(ctx.clone()));
    tokio::spawn(raffle::run(ctx.clone()));
    let _ = ctx.assistant.set(assistant::Assistant::start(ctx.clone(), llm));

    // Раз в секунду: отложенные и исчезающие сообщения.
    let ticker = ctx.clone();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(std::time::Duration::from_secs(1));
        let mut seconds = 0u32;
        loop {
            every.tick().await;
            if seconds % 10 == 0 {
                menu::save_online(&ticker.db, ticker.hub.online_users());
            }
            seconds = seconds.wrapping_add(1);
            if let Err(e) = ticker.tick() {
                eprintln!("[loomagram] tick {}", e.message);
            }
        }
    });

    let app = Router::new().route("/ws", get(ws::upgrade)).fallback(http::handle).with_state(ctx.clone());
    let wanted = port_from(&data);
    let host: std::net::IpAddr = std::env::var("LOOMAGRAM_HOST").ok().and_then(|h| h.parse().ok()).unwrap_or([0, 0, 0, 0].into());
    let listener = match tokio::net::TcpListener::bind(SocketAddr::new(host, wanted.unwrap_or(PREFERRED_PORT))).await {
        Ok(l) => l,
        Err(e) if wanted.is_some() => return Err(format!("Порт {} недоступен: {e}", wanted.unwrap())),
        Err(_) => tokio::net::TcpListener::bind(SocketAddr::new(host, 0)).await.map_err(|e| e.to_string())?,
    };
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    println!("[loomagram] сервер запущен на порту {port}, данные: {}", data.display());
    monitor::mark_started();
    notify::start(ctx.clone(), db_dir.clone());
    notify::push("🟢 Сервер запущен", format!("Loomagram {}", env!("CARGO_PKG_VERSION")));
    println!("[loomagram] приглашение: {}", ctx.identity.invite);
    if std::io::stdin().is_terminal() {
        println!("[loomagram] настройка (почта, порт): запустите эту программу с аргументом menu");
    }
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|e| e.to_string())?;
    if let Some(a) = ctx.assistant.get() {
        a.close();
    }
    Ok(())
}

/// Копия: <папка>/vibegram-backup/<дата>/vibegram.db и общая для всех копий папка files; хранится 7 последних.
pub(crate) fn backup(database: &db::Db, db_dir: &std::path::Path, target: &std::path::Path) -> Result<(), String> {
    use crate::p;
    let root = target.join("vibegram-backup");
    let files = root.join("files");
    let stamp = util::now_ms();
    let dir = root.join(format!("{}", chrono_like(stamp)));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&files).map_err(|e| e.to_string())?;
    let db_copy = dir.join("vibegram.db");
    database.run("VACUUM INTO ?", p![db_copy.to_string_lossy().to_string()]).map_err(|e| e.message)?;
    let ids = database.all("SELECT id FROM files", p![]).map_err(|e| e.message)?;
    let mut copied = 0;
    for row in &ids {
        let id = row.str("id");
        let to = files.join(id);
        if !to.exists() && std::fs::copy(db_dir.join("files").join(id), &to).is_ok() {
            copied += 1;
        }
    }
    let mut copies: Vec<String> = std::fs::read_dir(&root)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with("20") && n.contains('T'))
        .collect();
    copies.sort();
    let extra = copies.len().saturating_sub(7);
    for old in copies.into_iter().take(extra) {
        let _ = std::fs::remove_dir_all(root.join(old));
    }
    notify::set_setting(database, "last_backup", &stamp.to_string());
    println!("[loomagram] копия: {} (новых файлов: {copied})", dir.display());
    Ok(())
}

/// Дата вида 2026-12-15T10-20-30-123Z из миллисекунд эпохи (без внешних библиотек).
fn chrono_like(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{:02}-{:02}-{:02}-{:03}Z", rem / 3600, rem % 3600 / 60, rem % 60, ms.rem_euclid(1000))
}

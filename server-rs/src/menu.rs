//! Меню настройки в терминале: `loomagram-server menu` (на Linux также просто `sudo loomagram-server`).
//! Всё, что нужно владельцу сервера, выбирается цифрой: приглашение, почта, порт, копия данных, служба.
use crate::db::Db;
use crate::ui;
use crate::p;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

fn ask(prompt: &str) -> String {
    print!("{prompt}");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line).unwrap_or(0) == 0 {
        std::process::exit(0); // ввод закрыт
    }
    line.trim().to_string()
}

fn pause() {
    ask("\nНажмите Enter, чтобы вернуться в меню… ");
}

/// Файлы, созданные от имени root, отдаём владельцу папки данных, иначе служба их не прочитает.
fn write_file(data: &Path, name: &str, text: &str, secret: bool) -> Result<(), String> {
    let file = data.join(name);
    std::fs::write(&file, text).map_err(|e| format!("Не удалось записать {}: {e}. Запустите меню через sudo.", file.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if secret {
            let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600));
        }
        if let Ok(meta) = std::fs::metadata(data) {
            let _ = std::os::unix::fs::chown(&file, Some(meta.uid()), Some(meta.gid()));
        }
    }
    let _ = secret;
    Ok(())
}

fn read_json(data: &Path, name: &str) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(data.join(name)).ok()?).ok()
}

fn current_port(data: &Path) -> Option<u16> {
    read_json(data, "server-address.json")?.get("port")?.as_u64().and_then(|p| u16::try_from(p).ok())
}

fn mail_summary(data: &Path) -> String {
    match read_json(data, "mail.json") {
        Some(c) if c.get("script").is_some() => "через скрипт Google".into(),
        Some(c) if c.get("user").is_some() && c.get("pass").is_some() => format!("Gmail, {}", c["user"].as_str().unwrap_or("")),
        _ => "НЕ НАСТРОЕНА: люди не смогут войти".into(),
    }
}

/// Достаточно ли настроено, чтобы люди могли войти: нужна почта для кодов.
pub fn configured(data: &Path) -> bool {
    !mail_summary(data).starts_with("НЕ НАСТРОЕНА")
}

/// Мастер для самого первого запуска: почта и приглашение.
pub async fn first_run(data: &Path, invite: &str) {
    println!("\n=== Первая настройка Loomagram Server ===");
    println!("Это займёт пару минут. Любой шаг можно пропустить и вернуться к нему позже: запустите программу с аргументом menu.");
    println!("\n--- Почта ---");
    println!("Сервер присылает людям код входа письмом.");
    setup_mail(data).await;
    println!("\nГотово. Приглашение для людей (его вводят в приложении):\n\n{invite}\n");
    println!("Запускаю сервер. Окно закрывать нельзя, пока сервер нужен.\n");
}

fn systemd() -> bool {
    cfg!(target_os = "linux") && Path::new("/run/systemd/system").is_dir()
}

/// Служба, поставленная в домашнюю папку без sudo (`systemctl --user`).
fn user_service() -> bool {
    std::env::var("HOME").map_or(false, |home| Path::new(&home).join(".config/systemd/user/loomagram.service").is_file())
}

/// systemctl или journalctl, нацеленные на нашу службу: из пакета или пользовательскую.
fn service_tool(program: &str, before: &[&str], after: &[&str]) -> Command {
    let mut command = Command::new(program);
    let unit = if user_service() {
        command.arg("--user");
        "loomagram"
    } else {
        "loomagram-server"
    };
    command.args(before).arg(unit).args(after);
    command
}

fn service_state() -> String {
    if !systemd() {
        return "служба systemd не найдена (сервер запускается вручную)".into();
    }
    let out = service_tool("systemctl", &["is-active"], &[]).output();
    match out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()) {
        Ok(s) if s == "active" => "работает".into(),
        Ok(s) if !s.is_empty() => format!("не работает ({s})"),
        _ => "неизвестно".into(),
    }
}

fn restart_service() {
    if !systemd() {
        println!("Службы systemd здесь нет. Остановите сервер и запустите его заново.");
        return;
    }
    match service_tool("systemctl", &["restart"], &[]).status() {
        Ok(s) if s.success() => println!("Сервер перезапущен."),
        _ => println!("Не удалось перезапустить службу. Запустите меню через sudo."),
    }
}

fn backup_command() -> PathBuf {
    let wrapper = PathBuf::from("/usr/bin/loomagram-server");
    if wrapper.exists() { wrapper } else { std::env::current_exe().unwrap_or_else(|_| "loomagram-server".into()) }
}

async fn setup_mail(data: &Path) {
    ui::clear();
    println!("\nКак отправлять письма с кодом входа?");
    println!("  1. Через Gmail (нужен адрес Gmail и «пароль приложения»)");
    println!("  2. Через скрипт Google (адрес скрипта вида https://script.google.com/…/exec)");
    println!("  0. Назад");
    let config = match ask("Выбор: ").as_str() {
        "1" => {
            println!("\nПароль приложения создаётся в аккаунте Google: Безопасность → Двухэтапная проверка → Пароли приложений.");
            println!("Обычный пароль от почты не подойдёт.");
            let user = ask("Адрес Gmail: ");
            let pass = ask("Пароль приложения (16 букв, пробелы не важны): ");
            if !user.contains('@') || pass.len() < 8 {
                println!("Адрес или пароль выглядят неверно. Ничего не изменено.");
                return;
            }
            json!({ "user": user, "pass": pass })
        }
        "2" => {
            let url = ask("Адрес скрипта: ");
            if !url.starts_with("https://") {
                println!("Адрес должен начинаться с https://. Ничего не изменено.");
                return;
            }
            json!({ "script": url })
        }
        _ => return,
    };
    let test = ask("Куда отправить пробное письмо (адрес почты, Enter — пропустить): ");
    if !test.is_empty() {
        println!("Отправляю…");
        match crate::mail::deliver(&config, &test, "000000").await {
            Ok(()) => println!("Письмо ушло. Проверьте почту (в нём код 000000)."),
            Err(e) => {
                println!("Письмо не отправилось: {e}");
                if ask("Всё равно сохранить настройки? (д/н): ").to_lowercase() != "д" {
                    return;
                }
            }
        }
    }
    match write_file(data, "mail.json", &serde_json::to_string_pretty(&config).unwrap(), true) {
        Ok(()) => println!("Почта сохранена. Перезапуск сервера не нужен."),
        Err(e) => println!("{e}"),
    }
}

fn setup_port(data: &Path) {
    ui::clear();
    let now = current_port(data).map(|p| p.to_string()).unwrap_or_else(|| "47600 (по умолчанию)".into());
    println!("\nСейчас порт: {now}");
    let answer = ask("Новый порт (число от 1024 до 65535, Enter — не менять): ");
    if answer.is_empty() {
        return;
    }
    match answer.parse::<u16>() {
        Ok(p) if p >= 1024 => {
            match write_file(data, "server-address.json", &json!({ "port": p }).to_string(), false) {
                Ok(()) => {
                    println!("Порт {p} сохранён.");
                    if ask("Перезапустить сервер сейчас? (д/н): ").to_lowercase() == "д" {
                        restart_service();
                    }
                }
                Err(e) => println!("{e}"),
            }
        }
        _ => println!("Нужно число от 1024 до 65535."),
    }
}

fn make_backup(data: &Path) {
    let default = if cfg!(windows) {
        "backup".to_string()
    } else if user_service() {
        format!("{}/loomagram-backups", std::env::var("HOME").unwrap_or_default())
    } else {
        "/var/backups/loomagram".to_string()
    };
    let answer = ask(&format!("Куда сохранить копию (Enter — {default}): "));
    let target = if answer.is_empty() { default } else { answer };
    let _ = std::fs::create_dir_all(&target);
    #[cfg(unix)]
    {
        // Папку создал root, а копию пишет служебный пользователь: отдаём ему папку.
        use std::os::unix::fs::MetadataExt;
        if let Ok(meta) = std::fs::metadata(data) {
            let _ = std::os::unix::fs::chown(&target, Some(meta.uid()), Some(meta.gid()));
        }
    }
    let _ = data;
    match Command::new(backup_command()).args(["backup", &target]).status() {
        Ok(s) if s.success() => println!("Готово. Хранятся 7 последних копий."),
        _ => println!("Копия не создалась. Запустите меню через sudo."),
    }
}

fn show_logs() {
    if !systemd() {
        println!("Журнал есть только у службы systemd.");
        return;
    }
    let _ = service_tool("journalctl", &["-u"], &["-n", "40", "--no-pager"]).status();
}

/// Сколько людей сейчас в сети, знает только работающий сервер: он записывает это число в базу.
pub fn save_online(db: &Db, online: usize) {
    let value = format!("{online}:{}", crate::util::now_ms());
    let _ = db.run("INSERT OR REPLACE INTO settings (name, value) VALUES ('online', ?)", p![value]);
}

fn online_now(db: &Db) -> Option<i64> {
    let row = db.get("SELECT value FROM settings WHERE name = 'online'", p![]).ok()??;
    let (count, saved) = row.str("value").split_once(':')?;
    // запись старше минуты: сервер остановлен
    (crate::util::now_ms() - saved.parse::<i64>().ok()? < 60_000).then(|| count.parse().ok())?
}

/// `loomagram-server stats`
pub fn print_stats(db: &Db) -> Result<(), String> {
    let day = crate::util::now_ms() - 24 * 60 * 60 * 1000;
    let count = |sql: &str| db.get(sql, p![]).map(|r| r.map_or(0, |r| r.int("n"))).map_err(|e| e.message);
    let since = |sql: &str| db.get(sql, p![day]).map(|r| r.map_or(0, |r| r.int("n"))).map_err(|e| e.message);
    println!("\n--- Статистика ---");
    println!("Пользователи:        {}", count("SELECT COUNT(*) AS n FROM users WHERE bot_owner IS NULL")?);
    println!("  новых за сутки:    {}", since("SELECT COUNT(*) AS n FROM users WHERE bot_owner IS NULL AND created_at > ?")?);
    match online_now(db) {
        Some(n) => println!("  сейчас в сети:     {n}"),
        None => println!("  сейчас в сети:     неизвестно (сервер не запущен)"),
    }
    println!("  заблокировано:     {}", count("SELECT COUNT(*) AS n FROM users WHERE banned = 1 AND bot_owner IS NULL")?);
    println!("Боты:                {}", count("SELECT COUNT(*) AS n FROM users WHERE bot_owner > 0")?);
    println!("Группы и каналы:     {}", count("SELECT COUNT(*) AS n FROM channels WHERE type IS NOT NULL")?);
    println!("Сообщения:           {}", count("SELECT COUNT(*) AS n FROM messages")?);
    println!("  за сутки:          {}", since("SELECT COUNT(*) AS n FROM messages WHERE created_at > ?")?);
    let bytes = count("SELECT COALESCE(SUM(size), 0) AS n FROM files")?;
    println!("Файлы:               {:.1} МБ", bytes as f64 / 1_048_576.0);
    println!("Открытые жалобы:     {}", count("SELECT COUNT(*) AS n FROM reports WHERE status = 'open'")?);
    println!("Открытые обращения:  {}", count("SELECT COUNT(*) AS n FROM support_tickets WHERE status = 'open'")?);
    Ok(())
}

/// `loomagram-server users`
pub fn print_users(db: &Db) -> Result<(), String> {
    let rows = db
        .all("SELECT username, display_name, is_owner, is_admin, banned FROM users WHERE bot_owner IS NULL ORDER BY id", p![])
        .map_err(|e| e.message)?;
    println!("\n--- Люди ({}) ---", rows.len());
    for row in &rows {
        let role = if row.flag("is_owner") {
            "  [владелец]"
        } else if row.flag("banned") {
            "  [заблокирован]"
        } else if row.flag("is_admin") {
            "  [администратор]"
        } else {
            ""
        };
        println!("  @{}  {}{role}", row.str("username"), row.str("display_name"));
    }
    Ok(())
}

/// `loomagram-server admin <юзернейм> on|off`
pub fn set_admin(db: &Db, username: &str, value: bool) -> Result<(), String> {
    let name = username.trim().trim_start_matches('@').to_lowercase();
    let user = db
        .get("SELECT * FROM users WHERE username_lower = ? AND bot_owner IS NULL", p![&name])
        .map_err(|e| e.message)?
        .ok_or_else(|| format!("Пользователя @{name} нет."))?;
    if user.flag("is_owner") {
        return Err("Это владелец сервера, у него и так все права.".into());
    }
    if value && user.flag("banned") {
        return Err("Этот аккаунт заблокирован.".into());
    }
    db.run("UPDATE users SET is_admin = ? WHERE id = ?", p![value, user.int("id")]).map_err(|e| e.message)?;
    let what = if value { "теперь администратор" } else { "больше не администратор" };
    println!("@{} {what}. Чтобы увидеть изменения, ему нужно закрыть и открыть Loomagram.", user.str("username"));
    Ok(())
}

fn find(db: &Db, username: &str) -> Result<crate::db::Row, String> {
    let name = username.trim().trim_start_matches('@').to_lowercase();
    db.get("SELECT * FROM users WHERE username_lower = ?", p![&name])
        .map_err(|e| e.message)?
        .ok_or_else(|| format!("Пользователя @{name} нет."))
}

/// `loomagram-server owner <юзернейм>`: все права переходят к другому аккаунту.
pub fn set_owner(db: &Db, username: &str) -> Result<(), String> {
    let user = find(db, username)?;
    if !user.is_null("bot_owner") || user.flag("banned") {
        return Err("Владельцем может быть только обычный незаблокированный аккаунт.".into());
    }
    db.tx(|| {
        db.run("UPDATE users SET is_owner = 0 WHERE is_owner = 1", p![])?;
        db.run("UPDATE users SET is_owner = 1, is_admin = 0 WHERE id = ?", p![user.int("id")])?;
        Ok(())
    })
    .map_err(|e| e.message)?;
    println!("@{} теперь владелец сервера.", user.str("username"));
    Ok(())
}

/// `loomagram-server delete <юзернейм> yes`
pub fn delete_user(db: &Db, files_dir: &Path, username: &str) -> Result<(), String> {
    let user = find(db, username)?;
    crate::handlers::moderation::erase_user(db, files_dir, user.int("id")).map_err(|e| e.message)?;
    println!("Аккаунт @{} удалён.", user.str("username"));
    Ok(())
}

/// Запуск своей же программы с командой: в пакете она работает от служебного пользователя, и root не трогает базу.
fn subcommand(args: &[&str]) -> bool {
    let done = matches!(Command::new(backup_command()).args(args).status(), Ok(s) if s.success());
    if !done {
        println!("Не получилось. Если сервер ставился пакетом, запустите меню через sudo.");
    }
    done
}

fn manage_delete() {
    ui::clear();
    subcommand(&["users"]);
    let name = ask("\nКого удалить НАСОВСЕМ (юзернейм, Enter — назад): ");
    if name.is_empty() {
        return;
    }
    println!("Пропадут аккаунт, его боты, сообщения и личные чаты. Вернуть это нельзя.");
    if ask("Чтобы подтвердить, введите юзернейм ещё раз: ") != name {
        println!("Не совпало. Ничего не удалено.");
    } else if subcommand(&["delete", &name, "yes"]) {
        restart_service(); // чтобы у всех обновился список людей
    }
    pause();
}

/// Оплата: Cryptomus и DonationAlerts (без документов), перевод на карту с пересылкой уведомлений, курс.
pub fn pay_setup(db: &Db) -> Result<(), String> {
    let get = |name: &str| db.get("SELECT value FROM settings WHERE name = ?", p![name]).ok().flatten().map(|r| r.str("value").to_string()).unwrap_or_default();
    let put = |name: &str, value: &str| {
        if value == "-" {
            let _ = db.run("DELETE FROM settings WHERE name = ?", p![name]);
        } else if !value.is_empty() {
            let _ = db.run("INSERT INTO settings (name, value) VALUES (?, ?) ON CONFLICT (name) DO UPDATE SET value = excluded.value", p![name, value]);
        }
    };
    let field = |name: &str, label: &str, secret: bool| {
        let now = get(name);
        let shown = if now.is_empty() { "не задано".to_string() } else if secret { "задано".to_string() } else { now };
        put(name, &ask(&format!("{label} [{shown}] (Enter — оставить, «-» — стереть): ")));
    };
    println!("\nCryptomus (оплата криптой по ссылке, кнопка «Криптой»): ключи из личного кабинета Cryptomus, раздел «Мерчант».");
    field("crm_merchant", "Merchant ID (UUID)", false);
    field("crm_key", "Payment API key", true);
    println!("\nDonationAlerts (донат на вашу страницу с @ником в сообщении): страница доната и токен доступа.");
    field("da_page", "Адрес вашей страницы доната, например https://www.donationalerts.com/r/имя", false);
    let before = get("da_token");
    field("da_token", "Токен доступа (scope oauth-donation-index)", true);
    if get("da_token") != before {
        let _ = db.run("DELETE FROM settings WHERE name = 'da_primed'", p![]); // старые донаты не выдают задним числом
    }
    println!("\nПеревод на карту с пересылкой уведомлений банка (запасной способ, если донаты не подключены).");
    field("card_number", "Номер карты для показа людям", false);
    if get("hook_key").is_empty() {
        put("hook_key", &hex::encode(rand::random::<[u8; 16]>()));
    }
    if ask("Выпустить новый секретный ключ пересылки? Старый перестанет работать. (д/н): ").to_lowercase() == "д" {
        put("hook_key", &hex::encode(rand::random::<[u8; 16]>()));
    }
    println!("Адрес пересылки: https://web.loomagram.site/pay/hook?key={} (никому не показывайте)", get("hook_key"));
    field("rub_rate", "Сколько рублей за 1 доллар (по умолчанию 100)", false);
    println!("\nГотово. Настройки подхватятся в течение нескольких секунд.");
    Ok(())
}

/// Ручная выдача за перевод: `paid <юзернейм> <рубли>`.
pub fn paid(db: &Db, username: &str, rub: i64) -> Result<(), String> {
    let rate = db.get("SELECT value FROM settings WHERE name = 'rub_rate'", p![]).ok().flatten().and_then(|r| r.str("value").parse().ok()).filter(|v: &i64| *v > 0).unwrap_or(100);
    let (kind, item) = crate::shop::item_for(rub, rate).ok_or_else(|| format!("сумма {rub} ₽ не совпадает ни с одной ценой"))?;
    let user = db.get("SELECT id FROM users WHERE username_lower = ? AND bot_owner IS NULL", p![username.trim_start_matches('@').to_lowercase()]).map_err(|e| e.message)?.ok_or("Нет такого человека")?;
    crate::shop::grant_row(db, user.int("id"), None, kind, item).map_err(|e| e.message)?;
    println!("Выдано: {kind} {item} для @{}", username.trim_start_matches('@'));
    Ok(())
}

/// Промокоды для эфира: `promo add <код|auto> <gift|badge> <подарок|-> <сколько человек>`, `promo list`, `promo del <код>`, `promo drop [код] [секунд]`.
pub fn promo_command(db: &Db, args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("add") => {
            let usage = "Использование: promo add <код|auto> <gift|badge> <подарок или -> <сколько человек успеет>";
            let code = args.get(1).map(String::as_str).filter(|c| *c != "auto");
            let kind = args.get(2).ok_or(usage)?;
            let item = args.get(3).map(String::as_str).unwrap_or("-");
            let uses = args.get(4).and_then(|v| v.parse().ok()).ok_or(usage)?;
            let made = crate::promo::add_code(db, code, kind, item, uses).map_err(|e| e.message)?;
            println!("Код создан: {made}");
            Ok(())
        }
        Some("del") => {
            crate::promo::delete_code(db, args.get(1).ok_or("Использование: promo del <код>")?).map_err(|e| e.message)?;
            println!("Код удалён.");
            Ok(())
        }
        Some("drop") => {
            let seconds = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(30);
            let d = crate::promo::launch_drop(db, args.get(1).map(String::as_str), seconds, crate::util::now_ms()).map_err(|e| e.message)?;
            println!("Слив запущен: код {} откроется через {seconds} с.", d["code"].as_str().unwrap_or(""));
            Ok(())
        }
        _ => crate::promo::print_list(db),
    }
}

/// Розыгрыш в чате: `raffle` (статус), `raffle on|off`, `raffle minutes <N>`, `raffle gift <id>`, `raffle skip|cancel`.
pub fn raffle_command(db: &Db, args: &[String]) -> Result<(), String> {
    let now = crate::util::now_ms();
    match args.first().map(String::as_str) {
        Some("on") => { crate::raffle::control(db, "start", now).map_err(|e| e.message)?; println!("Розыгрыш включён."); }
        Some("off") => { crate::raffle::control(db, "stop", now).map_err(|e| e.message)?; println!("Розыгрыш выключен."); }
        Some("skip") => { let w = crate::raffle::control(db, "skip", now).map_err(|e| e.message)?; println!("{}", if w.is_some() { "Разыграно: победитель получил подарок." } else { "Разыграно: участников не было." }); }
        Some("cancel") => { crate::raffle::control(db, "cancel", now).map_err(|e| e.message)?; println!("Раунд отменён, таймер пошёл заново."); }
        Some("minutes") => {
            let m = args.get(1).and_then(|v| v.parse().ok()).ok_or("Использование: raffle minutes <минуты>")?;
            crate::raffle::configure(db, Some(m), None).map_err(|e| e.message)?;
            println!("Раунд теперь {m} мин. Применится с нового раунда.");
        }
        Some("gift") => {
            crate::raffle::configure(db, None, Some(args.get(1).ok_or("Использование: raffle gift <iskra|pulsar|prizma|kometa|avrora|singularnost>")?)).map_err(|e| e.message)?;
            println!("Подарок для розыгрыша сменён. Применится с нового раунда.");
        }
        _ => return crate::raffle::print_status(db),
    }
    Ok(())
}

/// Адреса для эфира: оверлей в TikTok LIVE Studio и кнопка запуска слива.
pub fn print_overlay(db: &Db) -> Result<(), String> {
    let key = crate::promo::overlay_key(db).map_err(|e| e.message)?;
    println!("Для TikTok LIVE Studio добавьте два источника «Ссылка» (адреса идут после адреса вашего сервера):");
    println!("  1. Реклама слева, размер 760 x 140:\n     /overlay/ad.html");
    println!("  2. Таймер розыгрыша и промокод справа, размер 480 x 700:\n     /overlay/timer.html?key={key}");
    println!("Пульт с кнопками (откройте в браузере, в том числе на телефоне):\n     /overlay/control.html?key={key}");
    println!("Кнопка слива промокода:\n     /overlay/drop?key={key}&seconds=30");
    println!("Ключ никому не показывайте.");
    Ok(())
}

/// Последние пересланные уведомления и что с ними сделано.
pub fn print_transfers(db: &Db) -> Result<(), String> {
    let rows = db.all("SELECT text, result, ok, created_at FROM transfers ORDER BY id DESC LIMIT 15", p![]).map_err(|e| e.message)?;
    if rows.is_empty() {
        println!("Уведомлений пока не было.");
    }
    for r in rows {
        let when = chrono_free_time(r.int("created_at"));
        println!("{} {} {}\n    {}", when, if r.int("ok") == 1 { "выдано " } else { "НЕ ВЫДАНО" }, r.str("result"), r.str("text").replace('\n', " "));
    }
    Ok(())
}

fn chrono_free_time(ms: i64) -> String {
    let s = ms / 1000;
    format!("{:02}.{:02} {:02}:{:02}", 1 + (s / 86400) % 31, 1 + (s / 86400 / 31) % 12, (s / 3600) % 24, (s / 60) % 60)
}

fn manage_promo() {
    loop {
        ui::clear();
        println!("\nПромокоды для эфира");
        println!("  1. Создать код");
        println!("  2. Список кодов");
        println!("  3. Удалить код");
        println!("  4. Адреса для эфира (оверлей и кнопка)");
        println!("  0. Назад");
        match ask("\nВыберите пункт: ").as_str() {
            "1" => {
                let code = ask("Код (Enter — придумать самому): ");
                let kind = ask("Что дарить: подарок (gift) или галочку (badge) [gift]: ");
                let kind = if kind.is_empty() { "gift".to_string() } else { kind };
                let item = if kind == "badge" { "-".to_string() } else { ask("Какой подарок (iskra, pulsar, prizma, kometa, avrora, singularnost): ") };
                let uses = ask("Сколько человек успеет [1]: ");
                let uses = if uses.is_empty() { "1".to_string() } else { uses };
                let code = if code.is_empty() { "auto".to_string() } else { code };
                subcommand(&["promo", "add", &code, &kind, &item, &uses]);
                pause();
            }
            "2" => { subcommand(&["promo", "list"]); pause(); }
            "3" => {
                subcommand(&["promo", "list"]);
                let code = ask("\nКакой код удалить (Enter — назад): ");
                if !code.is_empty() { subcommand(&["promo", "del", &code]); }
                pause();
            }
            "4" => { subcommand(&["overlay"]); pause(); }
            "0" | "q" | "" => return,
            _ => println!("Нет такого пункта."),
        }
    }
}

fn manage_raffle() {
    loop {
        ui::clear();
        subcommand(&["raffle"]);
        println!("\n  1. Включить   2. Выключить   3. Раз в сколько минут   4. Какой подарок   5. Разыграть сейчас   6. Отменить раунд   0. Назад");
        match ask("\nВыберите пункт: ").as_str() {
            "1" => { subcommand(&["raffle", "on"]); pause(); }
            "2" => { subcommand(&["raffle", "off"]); pause(); }
            "3" => { let m = ask("Минуты между розыгрышами [30]: "); let m = if m.is_empty() { "30".to_string() } else { m }; subcommand(&["raffle", "minutes", &m]); pause(); }
            "4" => { let g = ask("Подарок (iskra, pulsar, prizma, kometa, avrora, singularnost): "); if !g.is_empty() { subcommand(&["raffle", "gift", &g]); } pause(); }
            "5" => { subcommand(&["raffle", "skip"]); pause(); }
            "6" => { subcommand(&["raffle", "cancel"]); pause(); }
            "0" | "q" | "" => return,
            _ => println!("Нет такого пункта."),
        }
    }
}

fn manage_owner() {
    ui::clear();
    subcommand(&["users"]);
    let name = ask("\nКому передать права владельца (юзернейм, Enter — назад): ");
    if name.is_empty() {
        return;
    }
    if ask("Прежний владелец потеряет все права. Продолжить? (д/н): ").to_lowercase() == "д" && subcommand(&["owner", &name]) {
        restart_service();
    }
    pause();
}

fn manage_admins() {
    ui::clear();
    subcommand(&["users"]);
    let name = ask("\nЮзернейм, кому выдать или снять права (Enter — назад): ");
    if name.is_empty() {
        return;
    }
    println!("  1. Сделать администратором");
    println!("  2. Снять права");
    match ask("Выбор: ").as_str() {
        "1" => { subcommand(&["admin", &name, "on"]); }
        "2" => { subcommand(&["admin", &name, "off"]); }
        _ => return,
    }
    pause();
}

/// `loomagram-server header` — состояние для шапки меню одной строкой JSON.
/// Отдельной командой, чтобы базу открывал тот же пользователь, что и служба.
pub fn print_header(db: &Db, db_dir: &Path) -> Result<(), String> {
    let count = db.get("SELECT COUNT(*) AS n FROM users WHERE bot_owner IS NULL", p![]).map_err(|e| e.message)?.map_or(0, |r| r.int("n"));
    let last = crate::notify::setting(db, "last_backup").and_then(|v| v.parse::<i64>().ok());
    let disk = crate::notify::disk_free(db_dir);
    let pay = ["da_token", "crm_key", "yk_secret", "pay_token", "card_number"].iter().any(|n| crate::notify::setting(db, n).map_or(false, |v| !v.is_empty()));
    println!(
        "{}",
        json!({
            "users": count,
            "online": online_now(db),
            "raffle": crate::raffle::config(db).on,
            "ntfy": crate::notify::enabled(db),
            "autobackup": crate::notify::setting(db, "auto_backup").as_deref() != Some("0"),
            "backupHours": last.map(|t| (crate::util::now_ms() - t) / 3_600_000),
            "diskGb": disk.map(|d| d.0), "diskPercent": disk.map(|d| d.1),
            "pay": pay,
        })
    );
    Ok(())
}

fn header_info() -> Value {
    Command::new(backup_command())
        .arg("header")
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).lines().rev().find_map(|l| serde_json::from_str::<Value>(l).ok()))
        .unwrap_or(Value::Null)
}

fn age(hours: Option<i64>) -> String {
    match hours {
        None => "ещё не было".into(),
        Some(0) => "меньше часа назад".into(),
        Some(h) if h < 48 => format!("{h} ч назад"),
        Some(h) => format!("{} дн назад", h / 24),
    }
}

fn draw_header(version: &str, width: usize) {
    let info = header_info();
    ui::logo(width);
    let running = service_state();
    let (dot, state) = if running == "работает" { (ui::GREEN, "● работает".to_string()) } else { (ui::RED, format!("● {running}")) };
    let number = |v: &Value| v.as_i64().map_or("—".to_string(), |n| n.to_string());
    let backup_old = info["backupHours"].as_i64().map_or(true, |h| h > 48);
    let disk_low = info["diskPercent"].as_i64().map_or(false, |p| p < 10);
    let disk = match (info["diskGb"].as_f64(), info["diskPercent"].as_i64()) {
        (Some(gb), Some(p)) => format!("{gb:.0} ГБ ({p}%)"),
        _ => "—".into(),
    };
    let on = |v: &Value| if v.as_bool() == Some(true) { (ui::GREEN, "вкл".to_string()) } else { (ui::DIM, "выкл".to_string()) };
    // пара «подпись — значение»; в узком окне каждая пара на своей строке
    let pairs: Vec<Vec<ui::Part>> = vec![
        vec![(dot, state)],
        vec![(ui::DIM, "версия ".into()), (ui::BOLD, version.to_string())],
        vec![(ui::DIM, "онлайн ".into()), (ui::BOLD, number(&info["online"]))],
        vec![(ui::DIM, "людей ".into()), (ui::BOLD, number(&info["users"]))],
        vec![(ui::DIM, "свободно ".into()), (if disk_low { ui::RED } else { ui::BOLD }, disk)],
        vec![(ui::DIM, "копия ".into()), (if backup_old { ui::AMBER } else { ui::BOLD }, age(info["backupHours"].as_i64()))],
        vec![(ui::DIM, "розыгрыш ".into()), on(&info["raffle"])],
        vec![(ui::DIM, "уведомления ".into()), on(&info["ntfy"])],
    ];
    let lines: Vec<Vec<ui::Part>> = if width < 60 {
        pairs
    } else {
        pairs
            .chunks(2)
            .map(|two| {
                let mut line = two[0].clone();
                if let Some(second) = two.get(1) {
                    line.push((ui::DIM, "   ".into()));
                    line.extend(second.clone());
                }
                line
            })
            .collect()
    };
    ui::panel(&lines, width);
}

const SECTIONS: [ui::Section; 3] = [
    ui::Section { title: "ЛЮДИ", color: ui::BLUE, items: &[("1", "Статистика"), ("2", "Администраторы"), ("3", "Удалить аккаунт"), ("4", "Передать владельца")] },
    ui::Section { title: "ЭФИР И ОПЛАТА", color: ui::VIOLET, items: &[("5", "Промокоды"), ("6", "Розыгрыш в чате"), ("7", "Настройка оплаты"), ("8", "Выдать вручную"), ("9", "Переводы")] },
    ui::Section { title: "СЕРВЕР", color: ui::GREEN, items: &[("10", "Монитор (live)"), ("11", "Проверка здоровья"), ("12", "Уведомления"), ("13", "Приглашение"), ("14", "Почта для кодов"), ("15", "Порт"), ("16", "Копии данных"), ("17", "Перезапуск"), ("18", "Журнал"), ("19", "Запуск в окне"), ("20", "Откатить версию")] },
];

fn mark(ok: bool, name: &str, detail: &str) {
    let (color, sign) = if ok { (ui::GREEN, "✔") } else { (ui::RED, "✖") };
    println!("  {} {name}: {}", ui::paint(color, sign), ui::paint(if ok { ui::DIM } else { ui::AMBER }, detail));
}

async fn answers(url: &str) -> bool {
    let client = crate::notify::client();
    matches!(client.get(url).send().await, Ok(r) if r.status().is_success())
}

async fn health(data: &Path) {
    println!("{}\n", ui::paint(ui::BOLD, "Проверка здоровья"));
    let info = header_info();
    let service = service_state();
    mark(service == "работает", "Служба", if service == "работает" { "работает" } else { "не работает: пункт 17 или 18" });
    let port = std::fs::read_to_string(data.join("server-address.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["port"].as_u64()).unwrap_or(47600);
    let local = answers(&format!("http://127.0.0.1:{port}/health")).await;
    mark(local, "Сервер отвечает", if local { "да" } else { "нет: посмотрите журнал, пункт 18" });
    let public = std::env::var("LOOMAGRAM_PUBLIC_URL").unwrap_or_else(|_| "https://web.loomagram.site".into());
    let outside = answers(&format!("{}/health", public.trim_end_matches('/'))).await;
    mark(outside, "Сайт из интернета", if outside { &public } else { "не открывается: проверьте интернет и туннель" });
    let mail = mail_summary(data);
    mark(configured(data), "Почта для кодов входа", &mail);
    let pay = info["pay"].as_bool() == Some(true);
    mark(pay, "Оплата", if pay { "настроена" } else { "не настроена: пункт 7" });
    let percent = info["diskPercent"].as_i64();
    let room = percent.map_or(true, |p| p >= 10);
    mark(room, "Место на диске", &percent.map_or("неизвестно".to_string(), |p| format!("свободно {p}%")));
    let hours = info["backupHours"].as_i64();
    let fresh = hours.map_or(false, |h| h <= 48);
    mark(fresh, "Копия данных", &age(hours));
    let ntfy = info["ntfy"].as_bool() == Some(true);
    mark(ntfy, "Уведомления на телефон", if ntfy { "включены" } else { "выключены: пункт 12" });
}

fn manage_notify() {
    loop {
        ui::clear();
        subcommand(&["notify"]);
        println!("\n  1. Включить   2. Выключить   3. Отправить пробное   4. Отчёт за сутки вкл   5. Отчёт выкл   0. Назад");
        match ask("\nВыберите пункт: ").as_str() {
            "1" => { subcommand(&["notify", "on"]); pause(); }
            "2" => { subcommand(&["notify", "off"]); pause(); }
            "3" => { subcommand(&["notify", "test"]); pause(); }
            "4" => { subcommand(&["notify", "report", "on"]); pause(); }
            "5" => { subcommand(&["notify", "report", "off"]); pause(); }
            "0" | "q" | "" => return,
            _ => {}
        }
    }
}

fn manage_backups(data: &Path) {
    loop {
        ui::clear();
        let info = header_info();
        let auto = info["autobackup"].as_bool() != Some(false);
        println!("{}\n", ui::paint(ui::BOLD, "Копии данных"));
        println!("Последняя: {}", age(info["backupHours"].as_i64()));
        println!("Автокопия раз в сутки: {} (хранится 7 последних, папка loomagram-backups/auto)", if auto { "включена" } else { "выключена" });
        println!("\n  1. Сделать копию сейчас   2. {} автокопию   0. Назад", if auto { "Выключить" } else { "Включить" });
        match ask("\nВыберите пункт: ").as_str() {
            "1" => { make_backup(data); pause(); }
            "2" => { subcommand(&["autobackup", if auto { "off" } else { "on" }]); pause(); }
            "0" | "q" | "" => return,
            _ => {}
        }
    }
}

fn local_port(data: &Path) -> u64 {
    std::env::var("LOOMAGRAM_PORT").ok().and_then(|v| v.parse().ok()).or_else(|| {
        std::fs::read_to_string(data.join("server-address.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["port"].as_u64())
    }).unwrap_or(47600)
}

/// Живая статистика: перерисовывается раз в секунду, выход по Enter.
async fn monitor(data: &Path) {
    let url = format!("http://127.0.0.1:{}/local/stats", local_port(data));
    let client = crate::notify::client();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = stop.clone();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::stdin().lock().read_line(&mut line);
        flag.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    let mut history = crate::monitor::History::default();
    ui::clear();
    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
        let stats = match client.get(&url).send().await {
            Ok(r) => r.json::<Value>().await.unwrap_or(Value::Null),
            Err(_) => Value::Null,
        };
        history.push(&stats);
        if ui::fancy() {
            // курсор в начало и стереть хвост: экран не мигает
            print!("\x1b[H\x1b[J");
        }
        print!("{}", crate::monitor::render(&stats, &history, ui::width()));
        println!("\n  {}", ui::paint(ui::DIM, "обновляется раз в секунду · Enter — назад"));
        let _ = std::io::stdout().flush();
        for _ in 0..10 {
            if stop.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }
}

/// Вернуть прошлую версию программы, если новая сломалась. Прошлая лежит рядом как `.prev`.
fn rollback() {
    println!("{}\n", ui::paint(ui::BOLD, "Откат версии"));
    let Ok(current) = std::env::current_exe() else { println!("Не нашёл файл программы."); pause(); return };
    let previous = PathBuf::from(format!("{}.prev", current.display()));
    if !previous.is_file() {
        println!("Прошлой версии рядом нет ({}).", previous.display());
        pause();
        return;
    }
    let version = |p: &Path| Command::new(p).arg("--version").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    println!("Сейчас:  {}", version(&current));
    println!("Вернуть: {}", version(&previous));
    println!("\n{}", ui::paint(ui::AMBER, "Данные и переписка останутся. Функции новой версии пропадут, пока не обновите снова."));
    if ask("\nОткатить? Напишите «да»: ").to_lowercase() != "да" {
        return;
    }
    // меняем местами: тогда откат можно отменить тем же пунктом
    let spare = PathBuf::from(format!("{}.swap", current.display()));
    let done = std::fs::copy(&current, &spare)
        .and_then(|_| std::fs::rename(&previous, &current))
        .and_then(|_| std::fs::rename(&spare, &previous));
    match done {
        Ok(()) => {
            println!("Версия заменена.");
            restart_service();
            println!("Меню откроется уже старое: выйдите и зайдите снова.");
        }
        Err(e) => println!("Не получилось: {e}. Если сервер ставился пакетом, обновляйте его пакетом."),
    }
    pause();
}

pub async fn run(data: &Path, invite: &str, version: &str) {
    let mut note = String::new();
    loop {
        ui::clear();
        let width = ui::width();
        draw_header(version, width);
        ui::menu(&SECTIONS, width);
        println!("\n  {} Выйти", ui::paint(ui::DIM, "  0"));
        if !note.is_empty() {
            println!("\n  {}", ui::paint(ui::AMBER, &note));
            note.clear();
        }
        let choice = ask(&format!("\n  {} ", ui::paint(ui::VIOLET, "Выберите пункт ›")));
        ui::clear();
        match choice.as_str() {
            "13" => {
                println!("\nПриглашение:\n\n{invite}\n\nОтправьте его людям: оно нужно для входа в приложении.");
                pause();
            }
            "14" => { setup_mail(data).await; pause(); }
            "15" => { setup_port(data); pause(); }
            "16" => manage_backups(data),
            "17" => { restart_service(); pause(); }
            "18" => { show_logs(); pause(); }
            "19" => {
                println!("Запускаю. Остановить: Ctrl+C.");
                let _ = Command::new(backup_command()).arg("serve").status();
                return;
            }
            "1" => { subcommand(&["stats"]); pause(); }
            "2" => manage_admins(),
            "3" => manage_delete(),
            "4" => manage_owner(),
            "7" => { subcommand(&["pay"]); pause(); }
            "8" => {
                let name = ask("Кому выдать (юзернейм): ");
                let rub = ask("Сколько рублей пришло: ");
                if !name.is_empty() && !rub.is_empty() && subcommand(&["paid", &name, &rub]) {
                    restart_service();
                }
                pause();
            }
            "9" => { subcommand(&["transfers"]); pause(); }
            "5" => manage_promo(),
            "6" => manage_raffle(),
            "11" => { health(data).await; pause(); }
            "12" => manage_notify(),
            "10" => monitor(data).await,
            "20" => rollback(),
            "0" | "q" => return,
            "" => {}
            _ => note = format!("Нет такого пункта: {choice}"),
        }
    }
}

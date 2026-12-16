//! Меню настройки в терминале: `loomagram-server menu` (на Linux также просто `sudo loomagram-server`).
//! Всё, что нужно владельцу сервера, выбирается цифрой: приглашение, почта, порт, копия данных, служба.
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

fn cloudflare_summary(data: &Path) -> String {
    if crate::tunnel::token(data).is_some() { "подключён (сервер сам держит туннель)".into() } else { "НЕ НАСТРОЕН: сайт не откроется из интернета".into() }
}

async fn setup_cloudflare(data: &Path, port: u16) {
    println!("\nCloudflare нужен, чтобы сайт и приложение открывались из интернета. cloudflared скачается сам.");
    println!("\nЧто сделать в браузере (один раз):");
    println!("  1. Откройте https://one.dash.cloudflare.com → Networks → Tunnels.");
    println!("  2. Создайте туннель или откройте уже существующий и скопируйте токен");
    println!("     (длинная строка после слов «cloudflared service install»).");
    println!("  3. В туннеле на вкладке Public Hostname добавьте адреса, все с типом HTTP и адресом localhost:{port}:");
    println!("     loomagram.site, web.loomagram.site, api.loomagram.site, calls.loomagram.site, files.loomagram.site");
    println!("\nВставьте токен или всю команду целиком (Enter — пропустить).");
    let input = ask("Токен: ");
    if input.is_empty() {
        return;
    }
    let token = crate::tunnel::clean_token(&input);
    if !crate::tunnel::valid_token(&token) {
        println!("Это не похоже на токен туннеля. Ничего не изменено.");
        return;
    }
    match write_file(data, "cloudflare.json", &json!({ "token": token }).to_string(), true) {
        Ok(()) => {
            println!("Токен сохранён.");
            match crate::tunnel::ensure_binary(data).await {
                Ok(_) => println!("cloudflared готов."),
                Err(e) => println!("{e}"),
            }
            if systemd() && ask("Перезапустить сервер, чтобы туннель заработал? (д/н): ").to_lowercase() == "д" {
                restart_service();
            } else if !systemd() {
                println!("Перезапустите сервер, чтобы туннель заработал.");
            }
        }
        Err(e) => println!("{e}"),
    }
}

/// Мастер для самого первого запуска: почта, Cloudflare, приглашение.
pub async fn first_run(data: &Path, invite: &str) {
    println!("\n=== Первая настройка Loomagram Server ===");
    println!("Это займёт пару минут. Любой шаг можно пропустить и вернуться к нему позже: запустите программу с аргументом menu.");
    println!("\n--- Шаг 1 из 2: почта ---");
    println!("Сервер присылает людям код входа письмом.");
    setup_mail(data).await;
    println!("\n--- Шаг 2 из 2: доступ из интернета ---");
    setup_cloudflare(data, current_port(data).unwrap_or(47600)).await;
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

pub async fn run(data: &Path, invite: &str, version: &str) {
    loop {
        println!("\n=== Loomagram Server {version} ===");
        println!("Служба:  {}", service_state());
        println!("Порт:    {}", current_port(data).map(|p| p.to_string()).unwrap_or_else(|| "47600".into()));
        println!("Почта:   {}", mail_summary(data));
        println!("Интернет: {}", cloudflare_summary(data));
        println!("Данные:  {}", data.display());
        println!();
        println!("  1. Показать приглашение (его вводят в приложении)");
        println!("  2. Настроить почту для кодов входа");
        println!("  3. Сменить порт");
        println!("  8. Подключить интернет-доступ (Cloudflare)");
        println!("  4. Сделать копию данных");
        println!("  5. Перезапустить сервер");
        println!("  6. Показать журнал (последние строки)");
        println!("  7. Запустить сервер в этом окне");
        println!("  0. Выйти");
        match ask("\nВыберите пункт: ").as_str() {
            "1" => {
                println!("\nПриглашение:\n\n{invite}\n\nОтправьте его людям: оно нужно для входа в приложении.");
                pause();
            }
            "2" => { setup_mail(data).await; pause(); }
            "3" => { setup_port(data); pause(); }
            "8" => { setup_cloudflare(data, current_port(data).unwrap_or(47600)).await; pause(); }
            "4" => { make_backup(data); pause(); }
            "5" => { restart_service(); pause(); }
            "6" => { show_logs(); pause(); }
            "7" => {
                println!("Запускаю. Остановить: Ctrl+C.");
                let _ = Command::new(backup_command()).arg("serve").status();
                return;
            }
            "0" | "q" => return,
            _ => println!("Нет такого пункта."),
        }
    }
}

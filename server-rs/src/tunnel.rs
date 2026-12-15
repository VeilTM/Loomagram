//! Туннель Cloudflare: сервер сам скачивает cloudflared, запускает его с токеном из cloudflare.json
//! и перезапускает, если он упал. Так сайт loomagram.site доходит до этого компьютера без настройки сети.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

const CONFIG: &str = "cloudflare.json";

pub fn token(data: &Path) -> Option<String> {
    let value: Value = serde_json::from_str(&std::fs::read_to_string(data.join(CONFIG)).ok()?).ok()?;
    value.get("token").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()).map(String::from)
}

/// Токен хранится как есть; из строки «cloudflared service install <токен>» достаём сам токен.
pub fn clean_token(input: &str) -> String {
    input.split_whitespace().last().unwrap_or("").trim_matches('"').to_string()
}

pub fn valid_token(token: &str) -> bool {
    token.len() >= 40 && token.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '=' | '-' | '_' | '+' | '/'))
}

fn binary_name() -> &'static str {
    if cfg!(windows) { "cloudflared.exe" } else { "cloudflared" }
}

fn download_url() -> Option<&'static str> {
    let base = "https://github.com/cloudflare/cloudflared/releases/latest/download/";
    let _ = base;
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-windows-amd64.exe",
        ("linux", "x86_64") => "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-amd64",
        ("linux", "aarch64") => "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-arm64",
        _ => return None,
    })
}

/// Уже установленный cloudflared (в PATH или в нашей папке) либо свежескачанный.
pub async fn ensure_binary(data: &Path) -> Result<PathBuf, String> {
    let ours = data.join("bin").join(binary_name());
    if ours.exists() {
        return Ok(ours);
    }
    if let Ok(found) = std::process::Command::new(binary_name()).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status() {
        if found.success() {
            return Ok(PathBuf::from(binary_name()));
        }
    }
    let url = download_url().ok_or("Для этой системы нет готового cloudflared: установите его сами")?;
    println!("[loomagram] Скачиваю cloudflared (один раз, около 40 МБ)…");
    std::fs::create_dir_all(ours.parent().unwrap()).map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder().timeout(Duration::from_secs(600)).build().map_err(|e| e.to_string())?;
    let mut response = client.get(url).send().await.map_err(|e| format!("Не удалось скачать cloudflared: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("Не удалось скачать cloudflared: ответ {}", response.status()));
    }
    let part = ours.with_extension("part");
    let mut file = tokio::fs::File::create(&part).await.map_err(|e| e.to_string())?;
    use tokio::io::AsyncWriteExt;
    while let Some(chunk) = response.chunk().await.map_err(|e| format!("Скачивание оборвалось: {e}"))? {
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
    }
    file.flush().await.map_err(|e| e.to_string())?;
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755));
    }
    std::fs::rename(&part, &ours).map_err(|e| e.to_string())?;
    println!("[loomagram] cloudflared установлен: {}", ours.display());
    Ok(ours)
}

/// Держит туннель включённым, пока работает сервер. Если токена нет, ничего не делает.
pub fn supervise(data: PathBuf) {
    let Some(token) = token(&data) else { return };
    tokio::spawn(async move {
        let mut wait = 3u64;
        loop {
            let binary = match ensure_binary(&data).await {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("[loomagram] туннель: {e}");
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    continue;
                }
            };
            println!("[loomagram] запускаю туннель Cloudflare…");
            let child = Command::new(&binary)
                .args(["tunnel", "--no-autoupdate", "run", "--token", &token])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .spawn();
            match child {
                Ok(mut child) => {
                    let mut online = false;
                    let mut last = String::new();
                    if let Some(err) = child.stderr.take() {
                        let mut lines = BufReader::new(err).lines();
                        while let Ok(Some(line)) = lines.next_line().await {
                            if !line.trim().is_empty() {
                                last = line.chars().take(200).collect();
                            }
                            if !online && line.contains("Registered tunnel connection") {
                                online = true;
                                wait = 3;
                                println!("[loomagram] туннель Cloudflare подключён: сайт доступен из интернета");
                            } else if line.contains("ERR") && (line.contains("Unauthorized") || line.contains("token")) {
                                eprintln!("[loomagram] Cloudflare не принял токен туннеля: проверьте его в меню настройки");
                            }
                        }
                    }
                    let _ = child.wait().await;
                    eprintln!("[loomagram] туннель отключился (последнее сообщение cloudflared: {last}); перезапускаю через {wait} с");
                }
                Err(e) => eprintln!("[loomagram] не удалось запустить cloudflared: {e}"),
            }
            tokio::time::sleep(Duration::from_secs(wait)).await;
            wait = (wait * 2).min(60);
        }
    });
}

//! Обновление самой программы: раз в несколько часов смотрим последний выпуск на GitHub.
//! В Windows установщик скачивается и запускается тихо, в Linux открывается страница выпуска.
use once_cell::sync::Lazy;
use serde_json::Value;
use std::time::Duration;

const LATEST: &str = "https://api.github.com/repos/VeilTM/Loomagram/releases/latest";

#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    pub version: String,
    /// Прямая ссылка на установщик (только Windows).
    pub installer: Option<String>,
    pub page: String,
}

static HTTP: Lazy<reqwest::Client> = Lazy::new(|| {
    #[cfg(target_arch = "wasm32")]
    return reqwest::Client::new(); // веб-версию обновляет сервер, этим клиентом там не пользуются
    #[cfg(not(target_arch = "wasm32"))]
    reqwest::Client::builder().connect_timeout(Duration::from_secs(8)).timeout(Duration::from_secs(120)).user_agent("Loomagram-desktop").build().expect("http")
});

fn latest_url() -> String {
    // только в отладочной сборке: проверка против своего сервера
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("LOOMAGRAM_UPDATE_URL") {
        return url;
    }
    LATEST.to_string()
}

/// «1.10.0» -> [1, 10, 0]; всё, что не число, считается нулём.
fn parts(version: &str) -> Vec<u64> {
    version.trim().trim_start_matches('v').split('.').map(|p| p.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0)).collect()
}

pub fn newer(candidate: &str, current: &str) -> bool {
    let (a, b) = (parts(candidate), parts(current));
    (0..a.len().max(b.len())).map(|i| (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0))).find(|(x, y)| x != y).map_or(false, |(x, y)| x > y)
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Новее ли выпуск на GitHub, чем эта программа. Любая ошибка сети — просто «нет».
pub async fn check() -> Option<Info> {
    // веб-версия всегда та, что отдаёт сервер
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    let release: Value = HTTP.get(latest_url()).header("Accept", "application/vnd.github+json").send().await.ok()?.error_for_status().ok()?.json().await.ok()?;
    let version = release.get("tag_name")?.as_str()?.trim_start_matches('v').to_string();
    if !newer(&version, current()) {
        return None;
    }
    let installer = release["assets"]
        .as_array()?
        .iter()
        .find(|a| a["name"].as_str() == Some("Loomagram-Setup.exe"))
        .and_then(|a| a["browser_download_url"].as_str())
        .map(String::from);
    let page = release.get("html_url").and_then(Value::as_str).unwrap_or("https://loomagram.site").to_string();
    Some(Info { version, installer, page })
}

/// Скачивает установщик и запускает его без окон: он сам закроет программу и запустит её заново.
#[cfg(windows)]
pub async fn install(info: &Info) -> Result<(), String> {
    let url = info.installer.clone().ok_or("В выпуске нет установщика")?;
    let bytes = HTTP.get(&url).send().await.map_err(|_| "Не удалось скачать обновление")?.error_for_status().map_err(|_| "Не удалось скачать обновление")?.bytes().await.map_err(|_| "Скачивание оборвалось")?;
    if bytes.len() < 1_000_000 || &bytes[..2] != b"MZ" {
        return Err("Скачанный файл не похож на установщик".into());
    }
    let dir = std::env::temp_dir().join(format!("loomagram-update-{}", info.version));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("Loomagram-Setup.exe");
    std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
    std::process::Command::new(&path).args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS"]).spawn().map_err(|e| format!("Установщик не запустился: {e}"))?;
    Ok(())
}

#[cfg(not(windows))]
pub async fn install(_info: &Info) -> Result<(), String> {
    Err("В Linux обновление ставится из пакета".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number_not_text() {
        assert!(newer("1.10.0", "1.9.0"));
        assert!(newer("v2.0", "1.99.9"));
        assert!(newer("1.9.1", "1.9"));
        assert!(!newer("1.9.0", "1.9.0"));
        assert!(!newer("1.8.9", "1.9.0"));
        assert!(!newer("мусор", "1.0.0"));
    }
}

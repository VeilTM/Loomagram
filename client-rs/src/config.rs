//! Что вшито в программу при сборке и что человек выбрал сам.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Default, Deserialize, Clone)]
pub struct Build {
    pub invite: Option<String>,
    pub url: Option<String>,
    #[serde(default)]
    pub admin: bool,
}

#[cfg(target_arch = "wasm32")]
static WEB: std::sync::OnceLock<(String, Option<String>)> = std::sync::OnceLock::new();

/// Веб-версия берёт адрес из своей страницы, а ключ и код доступа — у сервера.
#[cfg(target_arch = "wasm32")]
pub fn set_web(origin: String, invite: Option<String>) {
    let _ = WEB.set((origin, invite));
}

#[cfg(target_arch = "wasm32")]
pub fn build() -> Build {
    let (url, invite) = WEB.get().cloned().unwrap_or_default();
    Build { invite, url: Some(url), admin: false }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn build() -> Build {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/client.json"))).unwrap_or_default()
}

static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Android сообщает папку приложения при запуске.
#[cfg(target_os = "android")]
pub fn set_dir(dir: PathBuf) {
    let _ = DIR.set(dir);
}

/// В браузере папок нет: всё лежит в хранилище страницы (см. vault).
#[cfg(target_arch = "wasm32")]
pub fn dir() -> PathBuf {
    PathBuf::new()
}

/// Папка данных: свой каталог, чтобы не мешать клиенту на Electron.
#[cfg(not(target_arch = "wasm32"))]
pub fn dir() -> PathBuf {
    let dir = DIR
        .get()
        .cloned()
        .or_else(|| std::env::var_os("LOOMAGRAM_CLIENT_DATA").map(PathBuf::from))
        .unwrap_or_else(|| dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("loomagram-desktop"));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

#[derive(Default, Serialize, Deserialize, Clone)]
pub struct Session {
    pub invite: String,
    pub url: String,
    pub token: String,
}

pub fn load_session() -> Option<Session> {
    serde_json::from_slice(&crate::vault::read("session.bin")?).ok()
}

pub fn save_session(session: &Session) {
    crate::vault::write("session.bin", &serde_json::to_vec(session).unwrap_or_default());
}

pub fn clear_session() {
    crate::vault::remove("session.bin");
}

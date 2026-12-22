//! Настройки этой программы на этом устройстве: оформление и звук в звонках.
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    /// Фон переписки: 0 — без фона, 1 — значки, 2 — точки, 3 — клетка.
    pub wall: u8,
    /// Размер всего интерфейса: 1.0 — обычный.
    pub scale: f32,
    /// Подавление шума микрофона в звонках.
    pub denoise: bool,
    /// Микрофон открыт, только пока зажата клавиша (на компьютере).
    pub ptt: bool,
    /// Уведомления, когда приложение закрыто: для них на телефоне работает фоновая служба.
    pub push: bool,
    /// Тема: 0 — тёмная, 1 — светлая, 2 — как в системе.
    pub theme: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self { wall: 0, scale: 1.0, denoise: true, ptt: false, push: true, theme: 0 }
    }
}

pub fn load() -> Settings {
    crate::vault::read("settings.bin").and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(settings: &Settings) {
    if let Ok(bytes) = serde_json::to_vec(settings) {
        crate::vault::write("settings.bin", &bytes);
    }
}

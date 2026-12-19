//! То, что на компьютере и на телефоне делается по-разному: буфер обмена, уведомления, выбор и сохранение файлов.
#[cfg(target_os = "android")]
pub mod android;
#[cfg(target_os = "android")]
pub use android::{copy, notify, pick_file, save_file, take_picked};

#[cfg(target_arch = "wasm32")]
#[path = "../web/platform.rs"]
mod web;
#[cfg(target_arch = "wasm32")]
pub use web::{copy, notify, pick_file, save_file, take_picked};

#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
mod computer {
    use std::{path::PathBuf, sync::Mutex};

    static PICKED: Mutex<Option<PathBuf>> = Mutex::new(None);

    pub fn copy(text: &str) -> bool {
        arboard::Clipboard::new().and_then(|mut c| c.set_text(text.to_string())).is_ok()
    }

    /// Картинка из буфера обмена в PNG. Если там есть текст, это обычная вставка текста — картинку не берём.
    pub fn clipboard_image() -> Option<Vec<u8>> {
        let mut clipboard = arboard::Clipboard::new().ok()?;
        if clipboard.get_text().map_or(false, |t| !t.is_empty()) {
            return None;
        }
        let image = clipboard.get_image().ok()?;
        let buffer = image::RgbaImage::from_raw(image.width as u32, image.height as u32, image.bytes.into_owned())?;
        let mut png = std::io::Cursor::new(Vec::new());
        buffer.write_to(&mut png, image::ImageFormat::Png).ok()?;
        Some(png.into_inner())
    }

    pub fn notify(title: &str, body: &str) {
        let _ = notify_rust::Notification::new().summary(title).body(body).appname("Loomagram").show();
    }

    /// Открывает окно выбора; выбранное забирают через `take_picked` (на телефоне ответ приходит позже).
    pub fn pick_file() {
        *PICKED.lock().unwrap() = rfd::FileDialog::new().pick_file();
    }

    pub fn take_picked() -> Option<PathBuf> {
        PICKED.lock().unwrap().take()
    }

    /// `None` — человек передумал.
    pub fn save_file(name: &str, bytes: &[u8]) -> Option<bool> {
        let path = rfd::FileDialog::new().set_file_name(name).save_file()?;
        Some(std::fs::write(path, bytes).is_ok())
    }
}
#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
pub use computer::{clipboard_image, copy, notify, pick_file, save_file, take_picked};

/// Зажата ли клавиша «говорить по нажатию» (F9). Следим только за ней.
#[cfg(windows)]
pub fn talk_key_down() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_F9};
    // старший бит: клавиша зажата сейчас
    unsafe { (GetAsyncKeyState(VK_F9 as i32) as u16) & 0x8000 != 0 }
}

#[cfg(not(windows))]
pub fn talk_key_down() -> bool {
    false
}

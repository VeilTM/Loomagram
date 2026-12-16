//! Буфер обмена, уведомления, выбор и сохранение файлов средствами браузера.
use std::sync::Mutex;
use wasm_bindgen::{closure::Closure, JsCast};

static PICKED: Mutex<Option<(String, Vec<u8>)>> = Mutex::new(None);

pub fn copy(text: &str) -> bool {
    let Some(window) = web_sys::window() else { return false };
    let _ = window.navigator().clipboard().write_text(text);
    true
}

pub fn notify(title: &str, body: &str) {
    if web_sys::Notification::permission() != web_sys::NotificationPermission::Granted {
        return;
    }
    let options = web_sys::NotificationOptions::new();
    options.set_body(body);
    let _ = web_sys::Notification::new_with_options(title, &options);
}

fn element<T: JsCast>(tag: &str) -> Option<T> {
    web_sys::window()?.document()?.create_element(tag).ok()?.dyn_into::<T>().ok()
}

pub fn pick_file() {
    let Some(input) = element::<web_sys::HtmlInputElement>("input") else { return };
    input.set_type("file");
    let chosen = input.clone();
    let changed = Closure::once_into_js(move || {
        let Some(file) = chosen.files().and_then(|f| f.get(0)) else { return };
        let name = file.name();
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(buffer) = wasm_bindgen_futures::JsFuture::from(file.array_buffer()).await {
                *PICKED.lock().unwrap() = Some((name, js_sys::Uint8Array::new(&buffer).to_vec()));
            }
        });
    });
    input.set_onchange(Some(changed.unchecked_ref()));
    input.click();
}

/// Выбранный файл: имя и содержимое.
pub fn take_picked() -> Option<(String, Vec<u8>)> {
    PICKED.lock().unwrap().take()
}

pub fn save_file(name: &str, bytes: &[u8]) -> Option<bool> {
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    let blob = web_sys::Blob::new_with_u8_array_sequence(&parts).ok()?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).ok()?;
    let link = element::<web_sys::HtmlAnchorElement>("a")?;
    link.set_href(&url);
    link.set_download(name);
    link.click();
    let _ = web_sys::Url::revoke_object_url(&url);
    Some(true)
}

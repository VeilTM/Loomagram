//! Секреты на диске (токен входа, ключи переписки) лежат зашифрованными средствами системы:
//! DPAPI в Windows. В Linux это ключ в файле с правами 0600 рядом с данными (как «простой текст»
//! в Electron без связки ключей, но не открытым текстом).
#[cfg(windows)]
pub fn seal(data: &[u8]) -> Vec<u8> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB};
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        let ok = CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut out);
        if ok == 0 {
            return Vec::new();
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        bytes
    }
}

#[cfg(windows)]
pub fn open(data: &[u8]) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        let ok = CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut out);
        if ok == 0 {
            return None;
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        Some(bytes)
    }
}

#[cfg(not(windows))]
fn file_key() -> [u8; 32] {
    use rand::RngCore;
    let path = crate::config::dir().join("vault.key");
    if let Ok(bytes) = std::fs::read(&path) {
        if let Ok(key) = <[u8; 32]>::try_from(bytes.as_slice()) {
            return key;
        }
    }
    let mut key = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut key);
    let _ = std::fs::write(&path, key);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    key
}

#[cfg(not(windows))]
pub fn seal(data: &[u8]) -> Vec<u8> {
    use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit, Nonce};
    use rand::RngCore;
    let cipher = Aes256Gcm::new_from_slice(&file_key()).unwrap();
    let mut iv = [0u8; 12];
    rand::rngs::OsRng.fill_bytes(&mut iv);
    let mut out = iv.to_vec();
    out.extend(cipher.encrypt(Nonce::from_slice(&iv), data).unwrap_or_default());
    out
}

#[cfg(not(windows))]
pub fn open(data: &[u8]) -> Option<Vec<u8>> {
    use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit, Nonce};
    if data.len() < 28 {
        return None;
    }
    let cipher = Aes256Gcm::new_from_slice(&file_key()).ok()?;
    cipher.decrypt(Nonce::from_slice(&data[..12]), &data[12..]).ok()
}

#[cfg(target_arch = "wasm32")]
fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

/// В браузере то же, что и в веб-версии раньше: хранилище страницы, доступное только этому сайту.
#[cfg(target_arch = "wasm32")]
pub fn write(name: &str, data: &[u8]) {
    use base64::Engine;
    if let Some(storage) = storage() {
        let _ = storage.set_item(&format!("loomagram:{name}"), &base64::engine::general_purpose::STANDARD.encode(data));
    }
}

#[cfg(target_arch = "wasm32")]
pub fn read(name: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let text = storage()?.get_item(&format!("loomagram:{name}")).ok()??;
    base64::engine::general_purpose::STANDARD.decode(text).ok()
}

#[cfg(target_arch = "wasm32")]
pub fn remove(name: &str) {
    if let Some(storage) = storage() {
        let _ = storage.remove_item(&format!("loomagram:{name}"));
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn remove(name: &str) {
    let _ = std::fs::remove_file(crate::config::dir().join(name));
}

#[cfg(not(target_arch = "wasm32"))]
pub fn write(name: &str, data: &[u8]) {
    let file = crate::config::dir().join(name);
    let sealed = seal(data);
    if sealed.is_empty() {
        return;
    }
    let tmp = file.with_extension("tmp");
    if std::fs::write(&tmp, sealed).is_ok() {
        let _ = std::fs::rename(tmp, file);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn read(name: &str) -> Option<Vec<u8>> {
    open(&std::fs::read(crate::config::dir().join(name)).ok()?)
}

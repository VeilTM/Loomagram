//! Ключ шифрования человека хранится на сервере, зашифрованным ключом сервера (escrow.key рядом с базой).
//! Формат тот же, что у сервера на Node: iv(12) | тег(16) | шифр, AAD = "escrow:<id>".
use crate::app::Ctx;
use crate::p;
use crate::util::*;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use rand::RngCore;

impl Ctx {
    fn escrow_master(&self) -> R<[u8; 32]> {
        let mut cached = self.escrow_key.lock().unwrap();
        if let Some(key) = *cached {
            return Ok(key);
        }
        let file = self.db_dir.join("escrow.key");
        let key: [u8; 32] = match std::fs::read_to_string(&file) {
            Ok(text) => hex::decode(text.trim())
                .ok()
                .and_then(|b| b.try_into().ok())
                .ok_or_else(|| ApiError::new(500, "escrow.key повреждён: нужен ключ в 64 шестнадцатеричных знака"))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let mut key = [0u8; 32];
                rand::thread_rng().fill_bytes(&mut key);
                std::fs::create_dir_all(&self.db_dir)?;
                std::fs::write(&file, hex::encode(key))?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600));
                }
                key
            }
            Err(error) => return Err(error.into()),
        };
        *cached = Some(key);
        Ok(key)
    }

    fn escrow_cipher(&self) -> R<Aes256Gcm> {
        Ok(Aes256Gcm::new_from_slice(&self.escrow_master()?).expect("key length"))
    }

    pub fn escrow_get(&self, user_id: i64) -> R<Option<String>> {
        let Some(blob) = self.db.blob("SELECT blob FROM e2e_escrow WHERE user_id = ?", p![user_id])? else { return Ok(None) };
        if blob.len() < 28 {
            return Err(ApiError::new(500, "Внутренняя ошибка сервера"));
        }
        let (iv, rest) = blob.split_at(12);
        let (tag, body) = rest.split_at(16);
        let mut joined = body.to_vec();
        joined.extend_from_slice(tag);
        let aad = format!("escrow:{user_id}");
        let plain = self
            .escrow_cipher()?
            .decrypt(Nonce::from_slice(iv), Payload { msg: &joined, aad: aad.as_bytes() })
            .map_err(|_| ApiError::new(500, "Внутренняя ошибка сервера"))?;
        Ok(Some(String::from_utf8_lossy(&plain).into_owned()))
    }

    /// replace=false: уже сохранённый не перезаписывается. -> true, если записано.
    pub fn escrow_put(&self, user_id: i64, secret: &str, replace: bool) -> R<bool> {
        if !replace && self.db.get("SELECT 1 AS x FROM e2e_escrow WHERE user_id = ?", p![user_id])?.is_some() {
            return Ok(false);
        }
        let mut iv = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut iv);
        let aad = format!("escrow:{user_id}");
        let sealed = self
            .escrow_cipher()?
            .encrypt(Nonce::from_slice(&iv), Payload { msg: secret.as_bytes(), aad: aad.as_bytes() })
            .map_err(|_| ApiError::new(500, "Внутренняя ошибка сервера"))?;
        let (body, tag) = sealed.split_at(sealed.len() - 16);
        let mut blob = iv.to_vec();
        blob.extend_from_slice(tag);
        blob.extend_from_slice(body);
        self.db.run(
            "INSERT INTO e2e_escrow (user_id, blob, created_at) VALUES (?, ?, ?)
             ON CONFLICT (user_id) DO UPDATE SET blob = excluded.blob, created_at = excluded.created_at",
            p![user_id, blob, now_ms()],
        )?;
        Ok(true)
    }
}

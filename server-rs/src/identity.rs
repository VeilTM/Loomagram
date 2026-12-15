//! Личность сервера: host.json в формате сервера на Node (ключ подписи и общий секрет приглашения).
use hmac::{Hmac, Mac};
use k256::schnorr::SigningKey;
use rand::RngCore;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::Path;

type HmacSha256 = Hmac<Sha256>;
const HELLO_KIND: u64 = 22242;

pub struct Identity {
    secret_key: [u8; 32],
    pub public_key: String,
    pub secret: Vec<u8>,
    pub access_token: String,
    pub invite: String,
    pub custom_url: String,
}

fn mac(secret: &[u8], label: &str) -> Vec<u8> {
    let mut m = HmacSha256::new_from_slice(secret).expect("hmac key");
    m.update(label.as_bytes());
    m.finalize().into_bytes().to_vec()
}

fn b64url(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

impl Identity {
    /// Читает host.json; если его нет (первый запуск), создаёт новую личность.
    pub fn load(dir: &Path) -> Result<Identity, String> {
        let file = dir.join("host.json");
        let saved: Value = match std::fs::read_to_string(&file) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| format!("Не удалось прочитать {}: {e}", file.display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let mut rng = rand::thread_rng();
                let secret_key = loop {
                    let mut k = [0u8; 32];
                    rng.fill_bytes(&mut k);
                    if SigningKey::from_bytes(&k).is_ok() {
                        break k;
                    }
                };
                let mut secret = [0u8; 16];
                rng.fill_bytes(&mut secret);
                let value = json!({
                    "secretKey": hex::encode(secret_key), "secret": hex::encode(secret),
                    "customUrl": "", "tunnel": true, "publishLocal": false,
                });
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                std::fs::write(&file, serde_json::to_string_pretty(&value).unwrap()).map_err(|e| e.to_string())?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600));
                    // Если файл создал root (меню настройки), он всё равно должен принадлежать владельцу папки данных.
                    use std::os::unix::fs::MetadataExt;
                    if let Ok(meta) = std::fs::metadata(dir) {
                        let _ = std::os::unix::fs::chown(&file, Some(meta.uid()), Some(meta.gid()));
                    }
                }
                value
            }
            Err(error) => return Err(format!("Не удалось прочитать {}: {error}", file.display())),
        };
        let key_bytes = hex::decode(saved["secretKey"].as_str().unwrap_or("")).map_err(|_| "host.json: неверный secretKey")?;
        let secret_key: [u8; 32] = key_bytes.try_into().map_err(|_| "host.json: secretKey должен быть 32 байта")?;
        let secret = hex::decode(saved["secret"].as_str().unwrap_or("")).map_err(|_| "host.json: неверный secret")?;
        let signing = SigningKey::from_bytes(&secret_key).map_err(|_| "host.json: неверный ключ")?;
        let public = signing.verifying_key().to_bytes();
        let access_token = hex::encode(mac(&secret, "access"));
        Ok(Identity {
            secret_key,
            public_key: hex::encode(public),
            invite: format!("vg1.{}.{}", b64url(&public), b64url(&secret)),
            access_token,
            custom_url: saved["customUrl"].as_str().unwrap_or("").trim_end_matches('/').to_string(),
            secret,
        })
    }

    /// Подпись рукопожатия: Schnorr по событию Nostr, как у сервера на Node.
    pub fn sign_hello(&self, nonce: &str) -> String {
        let content = format!("vibegram-hello:{nonce}");
        let serialized = serde_json::to_string(&json!([0, self.public_key, 0, HELLO_KIND, [], content])).unwrap();
        let id = Sha256::digest(serialized.as_bytes());
        let key = SigningKey::from_bytes(&self.secret_key).expect("key");
        let mut aux = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut aux);
        let signature = key.sign_raw(&id, &aux).expect("sign");
        hex::encode(signature.to_bytes())
    }
}

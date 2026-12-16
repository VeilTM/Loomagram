//! Код приглашения vg1.<ключ>.<секрет>: из него берутся токен доступа и ключ сервера для проверки подписи.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use hmac::{Hmac, Mac};
use k256::schnorr::{signature::hazmat::PrehashVerifier, Signature, VerifyingKey};
use sha2::{Digest, Sha256};

pub struct Invite {
    pub public_key: String,
    pub access_token: String,
}

pub fn parse(text: &str) -> Result<Invite, String> {
    let clean: String = text.split_whitespace().collect();
    let parts: Vec<&str> = clean.split('.').collect();
    let bad = || "Это не похоже на код приглашения Loomagram. Скопируйте код целиком.".to_string();
    // веб-версия получает от своего сервера не приглашение, а сразу ключ и код доступа
    if let ["vgw", public_key, access_token] = parts[..] {
        return Ok(Invite { public_key: public_key.into(), access_token: access_token.into() });
    }
    if parts.len() != 3 || parts[0] != "vg1" {
        return Err(bad());
    }
    let key = B64.decode(parts[1]).map_err(|_| bad())?;
    let secret = B64.decode(parts[2]).map_err(|_| bad())?;
    if key.len() != 32 || secret.len() != 16 {
        return Err(bad());
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(&secret).map_err(|_| bad())?;
    mac.update(b"access");
    Ok(Invite { public_key: hex::encode(key), access_token: hex::encode(mac.finalize().into_bytes()) })
}

/// Сервер подписал наш случайный nonce ключом из приглашения (Nostr-событие kind 22242).
pub fn verify_hello(public_key: &str, nonce: &str, sig: &str) -> bool {
    let (Ok(key), Ok(sig)) = (hex::decode(public_key), hex::decode(sig)) else { return false };
    if sig.len() != 64 {
        return false;
    }
    let event = format!("[0,\"{public_key}\",0,22242,[],\"vibegram-hello:{nonce}\"]");
    let id = Sha256::digest(event.as_bytes());
    let (Ok(key), Ok(sig)) = (VerifyingKey::from_bytes(&key), Signature::try_from(sig.as_slice())) else { return false };
    key.verify_prehash(&id, &sig).is_ok()
}

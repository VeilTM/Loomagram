//! Шифрование личных чатов: тот же формат, что в `src/renderer/js/e2e.js`, поэтому переписка
//! читается во всех клиентах. Ключ человека выводится из кода восстановления; сам код хранится
//! на сервере в виде депонированного секрета (`e2e_escrow_*`), вводить его не нужно.
use aes_gcm::{aead::Aead, aead::Payload, Aes256Gcm, KeyInit, Nonce};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use hkdf::Hkdf;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use x25519_dalek::{PublicKey, StaticSecret};

const ENVELOPE: &str = "e2e1.";
pub const FRAME_HEAD: usize = 14; // вид, флаги, номер, время (см. docs/contract.md)
const SEALED_FRAME: u8 = 16; // бит во флагах кадра
const ALPHABET: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const SALT: &[u8] = b"vibegram-e2e-v1";
pub const LOCKED: &str = "Ключ переписки на этом компьютере ещё не получен";
pub const CHANGED: &str = "Ключ собеседника сменился. Проверьте код безопасности и подтвердите новый ключ";
pub const BROKEN: &str = "🔒 Не удалось расшифровать";

fn random<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    rand::rngs::OsRng.fill_bytes(&mut out);
    out
}

fn base32(bytes: &[u8]) -> String {
    let (mut bits, mut value, mut out) = (0u32, 0u32, String::new());
    for byte in bytes {
        value = (value << 8) | *byte as u32;
        bits += 8;
        while bits >= 5 {
            out.push(ALPHABET[((value >> (bits - 5)) & 31) as usize] as char);
            bits -= 5;
        }
        value &= 31;
    }
    if bits > 0 {
        out.push(ALPHABET[((value << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn checksum(body: &str) -> String {
    base32(&Sha256::digest(body.as_bytes()))[..2].to_string()
}

fn grouped(text: &str) -> String {
    text.as_bytes().chunks(4).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join("-")
}

pub fn new_code() -> String {
    let body = base32(&random::<16>());
    grouped(&format!("{body}{}", checksum(&body)))
}

/// Приводит введённый код к 28 знакам (O → 0, I и L → 1) и проверяет контрольные знаки.
pub fn normalize(code: &str) -> Result<String, String> {
    let clean: String = code
        .to_uppercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| match c {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect();
    if clean.len() != 28 || checksum(&clean[..26]) != clean[26..] {
        return Err("В коде восстановления ошибка: проверьте буквы и цифры".into());
    }
    Ok(clean)
}

#[derive(Clone)]
pub struct Keys {
    pub code: String,
    secret: StaticSecret,
    pub public: String,
}

pub fn keys_from(code: &str) -> Result<Keys, String> {
    let clean = normalize(code)?;
    let hk = Hkdf::<Sha256>::new(Some(SALT), clean[..26].as_bytes());
    let mut seed = [0u8; 32];
    hk.expand(b"identity", &mut seed).map_err(|_| "ключ")?;
    let secret = StaticSecret::from(seed);
    let public = B64.encode(PublicKey::from(&secret).as_bytes());
    Ok(Keys { code: grouped(&clean), secret, public })
}

struct Pair {
    message: [u8; 32],
    call: [u8; 32],
}

fn shared(mine: &Keys, theirs: &str, a: i64, b: i64) -> Option<Pair> {
    let peer: [u8; 32] = B64.decode(theirs).ok()?.try_into().ok()?;
    let secret = mine.secret.diffie_hellman(&PublicKey::from(peer));
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let who = format!("{lo}:{hi}");
    let hk = Hkdf::<Sha256>::new(Some(SALT), secret.as_bytes());
    let (mut message, mut call) = ([0u8; 32], [0u8; 32]);
    hk.expand(format!("message:{who}").as_bytes(), &mut message).ok()?;
    hk.expand(format!("call:{who}").as_bytes(), &mut call).ok()?;
    Some(Pair { message, call })
}

fn encrypt(key: &[u8; 32], bytes: &[u8], aad: &[u8]) -> Vec<u8> {
    let iv = random::<12>();
    let cipher = Aes256Gcm::new_from_slice(key).unwrap();
    let mut out = iv.to_vec();
    out.extend(cipher.encrypt(Nonce::from_slice(&iv), Payload { msg: bytes, aad }).unwrap_or_default());
    out
}

fn decrypt(key: &[u8; 32], bytes: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < 28 {
        return None;
    }
    let cipher = Aes256Gcm::new_from_slice(key).ok()?;
    cipher.decrypt(Nonce::from_slice(&bytes[..12]), Payload { msg: &bytes[12..], aad }).ok()
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    #[serde(default)]
    codes: Vec<String>,
    #[serde(default)]
    pins: HashMap<String, Vec<String>>,
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum Status {
    Off,
    Ready,
    NeedCode,
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum State {
    None,
    Open,
    Locked,
    Changed,
    Sealed,
}

/// Что надо сделать с сервером после входа.
pub enum Plan {
    Nothing,
    /// Ключ ещё не опубликован: отправить `e2e_publish` и `e2e_escrow_put`; показать код.
    Publish { key: String, secret: String },
    /// Ключ уже есть, но секрета на сервере может не быть.
    Store { secret: String },
    /// Ключ создан на другом устройстве: запросить `e2e_escrow_get`.
    Recover { published: String },
}

struct Seen {
    channel_id: i64,
    payload: Value,
    sealed: bool,
}

pub struct Session {
    file: String,
    stored: Stored,
    enabled: bool,
    me: i64,
    mine: Option<Keys>,
    identities: Vec<Keys>,
    pub status: Status,
    users: HashMap<i64, Option<String>>,
    channels: HashMap<i64, (String, Vec<i64>)>,
    seen: HashMap<i64, Seen>,
    pending: HashMap<String, Value>,
    cache: HashMap<String, Option<(Vec<u8>, Vec<u8>)>>,
}

fn summary(p: &Value) -> String {
    if p.get("s").map_or(false, |v| !v.is_null()) {
        return "Стикер".into();
    }
    if let Some(q) = p.pointer("/p/question").and_then(Value::as_str) {
        return format!("Опрос: {q}");
    }
    if let Some(m) = p.get("m").and_then(Value::as_str) {
        return if m == "voice" { "Голосовое сообщение" } else { "Кружок" }.into();
    }
    p.get("x").and_then(Value::as_str).filter(|x| !x.is_empty()).map(String::from)
        .or_else(|| p.pointer("/f/n").and_then(Value::as_str).map(String::from))
        .unwrap_or_else(|| "Сообщение".into())
}

fn id_of(v: &Value, key: &str) -> Option<i64> {
    v.get(key).and_then(Value::as_i64)
}

impl Session {
    pub fn new() -> Self {
        Self {
            file: "e2e.bin".into(), stored: Stored::default(), enabled: false, me: 0, mine: None, identities: vec![], status: Status::Off,
            users: HashMap::new(), channels: HashMap::new(), seen: HashMap::new(), pending: HashMap::new(), cache: HashMap::new(),
        }
    }

    fn save(&self) {
        crate::vault::write(&self.file, &serde_json::to_vec(&self.stored).unwrap_or_default());
    }

    pub fn code(&self) -> Option<String> {
        if self.status == Status::Ready { self.mine.as_ref().map(|k| k.code.clone()) } else { None }
    }

    fn pins_of(&self, peer: i64) -> Vec<String> {
        self.mine.as_ref().and_then(|m| self.stored.pins.get(&format!("{}:{peer}", m.public)).cloned()).unwrap_or_default()
    }

    fn key_of(&self, peer: i64) -> Option<String> {
        if peer == self.me { self.mine.as_ref().map(|m| m.public.clone()) } else { self.users.get(&peer).cloned().flatten() }
    }

    fn peer_of(&self, channel_id: i64) -> Option<i64> {
        let (_, members) = self.channels.get(&channel_id)?;
        Some(members.iter().copied().find(|id| *id != self.me).unwrap_or(self.me))
    }

    fn pair(&mut self, identity: &Keys, peer: i64, theirs: &str) -> Option<([u8; 32], [u8; 32])> {
        let id = format!("{}|{theirs}|{peer}", identity.public);
        let me = self.me;
        let found = self.cache.entry(id).or_insert_with(|| shared(identity, theirs, me, peer).map(|p| (p.message.to_vec(), p.call.to_vec())));
        found.as_ref().map(|(m, c)| (m.clone().try_into().unwrap(), c.clone().try_into().unwrap()))
    }

    /// Первый увиденный ключ собеседника запоминается; о смене нужно сказать человеку.
    fn remember(&mut self, peer: i64) -> bool {
        let Some(mine) = &self.mine else { return false };
        let Some(Some(key)) = self.users.get(&peer).cloned() else { return false };
        if self.status != Status::Ready || peer == self.me || !self.pins_of(peer).is_empty() {
            return false;
        }
        self.stored.pins.insert(format!("{}:{peer}", mine.public), vec![key]);
        true
    }

    pub fn set_user(&mut self, user: &Value) {
        let Some(id) = id_of(user, "id") else { return };
        let key = user.get("e2eKey").and_then(Value::as_str).map(String::from);
        if id == self.me && self.enabled && self.mine.is_some() && key.is_some() && key != self.mine.as_ref().map(|m| m.public.clone()) {
            self.status = Status::NeedCode;
        }
        self.users.insert(id, key);
        if self.remember(id) {
            self.save();
        }
    }

    pub fn state(&self, channel_id: i64) -> State {
        let Some((kind, _)) = self.channels.get(&channel_id) else { return State::None };
        if !self.enabled || kind != "dm" {
            return State::None;
        }
        let Some(peer) = self.peer_of(channel_id) else { return State::None };
        let pins = if peer == self.me { vec![] } else { self.pins_of(peer) };
        let key = self.key_of(peer);
        if key.is_none() && pins.is_empty() {
            return State::Open;
        }
        if self.status != Status::Ready {
            return State::Locked;
        }
        if let (Some(last), Some(key)) = (pins.last(), &key) {
            if last != key {
                return State::Changed;
            }
        }
        State::Sealed
    }

    fn sealed_channel(&self, channel_id: i64) -> Result<bool, String> {
        match self.state(channel_id) {
            State::Locked => Err(LOCKED.into()),
            State::Changed => Err(CHANGED.into()),
            State::Sealed => Ok(true),
            _ => Ok(false),
        }
    }

    fn seal(&mut self, channel_id: i64, payload: &Value) -> Result<String, String> {
        let peer = self.peer_of(channel_id).ok_or("чат не найден")?;
        let theirs = self.key_of(peer).ok_or(LOCKED)?;
        let mine = self.mine.clone().ok_or(LOCKED)?;
        let (message, _) = self.pair(&mine, peer, &theirs).ok_or(LOCKED)?;
        let aad = format!("{channel_id}:{}", self.me);
        let bytes = encrypt(&message, payload.to_string().as_bytes(), aad.as_bytes());
        Ok(format!("{ENVELOPE}{}", B64.encode(bytes)))
    }

    /// Кадр звука или видео перед отправкой (шапка `FRAME_HEAD` байт и данные). Без шифрования возвращает его как есть.
    pub fn seal_frame(&mut self, channel_id: i64, packet: &[u8]) -> Option<Vec<u8>> {
        match self.state(channel_id) {
            State::None | State::Open => return Some(packet.to_vec()),
            State::Sealed => {}
            _ => return None,
        }
        if packet.len() < FRAME_HEAD {
            return None;
        }
        let peer = self.peer_of(channel_id)?;
        let theirs = self.key_of(peer)?;
        let mine = self.mine.clone()?;
        let (_, call) = self.pair(&mine, peer, &theirs)?;
        let mut head = packet[..FRAME_HEAD].to_vec();
        head[1] |= SEALED_FRAME;
        let mut aad = (self.me as u32).to_be_bytes().to_vec();
        aad.extend(&head);
        let body = encrypt(&call, &packet[FRAME_HEAD..], &aad);
        head.extend(body);
        Some(head)
    }

    /// Кадр от сервера: номер отправителя (4 байта), шапка, данные. Возвращает его открытым или None.
    pub fn open_frame(&mut self, channel_id: i64, buffer: &[u8]) -> Option<Vec<u8>> {
        if buffer.len() <= 4 + FRAME_HEAD {
            return None;
        }
        let sealed = buffer[5] & SEALED_FRAME != 0;
        match self.state(channel_id) {
            State::None | State::Open => return if sealed { None } else { Some(buffer.to_vec()) },
            State::Sealed if sealed => {}
            _ => return None,
        }
        let peer = self.peer_of(channel_id)?;
        if u32::from_be_bytes(buffer[..4].try_into().ok()?) as i64 != peer {
            return None;
        }
        let theirs = self.key_of(peer)?;
        let mine = self.mine.clone()?;
        let (_, call) = self.pair(&mine, peer, &theirs)?;
        let body = decrypt(&call, &buffer[4 + FRAME_HEAD..], &buffer[..4 + FRAME_HEAD])?;
        let mut out = buffer[..4 + FRAME_HEAD].to_vec();
        out[5] &= !SEALED_FRAME;
        out.extend(body);
        Some(out)
    }

    /// Пробует все известные ключи: переписка до смены ключа должна читаться.
    fn unseal(&mut self, channel_id: i64, user_id: i64, envelope: &str) -> Option<Value> {
        let peer = self.peer_of(channel_id)?;
        let bytes = B64.decode(envelope.strip_prefix(ENVELOPE)?).ok()?;
        let identities = self.identities.clone();
        let mut theirs: Vec<String> = if peer == self.me {
            identities.iter().map(|i| i.public.clone()).collect()
        } else {
            let mut list: Vec<String> = self.users.get(&peer).cloned().flatten().into_iter().collect();
            for i in &identities {
                list.extend(self.stored.pins.get(&format!("{}:{peer}", i.public)).cloned().unwrap_or_default());
            }
            list
        };
        theirs.dedup();
        let aad = format!("{channel_id}:{user_id}");
        for identity in &identities {
            for key in &theirs {
                if let Some((message, _)) = self.pair(identity, peer, key) {
                    if let Some(plain) = decrypt(&message, &bytes, aad.as_bytes()) {
                        if let Ok(v) = serde_json::from_slice(&plain) {
                            return Some(v);
                        }
                    }
                }
            }
        }
        None
    }

    fn open_short(&mut self, item: &mut Value, channel_id: i64) {
        let Some(enc) = item.get("enc").and_then(Value::as_str).map(String::from) else { return };
        let user = id_of(item, "userId").unwrap_or(0);
        let payload = self.unseal(channel_id, user, &enc);
        let text = match &payload {
            Some(p) => p.get("x").and_then(Value::as_str).filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| summary(p)),
            None => BROKEN.into(),
        };
        item["text"] = json!(text.chars().take(200).collect::<String>());
        if let Some(name) = payload.as_ref().and_then(|p| p.pointer("/f/n")).cloned() {
            item["fileName"] = name;
        }
        // непрочитанное оставляем: ключ может прийти позже (см. Cmd::Reopen)
        if payload.is_some() {
            item.as_object_mut().map(|o| o.remove("enc"));
        }
    }

    pub fn open_channel(&mut self, channel: &mut Value) {
        let (Some(id), Some(kind)) = (id_of(channel, "id"), channel.get("kind").and_then(Value::as_str).map(String::from)) else { return };
        let members: Vec<i64> = if kind == "dm" {
            channel.get("members").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_i64).collect()).unwrap_or_default()
        } else { vec![] };
        self.channels.insert(id, (kind.clone(), members));
        if kind != "dm" {
            return;
        }
        if let Some(peer) = self.peer_of(id) {
            if self.remember(peer) {
                self.save();
            }
        }
        for field in ["last", "pinnedMessage"] {
            if let Some(mut item) = channel.get_mut(field).map(Value::take).filter(|v| v.is_object()) {
                self.open_short(&mut item, id);
                channel[field] = item;
            }
        }
    }

    /// Отложенные сообщения личного чата сервер хранит зашифрованными: для списка читаем их здесь.
    pub fn open_scheduled(&mut self, channel_id: i64, reply: &mut Value) {
        let me = self.me;
        for item in reply["items"].as_array_mut().into_iter().flatten() {
            let Some(enc) = item.get("enc").and_then(Value::as_str).map(String::from) else { continue };
            item["text"] = json!(self.unseal(channel_id, me, &enc).map(|p| summary(&p)).unwrap_or_else(|| BROKEN.into()));
        }
    }

    pub fn open_message(&mut self, message: &mut Value) {
        let Some(channel_id) = id_of(message, "channelId") else { return };
        if self.channels.get(&channel_id).map(|c| c.0.as_str()) != Some("dm") {
            return;
        }
        let user_id = id_of(message, "userId").unwrap_or(0);
        let file_id = message.pointer("/file/id").cloned();
        let mut payload = json!({ "x": message.get("text").cloned().unwrap_or(json!("")) });
        if let Some(enc) = message.get("enc").and_then(Value::as_str).map(String::from) {
            match self.unseal(channel_id, user_id, &enc) {
                None => {
                    for (k, v) in [("text", json!(BROKEN)), ("broken", json!(true)), ("file", Value::Null), ("sticker", Value::Null)] {
                        message[k] = v;
                    }
                    payload = Value::Null;
                }
                Some(p) => {
                    message["text"] = json!(p.get("x").and_then(Value::as_str).unwrap_or(""));
                    message["sticker"] = p.get("s").cloned().unwrap_or(Value::Null);
                    message["preview"] = p.get("l").cloned().unwrap_or(Value::Null);
                    message["media"] = p.get("m").cloned().unwrap_or(Value::Null);
                    message["duration"] = p.get("d").cloned().unwrap_or(Value::Null);
                    // вопрос и варианты опроса сервер не видит: возвращаем их из шифра
                    if let (Some(question), Some(options)) = (p.pointer("/p/question").cloned(), p.pointer("/p/options").and_then(Value::as_array)) {
                        if message["poll"].is_object() {
                            message["poll"]["question"] = question;
                            for (i, option) in message["poll"]["options"].as_array_mut().into_iter().flatten().enumerate() {
                                option["text"] = options.get(i).cloned().unwrap_or(json!(""));
                            }
                        }
                    }
                    if message.get("file").map_or(false, |f| !f.is_null()) {
                        if let Some(f) = p.get("f") {
                            message["file"] = json!({
                                "id": file_id, "name": f["n"], "mime": f["t"], "size": f["s"], "e2e": { "k": f["k"], "iv": f["iv"] }
                            });
                        }
                    }
                    payload = p;
                }
            }
            message["sealed"] = json!(true);
            message.as_object_mut().map(|o| o.remove("enc"));
        } else if !matches!(self.state(channel_id), State::Open | State::None) {
            message["plain"] = json!(true); // сервер мог прислать открытый текст от чужого имени
        }
        if let Some(mut quoted) = message.get_mut("replyTo").map(Value::take).filter(|v| v.is_object()) {
            if let Some(enc) = quoted.get("enc").and_then(Value::as_str).map(String::from) {
                let who = id_of(&quoted, "userId").unwrap_or(0);
                quoted["text"] = json!(self.unseal(channel_id, who, &enc).map(|q| summary(&q)).unwrap_or_else(|| BROKEN.into()));
                quoted.as_object_mut().map(|o| o.remove("enc"));
            }
            message["replyTo"] = quoted;
        }
        if let Some(id) = id_of(message, "id") {
            let sealed = message.get("sealed").and_then(Value::as_bool).unwrap_or(false) && !payload.is_null();
            self.seen.insert(id, Seen { channel_id, payload, sealed });
        }
    }

    /// Всё, что пришло от сервера, проходит здесь: открытый текст получает интерфейс.
    pub fn incoming(&mut self, msg: &mut Value) -> Plan {
        let mut plan = Plan::Nothing;
        if msg.get("t").and_then(Value::as_str) == Some("ready") {
            plan = self.start(msg);
        } else {
            if let Some(user) = msg.get("user").cloned() {
                self.set_user(&user);
            }
            if let Some(users) = msg.get("users").and_then(Value::as_array).cloned() {
                for user in users.iter().filter(|u| u.get("e2eKey").is_some()) {
                    self.set_user(user);
                }
            }
        }
        if let Some(list) = msg.get_mut("channels").and_then(Value::as_array_mut) {
            for c in list.iter_mut() {
                self.open_channel(c);
            }
        }
        if let Some(c) = msg.get_mut("channel").filter(|c| c.is_object()) {
            let mut c = c.take();
            self.open_channel(&mut c);
            msg["channel"] = c;
        }
        if let Some(m) = msg.get_mut("message").filter(|m| m.get("channelId").is_some()) {
            let mut m2 = m.take();
            self.open_message(&mut m2);
            msg["message"] = m2;
        }
        if let Some(list) = msg.get_mut("messages").and_then(Value::as_array_mut) {
            for m in list.iter_mut().filter(|m| m.get("createdAt").is_some()) {
                self.open_message(m);
            }
        }
        if msg.get("t").and_then(Value::as_str) == Some("message_deleted") {
            if let Some(id) = id_of(msg, "messageId") {
                self.seen.remove(&id);
            }
            if let (Some(channel_id), Some(mut last)) = (id_of(msg, "channelId"), msg.get_mut("last").map(Value::take).filter(|v| v.is_object())) {
                self.open_short(&mut last, channel_id);
                msg["last"] = last;
            }
        }
        plan
    }

    fn start(&mut self, msg: &Value) -> Plan {
        self.enabled = msg.get("e2e").and_then(Value::as_i64) == Some(1) && !msg.pointer("/me/isBot").and_then(Value::as_bool).unwrap_or(false);
        self.me = msg.pointer("/me/id").and_then(Value::as_i64).unwrap_or(0);
        self.users.clear();
        self.channels.clear();
        self.seen.clear();
        self.mine = None;
        self.identities.clear();
        self.status = Status::Off;
        for user in msg.get("users").and_then(Value::as_array).into_iter().flatten() {
            if let Some(id) = id_of(user, "id") {
                self.users.insert(id, user.get("e2eKey").and_then(Value::as_str).map(String::from));
            }
        }
        if !self.enabled {
            return Plan::Nothing;
        }
        self.file = format!("e2e-{}.bin", self.me);
        self.stored = crate::vault::read(&self.file).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        self.identities = self.stored.codes.iter().filter_map(|c| keys_from(c).ok()).collect();
        let published = self.users.get(&self.me).cloned().flatten();
        let found = match &published {
            Some(p) => self.identities.iter().find(|i| &i.public == p).cloned(),
            None => self.identities.first().cloned(),
        };
        if let (Some(p), None) = (&published, &found) {
            self.status = Status::NeedCode;
            return Plan::Recover { published: p.clone() };
        }
        let keys = found.unwrap_or_else(|| keys_from(&new_code()).expect("новый код"));
        let secret = keys.code.replace('-', "");
        let key = keys.public.clone();
        self.adopt(keys);
        if published.is_none() {
            self.users.insert(self.me, Some(key.clone()));
            Plan::Publish { key, secret }
        } else {
            Plan::Store { secret }
        }
    }

    fn adopt(&mut self, keys: Keys) {
        self.identities.retain(|i| i.public != keys.public);
        self.identities.insert(0, keys.clone());
        self.stored.codes.retain(|c| *c != keys.code);
        self.stored.codes.insert(0, keys.code.clone());
        self.mine = Some(keys);
        self.status = Status::Ready;
        let ids: Vec<i64> = self.users.keys().copied().collect();
        for id in ids {
            self.remember(id);
        }
        self.save();
    }

    /// Секрет пришёл с сервера (новое устройство). -> получилось ли.
    pub fn recovered(&mut self, secret: &str, published: &str) -> bool {
        match keys_from(secret) {
            Ok(keys) if keys.public == published => {
                self.adopt(keys);
                true
            }
            _ => false,
        }
    }

    pub fn enter_code(&mut self, code: &str) -> Result<(), String> {
        let keys = keys_from(code)?;
        if Some(&keys.public) != self.users.get(&self.me).and_then(|k| k.as_ref()) {
            return Err("Этот код не подходит к вашему аккаунту".into());
        }
        self.adopt(keys);
        Ok(())
    }

    /// Код потерян: новый ключ. Возвращает (публичный ключ, секрет).
    pub fn start_over(&mut self) -> (String, String) {
        let keys = keys_from(&new_code()).expect("новый код");
        let out = (keys.public.clone(), keys.code.replace('-', ""));
        self.users.insert(self.me, Some(keys.public.clone()));
        self.adopt(keys);
        out
    }

    pub fn trust(&mut self, channel_id: i64) {
        let (Some(peer), Some(mine)) = (self.peer_of(channel_id), self.mine.clone()) else { return };
        let Some(key) = self.users.get(&peer).cloned().flatten() else { return };
        let mut pins = self.pins_of(peer);
        pins.retain(|k| *k != key);
        pins.push(key);
        self.stored.pins.insert(format!("{}:{peer}", mine.public), pins);
        self.save();
    }

    /// Одинаковый у обоих собеседников, пока никто не подменил ключи.
    pub fn fingerprint(&self, channel_id: i64) -> Option<String> {
        let peer = self.peer_of(channel_id)?;
        let theirs = self.key_of(peer)?;
        if self.status != Status::Ready {
            return None;
        }
        let mut keys = [self.mine.as_ref()?.public.clone(), theirs];
        keys.sort();
        let digest = Sha256::digest(keys.join(".").as_bytes());
        Some((0..6).map(|i| format!("{:05}", u32::from_be_bytes(digest[i * 4..i * 4 + 4].try_into().unwrap()) % 100000)).collect::<Vec<_>>().join(" "))
    }

    /// Перед отправкой: -> (тип, данные) для сервера.
    pub fn outgoing(&mut self, t: &str, request: Value) -> Result<(String, Value), String> {
        if !self.enabled {
            return Ok((t.into(), request));
        }
        match t {
            "send" => {
                let channel_id = id_of(&request, "channelId").ok_or("нет чата")?;
                if !self.sealed_channel(channel_id)? {
                    return Ok((t.into(), request));
                }
                let file_id = request.get("fileId").and_then(Value::as_str).map(String::from);
                // всё содержимое уходит внутрь шифра: открытыми сервер такие поля не принимает
                let mut payload = serde_json::Map::new();
                let mut sent = request.clone();
                let o = sent.as_object_mut().ok_or("нет данных")?;
                for (field, key) in [("text", "x"), ("sticker", "s"), ("poll", "p"), ("media", "m"), ("duration", "d"), ("preview", "l")] {
                    if let Some(value) = o.remove(field).filter(|v| !v.is_null() && v.as_str() != Some("")) {
                        payload.insert(key.into(), value);
                    }
                }
                if let Some(f) = file_id.as_ref().and_then(|f| self.pending.get(f)) {
                    payload.insert("f".into(), json!(f));
                }
                if let Some(poll) = payload.get("p") {
                    sent["poll"] = json!({ "n": poll["options"].as_array().map_or(0, Vec::len), "multi": poll["multi"] == json!(true) });
                }
                let payload = Value::Object(payload);
                sent["enc"] = json!(self.seal(channel_id, &payload)?);
                Ok((t.into(), sent))
            }
            "edit" => {
                let message_id = id_of(&request, "messageId").ok_or("нет сообщения")?;
                let Some(old) = self.seen.get(&message_id) else { return Ok((t.into(), request)) };
                let (channel_id, sealed, mut payload) = (old.channel_id, old.sealed, old.payload.clone());
                if self.sealed_channel(channel_id)? || sealed {
                    payload["x"] = request["text"].clone();
                    Ok((t.into(), json!({ "messageId": message_id, "enc": self.seal(channel_id, &payload)? })))
                } else {
                    Ok((t.into(), request))
                }
            }
            "forward" => {
                let target = id_of(&request, "channelId").ok_or("нет чата")?;
                let source = self.seen.get(&id_of(&request, "messageId").unwrap_or(0));
                let (sealed_source, payload) = source.map(|s| (s.sealed, s.payload.clone())).unwrap_or((false, Value::Null));
                if !sealed_source && !self.sealed_channel(target)? {
                    return Ok((t.into(), request));
                }
                if payload.is_null() {
                    return Err("Откройте чат с этим сообщением и перешлите его ещё раз".into());
                }
                if self.sealed_channel(target)? {
                    let mut sent = json!({ "channelId": target, "forwardOf": request["messageId"], "enc": self.seal(target, &payload)? });
                    if let Some(id) = request.get("fileId") {
                        sent["fileId"] = id.clone();
                    }
                    Ok(("send".into(), sent))
                } else {
                    Err("Из личного чата можно переслать только в другой личный".into())
                }
            }
            _ => Ok((t.into(), request)),
        }
    }

    /// Файл перед загрузкой: -> (зашифрованные байты, описание) или None, если чат открытый.
    pub fn seal_file(&mut self, channel_id: i64, name: &str, mime: &str, bytes: &[u8]) -> Result<Option<(Vec<u8>, Value)>, String> {
        if !self.sealed_channel(channel_id)? {
            return Ok(None);
        }
        let key = random::<32>();
        let packed = encrypt(&key, bytes, &[]);
        let meta = json!({ "k": B64.encode(key), "iv": B64.encode(&packed[..12]), "n": name, "t": if mime.is_empty() { "application/octet-stream" } else { mime }, "s": bytes.len() });
        Ok(Some((packed[12..].to_vec(), meta)))
    }

    pub fn uploaded(&mut self, file_id: &str, meta: Value) {
        self.pending.insert(file_id.into(), meta);
    }

    pub fn open_file(file: &Value, bytes: &[u8]) -> Option<Vec<u8>> {
        let keys = file.get("e2e").unwrap_or(file);
        let key: [u8; 32] = B64.decode(keys.get("k")?.as_str()?).ok()?.try_into().ok()?;
        let mut joined = B64.decode(keys.get("iv")?.as_str()?).ok()?;
        joined.extend_from_slice(bytes);
        decrypt(&key, &joined, &[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_roundtrip_and_typos() {
        let code = new_code();
        assert_eq!(code.len(), 28 + 6);
        assert!(normalize(&code).is_ok());
        assert!(normalize(&code.to_lowercase()).is_ok());
        let mut bad = code.clone().into_bytes();
        bad[0] = if bad[0] == b'1' { b'2' } else { b'1' };
        assert!(normalize(std::str::from_utf8(&bad).unwrap()).is_err());
    }

    #[test]
    fn two_sides_share_keys() {
        let a = keys_from(&new_code()).unwrap();
        let b = keys_from(&new_code()).unwrap();
        let ab = shared(&a, &b.public, 1, 2).unwrap();
        let ba = shared(&b, &a.public, 2, 1).unwrap();
        assert_eq!(ab.message, ba.message);
        assert_eq!(ab.call, ba.call);
        let sealed = encrypt(&ab.message, b"privet", b"5:1");
        assert_eq!(decrypt(&ba.message, &sealed, b"5:1").unwrap(), b"privet");
        assert!(decrypt(&ba.message, &sealed, b"5:2").is_none());
    }

    // Векторы получены из src/renderer/js/e2e.js (Node): тот же код даёт тот же ключ, сообщение из JS читается здесь.
    #[test]
    fn interop_with_js() {
        let dir = std::env::temp_dir().join(format!("lg-e2e-test-{}", std::process::id()));
        std::env::set_var("LOOMAGRAM_CLIENT_DATA", &dir);
        let a = keys_from("ABCDEFGHJKMNPQRSTVWXYZ01231M").unwrap();
        assert_eq!(a.public, "2CaUYhjqTvy_T-XQeQbKe4hCfOYDqSR8IOuJ1V8MWmY");
        let b_code = "0123456789ABCDEFGHJKMNPQRSYQ";
        let b = keys_from(b_code).unwrap();
        assert_eq!(b.public, "7vqtVdi44ya0Ca2SW9DG7-S9gpCbuEhAZGEarxmO91M");

        let mut session = Session::new();
        let mut ready = json!({
            "t": "ready", "e2e": 1, "me": { "id": 9 },
            "users": [{ "id": 7, "e2eKey": a.public }, { "id": 9, "e2eKey": b.public }],
            "channels": [{ "id": 5, "kind": "dm", "members": [7, 9] }],
        });
        let plan = session.incoming(&mut ready);
        assert!(matches!(plan, Plan::Recover { .. }));
        assert!(session.recovered(b_code, &b.public));
        let mut message = json!({
            "id": 1, "channelId": 5, "userId": 7, "text": "",
            "enc": "e2e1.P41DolNVOHtQ4wlJKsV7-NfSi7yJxw_DjT7xo0hpGrsKDlfMGvwRezDdOH0UoVVoc-GBzg76qKQ",
        });
        session.open_message(&mut message);
        assert_eq!(message["text"], "Привет из JS");
        assert_eq!(message["sealed"], true);

        // и обратно: то, что запечатали мы, читается тем же способом
        // стикер и опрос не должны уезжать открытыми
        let (_, sticker) = session.outgoing("send", json!({ "channelId": 5, "sticker": "ok" })).unwrap();
        assert!(sticker.get("sticker").is_none() && sticker["enc"].is_string());
        let (_, poll) = session.outgoing("send", json!({ "channelId": 5, "poll": { "question": "Когда?", "options": ["Сейчас", "Потом"], "multi": false } })).unwrap();
        assert_eq!(poll["poll"], json!({ "n": 2, "multi": false }));
        let (t, sent) = session.outgoing("send", json!({ "channelId": 5, "text": "Ответ из Rust" })).unwrap();
        assert_eq!(t, "send");
        assert!(sent["enc"].as_str().unwrap().starts_with("e2e1."));
        assert!(sent.get("text").is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}

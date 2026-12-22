//! Реестр авторизованных соединений и рассылка событий.
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::UnboundedSender;

const MAX_BUFFERED: usize = 8 * 1024 * 1024;

pub enum Out {
    Text(Arc<str>),
    Bin(Arc<Vec<u8>>),
    Close(u16, &'static str),
    Terminate,
}

pub struct Conn {
    pub id: u64,
    pub user_id: i64,
    pub bot: bool,
    pub media: bool,
    pub camera: bool,
    /// Отпечаток ключа входа: по нему закрывают именно это устройство.
    pub session: String,
    /// Человек сейчас смотрит в это окно: на телефон его звать незачем.
    pub active: std::sync::atomic::AtomicBool,
    pub voice_channel: Mutex<Option<i64>>,
    pub tx: UnboundedSender<Out>,
    pub pending: Arc<AtomicUsize>,
    pub bucket: Arc<Mutex<crate::util::TokenBucket>>,
}

impl Conn {
    pub fn close(&self, code: u16, reason: &'static str) {
        let _ = self.tx.send(Out::Close(code, reason));
    }

    pub fn voice(&self) -> Option<i64> {
        *self.voice_channel.lock().unwrap()
    }

    pub fn set_voice(&self, value: Option<i64>) {
        *self.voice_channel.lock().unwrap() = value;
    }
}

#[derive(Default)]
pub struct Hub {
    users: Mutex<HashMap<i64, Vec<Arc<Conn>>>>,
}

impl Hub {
    /// true, если это первое соединение пользователя.
    pub fn add(&self, conn: Arc<Conn>) -> bool {
        let mut users = self.users.lock().unwrap();
        let list = users.entry(conn.user_id).or_default();
        let first = list.is_empty();
        list.push(conn);
        first
    }

    /// true, если у пользователя не осталось соединений.
    pub fn remove(&self, conn: &Arc<Conn>) -> bool {
        let mut users = self.users.lock().unwrap();
        let Some(list) = users.get_mut(&conn.user_id) else { return false };
        let before = list.len();
        list.retain(|c| c.id != conn.id);
        if list.len() == before || !list.is_empty() {
            return false;
        }
        users.remove(&conn.user_id);
        true
    }

    pub fn is_online(&self, user_id: i64) -> bool {
        self.users.lock().unwrap().contains_key(&user_id)
    }

    pub fn is_active(&self, user_id: i64) -> bool {
        self.conns_of(user_id).iter().any(|c| c.active.load(Ordering::Relaxed))
    }

    pub fn count(&self, user_id: i64) -> usize {
        self.users.lock().unwrap().get(&user_id).map_or(0, Vec::len)
    }

    /// (соединений всего, людей в голосовых чатах)
    pub fn totals(&self) -> (usize, usize) {
        let users = self.users.lock().unwrap();
        let connections = users.values().map(Vec::len).sum();
        let talking = users.values().filter(|list| list.iter().any(|c| c.voice().is_some())).count();
        (connections, talking)
    }

    pub fn online_users(&self) -> usize {
        self.users.lock().unwrap().len()
    }

    pub fn conns_of(&self, user_id: i64) -> Vec<Arc<Conn>> {
        self.users.lock().unwrap().get(&user_id).cloned().unwrap_or_default()
    }

    fn send_text(&self, conn: &Conn, text: &Arc<str>) {
        // Клиент, который не читает, не должен съесть всю память сервера.
        if conn.pending.load(Ordering::Relaxed) > MAX_BUFFERED {
            let _ = conn.tx.send(Out::Terminate);
            return;
        }
        conn.pending.fetch_add(text.len(), Ordering::Relaxed);
        let _ = conn.tx.send(Out::Text(text.clone()));
    }

    pub fn send(&self, conn: &Conn, payload: &Value) {
        let text: Arc<str> = Arc::from(payload.to_string());
        self.send_text(conn, &text);
    }

    /// Кадр звука или экрана: если получатель не успевает, кадр выбрасывается, а не копится.
    pub fn send_binary(&self, conn: &Conn, packet: &Arc<Vec<u8>>, max_backlog: usize) {
        if conn.pending.load(Ordering::Relaxed) <= max_backlog {
            conn.pending.fetch_add(packet.len(), Ordering::Relaxed);
            let _ = conn.tx.send(Out::Bin(packet.clone()));
        }
    }

    pub fn close_all(&self, code: u16, reason: &'static str) {
        for conn in self.users.lock().unwrap().values().flatten() {
            conn.close(code, reason);
        }
    }

    pub fn send_user(&self, user_id: i64, payload: &Value) {
        self.send_user_except(user_id, payload, None);
    }

    pub fn send_user_except(&self, user_id: i64, payload: &Value, except: Option<u64>) {
        let conns = self.conns_of(user_id);
        if conns.is_empty() {
            return;
        }
        let text: Arc<str> = Arc::from(payload.to_string());
        for conn in conns {
            if Some(conn.id) != except {
                self.send_text(&conn, &text);
            }
        }
    }

    pub fn broadcast(&self, payload: &Value) {
        self.broadcast_except(payload, None);
    }

    pub fn broadcast_except(&self, payload: &Value, except: Option<u64>) {
        let text: Arc<str> = Arc::from(payload.to_string());
        let all: Vec<Arc<Conn>> = self.users.lock().unwrap().values().flatten().cloned().collect();
        for conn in all {
            if Some(conn.id) != except {
                self.send_text(&conn, &text);
            }
        }
    }
}

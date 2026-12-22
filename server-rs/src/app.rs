//! Общее состояние сервера: база, соединения, лимиты. Все запросы идут под одним замком (lock),
//! как в однопоточном сервере на Node: транзакции и проверки не гоняются друг с другом.
use crate::db::Db;
use crate::hub::Hub;
use crate::identity::Identity;
use crate::util::RateLimiter;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

pub struct CodeEntry {
    pub code: String,
    pub sent_at: i64,
    pub tries: u32,
}

pub struct Participant {
    pub conn: std::sync::Arc<crate::hub::Conn>,
    pub muted: bool,
    pub deafened: bool,
    pub screen: bool,
    pub camera: bool,
}

pub struct Ctx {
    pub db: Db,
    pub hub: Hub,
    pub data_dir: PathBuf,
    pub db_dir: PathBuf,
    pub assets: PathBuf,
    pub assistant: once_cell::sync::OnceCell<std::sync::Arc<crate::assistant::Assistant>>,
    pub web_index: once_cell::sync::OnceCell<Vec<u8>>,
    pub site_index: once_cell::sync::OnceCell<Vec<u8>>,
    pub files_dir: PathBuf,
    pub identity: Identity,
    pub push_queue: once_cell::sync::OnceCell<tokio::sync::mpsc::UnboundedSender<(i64, serde_json::Value)>>,
    pub push_streams: Mutex<HashMap<i64, Vec<tokio::sync::mpsc::UnboundedSender<String>>>>,
    pub gate: Mutex<()>,
    pub rooms: Mutex<HashMap<i64, HashMap<i64, Participant>>>,
    pub escrow_key: Mutex<Option<[u8; 32]>>,
    pub codes: Mutex<HashMap<String, CodeEntry>>,
    pub attempts: RateLimiter,
    pub failures: RateLimiter,
    pub signups: RateLimiter,
    pub mail_by_ip: RateLimiter,
    pub mail_by_address: RateLimiter,
    pub mail_total: RateLimiter,
    pub hellos: RateLimiter,
    pub shares: RateLimiter,
    pub uploads: RateLimiter,
    pub flood: RateLimiter,
    pub report_limit: RateLimiter,
    pub support_limit: RateLimiter,
    pub dummy_salt: [u8; 16],
}

impl Ctx {
    pub fn new(db: Db, data_dir: PathBuf, db_dir: PathBuf, assets: PathBuf, identity: Identity) -> Ctx {
        let files_dir = db_dir.join("files");
        use rand::RngCore;
        let mut dummy_salt = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut dummy_salt);
        const WINDOW: i64 = 10 * 60 * 1000;
        const HOUR: i64 = 60 * 60 * 1000;
        const DAY: i64 = 24 * HOUR;
        Ctx {
            db,
            hub: Hub::default(),
            data_dir,
            db_dir,
            assets,
            assistant: once_cell::sync::OnceCell::new(),
            push_queue: once_cell::sync::OnceCell::new(),
            push_streams: Mutex::default(),
            web_index: once_cell::sync::OnceCell::new(),
            site_index: once_cell::sync::OnceCell::new(),
            files_dir,
            identity,
            gate: Mutex::new(()),
            rooms: Mutex::new(HashMap::new()),
            escrow_key: Mutex::new(None),
            codes: Mutex::new(HashMap::new()),
            attempts: RateLimiter::new(60, WINDOW),
            failures: RateLimiter::new(10, WINDOW),
            signups: RateLimiter::new(3, DAY),
            mail_by_ip: RateLimiter::new(10, HOUR),
            mail_by_address: RateLimiter::new(5, HOUR),
            mail_total: RateLimiter::new(200, DAY),
            hellos: RateLimiter::new(120, 60 * 1000),
            shares: RateLimiter::new(120, 60 * 1000),
            uploads: RateLimiter::new(60, 60 * 1000),
            flood: RateLimiter::new(10, 10 * 1000),
            report_limit: RateLimiter::new(10, HOUR),
            support_limit: RateLimiter::new(20, 60 * 1000),
            dummy_salt,
        }
    }

    pub fn lock(&self) -> MutexGuard<'_, ()> {
        self.gate.lock().unwrap_or_else(|e| e.into_inner())
    }
}

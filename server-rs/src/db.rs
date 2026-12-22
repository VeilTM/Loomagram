//! SQLite: та же база и те же миграции, что у сервера на Node (vibegram.db, user_version 13).
use crate::util::ApiError;
use rusqlite::types::{ToSql, ToSqlOutput, Value as SqlValue, ValueRef};
use rusqlite::Connection;
use serde_json::{Map, Number, Value};
use std::path::Path;
use std::sync::Mutex;

/// Параметр запроса.
pub enum P {
    Null,
    I(i64),
    R(f64),
    S(String),
    B(Vec<u8>),
}

impl ToSql for P {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(match self {
            P::Null => ToSqlOutput::Owned(SqlValue::Null),
            P::I(i) => ToSqlOutput::Owned(SqlValue::Integer(*i)),
            P::R(f) => ToSqlOutput::Owned(SqlValue::Real(*f)),
            P::S(s) => ToSqlOutput::Owned(SqlValue::Text(s.clone())),
            P::B(b) => ToSqlOutput::Owned(SqlValue::Blob(b.clone())),
        })
    }
}

macro_rules! p_from_int { ($($t:ty),*) => { $(impl From<$t> for P { fn from(v: $t) -> P { P::I(v as i64) } })* } }
p_from_int!(i64, i32, u32, u64, usize, u8, u16);
impl From<bool> for P { fn from(v: bool) -> P { P::I(v as i64) } }
impl From<f64> for P { fn from(v: f64) -> P { P::R(v) } }
impl From<&str> for P { fn from(v: &str) -> P { P::S(v.to_string()) } }
impl From<String> for P { fn from(v: String) -> P { P::S(v) } }
impl From<&String> for P { fn from(v: &String) -> P { P::S(v.clone()) } }
impl From<Vec<u8>> for P { fn from(v: Vec<u8>) -> P { P::B(v) } }
impl<T: Into<P>> From<Option<T>> for P {
    fn from(v: Option<T>) -> P { v.map_or(P::Null, Into::into) }
}

#[macro_export]
macro_rules! p {
    ($($x:expr),* $(,)?) => { vec![$($crate::db::P::from($x)),*] };
}

/// Строка результата: имя столбца -> значение (blob — hex-строкой).
#[derive(Clone, Debug)]
pub struct Row(pub Map<String, Value>);

impl Row {
    pub fn val(&self, key: &str) -> Value {
        self.0.get(key).cloned().unwrap_or(Value::Null)
    }
    pub fn int(&self, key: &str) -> i64 {
        self.opt_int(key).unwrap_or(0)
    }
    pub fn opt_int(&self, key: &str) -> Option<i64> {
        self.0.get(key).and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
    }
    pub fn str(&self, key: &str) -> &str {
        self.0.get(key).and_then(Value::as_str).unwrap_or("")
    }
    pub fn opt_str(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(Value::as_str)
    }
    pub fn flag(&self, key: &str) -> bool {
        self.opt_int(key) == Some(1)
    }
    pub fn is_null(&self, key: &str) -> bool {
        self.0.get(key).map_or(true, Value::is_null)
    }
}

pub struct Db {
    conn: Mutex<Connection>,
}

fn to_json(value: ValueRef<'_>) -> Value {
    match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::Number(i.into()),
        ValueRef::Real(f) => Number::from_f64(f).map_or(Value::Null, Value::Number),
        ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Value::String(hex::encode(b)),
    }
}

impl Db {
    pub fn all(&self, sql: &str, params: Vec<P>) -> Result<Vec<Row>, ApiError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare_cached(sql)?;
        let names: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let mut map = Map::new();
            for (i, name) in names.iter().enumerate() {
                map.insert(name.clone(), to_json(row.get_ref(i)?));
            }
            out.push(Row(map));
        }
        Ok(out)
    }

    pub fn get(&self, sql: &str, params: Vec<P>) -> Result<Option<Row>, ApiError> {
        Ok(self.all(sql, params)?.into_iter().next())
    }

    /// -> (затронуто строк, id последней вставленной).
    pub fn run(&self, sql: &str, params: Vec<P>) -> Result<(usize, i64), ApiError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare_cached(sql)?;
        let changes = stmt.execute(rusqlite::params_from_iter(params.iter()))?;
        Ok((changes, conn.last_insert_rowid()))
    }

    pub fn exec(&self, sql: &str) -> Result<(), ApiError> {
        self.conn.lock().unwrap().execute_batch(sql)?;
        Ok(())
    }

    /// Сырые байты столбца (хеши паролей).
    pub fn blob(&self, sql: &str, params: Vec<P>) -> Result<Option<Vec<u8>>, ApiError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare_cached(sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
        match rows.next()? {
            Some(row) => Ok(Some(row.get::<_, Vec<u8>>(0)?)),
            None => Ok(None),
        }
    }

    /// Все обращения идут под общим замком запросов (см. Ctx::lock), поэтому транзакция никому не мешает.
    pub fn tx<T>(&self, f: impl FnOnce() -> Result<T, ApiError>) -> Result<T, ApiError> {
        self.exec("BEGIN IMMEDIATE")?;
        match f() {
            Ok(value) => {
                self.exec("COMMIT")?;
                Ok(value)
            }
            Err(error) => {
                let _ = self.exec("ROLLBACK");
                Err(error)
            }
        }
    }

    fn version(&self) -> i64 {
        self.get("PRAGMA user_version", vec![]).ok().flatten().map_or(0, |r| r.int("user_version"))
    }
}

const SCHEMA: &str = "
CREATE TABLE users (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  username TEXT NOT NULL,
  username_lower TEXT NOT NULL UNIQUE,
  display_name TEXT NOT NULL,
  pass_salt BLOB NOT NULL,
  pass_hash BLOB NOT NULL,
  avatar_file_id TEXT,
  color TEXT NOT NULL,
  is_owner INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL
);
CREATE TABLE sessions (
  token_hash TEXT PRIMARY KEY,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  created_at INTEGER NOT NULL
);
CREATE TABLE channels (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('text', 'voice', 'dm')),
  created_by INTEGER REFERENCES users(id),
  dm_key TEXT UNIQUE,
  created_at INTEGER NOT NULL
);
CREATE TABLE channel_members (
  channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  PRIMARY KEY (channel_id, user_id)
);
CREATE TABLE files (
  id TEXT PRIMARY KEY,
  user_id INTEGER NOT NULL REFERENCES users(id),
  name TEXT NOT NULL,
  size INTEGER NOT NULL,
  mime TEXT NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE TABLE messages (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
  user_id INTEGER NOT NULL REFERENCES users(id),
  text TEXT NOT NULL,
  text_lower TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  edited_at INTEGER,
  file_id TEXT REFERENCES files(id),
  reply_to INTEGER
);
CREATE INDEX messages_channel ON messages (channel_id, id);
CREATE INDEX messages_file ON messages (file_id);
CREATE TABLE reactions (
  message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  emoji TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (message_id, user_id, emoji)
);
CREATE TABLE reads (
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
  message_id INTEGER NOT NULL,
  PRIMARY KEY (user_id, channel_id)
);
PRAGMA user_version = 1;
";

/// Миграции по порядку: (версия, до которой доводит, SQL).
const MIGRATIONS: &[(i64, &str)] = &[
    (2, "
ALTER TABLE users ADD COLUMN banned INTEGER NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN reg_ip TEXT;
CREATE TABLE banned_ips (ip TEXT PRIMARY KEY, user_id INTEGER NOT NULL);
"),
    (3, "
CREATE TABLE servers (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL,
  owner_id INTEGER NOT NULL REFERENCES users(id),
  created_at INTEGER NOT NULL
);
CREATE TABLE server_members (
  server_id INTEGER NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  joined_at INTEGER NOT NULL,
  PRIMARY KEY (server_id, user_id)
);
ALTER TABLE channels ADD COLUMN server_id INTEGER REFERENCES servers(id) ON DELETE CASCADE;
"),
    (4, "
ALTER TABLE channels ADD COLUMN type TEXT CHECK (type IN ('group', 'channel'));
UPDATE channels SET
  type = 'group',
  name = (SELECT s.name FROM servers s WHERE s.id = channels.server_id)
    || CASE WHEN name = 'общий' THEN '' ELSE ': ' || name END,
  created_by = (SELECT s.owner_id FROM servers s WHERE s.id = channels.server_id)
WHERE server_id IS NOT NULL AND kind = 'text';
INSERT OR IGNORE INTO channel_members (channel_id, user_id)
  SELECT c.id, m.user_id FROM channels c JOIN server_members m ON m.server_id = c.server_id
  WHERE c.type = 'group';
UPDATE channels SET server_id = NULL;
DELETE FROM servers;
"),
    (5, "
ALTER TABLE users ADD COLUMN email TEXT;
CREATE UNIQUE INDEX users_email ON users (email) WHERE email IS NOT NULL;
"),
    (6, "
ALTER TABLE users ADD COLUMN is_admin INTEGER NOT NULL DEFAULT 0;
CREATE TABLE reports (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  reporter_id INTEGER NOT NULL REFERENCES users(id),
  target_id INTEGER NOT NULL REFERENCES users(id),
  message_id INTEGER,
  text TEXT NOT NULL,
  file_name TEXT,
  reason TEXT NOT NULL,
  comment TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'open',
  action TEXT,
  resolved_by INTEGER,
  created_at INTEGER NOT NULL
);
CREATE TABLE support_tickets (user_id INTEGER PRIMARY KEY REFERENCES users(id), status TEXT NOT NULL);
CREATE TABLE support_messages (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  user_id INTEGER NOT NULL REFERENCES users(id),
  from_id INTEGER NOT NULL REFERENCES users(id),
  text TEXT NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE INDEX support_thread ON support_messages (user_id, id);
"),
    (7, "
ALTER TABLE users ADD COLUMN status TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN last_seen INTEGER;
ALTER TABLE channels ADD COLUMN pinned_id INTEGER;
ALTER TABLE messages ADD COLUMN forwarded_from INTEGER;
CREATE TABLE chat_prefs (
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
  muted INTEGER NOT NULL DEFAULT 0,
  pinned INTEGER NOT NULL DEFAULT 0,
  folder TEXT NOT NULL DEFAULT '',
  PRIMARY KEY (user_id, channel_id)
);
"),
    (8, "
ALTER TABLE messages ADD COLUMN extra TEXT;
ALTER TABLE messages ADD COLUMN expires_at INTEGER;
CREATE INDEX messages_expires ON messages (expires_at) WHERE expires_at IS NOT NULL;
ALTER TABLE channels ADD COLUMN private INTEGER NOT NULL DEFAULT 0;
ALTER TABLE channels ADD COLUMN invite_code TEXT;
CREATE UNIQUE INDEX channels_invite ON channels (invite_code) WHERE invite_code IS NOT NULL;
ALTER TABLE channel_members ADD COLUMN admin INTEGER NOT NULL DEFAULT 0;
CREATE TABLE poll_votes (
  message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  option INTEGER NOT NULL,
  PRIMARY KEY (message_id, user_id, option)
);
CREATE TABLE scheduled (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
  send_at INTEGER NOT NULL,
  text TEXT NOT NULL,
  data TEXT NOT NULL
);
"),
    (9, "
CREATE TABLE blocks (
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  blocked_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  PRIMARY KEY (user_id, blocked_id)
);
ALTER TABLE chat_prefs ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;
ALTER TABLE chat_prefs ADD COLUMN cleared_id INTEGER NOT NULL DEFAULT 0;
"),
    (10, "
CREATE TABLE settings (name TEXT PRIMARY KEY, value TEXT NOT NULL);
ALTER TABLE reports ADD COLUMN note TEXT NOT NULL DEFAULT '';
"),
    (11, "
ALTER TABLE users ADD COLUMN banned_forever INTEGER NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN bot_owner INTEGER;
ALTER TABLE reports ADD COLUMN category TEXT;
CREATE TABLE screen_queue (message_id INTEGER PRIMARY KEY);
CREATE TRIGGER IF NOT EXISTS screen_new AFTER INSERT ON messages
  BEGIN INSERT OR IGNORE INTO screen_queue (message_id) VALUES (NEW.id); END;
CREATE TRIGGER IF NOT EXISTS screen_edit AFTER UPDATE OF text ON messages
  BEGIN INSERT OR IGNORE INTO screen_queue (message_id) VALUES (NEW.id); END;
"),
    (12, "
ALTER TABLE users ADD COLUMN e2e_key TEXT;
ALTER TABLE reports ADD COLUMN unverified INTEGER NOT NULL DEFAULT 0;
"),
    (13, "
CREATE TABLE IF NOT EXISTS e2e_escrow (user_id INTEGER PRIMARY KEY, blob BLOB NOT NULL, created_at INTEGER NOT NULL);
"),
    (14, "
ALTER TABLE users ADD COLUMN bot_commands TEXT;
ALTER TABLE users ADD COLUMN bot_about TEXT;
"),
    (15, "
ALTER TABLE users ADD COLUMN badge_until INTEGER;
CREATE TABLE IF NOT EXISTS gifts_owned (
  id INTEGER PRIMARY KEY AUTOINCREMENT, gift TEXT NOT NULL, serial INTEGER NOT NULL,
  owner_id INTEGER NOT NULL, from_id INTEGER, created_at INTEGER NOT NULL, UNIQUE (gift, serial)
);
CREATE INDEX IF NOT EXISTS gifts_owner ON gifts_owned (owner_id);
CREATE TABLE IF NOT EXISTS orders (
  id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL, to_user_id INTEGER NOT NULL,
  kind TEXT NOT NULL, item TEXT NOT NULL, cents INTEGER NOT NULL, provider TEXT NOT NULL, rate INTEGER NOT NULL DEFAULT 100,
  status TEXT NOT NULL, invoice TEXT, pay_url TEXT, created_at INTEGER NOT NULL
);
"),
    (16, "
CREATE TABLE IF NOT EXISTS transfers (
  id INTEGER PRIMARY KEY AUTOINCREMENT, digest TEXT NOT NULL UNIQUE, text TEXT NOT NULL,
  result TEXT NOT NULL, ok INTEGER NOT NULL, created_at INTEGER NOT NULL
);
"),
    (17, "
CREATE TABLE IF NOT EXISTS promo_codes (
  code TEXT PRIMARY KEY, kind TEXT NOT NULL, item TEXT NOT NULL,
  uses INTEGER NOT NULL, left INTEGER NOT NULL, created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS promo_used (
  code TEXT NOT NULL, user_id INTEGER NOT NULL, created_at INTEGER NOT NULL, PRIMARY KEY (code, user_id)
);
CREATE TABLE IF NOT EXISTS promo_drops (
  id INTEGER PRIMARY KEY AUTOINCREMENT, code TEXT NOT NULL, starts_at INTEGER NOT NULL,
  reveal_at INTEGER NOT NULL, ends_at INTEGER NOT NULL
);
"),
    (18, "
CREATE TABLE IF NOT EXISTS raffle_rounds (
  id INTEGER PRIMARY KEY AUTOINCREMENT, started_at INTEGER NOT NULL, ends_at INTEGER NOT NULL,
  status TEXT NOT NULL, winner_id INTEGER, gift TEXT NOT NULL, drawn_at INTEGER
);
CREATE TABLE IF NOT EXISTS raffle_entries (
  round_id INTEGER NOT NULL, user_id INTEGER NOT NULL, source TEXT NOT NULL DEFAULT '', created_at INTEGER NOT NULL,
  PRIMARY KEY (round_id, user_id)
);
"),
    (19, "
CREATE TABLE stories (
  id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  file_id TEXT, text TEXT NOT NULL, bg INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL
);
CREATE INDEX stories_expires ON stories (expires_at);
CREATE TABLE story_views (
  story_id INTEGER NOT NULL REFERENCES stories(id) ON DELETE CASCADE, user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  emoji TEXT, created_at INTEGER NOT NULL, PRIMARY KEY (story_id, user_id)
);
ALTER TABLE reports ADD COLUMN story_id INTEGER;
"),
    (20, "
CREATE TABLE comments (
  id INTEGER PRIMARY KEY AUTOINCREMENT, message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, text TEXT NOT NULL, created_at INTEGER NOT NULL
);
CREATE INDEX comments_message ON comments (message_id, id);
CREATE INDEX comments_user ON comments (user_id);
ALTER TABLE channels ADD COLUMN page_of INTEGER;
CREATE UNIQUE INDEX channels_page ON channels (page_of) WHERE page_of IS NOT NULL;
ALTER TABLE reports ADD COLUMN comment_id INTEGER;
"),
    (21, "
ALTER TABLE comments ADD COLUMN reply_to INTEGER REFERENCES comments(id) ON DELETE CASCADE;
CREATE INDEX comments_reply ON comments (reply_to) WHERE reply_to IS NOT NULL;
CREATE TABLE comment_likes (
  comment_id INTEGER NOT NULL REFERENCES comments(id) ON DELETE CASCADE, user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  PRIMARY KEY (comment_id, user_id)
);
CREATE TABLE notices (
  id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, kind TEXT NOT NULL,
  actor_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, message_id INTEGER REFERENCES messages(id) ON DELETE CASCADE,
  comment_id INTEGER REFERENCES comments(id) ON DELETE CASCADE, created_at INTEGER NOT NULL
);
CREATE UNIQUE INDEX notices_once ON notices (user_id, kind, actor_id, IFNULL(message_id, 0), IFNULL(comment_id, 0));
CREATE INDEX notices_message ON notices (message_id);
CREATE INDEX notices_comment ON notices (comment_id);
ALTER TABLE users ADD COLUMN notices_seen INTEGER NOT NULL DEFAULT 0;
CREATE TABLE push_subs (
  endpoint TEXT PRIMARY KEY, user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, p256dh TEXT NOT NULL, auth TEXT NOT NULL, created_at INTEGER NOT NULL
);
CREATE INDEX push_subs_user ON push_subs (user_id);
CREATE TABLE referrals (
  user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE, inviter_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  created_at INTEGER NOT NULL, rewarded_at INTEGER
);
CREATE INDEX referrals_inviter ON referrals (inviter_id);
"),
    (22, "
ALTER TABLE sessions ADD COLUMN device TEXT NOT NULL DEFAULT '';
ALTER TABLE sessions ADD COLUMN seen_at INTEGER;
ALTER TABLE push_subs ADD COLUMN session TEXT NOT NULL DEFAULT '';
ALTER TABLE messages ADD COLUMN repost_of INTEGER REFERENCES messages(id) ON DELETE CASCADE;
CREATE INDEX messages_repost ON messages (repost_of) WHERE repost_of IS NOT NULL;
CREATE TABLE post_views (
  message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE, user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  PRIMARY KEY (message_id, user_id)
) WITHOUT ROWID;
CREATE TABLE comment_queue (comment_id INTEGER PRIMARY KEY);
CREATE TRIGGER comment_new AFTER INSERT ON comments
  BEGIN INSERT OR IGNORE INTO comment_queue (comment_id) VALUES (NEW.id); END;
CREATE TABLE sticker_packs (
  id INTEGER PRIMARY KEY AUTOINCREMENT, owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, title TEXT NOT NULL, created_at INTEGER NOT NULL
);
CREATE TABLE stickers (
  id INTEGER PRIMARY KEY AUTOINCREMENT, pack_id INTEGER NOT NULL REFERENCES sticker_packs(id) ON DELETE CASCADE, file_id TEXT NOT NULL UNIQUE
);
CREATE INDEX stickers_pack ON stickers (pack_id);
CREATE TABLE sticker_subs (
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, pack_id INTEGER NOT NULL REFERENCES sticker_packs(id) ON DELETE CASCADE,
  PRIMARY KEY (user_id, pack_id)
);
"),
    // 23: канал попадает в ленту только с согласия создателя
    (23, "ALTER TABLE channels ADD COLUMN in_feed INTEGER NOT NULL DEFAULT 0;"),
    (24, "ALTER TABLE post_views ADD COLUMN at INTEGER NOT NULL DEFAULT 0;"),
];

/// Чистит имена, названия и статусы, сохранённые до появления проверки разметки.
fn scrub_names(db: &Db) -> Result<(), ApiError> {
    use crate::util::{collapse, defang};
    for r in db.all("SELECT id, username, display_name FROM users", vec![])? {
        let old = r.str("display_name");
        let mut new = collapse(&defang(old));
        if new.is_empty() {
            new = r.str("username").to_string();
        }
        if new != old {
            db.run("UPDATE users SET display_name = ? WHERE id = ?", crate::p![new, r.int("id")])?;
        }
    }
    for r in db.all("SELECT id, status FROM users WHERE status IS NOT NULL", vec![])? {
        let old = r.str("status");
        let new = collapse(&defang(old));
        if new != old {
            db.run("UPDATE users SET status = ? WHERE id = ?", crate::p![new, r.int("id")])?;
        }
    }
    for r in db.all("SELECT id, name FROM channels WHERE name IS NOT NULL", vec![])? {
        let old = r.str("name");
        let mut new = collapse(&defang(old));
        if new.is_empty() {
            new = "Без названия".to_string();
        }
        if new != old {
            db.run("UPDATE channels SET name = ? WHERE id = ?", crate::p![new, r.int("id")])?;
        }
    }
    Ok(())
}

/// Открывает базу в папке и доводит схему до последней версии.
pub fn open(dir: &Path) -> Result<Db, ApiError> {
    std::fs::create_dir_all(dir)?;
    let conn = Connection::open(dir.join("vibegram.db"))?;
    conn.execute_batch(
        "PRAGMA busy_timeout = 3000; PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;",
    )?;
    conn.set_prepared_statement_cache_capacity(256);
    let db = Db { conn: Mutex::new(conn) };
    if db.version() == 0 {
        db.tx(|| db.exec(SCHEMA))?;
    }
    for (version, sql) in MIGRATIONS {
        if db.version() == version - 1 {
            db.tx(|| db.exec(&format!("{sql}\nPRAGMA user_version = {version};")))?;
        }
    }
    scrub_names(&db)?;
    Ok(db)
}

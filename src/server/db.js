'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { DatabaseSync } = require('node:sqlite');

// AUTOINCREMENT: id удалённых сообщений и каналов не должны выдаваться повторно.
// *_lower заполняются из JS, потому что lower() в SQLite не знает кириллицу.
const SCHEMA = `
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
`;

function openDb(dataDir) {
  fs.mkdirSync(dataDir, { recursive: true });
  const raw = new DatabaseSync(path.join(dataDir, 'vibegram.db'));
  const statements = new Map();

  const prepare = (sql) => {
    let statement = statements.get(sql);
    if (!statement) {
      statement = raw.prepare(sql);
      statements.set(sql, statement);
    }
    return statement;
  };

  const db = {
    get: (sql, ...params) => prepare(sql).get(...params),
    all: (sql, ...params) => prepare(sql).all(...params),
    run: (sql, ...params) => prepare(sql).run(...params),
    tx(fn) {
      raw.exec('BEGIN IMMEDIATE');
      try {
        const result = fn();
        raw.exec('COMMIT');
        return result;
      } catch (error) {
        raw.exec('ROLLBACK');
        throw error;
      }
    },
    close() {
      statements.clear();
      raw.close();
    },
  };

  try {
    raw.exec('PRAGMA busy_timeout = 3000; PRAGMA journal_mode = WAL;');
    raw.exec('PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;');
    if (db.get('PRAGMA user_version').user_version === 0) {
      db.tx(() => {
        raw.exec(SCHEMA);
        const insert = 'INSERT INTO channels (name, kind, created_at) VALUES (?, ?, ?)';
        db.run(insert, 'общий', 'text', Date.now());
        db.run(insert, 'Голосовая', 'voice', Date.now());
        raw.exec('PRAGMA user_version = 1');
      });
    }
    // Версия 2: модерация публичного сервера.
    if (db.get('PRAGMA user_version').user_version === 1) {
      db.tx(() => {
        raw.exec(`
          ALTER TABLE users ADD COLUMN banned INTEGER NOT NULL DEFAULT 0;
          ALTER TABLE users ADD COLUMN reg_ip TEXT;
          CREATE TABLE banned_ips (ip TEXT PRIMARY KEY, user_id INTEGER NOT NULL);
          PRAGMA user_version = 2;
        `);
      });
    }
  } catch (error) {
    raw.close();
    throw error;
  }
  return db;
}

module.exports = { openDb };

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
    // Версия 3: серверы. Прежние каналы остаются общими для всех (server_id = NULL).
    if (db.get('PRAGMA user_version').user_version === 2) {
      db.tx(() => {
        raw.exec(`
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
          PRAGMA user_version = 3;
        `);
      });
    }
    // Версия 4: вместо общих чатов и серверов — группы и каналы (type). Прежние общие чаты остаются в базе,
    // но без type их никто не видит; текстовые каналы серверов становятся группами с теми же участниками.
    if (db.get('PRAGMA user_version').user_version === 3) {
      db.tx(() => {
        raw.exec(`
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
          PRAGMA user_version = 4;
        `);
      });
    }
    // Версия 5: вход по почте. У аккаунтов прошлых версий email пуст, пока владелец его не привяжет.
    if (db.get('PRAGMA user_version').user_version === 4) {
      db.tx(() => {
        raw.exec(`
          ALTER TABLE users ADD COLUMN email TEXT;
          CREATE UNIQUE INDEX users_email ON users (email) WHERE email IS NOT NULL;
          PRAGMA user_version = 5;
        `);
      });
    }
    // Версия 6: команда сервера — администраторы, жалобы, поддержка.
    if (db.get('PRAGMA user_version').user_version === 5) {
      db.tx(() => {
        raw.exec(`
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
          PRAGMA user_version = 6;
        `);
      });
    }
    // Версия 7: закреп, пересылка, настройки чатов, статус и «был в сети».
    if (db.get('PRAGMA user_version').user_version === 6) {
      db.tx(() => {
        raw.exec(`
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
          PRAGMA user_version = 7;
        `);
      });
    }
    // Версия 8: медиа, опросы, отложенные и исчезающие сообщения, закрытые группы и их администраторы.
    if (db.get('PRAGMA user_version').user_version === 7) {
      db.tx(() => {
        raw.exec(`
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
          PRAGMA user_version = 8;
        `);
      });
    }
    if (db.get('PRAGMA user_version').user_version === 8) {
      db.tx(() => {
        raw.exec(`
          CREATE TABLE blocks (
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            blocked_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            PRIMARY KEY (user_id, blocked_id)
          );
          -- «удалить чат у себя»: чат скрыт до нового сообщения, старая переписка не возвращается
          ALTER TABLE chat_prefs ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;
          ALTER TABLE chat_prefs ADD COLUMN cleared_id INTEGER NOT NULL DEFAULT 0;
          PRAGMA user_version = 9;
        `);
      });
    }
    if (db.get('PRAGMA user_version').user_version === 9) {
      db.tx(() => {
        raw.exec(`
          CREATE TABLE settings (name TEXT PRIMARY KEY, value TEXT NOT NULL);
          ALTER TABLE reports ADD COLUMN note TEXT NOT NULL DEFAULT '';
          PRAGMA user_version = 10;
        `);
      });
    }
    // Версия 11: проверка всех сообщений нейронкой, вечный бан и боты.
    if (db.get('PRAGMA user_version').user_version === 10) {
      db.tx(() => {
        raw.exec(`
          ALTER TABLE users ADD COLUMN banned_forever INTEGER NOT NULL DEFAULT 0;
          ALTER TABLE users ADD COLUMN bot_owner INTEGER;
          ALTER TABLE reports ADD COLUMN category TEXT;
          CREATE TABLE screen_queue (message_id INTEGER PRIMARY KEY);
          CREATE TRIGGER IF NOT EXISTS screen_new AFTER INSERT ON messages
            BEGIN INSERT OR IGNORE INTO screen_queue (message_id) VALUES (NEW.id); END;
          CREATE TRIGGER IF NOT EXISTS screen_edit AFTER UPDATE OF text ON messages
            BEGIN INSERT OR IGNORE INTO screen_queue (message_id) VALUES (NEW.id); END;
          PRAGMA user_version = 11;
        `);
      });
    }
    // Версия 12: сквозное шифрование личных чатов.
    if (db.get('PRAGMA user_version').user_version === 11) {
      db.tx(() => {
        raw.exec(`
          ALTER TABLE users ADD COLUMN e2e_key TEXT;
          ALTER TABLE reports ADD COLUMN unverified INTEGER NOT NULL DEFAULT 0;
          PRAGMA user_version = 12;
        `);
      });
    }
    // Версия 13: ключ шифрования человека на сервере (зашифрован ключом сервера, см. escrow.js).
    if (db.get('PRAGMA user_version').user_version === 12) {
      db.tx(() => {
        raw.exec(`
          CREATE TABLE IF NOT EXISTS e2e_escrow (user_id INTEGER PRIMARY KEY, blob BLOB NOT NULL, created_at INTEGER NOT NULL);
          PRAGMA user_version = 13;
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

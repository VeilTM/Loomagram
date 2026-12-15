'use strict';
/* Ключ шифрования человека хранится на сервере, чтобы вход с нового устройства не требовал кода.
   В базе он лежит зашифрованным ключом сервера (escrow.key рядом с базой): копия одной только базы
   ничего не открывает. Отдаётся ключ только самому владельцу аккаунта; в панели и в API
   администратора такого действия нет. */
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');

function createEscrow({ db, dataDir }) {
  const file = path.join(dataDir, 'escrow.key');
  let master = null;

  function masterKey() {
    if (master) return master;
    try {
      master = Buffer.from(fs.readFileSync(file, 'utf8').trim(), 'hex');
    } catch (error) {
      if (error.code !== 'ENOENT') throw error;
      master = crypto.randomBytes(32);
      fs.mkdirSync(dataDir, { recursive: true });
      fs.writeFileSync(file, master.toString('hex'), { mode: 0o600, flag: 'wx' });
    }
    if (master.length !== 32) throw new Error('escrow.key повреждён: нужен ключ в 64 шестнадцатеричных знака');
    return master;
  }

  const seal = (userId, secret) => {
    const iv = crypto.randomBytes(12);
    const cipher = crypto.createCipheriv('aes-256-gcm', masterKey(), iv);
    cipher.setAAD(Buffer.from(`escrow:${userId}`));
    const body = Buffer.concat([cipher.update(secret, 'utf8'), cipher.final()]);
    return Buffer.concat([iv, cipher.getAuthTag(), body]);
  };

  const open = (userId, blob) => {
    const decipher = crypto.createDecipheriv('aes-256-gcm', masterKey(), blob.subarray(0, 12));
    decipher.setAAD(Buffer.from(`escrow:${userId}`));
    decipher.setAuthTag(blob.subarray(12, 28));
    return Buffer.concat([decipher.update(blob.subarray(28)), decipher.final()]).toString('utf8');
  };

  return {
    /** Сохранённый секрет или null. */
    get(userId) {
      const row = db.get('SELECT blob FROM e2e_escrow WHERE user_id = ?', userId);
      return row ? open(userId, row.blob) : null;
    },
    /** replace=false: уже сохранённый не перезаписывается. -> true, если записано. */
    put(userId, secret, replace) {
      if (!replace && db.get('SELECT 1 AS x FROM e2e_escrow WHERE user_id = ?', userId)) return false;
      db.run(`INSERT INTO e2e_escrow (user_id, blob, created_at) VALUES (?, ?, ?)
              ON CONFLICT (user_id) DO UPDATE SET blob = excluded.blob, created_at = excluded.created_at`,
      userId, seal(userId, secret), Date.now());
      return true;
    },
  };
}

module.exports = { createEscrow };

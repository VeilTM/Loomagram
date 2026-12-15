'use strict';
// Ключ шифрования на сервере: в базе он зашифрован ключом сервера, чужому и без ключа не отдаётся.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { openDb } = require('../src/server/db');
const { createEscrow } = require('../src/server/escrow');

test('секрет лежит в базе зашифрованным и читается только своим ключом сервера', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'vg-escrow-'));
  const db = openDb(dir);
  try {
    const escrow = createEscrow({ db, dataDir: dir });
    const secret = '0123456789ABCDEFGHJKMNPQRSTV';
    assert.equal(escrow.get(1), null);
    assert.equal(escrow.put(1, secret, false), true);
    assert.equal(escrow.put(1, '1'.repeat(28), false), false, 'без replace прежний ключ не затирается');
    assert.equal(escrow.get(1), secret);
    assert.ok(!Buffer.from(db.get('SELECT blob FROM e2e_escrow WHERE user_id = 1').blob).includes(secret), 'в базе не открытый текст');
    assert.equal(escrow.put(1, '2'.repeat(28), true), true);
    assert.equal(escrow.get(1), '2'.repeat(28));
    // секрет одного пользователя не открывается как секрет другого
    db.run('INSERT INTO e2e_escrow (user_id, blob, created_at) SELECT 2, blob, created_at FROM e2e_escrow WHERE user_id = 1');
    assert.throws(() => escrow.get(2));
    // база без escrow.key бесполезна
    fs.rmSync(path.join(dir, 'escrow.key'));
    assert.throws(() => createEscrow({ db, dataDir: dir }).get(1));
  } finally {
    db.close();
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

'use strict';
// Поиск сервера в Android-версии обязан понимать ровно то, что публикует сервер.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const nostr = require('nostr-tools/pure');
const { loadIdentity, parseInvite, signHello } = require('../src/main/invite');
const { buildRecord } = require('../src/main/rendezvous');
const phone = require('../mobile/web/resolve')(nostr);

test('телефон читает приглашение, запись с адресами и подпись сервера так же, как программа', async () => {
  const identity = loadIdentity(fs.mkdtempSync(path.join(os.tmpdir(), 'vg-phone-')));
  const desktop = parseInvite(identity.invite);
  const mine = await phone.parseInvite(identity.invite);
  for (const key of ['publicKey', 'accessToken', 'dTag', 'ntfyTopic']) assert.equal(mine[key], desktop[key], key);

  const addresses = [{ url: 'http://192.168.1.5:47600', via: 'lan' }];
  const record = await phone.openRecord(mine, buildRecord(identity, addresses));
  assert.deepEqual(record.addresses, addresses);
  const forged = { ...buildRecord(identity, addresses), content: 'AAAA' };
  assert.equal(await phone.openRecord(mine, forged), null);

  const nonce = 'ab'.repeat(32);
  assert.equal(phone.verifyHello(mine.publicKey, nonce, signHello(identity.secretKey, nonce)), true);
  assert.equal(phone.verifyHello(mine.publicKey, 'cd'.repeat(32), signHello(identity.secretKey, nonce)), false);
  await assert.rejects(phone.parseInvite('vg1.abc.def'), /приглашения/);
});

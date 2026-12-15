'use strict';
// Переменные для сервера за своим туннелем: адрес публикуется клиентам, а свой quick tunnel можно отключить.
// Новые переменные VIBEGRAM_PUBLIC_URL и VIBEGRAM_TUNNEL из host.js; существующих тестов для них нет.
// Пользователь просил: постоянный адрес в настройках сервера, отключаемый временный туннель.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { applyOverrides, readSavedSettings, saveSettings } = require('../src/main/host');

test('без переменных настройки сервера не меняются', () => {
  const identity = applyOverrides({ customUrl: '', tunnel: true }, {});
  assert.deepEqual(identity, { customUrl: '', tunnel: true });
});

test('постоянный адрес и выключенный туннель берутся из окружения', () => {
  const identity = applyOverrides({ customUrl: '', tunnel: true },
    { VIBEGRAM_PUBLIC_URL: 'https://api.example.com/', VIBEGRAM_TUNNEL: 'off' });
  assert.equal(identity.customUrl, 'https://api.example.com');
  assert.equal(identity.tunnel, false);
});

test('адрес без https или с путём отклоняется', () => {
  for (const bad of ['http://api.example.com', 'api.example.com', 'https://api.example.com/ws']) {
    assert.throws(() => applyOverrides({}, { VIBEGRAM_PUBLIC_URL: bad }), /VIBEGRAM_PUBLIC_URL/, bad);
  }
});

test('адрес, сохранённый из окна сервера, читается обратно и отклоняется, если неверный', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'vg-address-'));
  assert.deepEqual(readSavedSettings(dir), {});
  saveSettings(dir, { publicUrl: 'https://api.example.com/', tunnelOff: true });
  assert.deepEqual(readSavedSettings(dir), { VIBEGRAM_PUBLIC_URL: 'https://api.example.com', VIBEGRAM_TUNNEL: 'off' });
  assert.throws(() => saveSettings(dir, { publicUrl: 'http://api.example.com' }), /VIBEGRAM_PUBLIC_URL/);
  // пустой адрес — просто без постоянного адреса
  saveSettings(dir, { publicUrl: '', tunnelOff: false });
  assert.deepEqual(readSavedSettings(dir), { VIBEGRAM_PUBLIC_URL: '', VIBEGRAM_TUNNEL: '' });
});
test('вшитый адрес сервера: поиск по записям не запускается, недоступный адрес даёт понятную ошибку', async () => {
  const { resolveInvite } = require('../src/main/resolve');
  const { loadIdentity } = require('../src/main/invite');
  const identity = loadIdentity(fs.mkdtempSync(path.join(os.tmpdir(), 'vg-direct-')));
  let searched = false;
  const rendezvous = { relays: [], ntfy: null, timeoutMs: 50 };
  await assert.rejects(
    resolveInvite(identity.invite, { directUrl: 'http://127.0.0.1:9', rendezvous: new Proxy(rendezvous, { get: (t, k) => { searched = true; return t[k]; } }) }),
    /не отвечает/,
  );
  assert.equal(searched, false);
});
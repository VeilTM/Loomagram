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
  assert.deepEqual(readSavedSettings(dir), { VIBEGRAM_PUBLIC_URL: 'https://api.example.com', VIBEGRAM_TUNNEL: 'off', VIBEGRAM_PORT: '' });
  assert.throws(() => saveSettings(dir, { publicUrl: 'http://api.example.com' }), /VIBEGRAM_PUBLIC_URL/);
  // пустой адрес — просто без постоянного адреса
  saveSettings(dir, { publicUrl: '', tunnelOff: false });
  assert.deepEqual(readSavedSettings(dir), { VIBEGRAM_PUBLIC_URL: '', VIBEGRAM_TUNNEL: '', VIBEGRAM_PORT: '' });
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
test('порт сервера сохраняется из окна и проверяется', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'vg-port-'));
  saveSettings(dir, { publicUrl: 'https://loomagram.site', tunnelOff: true, port: '443' });
  assert.equal(readSavedSettings(dir).VIBEGRAM_PORT, '443');
  assert.equal(applyOverrides({}, readSavedSettings(dir)).port, 443);
  for (const bad of ['0', '70000', 'abc']) assert.throws(() => saveSettings(dir, { port: bad }), /Порт/, bad);
});

test('сервер отвечает 200 на / и /health; клиент с другим ключом говорит про чужой ключ, а не «не отвечает»', async () => {
  const { startServer } = require('../src/server');
  const { loadIdentity, signHello } = require('../src/main/invite');
  const { resolveInvite } = require('../src/main/resolve');
  const real = loadIdentity(fs.mkdtempSync(path.join(os.tmpdir(), 'vg-real-')));
  const other = loadIdentity(fs.mkdtempSync(path.join(os.tmpdir(), 'vg-other-')));
  const server = await startServer({
    dataDir: fs.mkdtempSync(path.join(os.tmpdir(), 'vg-srv-')), port: 0, host: '127.0.0.1',
    accessToken: real.accessToken, signChallenge: (nonce) => signHello(real.secretKey, nonce),
  });
  try {
    const url = `http://127.0.0.1:${server.port}`;
    for (const p of ['/', '/health']) {
      const response = await fetch(url + p);
      assert.equal(response.status, 200, p);
      assert.deepEqual(await response.json(), { status: 'ok' });
    }
    const ok = await resolveInvite(real.invite, { directUrl: url });
    assert.equal(ok.url, url);
    await assert.rejects(resolveInvite(other.invite, { directUrl: url }), /другим ключом/);
  } finally {
    await server.close();
  }
});

test('недоступный сохранённый порт не мешает запуску: сервер встаёт на обычный и предупреждает', async () => {
  const net = require('node:net');
  const { createHost } = require('../src/main/host');
  const busy = net.createServer().listen(0, '127.0.0.1');
  await new Promise((r) => busy.once('listening', r));
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'vg-busy-'));
  saveSettings(dir, { port: String(busy.address().port) });
  const started = [];
  const host = createHost({
    dataDir: dir, rendezvous: { relays: [], ntfy: null, timeoutMs: 50 },
    startServer: async ({ port }) => {
      if (port === busy.address().port) throw Object.assign(new Error('busy'), { code: 'EADDRINUSE' });
      started.push(port);
      return { port: port || 50000, close: async () => {} };
    },
  });
  try {
    await host.start();
    assert.equal(host.status().running, true);
    assert.match(host.status().portWarning, /занят/);
    assert.deepEqual(started, [47600]);
  } finally {
    await host.stop();
    busy.close();
  }
});

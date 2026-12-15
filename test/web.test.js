'use strict';
// Веб-версия и сайт, которые раздаёт сервер: программа на web.*, сайт со скачиванием на основном адресе,
// проверка для туннеля, никаких файлов за пределами своих папок.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const http = require('node:http');
const os = require('node:os');
const path = require('node:path');
const { startServer } = require('../src/server');

function get(port, pathname, headers = {}) {
  return new Promise((resolve, reject) => {
    http.get({ host: '127.0.0.1', port, path: pathname, headers }, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => resolve({ status: res.statusCode, type: res.headers['content-type'], body: Buffer.concat(chunks).toString('utf8') }));
    }).on('error', reject);
  });
}

test('программа на web.*, сайт со скачиванием на основном адресе, {"status":"ok"} для проверок', async () => {
  const server = await startServer({
    dataDir: fs.mkdtempSync(path.join(os.tmpdir(), 'vg-web-')), port: 0, host: '127.0.0.1',
    accessToken: 'token-123', signChallenge: () => '00',
  });
  const { port } = server;
  const html = { Accept: 'text/html,application/xhtml+xml' };
  try {
    const app = await get(port, '/', { ...html, Host: 'web.loomagram.site' });
    assert.equal(app.status, 200);
    for (const part of ['phone/web-bridge.js', 'phone/ios.js', 'phone/phone.js', 'manifest.webmanifest', 'css/mono.css']) {
      assert.ok(app.body.includes(part), part);
    }
    const site = await get(port, '/', { ...html, Host: 'loomagram.site' });
    assert.equal(site.status, 200);
    assert.ok(site.body.includes('Loomagram-Setup.exe') && site.body.includes('https://web.loomagram.site/'), 'ссылки на скачивание и веб-версию');
    assert.ok(!site.body.includes('web-bridge.js'), 'на основном адресе нет программы');
    assert.deepEqual(JSON.parse((await get(port, '/', { Host: 'loomagram.site' })).body), { status: 'ok' });
    assert.deepEqual(JSON.parse((await get(port, '/health', { ...html, Host: 'web.loomagram.site' })).body), { status: 'ok' });
    assert.deepEqual(JSON.parse((await get(port, '/web.json')).body), { accessToken: 'token-123' });
    for (const asset of ['/js/app.js', '/css/mono.css', '/phone/web-bridge.js', '/manifest.webmanifest', '/site/site.css', '/site/desktop.webp']) {
      assert.equal((await get(port, asset)).status, 200, asset);
    }
    assert.equal((await get(port, '/site/desktop.webp')).type, 'image/webp');
    for (const outside of ['/phone/../server/index.js', '/site/../../server/db.js', '/phone/%2e%2e/server/index.js', '/site/%2e%2e/%2e%2e/main/main.js']) {
      assert.notEqual((await get(port, outside)).status, 200, outside);
    }
  } finally {
    await server.close();
  }
});

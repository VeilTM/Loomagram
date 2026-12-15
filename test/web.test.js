'use strict';
// Веб-версия, которую раздаёт сервер: страница для браузера, проверка для туннеля, никаких файлов за пределами папок.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { startServer } = require('../src/server');

test('сервер раздаёт веб-версию браузеру, а проверкам отвечает {"status":"ok"}', async () => {
  const server = await startServer({
    dataDir: fs.mkdtempSync(path.join(os.tmpdir(), 'vg-web-')), port: 0, host: '127.0.0.1',
    accessToken: 'token-123', signChallenge: () => '00',
  });
  const url = `http://127.0.0.1:${server.port}`;
  try {
    const page = await fetch(url + '/', { headers: { Accept: 'text/html,application/xhtml+xml' } });
    assert.equal(page.status, 200);
    const html = await page.text();
    for (const part of ['phone/web-bridge.js', 'phone/ios.js', 'phone/phone.js', 'manifest.webmanifest', 'css/mono.css']) {
      assert.ok(html.includes(part), part);
    }
    assert.deepEqual(await (await fetch(url + '/')).json(), { status: 'ok' });
    assert.deepEqual(await (await fetch(url + '/health', { headers: { Accept: 'text/html' } })).json(), { status: 'ok' });
    assert.deepEqual(await (await fetch(url + '/web.json')).json(), { accessToken: 'token-123' });
    for (const asset of ['/js/app.js', '/css/mono.css', '/phone/web-bridge.js', '/manifest.webmanifest']) {
      assert.equal((await fetch(url + asset)).status, 200, asset);
    }
    for (const outside of ['/phone/../server/index.js', '/js/../../server/db.js', '/phone/%2e%2e/server/index.js']) {
      const response = await fetch(url + outside);
      assert.notEqual(response.status, 200, outside);
    }
  } finally {
    await server.close();
  }
});

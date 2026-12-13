'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { extract, isPublic, parse, fetchPreview, guardedLookup } = require('../src/main/preview');

test('предпросмотр не ходит в домашнюю сеть и на этот компьютер', async () => {
  for (const address of ['127.0.0.1', '10.0.0.5', '192.168.1.1', '172.20.0.1', '169.254.169.254', '26.1.2.3', '100.100.1.1', '0.0.0.0',
    '::1', 'fe80::1', 'fd00::1', '::ffff:127.0.0.1', '64:ff9b::7f00:1', 'не адрес']) assert.equal(isPublic(address), false, address);
  for (const address of ['8.8.8.8', '93.184.216.34', '2606:4700:4700::1111']) assert.equal(isPublic(address), true, address);
  for (const url of ['http://127.0.0.1/', 'http://[::1]/', 'file:///c:/x', 'http://example.com:8080/', 'http://user:pw@example.com/', 'http://2130706433/']) {
    assert.equal(parse(url), null, url);
  }
  assert.equal(await fetchPreview('http://localhost/'), null);
  await assert.rejects(new Promise((resolve, reject) => guardedLookup('localhost', {}, (e) => (e ? reject(e) : resolve()))));
});

test('заголовок и описание из страницы, без разметки', () => {
  const html = '<title>Запасной</title><meta content="Про &laquo;кота&raquo; &amp; пса" property="og:title"><meta name="description" content=\'Описание\n  тут\'>';
  assert.deepEqual(extract(html), { title: 'Про «кота» & пса', description: 'Описание тут' });
  assert.deepEqual(extract('<title> Только заголовок </title>'), { title: 'Только заголовок', description: '' });
  assert.equal(extract('<p>ничего</p>'), null);
});

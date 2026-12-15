'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { createMailer } = require('../src/main/mailer');

function setup(t, { reject, fetch } = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'vibegram-mail-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const file = path.join(dir, 'mail.json');
  const log = { options: [], sent: [] };
  const createTransport = (options) => {
    log.options.push(options);
    return {
      verify: async () => { if (reject) throw Object.assign(new Error('535 bad'), { code: reject }); },
      sendMail: async (letter) => { log.sent.push(letter); },
      close() {},
    };
  };
  const mailer = createMailer({
    file, createTransport, fetch,
    encrypt: (text) => Buffer.from([...Buffer.from(text)].reverse()),
    decrypt: (data) => Buffer.from([...data].reverse()).toString(),
  });
  return { mailer, file, log };
}

test('без настроек почты нет, и пароль наружу не отдаётся', async (t) => {
  const { mailer } = setup(t);
  assert.deepEqual(mailer.status(), { user: '', configured: false });
  await assert.rejects(mailer.send('a@b.ru', '123456'), /не настроена/);
});

test('пароль приложения проверяется, шифруется и переживает перезапуск', async (t) => {
  const { mailer, file, log } = setup(t);
  const status = await mailer.save({ user: ' Host@Gmail.com ', pass: 'abcd efgh ijkl mnop' });
  assert.deepEqual(status, { user: 'host@gmail.com', configured: true });
  assert.equal(log.options[0].host, 'smtp.gmail.com');
  assert.equal(log.options[0].secure, true);
  assert.deepEqual(log.options[0].auth, { user: 'host@gmail.com', pass: 'abcdefghijklmnop' });
  assert.ok(!fs.readFileSync(file, 'utf8').includes('abcdefgh'), 'пароль в файле открытым текстом не лежит');

  await mailer.send('friend@mail.ru', '042137');
  const [letter] = log.sent;
  assert.equal(letter.to, 'friend@mail.ru');
  assert.equal(letter.from, 'Loomagram <host@gmail.com>');
  assert.match(letter.subject, /042137/);
  assert.match(letter.text, /042137/);
  assert.deepEqual(mailer.status(), { user: 'host@gmail.com', configured: true });
});

test('неверный пароль не сохраняется', async (t) => {
  const { mailer } = setup(t, { reject: 'EAUTH' });
  await assert.rejects(mailer.save({ user: 'host@gmail.com', pass: 'obychnyi-parol' }), /пароль приложения/);
  assert.equal(mailer.status().configured, false);
  await assert.rejects(setup(t).mailer.save({ user: 'не почта', pass: 'x' }), /адрес/);
  await assert.rejects(setup(t).mailer.save({ user: 'a@gmail.com', pass: '  ' }), /пароль/);
});

const LINK = 'https://script.google.com/macros/s/AKfycbx_test-123/exec';

/** Скрипт из программы, запущенный как у Google: fetch ведёт прямо в его doPost. */
function google() {
  const vm = require('node:vm');
  const { SCRIPT } = require('../src/main/mailer');
  const sent = [];
  const sandbox = {
    MailApp: { sendEmail: (...letter) => sent.push(letter) },
    ContentService: { createTextOutput: (text) => ({ text }) },
  };
  vm.runInNewContext(SCRIPT, sandbox);
  const post = (data) => sandbox.doPost({ postData: { contents: JSON.stringify(data) } }).text;
  const fetch = async (url, { body }) => {
    assert.equal(url, LINK);
    return { ok: true, text: async () => post(JSON.parse(body)) };
  };
  return { sent, post, fetch };
}

test('письмо уходит через скрипт Google, ссылка на диске зашифрована', async (t) => {
  const script = google();
  const { mailer, file, log } = setup(t, { fetch: script.fetch });
  assert.deepEqual(await mailer.save({ script: `  ${LINK}  ` }), { user: '', configured: true, viaScript: true });
  assert.ok(!fs.readFileSync(file, 'utf8').includes('AKfycbx'), 'ссылка открытым текстом не лежит');
  assert.equal(script.sent.length, 0, 'проверка ссылки писем не шлёт');

  await mailer.send('friend@mail.ru', '042137');
  const [[to, subject, text]] = script.sent;
  assert.equal(to, 'friend@mail.ru');
  assert.match(subject, /042137/);
  assert.match(text, /042137/);
  assert.equal(log.options.length, 0, 'SMTP не трогаем');
});

test('скрипт шлёт только коды входа и только на один адрес', () => {
  const script = google();
  for (const data of [{ to: 'a@b.ru,c@d.ru', code: '123456' }, { to: 'a@b.ru', code: 'купи слона' }, { to: 'не почта', code: '123456' }]) {
    assert.notEqual(script.post(data), 'sent', JSON.stringify(data));
  }
  assert.equal(script.sent.length, 0);
});

test('чужая ссылка и закрытый скрипт не сохраняются, сбой отправки виден', async (t) => {
  const page = async () => ({ ok: true, text: async () => '<!doctype html>Sign in' });
  const { mailer } = setup(t, { fetch: page });
  await assert.rejects(mailer.save({ script: 'https://example.com/exec' }), /script\.google\.com/);
  await assert.rejects(mailer.save({ script: LINK }), /Все/);
  assert.equal(mailer.status().configured, false);

  const script = google();
  let broken = false;
  const flaky = setup(t, { fetch: (...args) => (broken ? page() : script.fetch(...args)) });
  await flaky.mailer.save({ script: LINK });
  broken = true;
  await assert.rejects(flaky.mailer.send('a@b.ru', '123456'), /скрипт/i);
});

'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { createMailer } = require('../src/main/mailer');

function setup(t, { reject } = {}) {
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
    file, createTransport,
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
  assert.equal(letter.from, 'Vibegram <host@gmail.com>');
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

'use strict';
// Письма с кодом входа уходят с ящика владельца сервера через Gmail. Пароль приложения вводится
// в программе сервера и лежит в mail.json зашифрованным средствами Windows.
// Если провайдер не пропускает почту, письма шлёт скрипт в Google-аккаунте владельца: до него идут по HTTPS.
const fs = require('node:fs');

const SMTP = { host: 'smtp.gmail.com', port: 465, secure: true };
const EMAIL = /^[^\s@<>()[\]",;:\\]+@[^\s@<>()[\]",;:\\]+\.[^\s@<>()[\]",;:\\.]{2,}$/;

const subject = (code) => `${code} — код входа в Loomagram`;
const body = (code) => `Ваш код для входа в Loomagram: ${code}\n\nОн действует 10 минут. Если вы не входили, просто удалите это письмо.`;

// Вставляется на script.google.com. Умеет только отправить код входа на один адрес:
// даже если ссылка утечёт, чужой текст через неё не разослать.
const SCRIPT = `function doPost(e) {
  var data = JSON.parse(e.postData.contents);
  var ok = /^[^\\s,;@<>]+@[^\\s,;@<>]+$/.test(data.to) && /^[0-9]{6}$/.test(data.code);
  if (!ok) return ContentService.createTextOutput('vibegram');
  MailApp.sendEmail(data.to, data.code + ' — код входа в Loomagram',
    'Ваш код для входа в Loomagram: ' + data.code + '\\n\\nОн действует 10 минут. Если вы не входили, просто удалите это письмо.',
    { name: 'Loomagram' });
  return ContentService.createTextOutput('sent');
}
`;
const SCRIPT_URL = /^https:\/\/script\.google\.com\/(a\/macros\/[\w.-]+|macros)\/s\/[\w-]+\/exec$/;

function createMailer({
  file, encrypt, decrypt,
  createTransport = require('nodemailer').createTransport, fetch = globalThis.fetch,
}) {
  function read() {
    try {
      return JSON.parse(fs.readFileSync(file, 'utf8'));
    } catch {
      return {};
    }
  }

  function status() {
    const { user = '', secret, script } = read();
    if (script) return { user, configured: true, viaScript: true };
    return { user, configured: Boolean(user && secret) };
  }

  const seal = (text) => encrypt(text).toString('base64');
  const open = (text) => decrypt(Buffer.from(text, 'base64'));

  /** POST на скрипт; он отвечает одним словом. Всё остальное — страница входа или ошибка Google. */
  async function callScript(url, data) {
    let answer;
    try {
      const response = await fetch(url, { method: 'POST', body: JSON.stringify(data), signal: AbortSignal.timeout(20_000) });
      answer = response.ok ? await response.text() : '';
    } catch (error) {
      throw new Error(`Не получилось связаться со скриптом Google: ${error.cause?.code || error.message}`);
    }
    return answer.trim();
  }

  async function saveScript(url) {
    if (!SCRIPT_URL.test(url)) throw new Error('Нужна ссылка вида https://script.google.com/macros/s/…/exec');
    if (await callScript(url, {}) !== 'vibegram') {
      throw new Error('Скрипт не отвечает. Проверьте, что вставлен код из программы и доступ в развёртывании — «Все»');
    }
    fs.writeFileSync(file, JSON.stringify({ script: seal(url) }, null, 2));
    return status();
  }

  const transport = (user, pass) => createTransport({
    ...SMTP, auth: { user, pass }, connectionTimeout: 15000, greetingTimeout: 15000, socketTimeout: 20000,
  });

  /** Сохраняет только то, с чем Gmail действительно пустил. */
  async function save({ user, pass, script } = {}) {
    if (String(script || '').trim()) return saveScript(String(script).trim());
    const address = String(user || '').trim().toLowerCase();
    // Google показывает пароль приложения группами по четыре буквы.
    const password = String(pass || '').replace(/\s+/g, '');
    if (!EMAIL.test(address)) throw new Error('Проверьте адрес почты');
    if (!password) throw new Error('Введите пароль приложения');
    const connection = transport(address, password);
    try {
      await connection.verify();
    } catch (error) {
      throw new Error(error.code === 'EAUTH'
        ? 'Gmail не принял пароль. Нужен пароль приложения, а не обычный пароль от почты'
        : `Не получилось связаться с Gmail: ${error.message}. Если провайдер не пропускает почту, используйте скрипт Google`);
    } finally {
      connection.close();
    }
    fs.writeFileSync(file, JSON.stringify({ user: address, secret: seal(password) }, null, 2));
    return status();
  }

  async function send(email, code) {
    const { user, secret, script } = read();
    if (script) {
      if (await callScript(open(script), { to: email, code }) !== 'sent') throw new Error('Скрипт Google не отправил письмо');
      return;
    }
    if (!user || !secret) throw new Error('почта не настроена');
    const connection = transport(user, open(secret));
    try {
      await connection.sendMail({
        from: `Loomagram <${user}>`,
        to: email,
        subject: subject(code),
        text: body(code),
      });
    } finally {
      connection.close();
    }
  }

  return { status, save, send };
}

module.exports = { createMailer, SCRIPT };

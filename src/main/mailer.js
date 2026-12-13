'use strict';
// Письма с кодом входа уходят с ящика владельца сервера через Gmail. Пароль приложения вводится
// в программе сервера и лежит в mail.json зашифрованным средствами Windows.
const fs = require('node:fs');

const SMTP = { host: 'smtp.gmail.com', port: 465, secure: true };
const EMAIL = /^[^\s@<>()[\]",;:\\]+@[^\s@<>()[\]",;:\\]+\.[^\s@<>()[\]",;:\\.]{2,}$/;

function createMailer({ file, encrypt, decrypt, createTransport = require('nodemailer').createTransport }) {
  function read() {
    try {
      return JSON.parse(fs.readFileSync(file, 'utf8'));
    } catch {
      return {};
    }
  }

  function status() {
    const { user = '', secret } = read();
    return { user, configured: Boolean(user && secret) };
  }

  const transport = (user, pass) => createTransport({
    ...SMTP, auth: { user, pass }, connectionTimeout: 15000, greetingTimeout: 15000, socketTimeout: 20000,
  });

  /** Сохраняет только то, с чем Gmail действительно пустил. */
  async function save({ user, pass } = {}) {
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
        : `Не получилось связаться с Gmail: ${error.message}`);
    } finally {
      connection.close();
    }
    fs.writeFileSync(file, JSON.stringify({ user: address, secret: encrypt(password).toString('base64') }, null, 2));
    return status();
  }

  async function send(email, code) {
    const { user, secret } = read();
    if (!user || !secret) throw new Error('почта не настроена');
    const connection = transport(user, decrypt(Buffer.from(secret, 'base64')));
    try {
      await connection.sendMail({
        from: `Vibegram <${user}>`,
        to: email,
        subject: `${code} — код входа в Vibegram`,
        text: `Ваш код для входа в Vibegram: ${code}\n\nОн действует 10 минут. Если вы не входили, просто удалите это письмо.`,
      });
    } finally {
      connection.close();
    }
  }

  return { status, save, send };
}

module.exports = { createMailer };

'use strict';

const crypto = require('node:crypto');
const { promisify } = require('node:util');
const { ApiError, check, safeEqual, sha256, randomHex, RateLimiter } = require('./util');

const scrypt = promisify(crypto.scrypt);
const USERNAME = /^[a-zA-Zа-яА-ЯёЁ0-9_.-]{3,24}$/;
const COLORS = ['#e17076', '#7bc862', '#e5ca77', '#65aadd', '#a695e7', '#ee7aae', '#6ec9cb', '#faa774'];
const MAX_SESSIONS = 50;
const WINDOW = 10 * 60 * 1000;

const hashPassword = (password, salt) => scrypt(password, salt, 64);
const tokenHash = (token) => sha256(token).toString('hex');

function createAuth({ db, model, hub, accessToken }) {
  const attempts = new RateLimiter(40, WINDOW);
  const failures = new RateLimiter(10, WINDOW);
  const signups = new RateLimiter(3, 24 * 60 * 60 * 1000);
  const dummySalt = crypto.randomBytes(16);
  const BANNED = 'Вы заблокированы на этом сервере';

  /** Общий вход для register/login: лимиты и код приглашения до любой дорогой работы. */
  function guard(body, ip) {
    const tooMany = 'Слишком много попыток. Подождите несколько минут';
    check(!failures.blocked(ip), tooMany, 429);
    check(attempts.hit(ip), tooMany, 429);
    if (typeof body.accessToken !== 'string' || !safeEqual(body.accessToken, accessToken)) {
      failures.hit(ip);
      throw new ApiError(403, 'Неверный код доступа. Запросите новое приглашение');
    }
  }

  function createSession(userId) {
    const token = randomHex(32);
    db.run('INSERT INTO sessions (token_hash, user_id, created_at) VALUES (?, ?, ?)',
      tokenHash(token), userId, Date.now());
    db.run(
      `DELETE FROM sessions WHERE user_id = ? AND rowid NOT IN
         (SELECT rowid FROM sessions WHERE user_id = ? ORDER BY created_at DESC, rowid DESC LIMIT ?)`,
      userId, userId, MAX_SESSIONS,
    );
    return token;
  }

  async function register(body, ip, local) {
    guard(body, ip);
    if (!local) check(!db.get('SELECT 1 AS x FROM banned_ips WHERE ip = ?', ip), BANNED, 403);
    const username = typeof body.username === 'string' ? body.username.normalize('NFC') : '';
    const { password } = body;
    check(USERNAME.test(username), 'Имя пользователя: 3–24 символа, буквы, цифры и _ . -');
    check(typeof password === 'string' && password.length >= 6 && password.length <= 128,
      'Пароль должен быть от 6 до 128 символов');

    const lower = username.toLowerCase();
    const taken = () => db.get('SELECT 1 AS x FROM users WHERE username_lower = ?', lower) !== undefined;
    check(!taken(), 'Это имя уже занято', 409);

    // Считаем только дошедшие до создания аккаунты: опечатка в имени лимит не тратит.
    if (!local) check(signups.hit(ip), 'С вашего адреса уже создано слишком много аккаунтов. Попробуйте завтра', 429);

    const salt = crypto.randomBytes(16);
    const hash = await hashPassword(password, salt);
    // Повторная проверка: пока считался хеш, имя могли занять.
    check(!taken(), 'Это имя уже занято', 409);

    const color = COLORS[crypto.randomInt(COLORS.length)];
    const { lastInsertRowid } = db.run(
      // Владельцем может стать только тот, кто регистрируется на самом ПК сервера.
      `INSERT INTO users (username, username_lower, display_name, pass_salt, pass_hash, color, is_owner, reg_ip, created_at)
       VALUES (?, ?, ?, ?, ?, ?, (? AND NOT EXISTS (SELECT 1 FROM users WHERE is_owner = 1)), ?, ?)`,
      username, lower, username, salt, hash, color, local ? 1 : 0, local ? null : ip, Date.now(),
    );
    const user = model.publicUser(model.userRow(Number(lastInsertRowid)));
    hub.broadcast({ t: 'user', user });
    return { token: createSession(user.id), user };
  }

  async function login(body, ip) {
    guard(body, ip);
    const { username, password } = body;
    check(typeof username === 'string' && username.length <= 64 &&
      typeof password === 'string' && password.length <= 128, 'Введите имя пользователя и пароль');

    const row = db.get('SELECT * FROM users WHERE username_lower = ?', username.normalize('NFC').toLowerCase());
    // Для несуществующего пользователя тоже считаем scrypt, чтобы время ответа не выдавало имена.
    const hash = await hashPassword(password, row ? row.pass_salt : dummySalt);
    if (!row || !crypto.timingSafeEqual(hash, row.pass_hash)) {
      failures.hit(ip);
      throw new ApiError(401, 'Неверное имя пользователя или пароль');
    }
    check(!row.banned, BANNED, 403);
    return { token: createSession(row.id), user: model.publicUser(row) };
  }

  /** Строка пользователя по токену сессии или undefined. */
  function sessionUser(token) {
    if (typeof token !== 'string' || !/^[0-9a-f]{64}$/.test(token)) return undefined;
    return db.get(
      'SELECT u.* FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.token_hash = ?',
      tokenHash(token),
    );
  }

  return { register, login, sessionUser };
}

module.exports = { createAuth };

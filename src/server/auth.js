'use strict';
// Вход только по почте: сервер шлёт код, по коду пускает. Паролей у новых аккаунтов нет;
// прежний пароль нужен один раз — чтобы привязать к почте аккаунт прошлой версии.

const crypto = require('node:crypto');
const { promisify } = require('node:util');
const { ApiError, check, safeEqual, sha256, randomHex, cleanName, checkUsername, RateLimiter } = require('./util');

const scrypt = promisify(crypto.scrypt);
// Без пробелов, запятых и скобок: письмо должно уйти ровно на один адрес.
const EMAIL = /^[^\s@<>()[\]",;:\\]+@[^\s@<>()[\]",;:\\]+\.[^\s@<>()[\]",;:\\.]{2,}$/;
const COLORS = ['#e17076', '#7bc862', '#e5ca77', '#65aadd', '#a695e7', '#ee7aae', '#6ec9cb', '#faa774'];
const MAX_SESSIONS = 50;
const WINDOW = 10 * 60 * 1000;
const HOUR = 60 * 60 * 1000;
const DAY = 24 * HOUR;
const CODE_TTL = 10 * 60 * 1000;
const RESEND_AFTER = 60 * 1000;
const CODE_TRIES = 5;

const hashPassword = (password, salt) => scrypt(password, salt, 64);
const tokenHash = (token) => sha256(token).toString('hex');

function normalizeEmail(value) {
  const email = typeof value === 'string' && value.length <= 300 ? value.trim().toLowerCase() : '';
  check(email.length <= 254 && EMAIL.test(email), 'Проверьте адрес почты');
  return email;
}

function createAuth({ db, model, hub, accessToken, sendCode }) {
  const attempts = new RateLimiter(60, WINDOW);
  const failures = new RateLimiter(10, WINDOW);
  const signups = new RateLimiter(3, DAY);
  // Приглашение вшито в программу, поэтому письма ограничены отдельно: иначе с ящика хоста можно слать спам.
  const mailByIp = new RateLimiter(10, HOUR);
  const mailByAddress = new RateLimiter(5, HOUR);
  const mailTotal = new RateLimiter(200, DAY);
  const codes = new Map(); // email -> { code, sentAt, tries }
  const dummySalt = crypto.randomBytes(16);
  const BANNED = 'Вы заблокированы на этом сервере';
  const TOO_MANY = 'Слишком много попыток. Подождите несколько минут';

  /** Лимиты и код приглашения до любой дорогой работы. */
  function guard(body, ip) {
    check(!failures.blocked(ip), TOO_MANY, 429);
    check(attempts.hit(ip), TOO_MANY, 429);
    if (typeof body.accessToken !== 'string' || !safeEqual(body.accessToken, accessToken)) {
      failures.hit(ip);
      throw new ApiError(403, 'Неверный код доступа. Запросите новое приглашение');
    }
    check(body.email !== undefined, 'Вход теперь по почте. Обновите Loomagram');
    return normalizeEmail(body.email);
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

  async function requestCode(body, ip, local) {
    const email = guard(body, ip);
    const now = Date.now();
    const previous = codes.get(email);
    check(!previous || now - previous.sentAt >= RESEND_AFTER, 'Код уже отправлен. Новый можно запросить через минуту', 429);
    check(local || mailByIp.hit(ip), TOO_MANY, 429);
    check(mailByAddress.hit(email), 'На этот адрес уже отправлено много писем. Попробуйте через час', 429);
    check(mailTotal.hit('all'), 'Сервер сегодня отправил слишком много писем. Попробуйте завтра', 429);

    for (const [address, entry] of codes) {
      if (now - entry.sentAt > CODE_TTL) codes.delete(address);
    }
    const entry = { code: String(crypto.randomInt(1_000_000)).padStart(6, '0'), sentAt: now, tries: 0 };
    codes.set(email, entry); // сразу: параллельный запрос не должен отправить второе письмо
    try {
      await sendCode(email, entry.code);
    } catch (error) {
      if (codes.get(email) === entry) codes.delete(email);
      if (error instanceof ApiError) throw error;
      console.error('[vibegram] mail', error.message || error);
      throw new ApiError(503, 'Не получилось отправить письмо. Попробуйте ещё раз'); // не 502: его туннель подменяет своей страницей
    }
    return { ok: true };
  }

  function checkCode(email, code, ip) {
    const entry = codes.get(email);
    check(entry && Date.now() - entry.sentAt <= CODE_TTL, 'Код устарел. Запросите новый', 401);
    if (typeof code !== 'string' || !safeEqual(code, entry.code)) {
      failures.hit(ip);
      entry.tries += 1;
      if (entry.tries >= CODE_TRIES) codes.delete(email);
      throw new ApiError(401, 'Неверный код');
    }
  }

  const byEmail = (email) => db.get('SELECT * FROM users WHERE email = ?', email);

  function create(body, email, ip, local) {
    if (!local) check(!db.get('SELECT 1 AS x FROM banned_ips WHERE ip = ?', ip), BANNED, 403);
    const username = checkUsername(body.username);
    const displayName = body.displayName === undefined ? username
      : cleanName(body.displayName, 32, 'Имя: от 1 до 32 символов');
    const lower = username.toLowerCase();
    check(!db.get('SELECT 1 AS x FROM users WHERE username_lower = ?', lower), 'Этот юзернейм уже занят', 409);
    // Считаем только дошедшие до создания аккаунты: опечатка в имени лимит не тратит.
    if (!local) check(signups.hit(ip), 'С вашего адреса уже создано слишком много аккаунтов. Попробуйте завтра', 429);

    const color = COLORS[crypto.randomInt(COLORS.length)];
    const { lastInsertRowid } = db.run(
      // Владельцем может стать только тот, кто регистрируется на самом ПК сервера.
      `INSERT INTO users (username, username_lower, display_name, email, pass_salt, pass_hash, color, is_owner, reg_ip, created_at)
       VALUES (?, ?, ?, ?, x'', x'', ?, (? AND NOT EXISTS (SELECT 1 FROM users WHERE is_owner = 1)), ?, ?)`,
      username, lower, displayName, email, color, local ? 1 : 0, local ? null : ip, Date.now(),
    );
    const row = model.userRow(Number(lastInsertRowid));
    hub.broadcast({ t: 'user', user: model.publicUser(row) });
    return row;
  }

  /** Аккаунт прошлой версии (без почты) по его имени и паролю. */
  async function link(body, email, ip) {
    const { oldUsername, oldPassword } = body;
    check(typeof oldUsername === 'string' && oldUsername.length <= 64 &&
      typeof oldPassword === 'string' && oldPassword.length <= 128, 'Введите прежние имя и пароль');
    const row = db.get('SELECT * FROM users WHERE username_lower = ? AND email IS NULL',
      oldUsername.normalize('NFC').toLowerCase());
    // Для несуществующего пользователя тоже считаем scrypt, чтобы время ответа не выдавало имена.
    const hash = await hashPassword(oldPassword, row ? row.pass_salt : dummySalt);
    const matches = row && row.pass_hash.length === hash.length && crypto.timingSafeEqual(hash, row.pass_hash);
    if (!matches) {
      failures.hit(ip);
      throw new ApiError(401, 'Неверное прежнее имя или пароль');
    }
    check(!row.banned, BANNED, 403);
    // Пока считался хеш, почту или аккаунт могли занять.
    check(!byEmail(email), 'Эта почта уже привязана', 409);
    const { changes } = db.run('UPDATE users SET email = ? WHERE id = ? AND email IS NULL', email, row.id);
    check(changes === 1, 'Этот аккаунт уже привязан к почте', 409);
    return model.userRow(row.id);
  }

  async function login(body, ip, local) {
    const email = guard(body, ip);
    checkCode(email, body.code, ip);
    let row = byEmail(email);
    if (!row) {
      if (body.oldUsername !== undefined) row = await link(body, email, ip);
      else if (body.username !== undefined) row = create(body, email, ip, local);
      else return { needName: true }; // код остаётся годным, пока не выбрано имя
    }
    check(!row.banned, BANNED, 403);
    codes.delete(email);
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

  return { requestCode, login, sessionUser, createSession };
}

module.exports = { createAuth };

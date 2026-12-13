'use strict';

const crypto = require('node:crypto');
const net = require('node:net');

/** Ожидаемая ошибка: текст показывается пользователю, status уходит в HTTP. */
class ApiError extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}

function check(condition, message, status = 400) {
  if (!condition) throw new ApiError(status, message);
}

const isId = (value) => Number.isSafeInteger(value) && value > 0;

/** Приводит пользовательскую строку к безопасному для БД и JSON виду. */
function cleanText(value) {
  return value
    .toWellFormed()
    .normalize('NFC')
    .replace(/\r\n?/g, '\n')
    .replace(/[\u0000-\u0008\u000B-\u001F\u007F]/g, '')
    .trim();
}

/** Однострочное имя (канала, пользователя) длиной 1..max. */
function cleanName(value, max, message) {
  check(typeof value === 'string' && value.length <= max * 4, message);
  const name = cleanText(value).replace(/\s+/g, ' ').trim();
  check(name.length >= 1 && name.length <= max, message);
  return name;
}

const USERNAME = /^[a-zA-Zа-яА-ЯёЁ0-9_.-]{3,24}$/;

/** Юзернейм: по нему находят человека, поэтому без пробелов. */
function checkUsername(value) {
  const username = typeof value === 'string' ? value.normalize('NFC') : '';
  check(USERNAME.test(username), 'Юзернейм: 3–24 символа, буквы, цифры и _ . -');
  return username;
}

const sha256 = (value) => crypto.createHash('sha256').update(value).digest();

const safeEqual = (a, b) => crypto.timingSafeEqual(sha256(a), sha256(b));

const randomHex = (bytes) => crypto.randomBytes(bytes).toString('hex');

const isLoopback = (address) =>
  address === '::1' || /^(::ffff:)?127\./.test(address || '');

/** Адрес клиента; заголовку туннеля верим только с loopback-сокета. */
function clientIp(req) {
  const remote = req.socket.remoteAddress || 'unknown';
  const forwarded = req.headers['cf-connecting-ip'];
  if (isLoopback(remote) && typeof forwarded === 'string' && net.isIP(forwarded)) return forwarded;
  return remote;
}

/** Запрос с самого ПК хоста: loopback и без следов туннеля или прокси. */
const isLocal = (req) =>
  isLoopback(req.socket.remoteAddress) &&
  req.headers['cf-connecting-ip'] === undefined &&
  req.headers['x-forwarded-for'] === undefined;

/** Счётчик событий в фиксированном окне по ключу. */
class RateLimiter {
  constructor(limit, windowMs) {
    this.limit = limit;
    this.windowMs = windowMs;
    this.entries = new Map();
  }

  entry(key) {
    const now = Date.now();
    let entry = this.entries.get(key);
    if (!entry || entry.resetAt <= now) {
      if (this.entries.size >= 5000) this.prune(now);
      entry = { count: 0, resetAt: now + this.windowMs };
      this.entries.set(key, entry);
    }
    return entry;
  }

  prune(now) {
    for (const [key, entry] of this.entries) {
      if (entry.resetAt <= now) this.entries.delete(key);
    }
    // Если всё ещё переполнено — выкидываем самые старые, чтобы память не росла.
    for (const key of this.entries.keys()) {
      if (this.entries.size < 5000) break;
      this.entries.delete(key);
    }
  }

  blocked(key) {
    return this.entry(key).count >= this.limit;
  }

  /** Учитывает событие; false, если лимит превышен. */
  hit(key) {
    const entry = this.entry(key);
    entry.count += 1;
    return entry.count <= this.limit;
  }
}

/** Token bucket для кадров одного WebSocket-соединения. */
class TokenBucket {
  constructor(capacity, perSecond) {
    this.capacity = capacity;
    this.perSecond = perSecond;
    this.tokens = capacity;
    this.last = Date.now();
  }

  take(cost = 1) {
    const now = Date.now();
    this.tokens = Math.min(this.capacity, this.tokens + ((now - this.last) / 1000) * this.perSecond);
    this.last = now;
    if (this.tokens < cost) return false;
    this.tokens -= cost;
    return true;
  }
}

module.exports = {
  ApiError,
  check,
  isId,
  cleanText,
  cleanName,
  checkUsername,
  sha256,
  safeEqual,
  randomHex,
  clientIp,
  isLocal,
  RateLimiter,
  TokenBucket,
};

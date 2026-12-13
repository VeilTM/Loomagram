'use strict';

/* Что ещё, кроме текста и файла, может нести сообщение: всё проверяется здесь. */

const { check, cleanText, cleanName } = require('./util');

const MEDIA = { voice: 'audio/', circle: 'video/' };
const MAX_DURATION = { voice: 15 * 60, circle: 60 };
const STICKER = /^[a-z]{2,20}$/;
const TTL = new Set([5, 60, 60 * 60, 24 * 60 * 60, 7 * 24 * 60 * 60]);

const clip = (value, max) => cleanText(String(value ?? '')).replace(/\s+/g, ' ').slice(0, max).toWellFormed();

// Предпросмотр собирает программа отправителя, поэтому подписать можно только ссылку из самого сообщения.
function preview(value, text) {
  if (!value || typeof value !== 'object' || typeof value.url !== 'string') return null;
  if (value.url.length > 500 || !/^https?:\/\//.test(value.url) || !text.includes(value.url)) return null;
  const title = clip(value.title, 140);
  return title ? { url: value.url, title, description: clip(value.description, 240) } : null;
}

function poll(value) {
  check(value && typeof value === 'object' && Array.isArray(value.options), 'Неверный опрос');
  const question = cleanName(value.question, 200, 'Вопрос: от 1 до 200 символов');
  check(value.options.length >= 2 && value.options.length <= 10, 'В опросе от 2 до 10 вариантов');
  const options = value.options.map((o) => cleanName(o, 80, 'Вариант: от 1 до 80 символов'));
  return { question, options, multi: value.multi === true };
}

/** -> {media?, duration?, sticker?, poll?, preview?} */
function extraOf(request, text, file) {
  const extra = {};
  if (request.media !== undefined && request.media !== null) {
    check(Object.hasOwn(MEDIA, request.media) && file && file.mime.startsWith(MEDIA[request.media]), 'Неверное вложение');
    check(Number.isSafeInteger(request.duration) && request.duration >= 0 && request.duration <= MAX_DURATION[request.media],
      'Слишком длинная запись');
    extra.media = request.media;
    extra.duration = request.duration;
  }
  if (request.sticker !== undefined && request.sticker !== null) {
    check(typeof request.sticker === 'string' && STICKER.test(request.sticker), 'Неизвестный стикер');
    extra.sticker = request.sticker;
  }
  if (request.poll !== undefined && request.poll !== null) extra.poll = poll(request.poll);
  const card = preview(request.preview, text);
  if (card) extra.preview = card;
  return extra;
}

module.exports = { extraOf, TTL };

#!/usr/bin/env node
/*
  Мост «чат TikTok → розыгрыш подарка в Loomagram».
  TikFinity (должен быть запущен и подключён к эфиру) отдаёт события чата по ws://localhost:21213/.
  Скрипт ловит сообщения вида «!подарок @ник» и присылает ник на сервер Loomagram: тот добавляет человека в текущий раунд.

  Запуск:  node stream-chat-bridge.js --base https://адрес-сервера --key КЛЮЧ
  Необязательно: --ws ws://localhost:21213/  --command подарок
  Адрес и ключ показывает меню сервера: пункт 15, «Адреса для эфира».
  Нужен Node.js 22 или новее (WebSocket встроен, пакеты ставить не нужно).
*/
'use strict';

const args = Object.fromEntries(process.argv.slice(2).reduce((acc, v, i, all) => (v.startsWith('--') ? acc.concat([[v.slice(2), all[i + 1]]]) : acc), []));
const BASE = (args.base || process.env.LOOMAGRAM_BASE || '').replace(/\/+$/, '');
const KEY = args.key || process.env.LOOMAGRAM_KEY || '';
const WS_URL = args.ws || 'ws://localhost:21213/';
const WORD = (args.command || 'подарок').toLowerCase();

/** «!подарок @ник», «подарок ник», «!gift @ник»: возвращает ник или null. */
function parseEntry(comment, word = WORD) {
  const m = new RegExp(`^\\s*!?(?:${word.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}|gift)\\s+@?([A-Za-z0-9_]{3,32})\\s*$`, 'i').exec(String(comment || ''));
  return m ? m[1] : null;
}

/** Кто написал в TikTok: стабильный идентификатор, чтобы один зритель не занимал много мест. */
function sourceOf(data) {
  return String(data.userId || data.uniqueId || data.nickname || '').trim();
}

const recent = new Map(); // не чаще раза в две секунды от одного зрителя

const stamp = () => new Date().toLocaleTimeString('ru-RU');

async function forward(nick, from) {
  const url = `${BASE}/overlay/enter?key=${encodeURIComponent(KEY)}&nick=${encodeURIComponent(nick)}&from=${encodeURIComponent(from)}`;
  try {
    const res = await fetch(url, { signal: AbortSignal.timeout(8000) });
    const body = await res.json().catch(() => ({}));
    if (res.ok) console.log(`${stamp()}  + @${nick} (${body.name || ''}), в раунде ${body.entries}`);
    else console.log(`${stamp()}  - @${nick}: ${body.error || body.message || res.status}`);
  } catch (e) {
    console.log(`${stamp()}  сервер недоступен: ${e.message}`);
  }
}

function connect() {
  const ws = new WebSocket(WS_URL);
  ws.addEventListener('open', () => console.log(`${stamp()}  подключено к TikFinity (${WS_URL}). Жду «!${WORD} @ник» в чате`));
  ws.addEventListener('message', (ev) => {
    let msg;
    try { msg = JSON.parse(typeof ev.data === 'string' ? ev.data : String(ev.data)); } catch { return; }
    if (msg.event !== 'chat' || !msg.data) return;
    const nick = parseEntry(msg.data.comment);
    if (!nick) return;
    const from = sourceOf(msg.data);
    const last = recent.get(from) || 0;
    if (Date.now() - last < 2000) return;
    recent.set(from, Date.now());
    forward(nick, from);
  });
  ws.addEventListener('close', () => { console.log(`${stamp()}  связь с TikFinity потеряна, пробую снова…`); setTimeout(connect, 3000); });
  ws.addEventListener('error', () => { /* закрытие придёт следом и запустит повтор */ });
}

if (require.main === module) {
  if (!BASE || !KEY) {
    console.error('Нужны --base (адрес сервера) и --key (ключ оверлея из меню сервера, пункт 15).');
    process.exit(1);
  }
  connect();
}

module.exports = { parseEntry, sourceOf };

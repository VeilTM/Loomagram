'use strict';
/* Библиотека для ботов Vibegram. Адрес сервера меняется, поэтому она ищет его по приглашению,
   как это делает сама программа, и переподключается, если связь пропала.

   const bot = createBot(process.env.VIBEGRAM_BOT);   // ключ из меню «Мои боты»
   bot.command('start', (message) => message.reply('Привет!'));
   bot.on('message', (message) => message.reply(message.text));
   bot.start();
*/
const WebSocket = require('ws');
const { resolveInvite } = require('../src/main/resolve');

const RETRY_MIN = 2000;
const RETRY_MAX = 60_000;

/** key — «приглашение#токен». url задаётся, только если адрес сервера уже известен. */
function createBot(key, { url } = {}) {
  const cut = String(key || '').lastIndexOf('#');
  const invite = cut < 0 ? '' : key.slice(0, cut);
  const token = cut < 0 ? String(key || '') : key.slice(cut + 1);
  if (!token || (!invite && !url)) throw new Error('Нужен ключ бота из меню «Мои боты»');

  const commands = new Map();
  const listeners = [];
  const waiting = new Map(); // rid -> { resolve, reject }
  let socket = null;
  let stopped = false;
  let retry = RETRY_MIN;
  let timer = null;
  let rid = 0;

  const bot = { me: null };

  bot.command = (name, handler) => commands.set(name.toLowerCase(), handler);
  bot.on = (event, handler) => {
    if (event !== 'message') throw new Error('Есть только событие message');
    listeners.push(handler);
  };

  bot.request = (t, params = {}) => new Promise((resolve, reject) => {
    if (socket?.readyState !== WebSocket.OPEN) return reject(new Error('Нет связи с сервером'));
    const id = ++rid;
    waiting.set(id, { resolve, reject });
    socket.send(JSON.stringify({ ...params, t, rid: id }));
  });

  bot.send = (channelId, text, extra = {}) => bot.request('send', { ...extra, channelId, text });

  async function incoming(raw) {
    const text = raw.text || '';
    const message = {
      id: raw.id, channelId: raw.channelId, userId: raw.userId, text,
      args: [],
      reply: (answer) => bot.send(raw.channelId, answer, { replyTo: raw.id }),
    };
    const match = /^\/([\p{L}\p{N}_]+)(?:@[\p{L}\p{N}_.-]+)?\s*([\s\S]*)$/u.exec(text);
    const command = match && commands.get(match[1].toLowerCase());
    if (command) {
      message.args = match[2].split(/\s+/).filter(Boolean);
      await command(message);
      return;
    }
    for (const listener of listeners) await listener(message);
  }

  function connect(address, onReady, onFail) {
    const ws = new WebSocket(`${address.replace(/^http/, 'ws')}/ws`);
    socket = ws;
    ws.on('open', () => ws.send(JSON.stringify({ t: 'auth', token })));
    ws.on('error', () => {}); // причину покажет close
    ws.on('message', (data, isBinary) => {
      if (isBinary) return;
      const event = JSON.parse(data.toString());
      if (event.t === 'ready') {
        bot.me = event.me;
        retry = RETRY_MIN;
        onReady();
      } else if (event.rid !== undefined && waiting.has(event.rid)) {
        const { resolve, reject } = waiting.get(event.rid);
        waiting.delete(event.rid);
        if (event.t === 'ok') resolve(event);
        else reject(new Error(event.error));
      } else if (event.t === 'message' && bot.me && event.message.userId !== bot.me.id) {
        incoming(event.message).catch((error) => console.error('[бот]', error.message));
      }
    });
    ws.on('close', (code) => {
      for (const { reject } of waiting.values()) reject(new Error('Связь с сервером прервалась'));
      waiting.clear();
      if (stopped) return;
      if (code === 4001) {
        stopped = true;
        onFail(new Error('Ключ бота недействителен или бот заблокирован'));
        console.error('[бот] ключ недействителен или бот заблокирован');
        return;
      }
      timer = setTimeout(() => open(onReady, onFail), retry);
      retry = Math.min(retry * 2, RETRY_MAX);
    });
  }

  async function open(onReady, onFail) {
    if (stopped) return;
    try {
      const address = url || (await resolveInvite(invite)).url;
      if (!stopped) connect(address, onReady, onFail);
    } catch (error) {
      console.error('[бот]', error.message);
      timer = setTimeout(() => open(onReady, onFail), retry);
      retry = Math.min(retry * 2, RETRY_MAX);
    }
  }

  /** Обещание выполняется после первого удачного входа. */
  bot.start = () => new Promise((resolve, reject) => open(resolve, reject));
  bot.stop = () => {
    stopped = true;
    clearTimeout(timer);
    socket?.close();
  };
  return bot;
}

module.exports = { createBot };

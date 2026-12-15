'use strict';

const http = require('node:http');
const path = require('node:path');
const { openDb } = require('./db');
const { ApiError } = require('./util');
const { createModel } = require('./model');
const { Hub } = require('./hub');
const { createAuth } = require('./auth');
const { createFiles } = require('./files');
const { createEscrow } = require('./escrow');
const { createVoice } = require('./voice');
const { createAssistant } = require('./assistant');
const { backup } = require('./backup');
const { createHttpHandler } = require('./http');
const { attachWs } = require('./ws');

/** Собирает зависимости сервера поверх открытой БД. */
function createContext({ db, dataDir, accessToken, signChallenge, sendCode }) {
  const hub = new Hub();
  const model = createModel(db, hub);
  const ctx = { db, dataDir, accessToken, signChallenge, sendCode, hub, model };

  /** Событие всем, кто видит канал; exceptUserId — кроме этого пользователя. */
  ctx.toChannel = (channel, payload, exceptUserId) => {
    for (const userId of model.memberIds(channel.id)) {
      if (userId !== exceptUserId) hub.sendUser(userId, payload);
    }
  };

  // Удалённая у себя личка возвращается, когда в ней снова пишут или звонят.
  ctx.revive = (channel) => {
    if (channel.kind !== 'dm') return;
    for (const userId of model.memberIds(channel.id)) {
      if (!model.isHidden(channel.id, userId)) continue;
      db.run('UPDATE chat_prefs SET hidden = 0 WHERE user_id = ? AND channel_id = ?', userId, channel.id);
      hub.sendUser(userId, { t: 'channel', channel: model.publicChannel(channel, userId) });
    }
  };

  ctx.auth = createAuth(ctx);
  ctx.files = createFiles(ctx);
  ctx.escrow = createEscrow(ctx);
  ctx.voice = createVoice(ctx);
  return ctx;
}

function listen(server, port, host) {
  return new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(port, host, () => {
      server.off('error', reject);
      resolve();
    });
  });
}

// Без настроенной почты войти нельзя: коды отправлять нечем.
const noMail = async () => { throw new ApiError(503, 'На сервере не настроена почта для писем с кодом'); };

async function startServer({ dataDir, port = 0, host = '0.0.0.0', accessToken, signChallenge, sendCode = noMail, llm } = {}) {
  if (typeof dataDir !== 'string' || !dataDir) throw new TypeError('startServer: нужен dataDir');
  if (typeof accessToken !== 'string' || !accessToken) throw new TypeError('startServer: нужен accessToken');
  if (typeof signChallenge !== 'function') throw new TypeError('startServer: нужен signChallenge');

  const root = path.resolve(dataDir);
  const db = openDb(root);
  let server;
  let sockets;
  let context;
  let ticker;
  const active = new Set(); // незавершённые HTTP-обработчики
  try {
    const ctx = createContext({ db, dataDir: root, accessToken, signChallenge, sendCode });
    context = ctx;
    const handle = createHttpHandler(ctx);
    server = http.createServer((req, res) => {
      const task = handle(req, res).catch((error) => console.error('[vibegram] http', error));
      active.add(task);
      task.finally(() => active.delete(task));
    });
    server.requestTimeout = 30 * 60 * 1000; // 50 МБ по медленному каналу
    server.headersTimeout = 30 * 1000;
    sockets = attachWs(server, ctx);
    if (llm) ctx.assistant = createAssistant(ctx, llm); // после attachWs: ему нужны бан и ответы поддержки
    await listen(server, port, host);
    server.on('error', (error) => console.error('[vibegram] server', error));
    ticker = setInterval(() => {
      try {
        context.tick();
      } catch (error) {
        console.error('[vibegram] tick', error);
      }
    }, 1000);
  } catch (error) {
    await sockets?.close();
    db.close();
    throw error;
  }

  let closed;
  const shutdown = async () => {
    clearInterval(ticker);
    context.assistant?.close();
    const stopped = new Promise((resolve) => server.close(resolve));
    await sockets.close();
    server.closeAllConnections();
    await stopped;
    await Promise.allSettled(active);
    db.close();
  };

  return {
    port: server.address().port,
    backup: (target) => backup(context, target), // только из программы сервера, не из сети
    busy: () => context.voice.busy(), // идёт ли сейчас звонок: тогда обновление подождёт
    close: () => (closed ??= shutdown()),
  };
}

module.exports = { startServer };

'use strict';

const http = require('node:http');
const path = require('node:path');
const { openDb } = require('./db');
const { createModel } = require('./model');
const { Hub } = require('./hub');
const { createAuth } = require('./auth');
const { createFiles } = require('./files');
const { createVoice } = require('./voice');
const { createHttpHandler } = require('./http');
const { attachWs } = require('./ws');

/** Собирает зависимости сервера поверх открытой БД. */
function createContext({ db, dataDir, accessToken, signChallenge }) {
  const hub = new Hub();
  const model = createModel(db, hub);
  const ctx = { db, dataDir, accessToken, signChallenge, hub, model };

  /** Событие всем, кто видит канал; exceptUserId — кроме этого пользователя. */
  ctx.toChannel = (channel, payload, exceptUserId) => {
    // У удалённого канала участников уже не спросить, но DM удалить нельзя.
    const audience = channel.kind === 'dm' ? model.memberIds(channel.id) : hub.users.keys();
    for (const userId of audience) {
      if (userId !== exceptUserId) hub.sendUser(userId, payload);
    }
  };

  ctx.auth = createAuth(ctx);
  ctx.files = createFiles(ctx);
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

async function startServer({ dataDir, port = 0, host = '0.0.0.0', accessToken, signChallenge } = {}) {
  if (typeof dataDir !== 'string' || !dataDir) throw new TypeError('startServer: нужен dataDir');
  if (typeof accessToken !== 'string' || !accessToken) throw new TypeError('startServer: нужен accessToken');
  if (typeof signChallenge !== 'function') throw new TypeError('startServer: нужен signChallenge');

  const root = path.resolve(dataDir);
  const db = openDb(root);
  let server;
  let sockets;
  const active = new Set(); // незавершённые HTTP-обработчики
  try {
    const ctx = createContext({ db, dataDir: root, accessToken, signChallenge });
    const handle = createHttpHandler(ctx);
    server = http.createServer((req, res) => {
      const task = handle(req, res).catch((error) => console.error('[vibegram] http', error));
      active.add(task);
      task.finally(() => active.delete(task));
    });
    server.requestTimeout = 30 * 60 * 1000; // 50 МБ по медленному каналу
    server.headersTimeout = 30 * 1000;
    sockets = attachWs(server, ctx);
    await listen(server, port, host);
    server.on('error', (error) => console.error('[vibegram] server', error));
  } catch (error) {
    await sockets?.close();
    db.close();
    throw error;
  }

  let closed;
  const shutdown = async () => {
    const stopped = new Promise((resolve) => server.close(resolve));
    await sockets.close();
    server.closeAllConnections();
    await stopped;
    await Promise.allSettled(active);
    db.close();
  };

  return {
    port: server.address().port,
    close: () => (closed ??= shutdown()),
  };
}

module.exports = { startServer };

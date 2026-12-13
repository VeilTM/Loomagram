'use strict';

const { WebSocketServer } = require('ws');
const { ApiError, TokenBucket } = require('./util');
const { messageHandlers } = require('./handlers/messages');
const { channelHandlers } = require('./handlers/channels');
const { moderationHandlers } = require('./handlers/moderation');
const { staffHandlers } = require('./handlers/staff');
const { botHandlers, BOT_REQUESTS } = require('./handlers/bots');

const MAX_FRAME = 1024 * 1024; // ключевой кадр демонстрации экрана
const MAX_TEXT = 256 * 1024;
const AUTH_TIMEOUT = 10 * 1000;
const HEARTBEAT = 30 * 1000;
const MAX_PENDING = 200;
const MAX_PER_USER = 20;

function parse(data, isBinary) {
  if (isBinary) return null;
  try {
    const value = JSON.parse(data.toString('utf8'));
    return value && typeof value === 'object' && !Array.isArray(value) ? value : null;
  } catch {
    return null;
  }
}

/** Обслуживает /ws на переданном HTTP-сервере. */
function attachWs(server, ctx) {
  const { auth, model, hub, voice } = ctx;
  const wss = new WebSocketServer({ noServer: true, maxPayload: MAX_FRAME, perMessageDeflate: false });
  const handlers = {
    ...messageHandlers(ctx),
    ...channelHandlers(ctx),
    ...moderationHandlers(ctx),
    ...staffHandlers(ctx),
    ...botHandlers(ctx),
    voice_join: (conn, { channelId }) => voice.join(conn, channelId),
    voice_leave: (conn) => voice.leave(conn),
    voice_update: (conn, request) => voice.update(conn, request),
    signal: (conn, { to, data }) => voice.signal(conn, to, data),
    ping: () => {},
  };
  let pending = 0;
  let closing = false;

  function dispatch(conn, request) {
    const { t, rid } = request;
    if (!Number.isFinite(rid)) return;
    try {
      if (!conn.bucket.take()) throw new ApiError(429, 'Слишком много запросов');
      if (typeof t !== 'string' || !Object.hasOwn(handlers, t)) throw new ApiError(400, 'Неизвестный запрос');
      if (conn.bot && !BOT_REQUESTS.has(t)) throw new ApiError(403, 'Ботам это недоступно');
      const result = handlers[t](conn, request);
      hub.send(conn, { t: 'ok', rid, ...result });
      if (t === 'send' || t === 'edit' || t === 'forward') ctx.assistant?.kick(); // новое проверяется сразу
    } catch (error) {
      if (!(error instanceof ApiError)) console.error('[vibegram] ws', t, error);
      hub.send(conn, {
        t: 'error',
        rid,
        error: error instanceof ApiError ? error.message : 'Внутренняя ошибка сервера',
      });
    }
  }

  function authenticate(conn, { token, media, camera }) {
    const user = auth.sessionUser(token);
    if (!user) {
      hub.send(conn, { t: 'error', error: 'Сессия недействительна, войдите заново', code: 'auth' });
      conn.ws.close(4001, 'auth');
      return false;
    }
    if (hub.count(user.id) >= MAX_PER_USER) {
      conn.ws.close(1013, 'too many connections');
      return false;
    }
    conn.userId = user.id;
    conn.bot = user.bot_owner !== null;
    conn.media = media === 1;
    conn.camera = conn.media && camera === 1;
    const first = hub.add(conn);
    hub.send(conn, {
      t: 'ready',
      me: { ...model.publicUser(user), email: user.email }, // свою почту видит только сам
      users: model.listUsers(),
      channels: model.listChannels(user.id),
      voice: voice.snapshot(user.id),
      blocked: model.blockedBy(user.id),
      media: 1, // сервер умеет пересылать звук и экран
      e2e: 1,
      camera: 1,
    });
    if (first) hub.broadcast({ t: 'presence', userId: user.id, online: true }, conn);
    return true;
  }

  function accept(ws) {
    const conn = { ws, userId: null, voiceChannel: null, media: false, bucket: new TokenBucket(300, 60) };
    // Звук и экран идут отдельным счётом: кадров в секунду и байт в секунду.
    const frames = new TokenBucket(600, 300);
    const bytes = new TokenBucket(8 * 1024 * 1024, 2 * 1024 * 1024);
    let unauthenticated = true;
    let strays = 0;
    pending += 1;
    const settle = () => {
      if (!unauthenticated) return;
      unauthenticated = false;
      pending -= 1;
      clearTimeout(timer);
    };
    const timer = setTimeout(() => ws.close(4000, 'auth timeout'), AUTH_TIMEOUT);

    ws.isAlive = true;
    ws.on('pong', () => { ws.isAlive = true; });
    ws.on('error', () => {}); // слишком большой или битый кадр: ws сам закроет соединение

    ws.on('message', (data, isBinary) => {
      if (closing || ws.readyState !== ws.OPEN) return;
      try {
        if (isBinary && conn.userId !== null) {
          if (frames.take() && bytes.take(data.length)) voice.relay(conn, data);
          return;
        }
        if (data.length > MAX_TEXT) {
          ws.close(1009, 'too big');
          return;
        }
        const request = parse(data, isBinary);
        if (conn.userId !== null) {
          if (request) dispatch(conn, request);
          else if (!conn.bucket.take()) ws.close(1008, 'flood');
        } else if (request && request.t === 'auth') {
          if (authenticate(conn, request)) settle();
        } else if ((strays += 1) > 5) {
          ws.close(1008, 'auth required');
        }
      } catch (error) {
        console.error('[vibegram] ws', error);
        ws.close(1011, 'internal error');
      }
    });

    ws.on('close', () => {
      settle();
      if (conn.userId === null) return;
      try {
        voice.leave(conn);
        if (hub.remove(conn)) {
          ctx.db.run('UPDATE users SET last_seen = ? WHERE id = ?', Date.now(), conn.userId);
          hub.broadcast({ t: 'presence', userId: conn.userId, online: false });
          hub.broadcast({ t: 'user', user: model.publicUser(model.userRow(conn.userId)) });
        }
      } catch (error) {
        console.error('[vibegram] ws close', error);
      }
    });
  }

  server.on('upgrade', (req, socket, head) => {
    socket.on('error', () => {});
    const path = (req.url || '').split('?')[0];
    if (closing || path !== '/ws' || pending >= MAX_PENDING) {
      socket.end('HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n', () => socket.destroy());
      return;
    }
    wss.handleUpgrade(req, socket, head, accept);
  });

  // Пинги держат соединение живым за туннелем и отсеивают оборванные.
  const heartbeat = setInterval(() => {
    for (const ws of wss.clients) {
      if (!ws.isAlive) {
        ws.terminate();
        continue;
      }
      ws.isAlive = false;
      ws.ping();
    }
  }, HEARTBEAT);

  async function close() {
    closing = true;
    clearInterval(heartbeat);
    await Promise.all(Array.from(wss.clients, (ws) => new Promise((resolve) => {
      const force = setTimeout(() => ws.terminate(), 500);
      ws.once('close', () => {
        clearTimeout(force);
        resolve();
      });
      ws.close(1001, 'server shutdown');
    })));
  }

  return { close };
}

module.exports = { attachWs };

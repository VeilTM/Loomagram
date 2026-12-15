'use strict';

const { ApiError, check, clientIp, isLocal, RateLimiter } = require('./util');
const { createWeb } = require('./web');

const MAX_JSON = 16 * 1024;
const JSON_TIMEOUT = 15 * 1000;

function readJson(req) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    let size = 0;
    const timer = setTimeout(() => req.destroy(), JSON_TIMEOUT);
    const done = (fn, value) => {
      clearTimeout(timer);
      req.off('data', onData);
      fn(value);
    };
    function onData(chunk) {
      size += chunk.length;
      if (size > MAX_JSON) {
        done(reject, new ApiError(413, 'Слишком большой запрос'));
        req.resume();
      } else {
        chunks.push(chunk);
      }
    }
    req.on('data', onData);
    req.on('end', () => {
      let value;
      try {
        value = JSON.parse(Buffer.concat(chunks).toString('utf8'));
      } catch {
        value = null;
      }
      if (value && typeof value === 'object' && !Array.isArray(value)) done(resolve, value);
      else done(reject, new ApiError(400, 'Неверный формат запроса'));
    });
    req.on('error', () => done(reject, new ApiError(400, 'Запрос прерван')));
    req.on('close', () => {
      if (!req.complete) done(reject, new ApiError(400, 'Запрос прерван'));
    });
  });
}

function sendJson(res, status, value) {
  const body = Buffer.from(JSON.stringify(value));
  res.writeHead(status, {
    'Content-Type': 'application/json; charset=utf-8',
    'Content-Length': body.length,
    'Cache-Control': 'no-store',
    'X-Content-Type-Options': 'nosniff',
  });
  res.end(body);
}

function createHttpHandler({ auth, files, signChallenge, accessToken }) {
  const hellos = new RateLimiter(120, 60 * 1000);
  const web = createWeb({ accessToken });

  async function route(req, res) {
    const target = req.url.replace(/^\/+/, '/');
    check(URL.canParse(target, 'http://localhost'), 'Неверный адрес');
    const url = new URL(target, 'http://localhost');
    const { method } = req;
    const { pathname } = url;

    if (method === 'OPTIONS') {
      res.writeHead(204, {
        'Access-Control-Allow-Methods': 'GET, HEAD, POST, OPTIONS',
        'Access-Control-Allow-Headers': 'Authorization, Content-Type, X-File-Name, Range',
        'Access-Control-Max-Age': '86400',
      });
      res.end();
      return;
    }

    // Браузер получает веб-версию; проверки «жив ли сервер» — {"status":"ok"}.
    if (web.serve(req, res, pathname)) return;
    if ((method === 'GET' || method === 'HEAD') && (pathname === '/' || pathname === '/health')) {
      sendJson(res, 200, { status: 'ok' });
      return;
    }

    if (method === 'GET' && pathname === '/api/hello') {
      check(hellos.hit(clientIp(req)), 'Слишком много запросов', 429);
      const nonce = url.searchParams.get('nonce') ?? '';
      check(/^[0-9a-fA-F]{64}$/.test(nonce), 'Неверный nonce');
      sendJson(res, 200, { app: 'vibegram', version: 1, sig: await signChallenge(nonce) });
    } else if (method === 'POST' && ['/api/code', '/api/login', '/api/register'].includes(pathname)) {
      // /api/register зовут только прежние программы: login ответит им «обновите»
      const ip = clientIp(req);
      const body = await readJson(req);
      const action = pathname === '/api/code' ? auth.requestCode : auth.login;
      sendJson(res, 200, await action(body, ip, isLocal(req)));
    } else if (method === 'POST' && pathname === '/api/upload') {
      const token = /^Bearer (\S+)$/.exec(req.headers.authorization || '')?.[1];
      const user = auth.sessionUser(token);
      check(user, 'Требуется вход', 401);
      sendJson(res, 200, await files.upload(req, user));
    } else if ((method === 'GET' || method === 'HEAD') && pathname.startsWith('/files/')) {
      await files.download(req, res, pathname.slice('/files/'.length));
    } else {
      throw new ApiError(404, 'Не найдено');
    }
  }

  return async function handle(req, res) {
    res.setHeader('Access-Control-Allow-Origin', '*');
    res.setHeader('Access-Control-Expose-Headers',
      'Accept-Ranges, Content-Disposition, Content-Length, Content-Range');
    res.on('error', () => {});
    try {
      await route(req, res);
    } catch (error) {
      if (!(error instanceof ApiError)) console.error('[vibegram] http', error);
      if (res.headersSent || res.destroyed) {
        res.destroy();
        return;
      }
      const status = error instanceof ApiError ? error.status : 500;
      sendJson(res, status, { error: error instanceof ApiError ? error.message : 'Внутренняя ошибка сервера' });
      req.resume(); // дочитываем тело, чтобы клиент успел получить ответ
    }
  };
}

module.exports = { createHttpHandler };

'use strict';
// Веб-версия: сервер раздаёт тот же интерфейс, что и в программе, плюс мост для браузера (src/web).
// На адресе web.* браузер получает программу, на основном адресе — сайт со скачиванием (src/web/site).
// Проверкам и туннелю на «/» отвечает {"status":"ok"}.
const fs = require('node:fs');
const path = require('node:path');

const RENDERER = path.join(__dirname, '..', 'renderer');
const WEB = path.join(__dirname, '..', 'web');
const SITE = path.join(WEB, 'site');
const isAppHost = (req) => /^web\./i.test(String(req.headers.host || ''));
const TYPES = {
  '.html': 'text/html; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.css': 'text/css; charset=utf-8',
  '.png': 'image/png', '.webp': 'image/webp', '.svg': 'image/svg+xml', '.json': 'application/json; charset=utf-8',
  '.webmanifest': 'application/manifest+json; charset=utf-8', '.woff2': 'font/woff2', '.ico': 'image/x-icon',
};

function buildIndex() {
  let html = fs.readFileSync(path.join(RENDERER, 'index.html'), 'utf8');
  const swap = (from, to) => {
    if (!html.includes(from)) throw new Error(`веб-версия: в index.html нет «${from}»`);
    html = html.replace(from, to);
  };
  swap('initial-scale=1"', 'initial-scale=1, maximum-scale=1, viewport-fit=cover">\n  <link rel="manifest" href="/manifest.webmanifest">\n'
    + '  <meta name="theme-color" content="#0b0b0c">\n  <link rel="apple-touch-icon" href="/phone/icon.png">\n  <link rel="icon" href="/phone/icon.png">\n'
    + '  <meta name="apple-mobile-web-app-capable" content="yes">\n  <meta name="mobile-web-app-capable" content="yes">\n'
    + '  <meta name="apple-mobile-web-app-status-bar-style" content="black-translucent">\n  <meta name="apple-mobile-web-app-title" content="Loomagram"');
  swap('<link rel="stylesheet" href="css/mono.css">', '<link rel="stylesheet" href="css/mono.css">\n  <link rel="stylesheet" href="phone/phone.css">');
  swap('<script src="js/util.js"></script>', '<script src="phone/ios.js"></script>\n  <script src="phone/web-bridge.js"></script>\n  <script src="js/util.js"></script>');
  swap('<script src="js/app.js"></script>', '<script src="js/app.js"></script>\n  <script src="phone/phone.js"></script>');
  return Buffer.from(html);
}

/** Файл из папки, только внутри неё; null, если такого нет. */
function inside(base, relative) {
  const file = path.resolve(base, '.' + path.posix.normalize('/' + relative));
  if (!file.startsWith(base + path.sep)) return null;
  try {
    return fs.statSync(file).isFile() ? file : null;
  } catch {
    return null;
  }
}

function createWeb({ accessToken }) {
  let index = null;
  let site = null;

  function send(req, res, status, body, type, cache) {
    res.writeHead(status, {
      'Content-Type': type, 'Content-Length': body.length, 'Cache-Control': cache, 'X-Content-Type-Options': 'nosniff',
    });
    res.end(req.method === 'HEAD' ? undefined : body);
  }

  /** -> true, если запрос — к веб-версии и ответ уже отправлен. */
  function serve(req, res, pathname) {
    if (req.method !== 'GET' && req.method !== 'HEAD') return false;
    if (pathname === '/' || pathname === '/index.html') {
      if (pathname === '/' && !String(req.headers.accept || '').includes('text/html')) return false; // это проверка, не браузер
      if (isAppHost(req)) {
        index ??= buildIndex();
        send(req, res, 200, index, TYPES['.html'], 'no-cache');
      } else {
        site ??= fs.readFileSync(path.join(SITE, 'index.html'));
        send(req, res, 200, site, TYPES['.html'], 'no-cache');
      }
      return true;
    }
    if (pathname === '/web.json') {
      // код доступа и так есть в каждой раздаваемой программе: веб-версии он нужен для входа
      send(req, res, 200, Buffer.from(JSON.stringify({ accessToken })), TYPES['.json'], 'no-store');
      return true;
    }
    if (pathname === '/manifest.webmanifest') pathname = '/phone/manifest.webmanifest';
    let file = null;
    if (pathname.startsWith('/site/')) file = inside(SITE, pathname.slice('/site/'.length));
    else if (pathname.startsWith('/phone/')) file = inside(WEB, pathname.slice('/phone/'.length));
    else if (/^\/(css|js|fonts|img)\//.test(pathname)) file = inside(RENDERER, pathname.slice(1));
    if (!file) return false;
    send(req, res, 200, fs.readFileSync(file), TYPES[path.extname(file)] || 'application/octet-stream', 'no-cache');
    return true;
  }

  return { serve };
}

module.exports = { createWeb };

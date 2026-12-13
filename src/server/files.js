'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { pipeline, finished } = require('node:stream');
const { ApiError, check, randomHex, RateLimiter } = require('./util');

const MAX_FILE = 50 * 1024 * 1024;
// Диск хоста не должен кончиться из-за чужих загрузок.
const DAILY_PER_USER = 500 * 1024 * 1024;
const TOTAL_STORAGE = 5 * 1024 * 1024 * 1024;
const INLINE = /^(image\/(png|jpeg|gif|webp|bmp|avif|x-icon|vnd\.microsoft\.icon)|(audio|video)\/[a-z0-9.+-]+)$/;
const RASTER = /^image\/(png|jpeg|gif|webp|bmp|avif)$/;
const MIME = /^[a-z0-9!#$&^_.+-]{1,64}\/[a-z0-9!#$&^_.+-]{1,100}$/;

function fileName(header) {
  let name = '';
  try {
    name = decodeURIComponent(typeof header === 'string' ? header : '');
  } catch {
    throw new ApiError(400, 'Неверное имя файла');
  }
  name = name.toWellFormed().normalize('NFC')
    .replace(/[\u0000-\u001F\u007F-\u009F\u202A-\u202E\u2066-\u2069]/g, '')
    .replace(/[\\/:*?"<>|]/g, '_')
    .trim();
  if (name.length > 200) {
    const ext = path.extname(name).slice(0, 16);
    name = name.slice(0, 200 - ext.length).toWellFormed() + ext;
  }
  return name && name !== '.' && name !== '..' ? name : 'file';
}

function mimeType(header) {
  const mime = String(header || '').split(';')[0].trim().toLowerCase();
  return MIME.test(mime) ? mime : 'application/octet-stream';
}

/** Пишет тело запроса в файл. При превышении лимита остаток читается и выбрасывается. */
function receive(req, target) {
  return new Promise((resolve, reject) => {
    const out = fs.createWriteStream(target, { flags: 'wx' });
    let size = 0;
    let settled = false;

    const abort = (error) => {
      if (settled) return;
      settled = true;
      req.off('data', onData);
      req.resume();
      // Удаляем только после закрытия дескриптора: иначе Windows не даст.
      finished(out, () => fs.rm(target, { force: true }, () => reject(error)));
      out.destroy();
    };

    function onData(chunk) {
      size += chunk.length;
      if (size > MAX_FILE) {
        abort(new ApiError(413, 'Файл больше 50 МБ'));
      } else if (!out.write(chunk)) {
        req.pause();
        out.once('drain', () => req.resume());
      }
    }

    out.on('error', abort);
    req.on('data', onData);
    req.on('end', () => {
      if (settled) return;
      out.end();
      out.once('close', () => {
        if (settled || !out.writableFinished) return;
        settled = true;
        resolve(size);
      });
    });
    req.on('error', () => abort(new ApiError(400, 'Загрузка прервана')));
    req.on('close', () => {
      if (!req.complete) abort(new ApiError(400, 'Загрузка прервана'));
    });
  });
}

function parseRange(header, size) {
  const match = /^bytes=(\d*)-(\d*)$/.exec(header || '');
  if (!match || (!match[1] && !match[2])) return null; // нет или не понят — отдаём целиком
  let start;
  let end = size - 1;
  if (match[1]) {
    start = Number(match[1]);
    if (match[2]) {
      if (Number(match[2]) < start) return null;
      end = Math.min(end, Number(match[2]));
    }
  } else {
    start = Number(match[2]) === 0 ? size : Math.max(0, size - Number(match[2]));
  }
  return start >= size ? 'unsatisfiable' : { start, end };
}

function disposition(kind, name) {
  const ascii = name.replace(/[^\x20-\x7e]|["\\%]/g, '_');
  const encoded = encodeURIComponent(name).replace(/['()*]/g,
    (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`);
  return `${kind}; filename="${ascii}"; filename*=UTF-8''${encoded}`;
}

function createFiles({ db, dataDir }) {
  const dir = path.join(dataDir, 'files');
  const uploads = new RateLimiter(60, 60 * 1000);
  fs.mkdirSync(dir, { recursive: true });
  for (const entry of fs.readdirSync(dir)) {
    if (entry.endsWith('.part')) fs.rmSync(path.join(dir, entry), { force: true });
  }

  async function upload(req, user) {
    check(uploads.hit(user.id), 'Слишком много загрузок, подождите минуту', 429);
    check(!(Number(req.headers['content-length']) > MAX_FILE), 'Файл больше 50 МБ', 413);
    if (user.is_owner !== 1) {
      const sum = (where, ...params) => db.get(`SELECT COALESCE(SUM(size), 0) AS n FROM files ${where}`, ...params).n;
      check(sum('WHERE user_id = ? AND created_at > ?', user.id, Date.now() - 24 * 60 * 60 * 1000) < DAILY_PER_USER,
        'Дневной лимит загрузок исчерпан (500 МБ)', 413);
      check(sum('') < TOTAL_STORAGE, 'На сервере закончилось место для файлов', 413);
    }
    const name = fileName(req.headers['x-file-name']);
    const mime = mimeType(req.headers['content-type']);
    const id = randomHex(16);
    const temp = path.join(dir, `${id}.part`);
    const size = await receive(req, temp);
    try {
      await fs.promises.rename(temp, path.join(dir, id));
      db.run('INSERT INTO files (id, user_id, name, size, mime, created_at) VALUES (?, ?, ?, ?, ?, ?)',
        id, user.id, name, size, mime, Date.now());
    } catch (error) {
      await fs.promises.rm(temp, { force: true });
      await fs.promises.rm(path.join(dir, id), { force: true });
      throw error;
    }
    return { file: { id, name, size, mime } };
  }

  async function download(req, res, id) {
    const row = /^[0-9a-f]{32}$/.test(id) ? db.get('SELECT * FROM files WHERE id = ?', id) : undefined;
    check(row, 'Файл не найден', 404);
    const full = path.join(dir, row.id);
    const stat = await fs.promises.stat(full).catch(() => null);
    check(stat, 'Файл не найден', 404);

    const inline = INLINE.test(row.mime);
    res.setHeader('Content-Type', inline ? row.mime : 'application/octet-stream');
    res.setHeader('Content-Disposition', disposition(inline ? 'inline' : 'attachment', row.name));
    res.setHeader('X-Content-Type-Options', 'nosniff');
    res.setHeader('Cross-Origin-Resource-Policy', 'cross-origin');
    res.setHeader('Accept-Ranges', 'bytes');
    res.setHeader('Cache-Control', 'private, max-age=31536000, immutable');
    if (!inline) res.setHeader('Content-Security-Policy', "default-src 'none'; sandbox");

    const range = parseRange(req.headers.range, stat.size);
    if (range === 'unsatisfiable') {
      res.writeHead(416, { 'Content-Range': `bytes */${stat.size}`, 'Content-Length': 0 });
      res.end();
      return;
    }
    if (range) {
      res.statusCode = 206;
      res.setHeader('Content-Range', `bytes ${range.start}-${range.end}/${stat.size}`);
      res.setHeader('Content-Length', range.end - range.start + 1);
    } else {
      res.setHeader('Content-Length', stat.size);
    }
    if (req.method === 'HEAD' || stat.size === 0) {
      res.end();
      return;
    }
    // Обрыв со стороны клиента — не ошибка сервера.
    pipeline(fs.createReadStream(full, range || {}), res, () => {});
  }

  /** Свой загруженный файл или ошибка. */
  function requireOwn(userId, fileId) {
    const row = typeof fileId === 'string'
      ? db.get('SELECT * FROM files WHERE id = ? AND user_id = ?', fileId, userId)
      : undefined;
    check(row, 'Файл не найден', 404);
    return row;
  }

  function requireAvatar(userId, fileId) {
    check(RASTER.test(requireOwn(userId, fileId).mime), 'Аватар должен быть картинкой');
  }

  /** Удаляет файлы, на которые больше не ссылаются ни сообщения, ни аватары. */
  function removeUnused(fileIds) {
    for (const id of new Set(fileIds)) {
      if (!id) continue;
      const used = db.get(
        `SELECT 1 AS x FROM messages WHERE file_id = ?
         UNION ALL SELECT 1 FROM users WHERE avatar_file_id = ?
         UNION ALL SELECT 1 FROM scheduled WHERE json_extract(data, '$.fileId') = ? LIMIT 1`,
        id, id, id,
      );
      const row = used ? undefined : db.get('SELECT * FROM files WHERE id = ?', id);
      if (!row) continue;
      db.run('DELETE FROM files WHERE id = ?', row.id);
      fs.rm(path.join(dir, row.id), { force: true, maxRetries: 3 }, () => {});
    }
  }

  return { upload, download, requireOwn, requireAvatar, removeUnused };
}

module.exports = { createFiles };

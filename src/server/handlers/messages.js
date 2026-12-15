'use strict';

const { check, isId, cleanText, RateLimiter } = require('../util');
const { extraOf, TTL } = require('../content');

const MAX_TEXT = 4000;
const MAX_REACTION_KINDS = 30;

function textOf(value) {
  if (value === undefined || value === null) return '';
  check(typeof value === 'string' && value.length <= MAX_TEXT * 2, 'Сообщение слишком длинное');
  const text = cleanText(value);
  check(text.length <= MAX_TEXT, 'Сообщение слишком длинное (максимум 4000 символов)');
  return text;
}
const ENVELOPE = /^e2e1\.[A-Za-z0-9_-]{16,48000}$/;

// Конверт сквозного шифрования: только в личке и вместо всего содержимого сразу.
function sealedOf(request, channel) {
  if (request.enc === undefined || request.enc === null) return null;
  check(channel.kind === 'dm', 'Шифруются только личные чаты');
  check(typeof request.enc === 'string' && ENVELOPE.test(request.enc), 'Неверное зашифрованное сообщение');
  check(!request.text && !request.sticker && !request.media && !request.preview, 'Лишние открытые данные');
  return request.enc;
}

// От опроса серверу нужно только число вариантов: по нему считаются голоса.
function sealedExtra(request) {
  const extra = { e2e: 1 };
  if (request.poll) {
    const { n, multi } = request.poll;
    check(Number.isSafeInteger(n) && n >= 2 && n <= 10, 'В опросе от 2 до 10 вариантов');
    extra.poll = { question: '', options: Array(n).fill(''), multi: multi === true };
  }
  return extra;
}

const sealedRow = (message) => Boolean(message.extra && JSON.parse(message.extra).e2e);

const MAX_SCHEDULED = 30;
const MAX_AHEAD = 365 * 24 * 60 * 60 * 1000;

function messageHandlers(ctx) {
  const { db, model, hub, files, toChannel, revive } = ctx;
  const { canPost } = model;
  const flood = new RateLimiter(10, 10 * 1000); // против спама; на владельца не действует

  const updated = (channel, messageId) =>
    toChannel(channel, { t: 'message_updated', message: model.publicMessage(model.messageRow(messageId)) });

  function post(channel, userId, body, { fileId, reply, extra, ttl, forwardedFrom }, nonce) {
    const now = Date.now();
    const json = Object.keys(extra).length ? JSON.stringify(extra) : null;
    // вопрос опроса тоже находится поиском
    const searchable = extra.e2e ? '' : `${body} ${extra.poll?.question ?? ''}`.trim().toLowerCase();
    revive(channel);
    const { lastInsertRowid } = db.run(
      `INSERT INTO messages (channel_id, user_id, text, text_lower, created_at, file_id, reply_to, extra, expires_at, forwarded_from)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      channel.id, userId, body, searchable, now, fileId, reply, json, ttl ? now + ttl * 1000 : null, forwardedFrom ?? null,
    );
    const message = model.publicMessage(model.messageRow(Number(lastInsertRowid)));
    const event = { t: 'message', message };
    if (nonce !== undefined && nonce !== null) event.nonce = nonce;
    toChannel(channel, event);
    return message;
  }

  function erase(channel, message) {
    db.run('DELETE FROM messages WHERE id = ?', message.id);
    files.removeUnused([message.file_id]);
    // «последнее сообщение» у каждого своё: удалённая у себя переписка не должна всплыть
    for (const userId of model.memberIds(channel.id)) {
      hub.sendUser(userId, {
        t: 'message_deleted', channelId: channel.id, messageId: message.id,
        last: model.lastMessage(channel.id, model.clearedId(channel.id, userId)),
      });
    }
  }

  // Раз в секунду: отправить отложенные, убрать отжившие.
  ctx.tick = () => {
    const now = Date.now();
    for (const item of db.all('SELECT * FROM scheduled WHERE send_at <= ? ORDER BY send_at, id LIMIT 50', now)) {
      db.run('DELETE FROM scheduled WHERE id = ?', item.id);
      const channel = model.channelRow(item.channel_id);
      const user = model.userRow(item.user_id);
      // за это время человека могли заблокировать или убрать из чата
      if (!channel || user.banned === 1 || !model.canAccess(channel, user.id) || !canPost(channel, user.id) || model.blockState(channel, user.id)) continue;
      const data = JSON.parse(item.data);
      if (data.fileId && !db.get('SELECT 1 AS x FROM files WHERE id = ?', data.fileId)) continue;
      if (data.reply && !model.messageRow(data.reply)) data.reply = null;
      post(channel, user.id, item.text, data);
    }
    for (const message of db.all('SELECT * FROM messages WHERE expires_at <= ? LIMIT 100', now)) {
      erase(model.channelRow(message.channel_id), message);
    }
  };

  return {
    scheduled(conn, { channelId }) {
      const channel = model.requireChannel(conn.userId, channelId);
      return {
        items: db.all('SELECT id, send_at, text, data FROM scheduled WHERE user_id = ? AND channel_id = ? ORDER BY send_at, id',
          conn.userId, channel.id).map((r) => ({
          id: r.id, sendAt: r.send_at, ...(JSON.parse(r.data).extra.e2e ? { text: '', enc: r.text } : { text: r.text }),
        })),
      };
    },

    unschedule(conn, { id }) {
      const item = isId(id) ? db.get('SELECT * FROM scheduled WHERE id = ? AND user_id = ?', id, conn.userId) : undefined;
      check(item, 'Отложенное сообщение не найдено', 404);
      db.run('DELETE FROM scheduled WHERE id = ?', item.id);
      files.removeUnused([JSON.parse(item.data).fileId]);
    },

    vote(conn, { messageId, option }) {
      const { message, channel } = model.requireMessage(conn.userId, messageId);
      const poll = message.extra ? JSON.parse(message.extra).poll : null;
      check(poll, 'Это не опрос', 404);
      check(Number.isSafeInteger(option) && option >= 0 && option < poll.options.length, 'Нет такого варианта');
      const removed = db.run('DELETE FROM poll_votes WHERE message_id = ? AND user_id = ? AND option = ?',
        message.id, conn.userId, option).changes;
      if (!removed) {
        if (!poll.multi) db.run('DELETE FROM poll_votes WHERE message_id = ? AND user_id = ?', message.id, conn.userId);
        db.run('INSERT INTO poll_votes (message_id, user_id, option) VALUES (?, ?, ?)', message.id, conn.userId, option);
      }
      updated(channel, message.id);
    },

    history(conn, { channelId, before, limit }) {
      const channel = model.requireChannel(conn.userId, channelId);
      check(before === undefined || before === null || isId(before), 'Неверный параметр before');
      const size = Number.isSafeInteger(limit) ? Math.min(Math.max(limit, 1), 100) : 50;
      const rows = db.all(
        'SELECT * FROM messages WHERE channel_id = ? AND id < ? AND id > ? ORDER BY id DESC LIMIT ?',
        channel.id, before ?? Number.MAX_SAFE_INTEGER, model.clearedId(channel.id, conn.userId), size + 1,
      );
      const hasMore = rows.length > size;
      return { messages: rows.slice(0, size).reverse().map(model.publicMessage), hasMore };
    },

    send(conn, request) {
      const { channelId, text, fileId, replyTo, nonce, sendAt, ttl, forwardOf } = request;
      const channel = model.requireChannel(conn.userId, channelId);
      check(canPost(channel, conn.userId), 'В этом канале пишет только создатель', 403);
      model.checkOpen(channel, conn.userId);
      const envelope = sealedOf(request, channel);
      const body = envelope ?? textOf(text);
      // Пересылка из личного чата идёт заново от пересылающего: сервер расшифровать оригинал не может.
      let source = null;
      if (forwardOf !== undefined && forwardOf !== null) {
        source = model.requireMessage(conn.userId, forwardOf).message;
        check(!source.expires_at, 'Исчезающее сообщение переслать нельзя');
      }
      let file = null;
      if (fileId !== undefined && fileId !== null) {
        file = source && source.file_id === fileId
          ? db.get('SELECT * FROM files WHERE id = ?', fileId)
          : files.requireOwn(conn.userId, fileId);
      }
      const extra = envelope ? sealedExtra(request) : extraOf(request, body, file);
      check(body || file || extra.sticker || extra.poll, 'Пустое сообщение');
      check(ttl === undefined || ttl === null || TTL.has(ttl), 'Неверный срок жизни сообщения');
      check(model.userRow(conn.userId).is_owner === 1 || flood.hit(conn.userId),
        'Слишком часто. Подождите несколько секунд', 429);
      let reply = null;
      if (replyTo !== undefined && replyTo !== null) {
        const target = isId(replyTo) ? model.messageRow(replyTo) : undefined;
        // Только из того же канала: иначе цитатой можно вытащить чужой DM.
        check(target && target.channel_id === channel.id, 'Сообщение для ответа не найдено', 404);
        reply = target.id;
      }
      check(nonce === undefined || nonce === null || typeof nonce === 'number' ||
        (typeof nonce === 'string' && nonce.length <= 100), 'Неверный nonce');

      const data = { fileId: file ? file.id : null, reply, extra, ttl: ttl ?? null };
      if (source) data.forwardedFrom = source.forwarded_from ?? source.user_id;
      if (sendAt !== undefined && sendAt !== null) {
        check(Number.isSafeInteger(sendAt) && sendAt > Date.now() && sendAt < Date.now() + MAX_AHEAD, 'Выберите время в будущем');
        check(db.get('SELECT COUNT(*) AS n FROM scheduled WHERE user_id = ?', conn.userId).n < MAX_SCHEDULED,
          `Отложенных сообщений может быть не больше ${MAX_SCHEDULED}`);
        const { lastInsertRowid } = db.run('INSERT INTO scheduled (user_id, channel_id, send_at, text, data) VALUES (?, ?, ?, ?, ?)',
          conn.userId, channel.id, sendAt, body, JSON.stringify(data));
        return { scheduled: { id: Number(lastInsertRowid), sendAt, text: body } };
      }
      return { message: post(channel, conn.userId, body, data, nonce) };
    },

    forward(conn, { messageId, channelId, nonce }) {
      const { message } = model.requireMessage(conn.userId, messageId);
      const channel = model.requireChannel(conn.userId, channelId);
      check(canPost(channel, conn.userId), 'В этом канале пишет только создатель', 403);
      model.checkOpen(channel, conn.userId);
      check(!message.expires_at, 'Исчезающее сообщение переслать нельзя');
      check(!message.extra || !JSON.parse(message.extra).poll, 'Опрос переслать нельзя');
      check(!sealedRow(message), 'Обновите Loomagram, чтобы переслать это сообщение');
      check(model.userRow(conn.userId).is_owner === 1 || flood.hit(conn.userId),
        'Слишком часто. Подождите несколько секунд', 429);
      revive(channel);
      const { lastInsertRowid } = db.run(
        `INSERT INTO messages (channel_id, user_id, text, text_lower, created_at, file_id, forwarded_from, extra)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
        channel.id, conn.userId, message.text, message.text_lower, Date.now(), message.file_id,
        message.forwarded_from ?? message.user_id, message.extra,
      );
      const sent = model.publicMessage(model.messageRow(Number(lastInsertRowid)));
      toChannel(channel, { t: 'message', message: sent, nonce });
      return { message: sent };
    },

    edit(conn, request) {
      const { messageId, text } = request;
      const { message, channel } = model.requireMessage(conn.userId, messageId);
      check(message.user_id === conn.userId, 'Можно изменять только свои сообщения', 403);
      model.checkOpen(channel, conn.userId);
      const envelope = sealedOf(request, channel);
      check(envelope || !sealedRow(message), 'Это сообщение зашифровано: измените его из обновлённой программы');
      const body = envelope ?? textOf(text);
      check(body || message.file_id, 'Пустое сообщение');
      if (body === message.text) return;
      const extra = message.extra ? JSON.parse(message.extra) : {};
      if (envelope) {
        extra.e2e = 1;
        delete extra.preview; // всё, что было открытым, теперь внутри конверта
        delete extra.sticker;
        delete extra.media;
        delete extra.duration;
      }
      db.run('UPDATE messages SET text = ?, text_lower = ?, edited_at = ?, extra = ? WHERE id = ?',
        body, envelope ? '' : body.toLowerCase(), Date.now(), Object.keys(extra).length ? JSON.stringify(extra) : null, message.id);
      updated(channel, message.id);
    },

    delete(conn, { messageId }) {
      const { message, channel } = model.requireMessage(conn.userId, messageId);
      // Модерирует хозяин сервера, а в группе и канале — ещё и создатель.
      check(message.user_id === conn.userId || model.canManage(channel, conn.userId), 'Недостаточно прав', 403);
      erase(channel, message);
    },

    react(conn, { messageId, emoji }) {
      const { message, channel } = model.requireMessage(conn.userId, messageId);
      model.checkOpen(channel, conn.userId);
      check(typeof emoji === 'string' && emoji.length >= 1 && emoji.length <= 32 &&
        !/[\s\u0000-\u001F\u007F]/.test(emoji) && emoji.isWellFormed(), 'Неверная реакция');
      const removed = db.run('DELETE FROM reactions WHERE message_id = ? AND user_id = ? AND emoji = ?',
        message.id, conn.userId, emoji).changes;
      if (!removed) {
        const kinds = db.all('SELECT DISTINCT emoji FROM reactions WHERE message_id = ?', message.id);
        check(kinds.length < MAX_REACTION_KINDS || kinds.some((k) => k.emoji === emoji),
          'Слишком много разных реакций');
        db.run('INSERT INTO reactions (message_id, user_id, emoji, created_at) VALUES (?, ?, ?, ?)',
          message.id, conn.userId, emoji, Date.now());
      }
      updated(channel, message.id);
    },

    typing(conn, { channelId }) {
      const channel = model.requireChannel(conn.userId, channelId);
      if (!canPost(channel, conn.userId) || model.blockState(channel, conn.userId)) return;
      toChannel(channel, { t: 'typing', channelId: channel.id, userId: conn.userId }, conn.userId);
    },

    read(conn, { channelId, messageId }) {
      const channel = model.requireChannel(conn.userId, channelId);
      check(isId(messageId), 'Неверный номер сообщения');
      const last = db.get('SELECT MAX(id) AS id FROM messages WHERE channel_id = ?', channel.id).id;
      const value = Math.min(messageId, last ?? 0);
      if (value === 0) return;
      // Отметка прочитанного только растёт.
      db.run(
        `INSERT INTO reads (user_id, channel_id, message_id) VALUES (?, ?, ?)
         ON CONFLICT (user_id, channel_id) DO UPDATE SET message_id = MAX(message_id, excluded.message_id)`,
        conn.userId, channel.id, value,
      );
      const saved = db.get('SELECT message_id FROM reads WHERE user_id = ? AND channel_id = ?',
        conn.userId, channel.id).message_id;
      hub.sendUser(conn.userId, { t: 'read', channelId: channel.id, messageId: saved }, conn);
      toChannel(channel, { t: 'peer_read', channelId: channel.id, messageId: saved }, conn.userId);
    },

    search(conn, { query, channelId }) {
      check(typeof query === 'string' && query.length <= 200, 'Неверный поисковый запрос');
      const needle = cleanText(query).toLowerCase();
      const scoped = channelId !== undefined && channelId !== null;
      const channel = scoped ? model.requireChannel(conn.userId, channelId) : null;
      if (!needle) return { messages: [] };
      const rows = channel
        ? db.all('SELECT * FROM messages WHERE channel_id = ? AND id > ? AND instr(text_lower, ?) > 0 ORDER BY id DESC LIMIT 50',
          channel.id, model.clearedId(channel.id, conn.userId), needle)
        : db.all(
          `SELECT m.* FROM messages m JOIN channels c ON c.id = m.channel_id
           WHERE instr(m.text_lower, ?) > 0 AND (c.kind = 'dm' OR c.type IS NOT NULL)
             AND EXISTS (SELECT 1 FROM channel_members cm WHERE cm.channel_id = c.id AND cm.user_id = ?)
             AND m.id > IFNULL((SELECT cleared_id FROM chat_prefs p WHERE p.channel_id = c.id AND p.user_id = ?), 0)
           ORDER BY m.id DESC LIMIT 50`,
          needle, conn.userId, conn.userId,
        );
      return { messages: rows.map(model.publicMessage) };
    },
  };
}

module.exports = { messageHandlers };

'use strict';

const { check, isId, cleanText, RateLimiter } = require('../util');

const MAX_TEXT = 4000;
const MAX_REACTION_KINDS = 30;

function textOf(value) {
  if (value === undefined || value === null) return '';
  check(typeof value === 'string' && value.length <= MAX_TEXT * 2, 'Сообщение слишком длинное');
  const text = cleanText(value);
  check(text.length <= MAX_TEXT, 'Сообщение слишком длинное (максимум 4000 символов)');
  return text;
}

// В канале пишет только тот, кто его создал.
const canPost = (channel, userId) => channel.type !== 'channel' || channel.created_by === userId;

function messageHandlers({ db, model, hub, files, toChannel }) {
  const flood = new RateLimiter(10, 10 * 1000); // против спама; на владельца не действует

  const updated = (channel, messageId) =>
    toChannel(channel, { t: 'message_updated', message: model.publicMessage(model.messageRow(messageId)) });

  return {
    history(conn, { channelId, before, limit }) {
      const channel = model.requireChannel(conn.userId, channelId);
      check(before === undefined || before === null || isId(before), 'Неверный параметр before');
      const size = Number.isSafeInteger(limit) ? Math.min(Math.max(limit, 1), 100) : 50;
      const rows = db.all(
        'SELECT * FROM messages WHERE channel_id = ? AND id < ? ORDER BY id DESC LIMIT ?',
        channel.id, before ?? Number.MAX_SAFE_INTEGER, size + 1,
      );
      const hasMore = rows.length > size;
      return { messages: rows.slice(0, size).reverse().map(model.publicMessage), hasMore };
    },

    send(conn, { channelId, text, fileId, replyTo, nonce }) {
      const channel = model.requireChannel(conn.userId, channelId);
      check(canPost(channel, conn.userId), 'В этом канале пишет только создатель', 403);
      const body = textOf(text);
      const file = fileId === undefined || fileId === null ? null : files.requireOwn(conn.userId, fileId);
      check(body || file, 'Пустое сообщение');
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

      const { lastInsertRowid } = db.run(
        `INSERT INTO messages (channel_id, user_id, text, text_lower, created_at, file_id, reply_to)
         VALUES (?, ?, ?, ?, ?, ?, ?)`,
        channel.id, conn.userId, body, body.toLowerCase(), Date.now(), file ? file.id : null, reply,
      );
      const message = model.publicMessage(model.messageRow(Number(lastInsertRowid)));
      const event = { t: 'message', message };
      if (nonce !== undefined && nonce !== null) event.nonce = nonce;
      toChannel(channel, event);
      return { message };
    },

    edit(conn, { messageId, text }) {
      const { message, channel } = model.requireMessage(conn.userId, messageId);
      check(message.user_id === conn.userId, 'Можно изменять только свои сообщения', 403);
      const body = textOf(text);
      check(body || message.file_id, 'Пустое сообщение');
      if (body === message.text) return;
      db.run('UPDATE messages SET text = ?, text_lower = ?, edited_at = ? WHERE id = ?',
        body, body.toLowerCase(), Date.now(), message.id);
      updated(channel, message.id);
    },

    delete(conn, { messageId }) {
      const { message, channel } = model.requireMessage(conn.userId, messageId);
      // Модерирует хозяин сервера, а в группе и канале — ещё и создатель.
      const moderator = channel.kind !== 'dm' &&
        (model.userRow(conn.userId).is_owner === 1 || channel.created_by === conn.userId);
      check(message.user_id === conn.userId || moderator, 'Недостаточно прав', 403);
      db.run('DELETE FROM messages WHERE id = ?', message.id);
      files.removeUnused([message.file_id]);
      toChannel(channel, {
        t: 'message_deleted', channelId: channel.id, messageId: message.id, last: model.lastMessage(channel.id),
      });
    },

    react(conn, { messageId, emoji }) {
      const { message, channel } = model.requireMessage(conn.userId, messageId);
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
      if (!canPost(channel, conn.userId)) return;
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
    },

    search(conn, { query, channelId }) {
      check(typeof query === 'string' && query.length <= 200, 'Неверный поисковый запрос');
      const needle = cleanText(query).toLowerCase();
      const scoped = channelId !== undefined && channelId !== null;
      const channel = scoped ? model.requireChannel(conn.userId, channelId) : null;
      if (!needle) return { messages: [] };
      const rows = channel
        ? db.all('SELECT * FROM messages WHERE channel_id = ? AND instr(text_lower, ?) > 0 ORDER BY id DESC LIMIT 50',
          channel.id, needle)
        : db.all(
          `SELECT m.* FROM messages m JOIN channels c ON c.id = m.channel_id
           WHERE instr(m.text_lower, ?) > 0 AND (c.kind = 'dm' OR c.type IS NOT NULL)
             AND EXISTS (SELECT 1 FROM channel_members cm WHERE cm.channel_id = c.id AND cm.user_id = ?)
           ORDER BY m.id DESC LIMIT 50`,
          needle, conn.userId,
        );
      return { messages: rows.map(model.publicMessage) };
    },
  };
}

module.exports = { messageHandlers };

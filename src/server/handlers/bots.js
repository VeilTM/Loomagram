'use strict';

/* Боты. Бот — обычный пользователь без почты: входит по ключу (токену сессии) вместо кода из письма. */

const { check, isId, cleanName, checkUsername, randomHex } = require('../util');

const MAX_BOTS = 10;
const COLOR = '#6ec9cb';

// Всё остальное боту закрыто: он не заводит чатов, не пишет первым, не жалуется и не командует сервером.
const BOT_REQUESTS = new Set(['history', 'send', 'edit', 'delete', 'react', 'typing', 'read', 'ping']);

function botHandlers(ctx) {
  const { db, model, hub, auth } = ctx;

  const announce = (userId) => hub.broadcast({ t: 'user', user: model.publicUser(model.userRow(userId)) });

  function person(conn) {
    const user = model.userRow(conn.userId);
    check(user.bot_owner === null, 'Бот не может заводить ботов', 403);
    return user;
  }

  function own(conn, botId) {
    person(conn);
    const bot = isId(botId) ? model.userRow(botId) : undefined;
    check(bot && bot.bot_owner === conn.userId, 'Это не ваш бот', 404);
    return bot;
  }

  /** Старые ключи перестают работать сразу. */
  function disconnect(botId) {
    db.run('DELETE FROM sessions WHERE user_id = ?', botId);
    for (const other of [...(hub.users.get(botId) ?? [])]) other.ws.close(4001, 'token');
  }

  return {
    create_bot(conn, { name, username }) {
      person(conn);
      const title = cleanName(name, 32, 'Имя бота: от 1 до 32 символов');
      const handle = checkUsername(username);
      check(/bot$/i.test(handle), 'Юзернейм бота должен заканчиваться на bot, например weather_bot');
      const lower = handle.toLowerCase();
      check(!db.get('SELECT 1 AS x FROM users WHERE username_lower = ?', lower), 'Этот юзернейм уже занят', 409);
      check(db.get('SELECT COUNT(*) AS n FROM users WHERE bot_owner = ?', conn.userId).n < MAX_BOTS,
        `Ботов может быть не больше ${MAX_BOTS}`);
      const { lastInsertRowid } = db.run(
        `INSERT INTO users (username, username_lower, display_name, pass_salt, pass_hash, color, bot_owner, created_at)
         VALUES (?, ?, ?, x'', x'', ?, ?, ?)`,
        handle, lower, title, COLOR, conn.userId, Date.now(),
      );
      const id = Number(lastInsertRowid);
      announce(id);
      return { bot: model.publicUser(model.userRow(id)), token: auth.createSession(id) };
    },

    my_bots(conn) {
      return { bots: db.all('SELECT * FROM users WHERE bot_owner = ? ORDER BY id', conn.userId).map(model.publicUser) };
    },

    bot_token(conn, { botId }) {
      const bot = own(conn, botId);
      check(!bot.banned, 'Бот заблокирован', 403);
      disconnect(bot.id);
      return { token: auth.createSession(bot.id) };
    },

    // Сообщения бота остаются, поэтому запись не стирается: у неё просто больше нет ни хозяина, ни ключа.
    delete_bot(conn, { botId }) {
      const bot = own(conn, botId);
      disconnect(bot.id);
      db.run('DELETE FROM channel_members WHERE user_id = ? AND channel_id IN (SELECT id FROM channels WHERE type IS NOT NULL)', bot.id);
      db.run('UPDATE users SET banned = 1, bot_owner = 0, username_lower = ?, username = ? WHERE id = ?',
        `deleted_${randomHex(6)}`, `deleted_${bot.id}`, bot.id);
      announce(bot.id);
    },

    add_bot(conn, { channelId, userId }) {
      const row = isId(channelId) ? model.channelRow(channelId) : undefined;
      check(row && row.type && model.isMember(row.id, conn.userId), 'Группа или канал не найдены', 404);
      check(model.canManage(row, conn.userId), 'Добавлять ботов могут только администраторы чата', 403);
      const bot = isId(userId) ? model.userRow(userId) : undefined;
      check(bot && bot.bot_owner !== null && !bot.banned, 'Бот не найден', 404);
      db.run('INSERT OR IGNORE INTO channel_members (channel_id, user_id) VALUES (?, ?)', row.id, bot.id);
      for (const id of model.memberIds(row.id)) hub.sendUser(id, { t: 'channel', channel: model.publicChannel(row, id) });
    },
  };
}

module.exports = { botHandlers, BOT_REQUESTS };

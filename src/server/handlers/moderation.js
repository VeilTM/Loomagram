'use strict';

const { check, isId } = require('../util');

/** Блокировка пользователей владельцем: сервер открыт всему интернету. */
function moderationHandlers({ db, model, hub, files, toChannel }) {
  function target(conn, userId) {
    check(model.userRow(conn.userId).is_owner === 1, 'Это может только владелец сервера', 403);
    const user = isId(userId) ? model.userRow(userId) : undefined;
    check(user, 'Пользователь не найден', 404);
    check(user.is_owner !== 1, 'Владельца заблокировать нельзя', 403);
    return user;
  }

  const announce = (userId) =>
    hub.broadcast({ t: 'user', user: model.publicUser(model.userRow(userId)) });

  function removeMessages(userId) {
    const rows = db.all('SELECT id, channel_id, file_id FROM messages WHERE user_id = ?', userId);
    db.run('DELETE FROM messages WHERE user_id = ?', userId);
    for (const row of rows) {
      toChannel(model.channelRow(row.channel_id), {
        t: 'message_deleted', channelId: row.channel_id, messageId: row.id, last: model.lastMessage(row.channel_id),
      });
    }
    files.removeUnused(rows.map((row) => row.file_id));
  }

  return {
    ban(conn, { userId, purge }) {
      const user = target(conn, userId);
      db.tx(() => {
        db.run('UPDATE users SET banned = 1 WHERE id = ?', user.id);
        db.run('DELETE FROM sessions WHERE user_id = ?', user.id);
        if (user.reg_ip) db.run('INSERT OR REPLACE INTO banned_ips (ip, user_id) VALUES (?, ?)', user.reg_ip, user.id);
      });
      // 4001 отправляет клиента на экран входа, где он увидит, что заблокирован.
      for (const other of [...(hub.users.get(user.id) ?? [])]) other.ws.close(4001, 'banned');
      if (purge === true) removeMessages(user.id);
      announce(user.id);
    },

    unban(conn, { userId }) {
      const user = target(conn, userId);
      db.run('UPDATE users SET banned = 0 WHERE id = ?', user.id);
      db.run('DELETE FROM banned_ips WHERE user_id = ?', user.id);
      announce(user.id);
    },
  };
}

module.exports = { moderationHandlers };

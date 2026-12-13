'use strict';

const { check, isId } = require('../util');

/** Блокировка пользователей командой сервера: сервер открыт всему интернету. */
function moderationHandlers(ctx) {
  const { db, model, hub, files, toChannel } = ctx;

  // Администратора может тронуть только владелец, владельца — никто.
  function allowed(staff, user) {
    check(model.isStaff(staff), 'Это может только команда сервера', 403);
    check(user.is_owner !== 1, 'Владельца заблокировать нельзя', 403);
    check(user.is_admin !== 1 || staff.is_owner === 1, 'Администратора может заблокировать только владелец', 403);
  }

  function target(conn, userId) {
    const staff = model.userRow(conn.userId);
    check(model.isStaff(staff), 'Это может только команда сервера', 403);
    const user = isId(userId) ? model.userRow(userId) : undefined;
    check(user, 'Пользователь не найден', 404);
    allowed(staff, user);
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

  // forever — за запрещённое (наркотики и подобное): такой бан снимает только владелец.
  function ban(staff, user, purge, forever = false) {
    allowed(staff, user);
    db.tx(() => {
        db.run('UPDATE users SET banned = 1, banned_forever = MAX(banned_forever, ?) WHERE id = ?', forever ? 1 : 0, user.id);
        db.run('DELETE FROM sessions WHERE user_id = ?', user.id);
        if (user.reg_ip) db.run('INSERT OR REPLACE INTO banned_ips (ip, user_id) VALUES (?, ?)', user.reg_ip, user.id);
      });
    // 4001 отправляет клиента на экран входа, где он увидит, что заблокирован.
      for (const other of [...(hub.users.get(user.id) ?? [])]) other.ws.close(4001, 'banned');
    if (purge === true) removeMessages(user.id);
    announce(user.id);
    // вместе с хозяином выключаются его боты
    for (const bot of db.all('SELECT id FROM users WHERE bot_owner = ? AND banned = 0', user.id)) {
      db.run('UPDATE users SET banned = 1 WHERE id = ?', bot.id);
      db.run('DELETE FROM sessions WHERE user_id = ?', bot.id);
      for (const other of [...(hub.users.get(bot.id) ?? [])]) other.ws.close(4001, 'banned');
      announce(bot.id);
    }
  }
  ctx.ban = ban; // этим же пользуется разбор жалоб

  return {
    ban(conn, { userId, purge }) {
      ban(model.userRow(conn.userId), target(conn, userId), purge === true);
    },

    unban(conn, { userId }) {
      const user = target(conn, userId);
      check(!user.banned_forever || model.userRow(conn.userId).is_owner === 1, 'Вечный бан может снять только владелец', 403);
      db.run('UPDATE users SET banned = 0, banned_forever = 0 WHERE id = ?', user.id);
      db.run('DELETE FROM banned_ips WHERE user_id = ?', user.id);
      announce(user.id);
    },
  };
}

module.exports = { moderationHandlers };

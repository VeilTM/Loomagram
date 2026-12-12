'use strict';

const { check, isId, cleanName } = require('../util');

const MAX_CHANNELS = 200;

function channelHandlers({ db, model, hub, files, voice, toChannel }) {
  /** Событие channel: lastReadId и unread у каждого получателя свои. */
  const announce = (row, userIds) => {
    for (const userId of userIds) {
      hub.sendUser(userId, { t: 'channel', channel: model.publicChannel(row, userId) });
    }
  };

  return {
    create_channel(conn, { name, kind }) {
      check(model.userRow(conn.userId).is_owner === 1, 'Каналы создаёт только владелец сервера', 403);
      check(kind === 'text' || kind === 'voice', 'Неверный тип канала');
      const title = cleanName(name, 48, 'Название канала: от 1 до 48 символов');
      const { n } = db.get("SELECT COUNT(*) AS n FROM channels WHERE kind != 'dm'");
      check(n < MAX_CHANNELS, 'Слишком много каналов');
      const { lastInsertRowid } = db.run(
        'INSERT INTO channels (name, kind, created_by, created_at) VALUES (?, ?, ?, ?)',
        title, kind, conn.userId, Date.now(),
      );
      const row = model.channelRow(Number(lastInsertRowid));
      announce(row, hub.users.keys());
      return { channel: model.publicChannel(row, conn.userId) };
    },

    delete_channel(conn, { channelId }) {
      const channel = model.requireChannel(conn.userId, channelId);
      check(channel.kind !== 'dm', 'Личный чат удалить нельзя', 403);
      check(channel.created_by === conn.userId || model.userRow(conn.userId).is_owner === 1,
        'Удалить канал может только создатель или владелец сервера', 403);
      const fileIds = db.all('SELECT file_id FROM messages WHERE channel_id = ? AND file_id IS NOT NULL', channel.id)
        .map((row) => row.file_id);
      voice.drop(channel.id);
      db.run('DELETE FROM channels WHERE id = ?', channel.id); // сообщения и отметки уходят каскадом
      files.removeUnused(fileIds);
      toChannel(channel, { t: 'channel_deleted', channelId: channel.id });
    },

    open_dm(conn, { userId }) {
      check(isId(userId) && model.userRow(userId), 'Пользователь не найден', 404);
      const members = [...new Set([conn.userId, userId])].sort((a, b) => a - b);
      const key = `${members[0]}:${members[members.length - 1]}`;
      let row = db.get('SELECT * FROM channels WHERE dm_key = ?', key);
      if (!row) {
        db.tx(() => {
          const { lastInsertRowid } = db.run(
            "INSERT INTO channels (name, kind, created_by, dm_key, created_at) VALUES ('', 'dm', ?, ?, ?)",
            conn.userId, key, Date.now(),
          );
          for (const member of members) {
            db.run('INSERT INTO channel_members (channel_id, user_id) VALUES (?, ?)', Number(lastInsertRowid), member);
          }
        });
        row = db.get('SELECT * FROM channels WHERE dm_key = ?', key);
      }
      announce(row, members);
      return { channel: model.publicChannel(row, conn.userId) };
    },

    set_profile(conn, { displayName, avatarFileId, color }) {
      const user = model.userRow(conn.userId);
      const name = displayName === undefined
        ? user.display_name
        : cleanName(displayName, 32, 'Имя: от 1 до 32 символов');
      let avatar = user.avatar_file_id;
      if (avatarFileId !== undefined) {
        if (avatarFileId !== null && avatarFileId !== avatar) files.requireAvatar(conn.userId, avatarFileId);
        avatar = avatarFileId;
      }
      check(color === undefined || (typeof color === 'string' && /^#[0-9a-fA-F]{6}$/.test(color)), 'Неверный цвет');
      db.run('UPDATE users SET display_name = ?, avatar_file_id = ?, color = ? WHERE id = ?',
        name, avatar, color ?? user.color, user.id);
      if (user.avatar_file_id !== avatar) files.removeUnused([user.avatar_file_id]);
      const result = model.publicUser(model.userRow(user.id));
      hub.broadcast({ t: 'user', user: result });
      return { user: result };
    },
  };
}

module.exports = { channelHandlers };

'use strict';

const { check, isId, cleanName, checkUsername } = require('../util');

const MAX_OWN_CHATS = 20;
const MAX_CHATS = 500;
const TYPES = new Set(['group', 'channel']);

function channelHandlers({ db, model, hub, files, voice }) {
  /** Событие channel: lastReadId и unread у каждого получателя свои. */
  const announce = (row, userIds) => {
    for (const userId of userIds) {
      hub.sendUser(userId, { t: 'channel', channel: model.publicChannel(row, userId) });
    }
  };

  const isHost = (userId) => model.userRow(userId).is_owner === 1;

  /** Группа или канал: найти и вступить может любой. */
  function requireChat(channelId) {
    const row = isId(channelId) ? model.channelRow(channelId) : undefined;
    check(row && row.type, 'Группа или канал не найдены', 404);
    return row;
  }

  const addMember = (channelId, userId) =>
    db.run('INSERT OR IGNORE INTO channel_members (channel_id, user_id) VALUES (?, ?)', channelId, userId);

  return {
    create_chat(conn, { type, name }) {
      check(TYPES.has(type), 'Выберите, что создать: группу или канал');
      const title = cleanName(name, 48, 'Название: от 1 до 48 символов');
      const own = db.get('SELECT COUNT(*) AS n FROM channels WHERE type IS NOT NULL AND created_by = ?', conn.userId).n;
      check(own < MAX_OWN_CHATS, `Можно создать не больше ${MAX_OWN_CHATS} групп и каналов`);
      check(db.get('SELECT COUNT(*) AS n FROM channels WHERE type IS NOT NULL').n < MAX_CHATS,
        'На сервере слишком много групп и каналов');
      const id = db.tx(() => {
        const channelId = Number(db.run(
          "INSERT INTO channels (name, kind, type, created_by, created_at) VALUES (?, 'text', ?, ?, ?)",
          title, type, conn.userId, Date.now(),
        ).lastInsertRowid);
        addMember(channelId, conn.userId);
        return channelId;
      });
      const row = model.channelRow(id);
      announce(row, [conn.userId]);
      return { channel: model.publicChannel(row, conn.userId) };
    },

    find_chats(conn) {
      const rows = db.all(
        `SELECT c.id, c.name, c.type, c.created_by, COUNT(m.user_id) AS count, MAX(m.user_id = ?) AS joined
         FROM channels c JOIN channel_members m ON m.channel_id = c.id
         WHERE c.type IS NOT NULL GROUP BY c.id ORDER BY count DESC, c.id`,
        conn.userId,
      );
      return {
        chats: rows.map((row) => ({
          id: row.id, name: row.name, kind: row.type, ownerId: row.created_by, count: row.count,
          joined: row.joined === 1,
        })),
      };
    },

    join_chat(conn, { channelId }) {
      const row = requireChat(channelId);
      addMember(row.id, conn.userId);
      announce(row, model.memberIds(row.id));
      return { channel: model.publicChannel(row, conn.userId), voice: voice.snapshot(conn.userId) };
    },

    leave_chat(conn, { channelId }) {
      const row = requireChat(channelId);
      check(model.isMember(row.id, conn.userId), 'Группа или канал не найдены', 404);
      check(row.created_by !== conn.userId, 'Создатель не может выйти, но может удалить для всех');
      voice.expel(conn.userId, [row.id]);
      db.run('DELETE FROM channel_members WHERE channel_id = ? AND user_id = ?', row.id, conn.userId);
      hub.sendUser(conn.userId, { t: 'channel_deleted', channelId: row.id });
      announce(row, model.memberIds(row.id));
    },

    delete_channel(conn, { channelId }) {
      const row = isId(channelId) ? model.channelRow(channelId) : undefined;
      check(row && (row.type || model.canAccess(row, conn.userId)), 'Группа или канал не найдены', 404);
      check(row.kind !== 'dm', 'Личный чат удалить нельзя', 403);
      check(row.created_by === conn.userId || isHost(conn.userId), 'Удалить может только создатель', 403);
      const members = model.memberIds(row.id);
      const fileIds = db.all('SELECT file_id FROM messages WHERE channel_id = ? AND file_id IS NOT NULL', row.id)
        .map((message) => message.file_id);
      voice.drop(row.id);
      db.run('DELETE FROM channels WHERE id = ?', row.id); // сообщения, участники и отметки уходят каскадом
      files.removeUnused(fileIds);
      for (const userId of members) hub.sendUser(userId, { t: 'channel_deleted', channelId: row.id });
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

    set_profile(conn, { displayName, avatarFileId, color, username }) {
      const user = model.userRow(conn.userId);
      const handle = username === undefined ? user.username : checkUsername(username);
      const taken = db.get('SELECT 1 AS x FROM users WHERE username_lower = ? AND id != ?', handle.toLowerCase(), user.id);
      check(!taken, 'Этот юзернейм уже занят');
      const name = displayName === undefined
        ? user.display_name
        : cleanName(displayName, 32, 'Имя: от 1 до 32 символов');
      let avatar = user.avatar_file_id;
      if (avatarFileId !== undefined) {
        if (avatarFileId !== null && avatarFileId !== avatar) files.requireAvatar(conn.userId, avatarFileId);
        avatar = avatarFileId;
      }
      check(color === undefined || (typeof color === 'string' && /^#[0-9a-fA-F]{6}$/.test(color)), 'Неверный цвет');
      db.run('UPDATE users SET display_name = ?, avatar_file_id = ?, color = ?, username = ?, username_lower = ? WHERE id = ?',
        name, avatar, color ?? user.color, handle, handle.toLowerCase(), user.id);
      if (user.avatar_file_id !== avatar) files.removeUnused([user.avatar_file_id]);
      const result = model.publicUser(model.userRow(user.id));
      hub.broadcast({ t: 'user', user: result });
      return { user: result };
    },
  };
}

module.exports = { channelHandlers };

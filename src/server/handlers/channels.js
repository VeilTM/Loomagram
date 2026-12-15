'use strict';

const { check, isId, cleanName, checkUsername, randomHex } = require('../util');

const MAX_OWN_CHATS = 20;
const MAX_CHATS = 500;
const TYPES = new Set(['group', 'channel']);

function channelHandlers({ db, model, hub, files, voice, escrow }) {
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

  function enter(row, userId) {
    addMember(row.id, userId);
    announce(row, model.memberIds(row.id));
    return { channel: model.publicChannel(row, userId), voice: voice.snapshot(userId) };
  }

  return {
    create_chat(conn, { type, name, private: closed }) {
      check(TYPES.has(type), 'Выберите, что создать: группу или канал');
      const title = cleanName(name, 48, 'Название: от 1 до 48 символов');
      const own = db.get('SELECT COUNT(*) AS n FROM channels WHERE type IS NOT NULL AND created_by = ?', conn.userId).n;
      check(own < MAX_OWN_CHATS, `Можно создать не больше ${MAX_OWN_CHATS} групп и каналов`);
      check(db.get('SELECT COUNT(*) AS n FROM channels WHERE type IS NOT NULL').n < MAX_CHATS,
        'На сервере слишком много групп и каналов');
      const id = db.tx(() => {
        const channelId = Number(db.run(
          "INSERT INTO channels (name, kind, type, created_by, created_at, private) VALUES (?, 'text', ?, ?, ?, ?)",
          title, type, conn.userId, Date.now(), closed === true ? 1 : 0,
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
         WHERE c.type IS NOT NULL GROUP BY c.id HAVING c.private = 0 OR joined = 1 ORDER BY count DESC, c.id`,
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
      // закрытый чат для посторонних неотличим от несуществующего
      check(row.private !== 1 || model.isMember(row.id, conn.userId), 'Группа или канал не найдены', 404);
      return enter(row, conn.userId);
    },

    join_invite(conn, { code }) {
      const row = typeof code === 'string' && /^[0-9a-f]{16}$/.test(code)
        ? db.get('SELECT * FROM channels WHERE invite_code = ?', code) : undefined;
      check(row && row.type, 'Приглашение недействительно', 404);
      return enter(row, conn.userId);
    },

    chat_invite(conn, { channelId, reset }) {
      const row = requireChat(channelId);
      check(model.canManage(row, conn.userId), 'Приглашать по ссылке могут только администраторы', 403);
      let code = row.invite_code;
      if (!code || reset === true) {
        code = randomHex(8);
        db.run('UPDATE channels SET invite_code = ? WHERE id = ?', code, row.id);
      }
      return { code };
    },

    set_private(conn, { channelId, value }) {
      const row = requireChat(channelId);
      check(row.created_by === conn.userId || isHost(conn.userId), 'Это может только создатель', 403);
      db.run('UPDATE channels SET private = ? WHERE id = ?', value === true ? 1 : 0, row.id);
      announce(model.channelRow(row.id), model.memberIds(row.id));
    },

    set_chat_admin(conn, { channelId, userId, value }) {
      const row = requireChat(channelId);
      check(row.created_by === conn.userId || isHost(conn.userId), 'Назначать администраторов может только создатель', 403);
      check(isId(userId) && model.isMember(row.id, userId), 'Этого человека нет в чате', 404);
      db.run('UPDATE channel_members SET admin = ? WHERE channel_id = ? AND user_id = ?', value === true ? 1 : 0, row.id, userId);
      announce(row, model.memberIds(row.id));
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
      db.run('UPDATE chat_prefs SET hidden = 0 WHERE user_id = ? AND channel_id = ?', conn.userId, row.id);
      // Заблокированный не должен подсовывать пустой чат, а удаливший переписку — получать её обратно без сообщений.
      announce(row, members.filter((id) => id === conn.userId
        || (!model.hasBlocked(id, conn.userId) && !model.isHidden(row.id, id))));
      return { channel: model.publicChannel(row, conn.userId) };
    },

    // Убрать личку из своего списка вместе со своей копией переписки. У собеседника всё остаётся.
    clear_dm(conn, { channelId }) {
      const row = model.requireChannel(conn.userId, channelId);
      check(row.kind === 'dm' && model.memberIds(row.id).length === 2, 'Удалить у себя можно только личный чат', 403);
      const last = db.get('SELECT IFNULL(MAX(id), 0) AS id FROM messages WHERE channel_id = ?', row.id).id;
      voice.expel(conn.userId, [row.id]);
      db.tx(() => {
        db.run(`INSERT INTO chat_prefs (user_id, channel_id, hidden, cleared_id) VALUES (?, ?, 1, ?)
                ON CONFLICT (user_id, channel_id) DO UPDATE SET hidden = 1, cleared_id = excluded.cleared_id, pinned = 0`,
          conn.userId, row.id, last);
        db.run(`INSERT INTO reads (user_id, channel_id, message_id) SELECT ?, ?, ? WHERE ? > 0
                ON CONFLICT (user_id, channel_id) DO UPDATE SET message_id = MAX(message_id, excluded.message_id)`,
          conn.userId, row.id, last, last);
        db.run('DELETE FROM scheduled WHERE user_id = ? AND channel_id = ?', conn.userId, row.id);
      });
      hub.sendUser(conn.userId, { t: 'channel_deleted', channelId: row.id });
    },

    set_block(conn, { userId, value }) {
      check(isId(userId) && userId !== conn.userId && model.userRow(userId), 'Пользователь не найден', 404);
      if (value === true) {
        db.run('INSERT OR IGNORE INTO blocks (user_id, blocked_id) VALUES (?, ?)', conn.userId, userId);
        const key = [conn.userId, userId].sort((a, b) => a - b).join(':');
        const dm = db.get('SELECT id FROM channels WHERE dm_key = ?', key);
        if (dm) voice.close(dm.id);
      } else {
        db.run('DELETE FROM blocks WHERE user_id = ? AND blocked_id = ?', conn.userId, userId);
      }
      hub.sendUser(conn.userId, { t: 'blocks', users: model.blockedBy(conn.userId) });
    },

    pin(conn, { channelId, messageId }) {
      const row = model.requireChannel(conn.userId, channelId);
      model.checkOpen(row, conn.userId);
      check(row.kind === 'dm' || model.canManage(row, conn.userId), 'Закреплять могут только администраторы', 403);
      let pinned = null;
      if (messageId !== null) {
        const message = isId(messageId) ? model.messageRow(messageId) : undefined;
        check(message && message.channel_id === row.id, 'Сообщение не найдено', 404);
        pinned = message.id;
      }
      db.run('UPDATE channels SET pinned_id = ? WHERE id = ?', pinned, row.id);
      announce(model.channelRow(row.id), model.memberIds(row.id));
    },

    // Отключение уведомлений, закреп чата и своя папка — личные настройки, другим их не видно.
    set_prefs(conn, { channelId, muted, pinned, folder }) {
      const row = model.requireChannel(conn.userId, channelId);
      const now = db.get('SELECT * FROM chat_prefs WHERE user_id = ? AND channel_id = ?', conn.userId, row.id);
      const name = folder === undefined ? now?.folder ?? ''
        : folder === '' ? '' : cleanName(folder, 20, 'Название папки: до 20 символов');
      const flag = (value, old) => (value === undefined ? old ?? 0 : value === true ? 1 : 0);
      const next = { muted: flag(muted, now?.muted), pinned: flag(pinned, now?.pinned), folder: name };
      db.run(`INSERT INTO chat_prefs (user_id, channel_id, muted, pinned, folder) VALUES (?, ?, ?, ?, ?)
              ON CONFLICT (user_id, channel_id) DO UPDATE SET muted = excluded.muted, pinned = excluded.pinned, folder = excluded.folder`,
        conn.userId, row.id, next.muted, next.pinned, next.folder);
      hub.sendUser(conn.userId, {
        t: 'prefs', channelId: row.id, muted: next.muted === 1, pinned: next.pinned === 1, folder: next.folder,
      });
    },

    // Открытый ключ для сквозного шифрования. Сменить его можно только осознанно: старую переписку новый не откроет.
    e2e_publish(conn, { key, replace }) {
      check(typeof key === 'string' && /^[A-Za-z0-9_-]{43}$/.test(key), 'Неверный ключ шифрования');
      const current = model.userRow(conn.userId).e2e_key;
      if (current === key) return {};
      check(!current || replace === true, 'Ключ уже есть: введите код восстановления', 409);
      db.run('UPDATE users SET e2e_key = ? WHERE id = ?', key, conn.userId);
      hub.broadcast({ t: 'user', user: model.publicUser(model.userRow(conn.userId)) });
      return {};
    },

    // Секрет ключа шифрования: человек получает его сам при входе с любого устройства.
    e2e_escrow_get(conn) {
      return { secret: escrow.get(conn.userId) };
    },

    e2e_escrow_put(conn, { secret, replace }) {
      check(typeof secret === 'string' && /^[0-9A-Z]{28}$/.test(secret), 'Неверный секрет ключа');
      return { stored: escrow.put(conn.userId, secret, replace === true) };
    },

    set_profile(conn, { displayName, avatarFileId, color, username, status }) {
      check(status === undefined || (typeof status === 'string' && status.length <= 200), 'Статус: до 70 символов');
      const about = status === undefined ? undefined : status.replace(/\s+/g, ' ').trim() === ''
        ? '' : cleanName(status, 70, 'Статус: до 70 символов');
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
      db.run('UPDATE users SET display_name = ?, avatar_file_id = ?, color = ?, username = ?, username_lower = ?, status = ? WHERE id = ?',
        name, avatar, color ?? user.color, handle, handle.toLowerCase(), about ?? user.status, user.id);
      if (user.avatar_file_id !== avatar) files.removeUnused([user.avatar_file_id]);
      const result = model.publicUser(model.userRow(user.id));
      hub.broadcast({ t: 'user', user: result });
      return { user: result };
    },
  };
}

module.exports = { channelHandlers };

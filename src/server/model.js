'use strict';

const { check, isId } = require('./util');

/** Чтение из БД в формы из контракта и проверки доступа. */
function createModel(db, hub) {
  const userRow = (id) => db.get('SELECT * FROM users WHERE id = ?', id);

  const publicUser = (row) => ({
    id: row.id,
    username: row.username,
    displayName: row.display_name,
    avatarFileId: row.avatar_file_id,
    color: row.color,
    online: hub.isOnline(row.id),
    status: row.status,
    lastSeen: row.last_seen,
    isOwner: row.is_owner === 1,
    isAdmin: row.is_admin === 1,
    banned: row.banned === 1,
    bannedForever: row.banned_forever === 1,
    isBot: row.bot_owner !== null,
    e2eKey: row.e2e_key,
  });

  /* Зашифрованное сообщение сервер прочитать не может: отдаёт конверт как есть, в поле enc. */
  const sealed = (row) => Boolean(row.extra && JSON.parse(row.extra).e2e);
  const textOf = (row, max) => (sealed(row) ? { text: '', enc: row.text } : { text: max ? row.text.slice(0, max) : row.text });

  /** Команда сервера: владелец и администраторы. */
  const isStaff = (row) => row.is_owner === 1 || row.is_admin === 1;

  const listUsers = () => db.all('SELECT * FROM users ORDER BY id').map(publicUser);

  const memberIds = (channelId) =>
    db.all('SELECT user_id FROM channel_members WHERE channel_id = ? ORDER BY user_id', channelId)
      .map((row) => row.user_id);

  const isMember = (channelId, userId) =>
    db.get('SELECT 1 AS x FROM channel_members WHERE channel_id = ? AND user_id = ?', channelId, userId) !== undefined;

  const isChatAdmin = (channelId, userId) =>
    db.get('SELECT 1 AS x FROM channel_members WHERE channel_id = ? AND user_id = ? AND admin = 1', channelId, userId) !== undefined;

  /** Создатель, назначенные им администраторы и хозяин сервера. */
  const canManage = (channel, userId) => channel.kind !== 'dm'
    && (channel.created_by === userId || isChatAdmin(channel.id, userId) || userRow(userId).is_owner === 1);

  // В канале пишут только создатель и администраторы.
  const canPost = (channel, userId) =>
    channel.type !== 'channel' || channel.created_by === userId || isChatAdmin(channel.id, userId);

  // Чат без type и не личный — общий чат прошлых версий: он скрыт от всех.
  const canAccess = (channel, userId) =>
    (channel.kind === 'dm' || channel.type !== null) && isMember(channel.id, userId);

  /** Кого этот человек заблокировал. */
  const blockedBy = (userId) =>
    db.all('SELECT blocked_id FROM blocks WHERE user_id = ? ORDER BY blocked_id', userId).map((r) => r.blocked_id);

  const hasBlocked = (userId, otherId) =>
    db.get('SELECT 1 AS x FROM blocks WHERE user_id = ? AND blocked_id = ?', userId, otherId) !== undefined;

  /** Личка с блокировкой: 'me' — заблокировал сам, 'them' — заблокировали его. */
  function blockState(channel, userId) {
    if (channel.kind !== 'dm') return null;
    const peer = memberIds(channel.id).find((id) => id !== userId);
    if (peer === undefined) return null;
    if (hasBlocked(userId, peer)) return 'me';
    return hasBlocked(peer, userId) ? 'them' : null;
  }

  function checkOpen(channel, userId) {
    const state = blockState(channel, userId);
    check(state !== 'me', 'Вы заблокировали этого человека. Чтобы писать и звонить, разблокируйте его', 403);
    check(state !== 'them', 'Этот человек ограничил вам сообщения и звонки', 403);
  }

  /** До какого сообщения человек удалил переписку у себя. */
  const clearedId = (channelId, userId) =>
    db.get('SELECT cleared_id FROM chat_prefs WHERE user_id = ? AND channel_id = ?', userId, channelId)?.cleared_id ?? 0;

  const isHidden = (channelId, userId) =>
    db.get('SELECT 1 AS x FROM chat_prefs WHERE user_id = ? AND channel_id = ? AND hidden = 1', userId, channelId) !== undefined;

  /** Последнее сообщение для списка чатов. */
  function lastMessage(channelId, after = 0) {
    const row = db.get(
      `SELECT m.id, m.user_id, m.text, m.created_at, m.extra, f.name AS file_name
       FROM messages m LEFT JOIN files f ON f.id = m.file_id
       WHERE m.channel_id = ? AND m.id > ? ORDER BY m.id DESC LIMIT 1`,
      channelId, after,
    );
    if (!row) return null;
    return {
      id: row.id,
      userId: row.user_id,
      ...textOf(row, 200),
      fileName: sealed(row) ? null : row.file_name ?? null,
      label: labelOf(row.extra),
      createdAt: row.created_at,
    };
  }

  function labelOf(json) {
    const extra = json ? JSON.parse(json) : {};
    if (extra.sticker) return 'Стикер';
    if (extra.poll) return `Опрос: ${extra.poll.question}`.slice(0, 200);
    if (extra.media) return extra.media === 'voice' ? 'Голосовое сообщение' : 'Кружок';
    return null;
  }

  const channelRow = (id) => db.get('SELECT * FROM channels WHERE id = ?', id);

  /** Канал, видимый пользователю. Чужой DM неотличим от несуществующего. */
  function requireChannel(userId, channelId) {
    const channel = isId(channelId) ? channelRow(channelId) : undefined;
    check(channel && canAccess(channel, userId), 'Канал не найден', 404);
    return channel;
  }

  // «@юзернейм» целиком: @carl не считается внутри @carlos.
  const mentioned = (text, username) =>
    new RegExp(`(^|[^\\p{L}\\p{N}_.-])@${username.replace(/[.\\-]/g, '\\$&')}(?![\\p{L}\\p{N}_-])`, 'iu').test(text);

  function mentionCount(channelId, userId, after) {
    const { username } = userRow(userId);
    return db.all(
      `SELECT text FROM messages WHERE channel_id = ? AND id > ? AND user_id != ? AND instr(text, '@') > 0
       ORDER BY id DESC LIMIT 100`,
      channelId, after, userId,
    ).filter((m) => mentioned(m.text, username)).length;
  }

  function pinnedMessage(row) {
    const message = row.pinned_id
      ? db.get(`SELECT m.id, m.user_id, m.text, m.extra, f.name AS file_name FROM messages m LEFT JOIN files f ON f.id = m.file_id
                WHERE m.id = ? AND m.channel_id = ?`, row.pinned_id, row.id)
      : undefined;
    return message
      ? { id: message.id, userId: message.user_id, ...textOf(message, 200), fileName: message.file_name ?? null }
      : null;
  }

  function publicChannel(row, userId) {
    const cleared = clearedId(row.id, userId);
    const last = lastMessage(row.id, cleared);
    const read = db.get('SELECT message_id FROM reads WHERE user_id = ? AND channel_id = ?', userId, row.id);
    const lastReadId = read ? read.message_id : null;
    const unread = db.get(
      'SELECT COUNT(*) AS n FROM messages WHERE channel_id = ? AND id > ? AND user_id != ?',
      row.id, Math.max(lastReadId ?? 0, cleared), userId,
    ).n;
    const kind = row.kind === 'dm' ? 'dm' : row.type;
    const members = memberIds(row.id);
    // Кто подписан на канал, видят только его создатель и хозяин сервера.
    const hidden = kind === 'channel' && !canManage(row, userId);
    const peerReadId = db.get('SELECT MAX(message_id) AS id FROM reads WHERE channel_id = ? AND user_id != ?', row.id, userId).id;
    const prefs = db.get('SELECT * FROM chat_prefs WHERE user_id = ? AND channel_id = ?', userId, row.id);
    return {
      peerReadId: peerReadId ?? null,
      pinnedMessage: row.pinned_id > cleared ? pinnedMessage(row) : null,
      muted: prefs?.muted === 1,
      pinned: prefs?.pinned === 1,
      folder: prefs?.folder ?? '',
      mentions: mentionCount(row.id, userId, Math.max(lastReadId ?? 0, cleared)),
      private: row.private === 1,
      admins: db.all('SELECT user_id FROM channel_members WHERE channel_id = ? AND admin = 1 ORDER BY user_id', row.id).map((r) => r.user_id),
      id: row.id,
      name: row.name,
      kind,
      members: hidden ? [userId] : members,
      count: members.length,
      createdBy: row.created_by,
      lastMessageId: last ? last.id : null,
      lastReadId,
      unread,
      last,
    };
  }

  const listChannels = (userId) =>
    db.all(
      `SELECT c.* FROM channels c JOIN channel_members m ON m.channel_id = c.id AND m.user_id = ?
       LEFT JOIN chat_prefs p ON p.channel_id = c.id AND p.user_id = m.user_id
       WHERE (c.kind = 'dm' OR c.type IS NOT NULL) AND IFNULL(p.hidden, 0) = 0 ORDER BY c.id`,
      userId,
    ).map((row) => publicChannel(row, userId));

  const publicFile = (row) => ({ id: row.id, name: row.name, size: row.size, mime: row.mime });

  function reactionsOf(messageId) {
    const groups = new Map();
    const rows = db.all(
      'SELECT emoji, user_id FROM reactions WHERE message_id = ? ORDER BY created_at, rowid',
      messageId,
    );
    for (const row of rows) {
      if (!groups.has(row.emoji)) groups.set(row.emoji, []);
      groups.get(row.emoji).push(row.user_id);
    }
    return Array.from(groups, ([emoji, userIds]) => ({ emoji, userIds }));
  }

  function publicPoll(messageId, poll) {
    const votes = db.all('SELECT user_id, option FROM poll_votes WHERE message_id = ? ORDER BY rowid', messageId);
    return {
      question: poll.question,
      multi: poll.multi,
      options: poll.options.map((text, i) => ({ text, userIds: votes.filter((v) => v.option === i).map((v) => v.user_id) })),
    };
  }

  function publicMessage(row) {
    const extra = row.extra ? JSON.parse(row.extra) : {};
    const file = row.file_id ? db.get('SELECT * FROM files WHERE id = ?', row.file_id) : undefined;
    const reply = row.reply_to
      ? db.get('SELECT id, user_id, text, extra FROM messages WHERE id = ? AND channel_id = ?', row.reply_to, row.channel_id)
      : undefined;
    return {
      id: row.id,
      channelId: row.channel_id,
      userId: row.user_id,
      ...textOf(row),
      createdAt: row.created_at,
      editedAt: row.edited_at,
      file: file ? publicFile(file) : null,
      replyTo: reply ? { id: reply.id, userId: reply.user_id, ...textOf(reply) } : null,
      reactions: reactionsOf(row.id),
      forwardedFrom: row.forwarded_from ?? null,
      media: extra.media ?? null,
      duration: extra.duration ?? null,
      sticker: extra.sticker ?? null,
      preview: extra.preview ?? null,
      poll: extra.poll ? publicPoll(row.id, extra.poll) : null,
      expiresAt: row.expires_at ?? null,
    };
  }

  const messageRow = (id) => db.get('SELECT * FROM messages WHERE id = ?', id);

  /** Сообщение вместе с каналом, если пользователь имеет к нему доступ. */
  function requireMessage(userId, messageId) {
    const message = isId(messageId) ? messageRow(messageId) : undefined;
    const channel = message ? channelRow(message.channel_id) : undefined;
    check(channel && canAccess(channel, userId), 'Сообщение не найдено', 404);
    return { message, channel };
  }

  return {
    blockedBy,
    hasBlocked,
    blockState,
    checkOpen,
    clearedId,
    isHidden,
    userRow,
    publicUser,
    isStaff,
    isChatAdmin,
    canManage,
    canPost,
    listUsers,
    memberIds,
    canAccess,
    isMember,
    lastMessage,
    channelRow,
    requireChannel,
    publicChannel,
    listChannels,
    publicFile,
    publicMessage,
    messageRow,
    requireMessage,
  };
}

module.exports = { createModel };

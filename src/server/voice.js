'use strict';

const { check, isId } = require('./util');

const FLAGS = ['muted', 'deafened', 'screen'];

/**
 * Голосовые комнаты (только в памяти). Участие привязано к соединению,
 * пользователь одновременно находится не больше чем в одной комнате.
 */
function createVoice({ model, hub, toChannel }) {
  const rooms = new Map(); // channelId -> Map<userId, {conn, muted, deafened, screen}>

  const participants = (channelId) =>
    Array.from(rooms.get(channelId) ?? [], ([userId, p]) => ({
      userId,
      muted: p.muted,
      deafened: p.deafened,
      screen: p.screen,
    }));

  function announce(channelId) {
    const channel = model.channelRow(channelId);
    if (channel) toChannel(channel, { t: 'voice_state', channelId, participants: participants(channelId) });
  }

  function remove(channelId, userId) {
    const room = rooms.get(channelId);
    const entry = room?.get(userId);
    if (!entry) return;
    room.delete(userId);
    if (room.size === 0) rooms.delete(channelId);
    entry.conn.voiceChannel = null;
    announce(channelId);
  }

  function leave(conn) {
    if (conn.voiceChannel !== null) remove(conn.voiceChannel, conn.userId);
  }

  /** Вытесняет участие того же пользователя с другого соединения. */
  function kickOthers(conn) {
    for (const [channelId, room] of rooms) {
      const entry = room.get(conn.userId);
      if (entry && entry.conn !== conn) {
        hub.send(entry.conn, { t: 'voice_kicked' });
        remove(channelId, conn.userId);
        return;
      }
    }
  }

  function join(conn, channelId) {
    const channel = model.requireChannel(conn.userId, channelId);
    check(channel.kind === 'voice' || channel.kind === 'dm', 'Это не голосовой канал');
    kickOthers(conn);
    if (conn.voiceChannel !== channel.id) {
      leave(conn);
      if (!rooms.has(channel.id)) rooms.set(channel.id, new Map());
      rooms.get(channel.id).set(conn.userId, { conn, muted: false, deafened: false, screen: false });
      conn.voiceChannel = channel.id;
    }
    announce(channel.id);
    return { participants: participants(channel.id) };
  }

  function update(conn, request) {
    const entry = rooms.get(conn.voiceChannel)?.get(conn.userId);
    check(entry, 'Вы не в голосовом канале');
    for (const flag of FLAGS) {
      check(request[flag] === undefined || typeof request[flag] === 'boolean', 'Неверное значение');
    }
    for (const flag of FLAGS) {
      if (request[flag] !== undefined) entry[flag] = request[flag];
    }
    announce(conn.voiceChannel);
  }

  function signal(conn, to, data) {
    check(isId(to) && to !== conn.userId && data !== undefined && data !== null, 'Неверный сигнал');
    const target = conn.voiceChannel === null ? undefined : rooms.get(conn.voiceChannel)?.get(to);
    check(target, 'Собеседник не в вашем голосовом канале', 403);
    hub.send(target.conn, { t: 'signal', from: conn.userId, data });
  }

  /** Канал удаляется: освобождаем всех участников. Вызывать до удаления из БД. */
  function drop(channelId) {
    const room = rooms.get(channelId);
    if (!room) return;
    for (const entry of room.values()) entry.conn.voiceChannel = null;
    rooms.delete(channelId);
    announce(channelId);
  }

  const snapshot = (userId) =>
    Array.from(rooms.keys())
      .filter((channelId) => {
        const channel = model.channelRow(channelId);
        return channel && model.canAccess(channel, userId);
      })
      .map((channelId) => ({ channelId, participants: participants(channelId) }));

  return { join, leave, update, signal, drop, snapshot };
}

module.exports = { createVoice };

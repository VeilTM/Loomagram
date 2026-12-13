'use strict';

const { check, isId } = require('./util');

const FLAGS = ['muted', 'deafened', 'screen', 'camera'];

// Кадр клиента: вид (1 микрофон, 2 экран, 3 звук экрана, 4 камера), флаги, номер, время — всего 14 байт, дальше данные.
const HEADER = 14;
const SCREEN = 2;
const CAMERA = 4;
const KINDS = new Set([1, SCREEN, 3, CAMERA]);
const MAX_BACKLOG = { video: 1024 * 1024, audio: 2 * 1024 * 1024 };

/**
 * Голосовые комнаты (только в памяти). Участие привязано к соединению,
 * пользователь одновременно находится не больше чем в одной комнате.
 */
function createVoice({ model, hub, toChannel, revive }) {
  const rooms = new Map(); // channelId -> Map<userId, {conn, muted, deafened, screen}>

  const participants = (channelId) =>
    Array.from(rooms.get(channelId) ?? [], ([userId, p]) => ({
      userId,
      muted: p.muted,
      deafened: p.deafened,
      screen: p.screen,
      camera: p.camera,
      // прошлые версии программы не умеют принимать звук через сервер
      ...(p.conn.media ? {} : { outdated: true }),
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

  const busy = () => rooms.size > 0;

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
    check(channel.kind === 'dm' || channel.type === 'group', 'Здесь нет голосового чата');
    model.checkOpen(channel, conn.userId);
    revive(channel);
    kickOthers(conn);
    if (conn.voiceChannel !== channel.id) {
      leave(conn);
      if (!rooms.has(channel.id)) rooms.set(channel.id, new Map());
      rooms.get(channel.id).set(conn.userId, { conn, muted: false, deafened: false, screen: false, camera: false });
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

  /** Пересылает кадр остальным в комнате, дописав в начало, чей он. */
  function relay(conn, data) {
    if (data.length <= HEADER || !KINDS.has(data[0])) return;
    const room = rooms.get(conn.voiceChannel);
    if (room?.get(conn.userId)?.conn !== conn) return;
    const sender = Buffer.alloc(4);
    sender.writeUInt32BE(conn.userId);
    const packet = Buffer.concat([sender, data]);
    const maxBacklog = data[0] === SCREEN || data[0] === CAMERA ? MAX_BACKLOG.video : MAX_BACKLOG.audio;
    for (const [userId, target] of room) {
      // прошлая версия программы приняла бы картинку с камеры за звук
      const understands = data[0] === CAMERA ? target.conn.camera : target.conn.media;
      if (userId !== conn.userId && understands) hub.sendBinary(target.conn, packet, maxBacklog);
    }
  }

  /** Канал удаляется: освобождаем всех участников. Вызывать до удаления из БД. */
  function drop(channelId) {
    const room = rooms.get(channelId);
    if (!room) return;
    for (const entry of room.values()) entry.conn.voiceChannel = null;
    rooms.delete(channelId);
    announce(channelId);
  }

  /** Пользователь потерял доступ к этим каналам; свой клиент узнает об этом из server_deleted. */
  function expel(userId, channelIds) {
    for (const channelId of channelIds) remove(channelId, userId);
  }

  const snapshot = (userId) =>
    Array.from(rooms.keys())
      .filter((channelId) => {
        const channel = model.channelRow(channelId);
        return channel && model.canAccess(channel, userId);
      })
      .map((channelId) => ({ channelId, participants: participants(channelId) }));

  /** Звонок прерывается для всех: кто-то из двоих заблокировал другого. */
  function close(channelId) {
    for (const entry of rooms.get(channelId)?.values() ?? []) hub.send(entry.conn, { t: 'voice_kicked', reason: 'blocked' });
    drop(channelId);
  }

  return { busy, join, leave, update, signal, relay, drop, expel, close, snapshot };
}

module.exports = { createVoice };

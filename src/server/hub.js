'use strict';

const OPEN = 1;
const MAX_BUFFERED = 8 * 1024 * 1024;

/** Реестр авторизованных соединений и рассылка событий. */
class Hub {
  constructor() {
    this.users = new Map(); // userId -> Set<conn>
  }

  /** true, если это первое соединение пользователя. */
  add(conn) {
    let set = this.users.get(conn.userId);
    const first = !set;
    if (first) {
      set = new Set();
      this.users.set(conn.userId, set);
    }
    set.add(conn);
    return first;
  }

  /** true, если у пользователя не осталось соединений. */
  remove(conn) {
    const set = this.users.get(conn.userId);
    if (!set || !set.delete(conn) || set.size > 0) return false;
    this.users.delete(conn.userId);
    return true;
  }

  isOnline(userId) {
    return this.users.has(userId);
  }

  count(userId) {
    return this.users.get(userId)?.size ?? 0;
  }

  send(conn, payload) {
    const { ws } = conn;
    if (ws.readyState !== OPEN) return;
    // Клиент, который не читает, не должен съесть всю память хоста.
    if (ws.bufferedAmount > MAX_BUFFERED) {
      ws.terminate();
      return;
    }
    ws.send(JSON.stringify(payload));
  }

  /** Кадр звука или экрана. Если получатель не успевает, кадр выбрасывается, а не копится. */
  sendBinary(conn, packet, maxBacklog) {
    const { ws } = conn;
    if (ws.readyState === OPEN && ws.bufferedAmount <= maxBacklog) ws.send(packet);
  }

  sendUser(userId, payload, exceptConn) {
    for (const conn of this.users.get(userId) ?? []) {
      if (conn !== exceptConn) this.send(conn, payload);
    }
  }

  broadcast(payload, exceptConn) {
    for (const userId of this.users.keys()) this.sendUser(userId, payload, exceptConn);
  }
}

module.exports = { Hub };

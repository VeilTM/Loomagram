/* Связь с сервером: поиск адреса, WebSocket с автопереподключением, HTTP. */
'use strict';

(function (VG) {
  const AUTH_TIMEOUT = 15000;
  const REQUEST_TIMEOUT = 20000;
  const PING_EVERY = 20000;
  const PING_TIMEOUT = 10000;
  const MAX_UPLOAD = 50 * 1024 * 1024;
  const MAX_MEDIA_BACKLOG = 2 * 1024 * 1024;

  const listeners = {};
  const pending = new Map();
  let session = null; // {mode: 'host'|'join', invite, token}
  let socket = null;
  let generation = 0;
  let rid = 0;
  let attempt = 0;
  let retryTimer = null;
  let authTimer = null;
  let pingTimer = null;
  let everReady = false;

  const net = {
    MAX_UPLOAD,
    status: 'offline', // offline | connecting | online | reconnecting
    endpoint: null, // {url, accessToken, via, invite}
    lastError: '',
    media: false, // умеет ли сервер пересылать звук и экран

    on(name, fn) { (listeners[name] ||= []).push(fn); },

    // Адрес может смениться, поэтому вызывается перед каждым подключением.
    async resolve(mode, invite) {
      let found;
      if (mode === 'host') {
        const host = await window.vibegram.startHost();
        found = { url: host.url, accessToken: host.accessToken, via: 'host', invite: host.invite, hostStatus: host.status };
      } else {
        found = { ...(await window.vibegram.resolveInvite(invite)), invite };
      }
      found.url = String(found.url).replace(/\/+$/, '');
      return found;
    },

    start(next) {
      net.stop();
      session = next;
      everReady = false;
      connect();
    },

    stop() {
      generation += 1;
      session = null;
      clearTimeout(retryTimer);
      closeSocket();
      rejectAll('lost', 'Соединение закрыто');
      setStatus('offline');
    },

    retryNow() {
      if (!session || socket || net.status === 'offline') return;
      if (!retryTimer) return; // подключение уже идёт
      clearTimeout(retryTimer);
      attempt = 0;
      connect();
    },

    // Принудительная проверка живости (например, после пробуждения компьютера).
    check() {
      if (net.status === 'online') ping();
      else net.retryNow();
    },

    request(t, data) {
      if (net.status !== 'online' || !socket || socket.readyState !== WebSocket.OPEN) {
        return Promise.reject(failure('offline', 'Нет соединения с сервером'));
      }
      const id = ++rid;
      return new Promise((resolve, reject) => {
        const timer = setTimeout(() => {
          pending.delete(id);
          reject(failure('timeout', 'Сервер не ответил вовремя'));
        }, t === 'ping' ? PING_TIMEOUT : REQUEST_TIMEOUT);
        pending.set(id, { resolve, reject, timer });
        socket.send(JSON.stringify({ t, rid: id, ...data }));
      });
    },

    // Кадр звука или экрана. Без ответа; если канал забит, кадр пропускается.
    sendMedia(packet) {
      if (net.status !== 'online' || !net.media || socket?.readyState !== WebSocket.OPEN) return;
      if (socket.bufferedAmount < MAX_MEDIA_BACKLOG) socket.send(packet);
    },

    mediaBacklog: () => socket?.bufferedAmount || 0,

    fileUrl(id) {
      return net.endpoint ? `${net.endpoint.url}/files/${encodeURIComponent(id)}` : '';
    },

    // POST /api/login и /api/register
    async post(endpoint, path, body) {
      let response;
      try {
        response = await fetch(endpoint.url + path, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(body),
          signal: AbortSignal.timeout(REQUEST_TIMEOUT),
        });
      } catch {
        throw failure('network', 'Не удалось связаться с сервером');
      }
      const data = await response.json().catch(() => null);
      if (!response.ok || !data) {
        throw failure('server', data?.error || `Сервер ответил ошибкой ${response.status}`);
      }
      return data;
    },

    // -> {promise, abort()}; XHR нужен ради прогресса загрузки.
    upload(file, onProgress) {
      const xhr = new XMLHttpRequest();
      const promise = new Promise((resolve, reject) => {
        if (!session || !net.endpoint || net.status !== 'online') {
          reject(failure('offline', 'Нет соединения с сервером'));
          return;
        }
        xhr.open('POST', net.endpoint.url + '/api/upload');
        xhr.setRequestHeader('Authorization', 'Bearer ' + session.token);
        xhr.setRequestHeader('X-File-Name', encodeURIComponent(file.name || 'файл'));
        xhr.setRequestHeader('Content-Type', file.type || 'application/octet-stream');
        xhr.upload.onprogress = (e) => { if (e.lengthComputable) onProgress?.(e.loaded / e.total); };
        xhr.onload = () => {
          let data = null;
          try { data = JSON.parse(xhr.responseText); } catch { /* не JSON */ }
          if (xhr.status >= 200 && xhr.status < 300 && data?.file) resolve(data.file);
          else if (xhr.status === 413) reject(failure('server', 'Файл больше 50 МБ'));
          else reject(failure('server', data?.error || `Не удалось загрузить файл (${xhr.status})`));
        };
        xhr.onerror = () => reject(failure('network', 'Загрузка прервалась. Проверьте соединение'));
        xhr.onabort = () => reject(failure('aborted', 'Загрузка отменена'));
        xhr.send(file);
      });
      return { promise, abort: () => xhr.abort() };
    },
  };

  function failure(code, message) {
    return Object.assign(new Error(message), { code });
  }

  function emit(name, data) {
    for (const fn of listeners[name] || []) {
      try {
        fn(data);
      } catch (error) {
        console.error('event', name, error);
      }
    }
  }

  function setStatus(status) {
    net.status = status;
    emit('status', status);
  }

  function rejectAll(code, message) {
    for (const entry of pending.values()) {
      clearTimeout(entry.timer);
      entry.reject(failure(code, message));
    }
    pending.clear();
  }

  function closeSocket() {
    clearTimeout(authTimer);
    clearInterval(pingTimer);
    retryTimer = null;
    if (!socket) return;
    const old = socket;
    socket = null;
    old.onopen = old.onmessage = old.onclose = old.onerror = null;
    try { old.close(1000); } catch { /* уже закрыт */ }
  }

  async function connect() {
    retryTimer = null;
    if (!session) return;
    const mine = ++generation;
    setStatus(everReady ? 'reconnecting' : 'connecting');
    let endpoint;
    try {
      endpoint = await net.resolve(session.mode, session.invite);
    } catch (error) {
      if (mine !== generation) return;
      net.lastError = error.message || 'Не удалось найти сервер';
      scheduleRetry();
      return;
    }
    if (mine !== generation) return;
    net.endpoint = endpoint;
    emit('endpoint', endpoint);

    let ws;
    try {
      ws = new WebSocket(endpoint.url.replace(/^http/i, 'ws') + '/ws');
    } catch {
      net.lastError = 'Некорректный адрес сервера';
      scheduleRetry();
      return;
    }
    socket = ws;
    ws.binaryType = 'arraybuffer';
    authTimer = setTimeout(() => lost('Сервер не отвечает'), AUTH_TIMEOUT);
    ws.onopen = () => ws.send(JSON.stringify({ t: 'auth', token: session.token, media: 1, camera: 1 }));
    ws.onmessage = (event) => receive(event.data);
    ws.onclose = (event) => {
      if (event.code === 4001) authFailed();
      else lost(everReady ? 'Соединение прервано' : 'Сервер не отвечает');
    };
  }

  function receive(raw) {
    if (typeof raw !== 'string') {
      emit('media', raw);
      return;
    }
    let msg;
    try {
      msg = JSON.parse(raw);
    } catch {
      return;
    }
    if (!msg || typeof msg.t !== 'string') return;

    if ((msg.t === 'ok' || msg.t === 'error') && msg.rid !== undefined) {
      const entry = pending.get(msg.rid);
      if (!entry) return;
      pending.delete(msg.rid);
      clearTimeout(entry.timer);
      if (msg.t === 'ok') entry.resolve(msg);
      else entry.reject(failure('server', msg.error || 'Ошибка сервера'));
      return;
    }
    if (msg.t === 'error') {
      if (msg.code === 'auth') authFailed(msg.error);
      else net.lastError = msg.error || '';
      return;
    }
    if (msg.t === 'ready') {
      clearTimeout(authTimer);
      clearInterval(pingTimer);
      pingTimer = setInterval(ping, PING_EVERY);
      attempt = 0;
      everReady = true;
      net.media = msg.media === 1;
      net.camera = msg.camera === 1;
      net.lastError = '';
      setStatus('online');
    }
    emit(msg.t, msg);
  }

  function ping() {
    const current = socket;
    net.request('ping').catch((error) => {
      // Ответ с ошибкой всё равно означает, что связь жива.
      if (error.code === 'timeout' && current === socket) lost('Соединение пропало');
    });
  }

  function lost(reason) {
    const wasOnline = net.status === 'online';
    closeSocket();
    if (!session) return;
    net.lastError = reason;
    rejectAll('lost', 'Соединение прервано');
    if (wasOnline) emit('lost');
    scheduleRetry();
  }

  function scheduleRetry() {
    const delay = Math.min(3000, 1000 * 2 ** attempt); // друг должен найти новый адрес за секунды
    attempt += 1;
    clearTimeout(retryTimer);
    retryTimer = setTimeout(connect, delay);
    setStatus(everReady ? 'reconnecting' : 'connecting');
  }

  function authFailed(text) {
    if (!session) return;
    net.stop();
    emit('auth-failed', text);
  }

  VG.net = net;
})(window.VG);

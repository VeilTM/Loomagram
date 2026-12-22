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
  let inbox = Promise.resolve(); // сообщения сервера расшифровываются строго по очереди
  const blobs = new Map(); // id файла -> Promise<blob-адрес расшифрованного>
  // Только эти виды открываются в окне программы: остальное из расшифрованного лишь скачивается.
  const SHOWABLE = /^(image\/(png|jpe?g|gif|webp|bmp|avif)|audio\/[\w.+-]+|video\/[\w.+-]+)/;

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

    async request(t, data) {
      if (t === 'ping') return exchange(t, data);
      if (!online()) throw failure('offline', 'Нет соединения с сервером');
      // в зашифрованном чате ищем только у себя: сервер текст всё равно не прочтёт, и слова запроса ему не нужны
      if (t === 'search' && data?.channelId && !['none', 'open'].includes(net.e2e.state(data.channelId))) return net.e2e.search(data, { messages: [] });
      const prepared = await net.e2e.outgoing(t, data);
      const reply = await exchange(prepared.t, prepared.data, { t, data });
      return t === 'search' ? net.e2e.search(data, reply) : reply;
    },

    // Расшифрованный файл из личного чата как blob-адрес.
    blobUrl(file) {
      let found = blobs.get(file.id);
      if (!found) {
        found = decryptFile(file.id, file.e2e).then((bytes) => URL.createObjectURL(
          new Blob([bytes], { type: SHOWABLE.test(file.mime) ? file.mime : 'application/octet-stream' })));
        found.catch(() => blobs.delete(file.id));
        blobs.set(file.id, found);
      }
      return found;
    },

    // Адрес файла подставляется сразу, а зашифрованного — когда расшифруется.
    fileSrc(node, file, attr = 'src') {
      if (!file.e2e) node.setAttribute(attr, net.fileUrl(file.id));
      else net.blobUrl(file).then((url) => node.setAttribute(attr, url), () => node.dispatchEvent(new Event('error')));
      return node;
    },

    online: () => online(),

    raw(t, data) {
      return exchange(t, data);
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

    // -> {promise, abort()}. В личном чате файл шифруется до отправки.
    upload(file, onProgress, channelId) {
      const state = channelId === undefined ? 'none' : net.e2e.state(channelId);
      if (state === 'none' || state === 'open') return net.uploadPlain(file, onProgress);
      let current = null;
      let aborted = false;
      const promise = (async () => {
        const sealed = await net.e2e.sealFile(channelId, { name: file.name, type: file.type, bytes: new Uint8Array(await file.arrayBuffer()) });
        if (aborted) throw failure('aborted', 'Загрузка отменена');
        current = net.uploadPlain(sealed ? new File([sealed.bytes], sealed.name, { type: sealed.type }) : file, onProgress);
        const saved = await current.promise;
        if (sealed) net.e2e.uploaded(saved.id, sealed.meta);
        return saved;
      })();
      return { promise, abort: () => { aborted = true; current?.abort(); } };
    },

    // XHR нужен ради прогресса загрузки.
    uploadPlain(file, onProgress) {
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

  const online = () => net.status === 'online' && socket?.readyState === WebSocket.OPEN;

  // Один запрос и ответ на него. origin — что спрашивала программа, если запрос пришлось переписать.
  function exchange(t, data, origin) {
    // именно сокет, а не status: ключ публикуется ещё до того, как связь объявлена готовой
    if (socket?.readyState !== WebSocket.OPEN) return Promise.reject(failure('offline', 'Нет соединения с сервером'));
    const id = ++rid;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        pending.delete(id);
        reject(failure('timeout', 'Сервер не ответил вовремя'));
      }, t === 'ping' ? PING_TIMEOUT : REQUEST_TIMEOUT);
      pending.set(id, { resolve, reject, timer, origin: origin || { t, data } });
      socket.send(JSON.stringify({ t, rid: id, ...data }));
    });
  }

  async function decryptFile(id, keys) {
    const response = await fetch(net.fileUrl(id));
    if (!response.ok) throw new Error('Файл уже удалён с сервера');
    return net.e2e.openFile(keys, await response.arrayBuffer());
  }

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
    inbox = Promise.resolve();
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
    ws.onopen = () => ws.send(JSON.stringify({ t: 'auth', token: session.token, media: 1, camera: 1, device: VG.device() }));
    ws.onmessage = (event) => receive(event.data, ws);
    ws.onclose = (event) => {
      if (event.code === 4001) authFailed();
      else lost(everReady ? 'Соединение прервано' : 'Сервер не отвечает');
    };
  }

  function receive(raw, from) {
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
    inbox = inbox.then(() => (from === socket ? dispatch(msg, from) : null)).catch((error) => console.error('receive', error));
  }

  async function dispatch(msg, from) {
    const entry = msg.rid !== undefined ? pending.get(msg.rid) : undefined;
    if (msg.t !== 'error') {
      await net.e2e.incoming(msg, entry?.origin).catch((error) => console.error('e2e', error));
      if (from !== socket) return;
    }

    if ((msg.t === 'ok' || msg.t === 'error') && msg.rid !== undefined) {
      if (!entry || !pending.has(msg.rid)) return;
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

  net.e2e = VG.e2eModule.createSession({
    load: () => window.vibegram.loadKeys(),
    save: (data) => window.vibegram.saveKeys(data),
    request: (t, data) => exchange(t, data),
    // пересылка из личного чата в обычный: там файл нужен открытым
    reupload: async (id, meta) => {
      const file = new File([await decryptFile(id, meta)], meta.n, { type: meta.t });
      return (await net.uploadPlain(file).promise).id;
    },
    onNewCode: (code) => emit('e2e-code', code),
    onRecovered: () => emit('e2e-recovered'),
  });

  VG.net = net;
})(window.VG);

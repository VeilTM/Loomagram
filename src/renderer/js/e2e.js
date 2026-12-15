/* Шифрование личных чатов. В базе сервера лежит только шифр.
   Ключ выводится из секрета, который создаётся сам и хранится на сервере зашифрованным (escrow.js):
   на новом устройстве сервер отдаёт секрет владельцу аккаунта, вводить ничего не нужно.
   Всё шифрование происходит на границе с сетью (net.js): интерфейс работает с открытым текстом. */
'use strict';

(function (exports) {
  const { subtle } = globalThis.crypto;
  const random = (n) => globalThis.crypto.getRandomValues(new Uint8Array(n));
  const utf8 = (text) => new TextEncoder().encode(text);
  const ENVELOPE = 'e2e1.';
  const ALPHABET = '0123456789ABCDEFGHJKMNPQRSTVWXYZ'; // без I, L, O, U: их путают при переписывании
  const FRAME_HEAD = 14; // вид, флаги, номер, время (см. media.js)
  const SEALED_FRAME = 16; // бит во флагах кадра

  const toBase64 = (bytes) => {
    let text = '';
    for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    return btoa(text).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  };
  const fromBase64 = (text) => Uint8Array.from(atob(text.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0));
  const join = (...parts) => {
    const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
    let at = 0;
    for (const part of parts) {
      out.set(part, at);
      at += part.length;
    }
    return out;
  };
  const sha256 = async (bytes) => new Uint8Array(await subtle.digest('SHA-256', bytes));

  async function hkdf(secret, info, usage) {
    const base = await subtle.importKey('raw', secret, 'HKDF', false, ['deriveKey', 'deriveBits']);
    const params = { name: 'HKDF', hash: 'SHA-256', salt: utf8('vibegram-e2e-v1'), info: utf8(info) };
    if (usage === 'bits') return new Uint8Array(await subtle.deriveBits(params, base, 256));
    return subtle.deriveKey(params, base, { name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt']);
  }

  /* ---------- код восстановления ---------- */

  function base32(bytes) {
    let bits = 0;
    let value = 0;
    let out = '';
    for (const byte of bytes) {
      value = (value << 8) | byte;
      bits += 8;
      while (bits >= 5) {
        out += ALPHABET[(value >>> (bits - 5)) & 31];
        bits -= 5;
      }
      value &= 31;
    }
    return bits ? out + ALPHABET[(value << (5 - bits)) & 31] : out;
  }

  // 26 знаков ключа и 2 знака проверки: опечатка видна сразу, а не после смены ключа.
  const checksum = async (body) => base32(await sha256(utf8(body))).slice(0, 2);
  const grouped = (text) => text.match(/.{1,4}/g).join('-');

  async function newCode() {
    const body = base32(random(16));
    return grouped(body + await checksum(body));
  }

  async function normalize(code) {
    const clean = String(code).toUpperCase().replace(/[^0-9A-Z]/g, '').replace(/O/g, '0').replace(/[IL]/g, '1');
    const body = clean.slice(0, 26);
    if (clean.length !== 28 || await checksum(body) !== clean.slice(26)) {
      throw new Error('В коде восстановления ошибка: проверьте буквы и цифры');
    }
    return clean;
  }

  async function keysFrom(code) {
    const clean = await normalize(code);
    const seed = await hkdf(utf8(clean.slice(0, 26)), 'identity', 'bits');
    const pkcs8 = join(Uint8Array.from([0x30, 0x2e, 2, 1, 0, 0x30, 5, 6, 3, 0x2b, 0x65, 0x6e, 4, 0x22, 4, 0x20]), seed);
    const privateKey = await subtle.importKey('pkcs8', pkcs8, { name: 'X25519' }, true, ['deriveBits']);
    const publicKey = (await subtle.exportKey('jwk', privateKey)).x;
    return { code: grouped(clean), privateKey, publicKey };
  }

  /** Общие ключи двоих: для сообщений и отдельный для звонков. */
  async function shared(mine, theirs, a, b) {
    const peer = await subtle.importKey('raw', fromBase64(theirs), { name: 'X25519' }, false, []);
    const secret = new Uint8Array(await subtle.deriveBits({ name: 'X25519', public: peer }, mine.privateKey, 256));
    const who = [a, b].sort((x, y) => x - y).join(':');
    return { message: await hkdf(secret, `message:${who}`), call: await hkdf(secret, `call:${who}`) };
  }

  async function encrypt(key, bytes, aad) {
    const iv = random(12);
    const params = { name: 'AES-GCM', iv, ...(aad ? { additionalData: aad } : {}) };
    return join(iv, new Uint8Array(await subtle.encrypt(params, key, bytes)));
  }

  async function decrypt(key, bytes, aad) {
    const params = { name: 'AES-GCM', iv: bytes.subarray(0, 12), ...(aad ? { additionalData: aad } : {}) };
    return new Uint8Array(await subtle.decrypt(params, key, bytes.subarray(12)));
  }

  /* ---------- сессия пользователя ---------- */

  const LOCKED = 'Чтобы писать и читать личные чаты здесь, введите код восстановления';
  const CHANGED = 'Ключ собеседника сменился. Сверьте код безопасности и подтвердите новый ключ';
  const BROKEN = '🔒 Не удалось расшифровать';

  const summary = (p) => {
    if (p.s) return 'Стикер';
    if (p.p) return `Опрос: ${p.p.question}`;
    if (p.m) return p.m === 'voice' ? 'Голосовое сообщение' : 'Кружок';
    return p.x || p.f?.n || 'Сообщение';
  };

  /**
   * deps: load() / save(data) — ключи на этом компьютере; request(t, data) — запрос к серверу;
   * reupload(fileId, meta) — расшифровать файл и загрузить открытым (пересылка из лички).
   */
  function createSession(deps) {
    let data = { codes: [], pins: {} };
    let enabled = false;
    let me = null;
    let mine = null; // {code, privateKey, publicKey}
    let status = 'off'; // off | ready | need-code
    let publishing = Promise.resolve();
    let identities = []; // все мои ключи, включая прежние: ими читается старое
    const users = new Map(); // id -> открытый ключ или null
    const channels = new Map(); // id -> {kind, members}
    const seen = new Map(); // id сообщения в личке -> что было внутри
    const pending = new Map(); // id загруженного файла -> ключ и настоящее имя
    const cache = new Map(); // "мой|чужой|кто" -> Promise<общие ключи>
    const listeners = [];
    const opened = new WeakSet(); // разобранное второй раз не разбирается

    const changed = () => listeners.forEach((fn) => fn());
    const save = () => deps.save(data);
    const peerOf = (channel) => channel.members.find((id) => id !== me) ?? me;
    const pinsOf = (peer) => data.pins[`${mine?.publicKey}:${peer}`] || [];
    const keyOf = (peer) => (peer === me ? mine?.publicKey : users.get(peer)) || null;

    function pairKeys(identity, peer, theirs) {
      const id = `${identity.publicKey}|${theirs}|${peer}`;
      if (!cache.has(id)) cache.set(id, shared(identity, theirs, me, peer));
      return cache.get(id);
    }

    // Первый увиденный ключ собеседника запоминается; о смене нужно сказать человеку.
    function remember(peer) {
      const key = users.get(peer);
      if (!mine || status !== 'ready' || !key || peer === me || pinsOf(peer).length) return false;
      data.pins[`${mine.publicKey}:${peer}`] = [key];
      return true;
    }

    async function setUser(user) {
      users.set(user.id, user.e2eKey || null);
      if (user.id === me && enabled && mine && user.e2eKey && user.e2eKey !== mine.publicKey) status = 'need-code';
      if (remember(user.id)) await save();
    }

    function setChannel(channel) {
      channels.set(channel.id, { kind: channel.kind, members: channel.kind === 'dm' ? channel.members : [] });
    }

    function state(channelId) {
      const channel = channels.get(channelId);
      if (!enabled || channel?.kind !== 'dm') return 'none';
      const peer = peerOf(channel);
      const pins = peer === me ? [] : pinsOf(peer);
      const key = peer === me ? mine?.publicKey : users.get(peer);
      if (!key && !pins.length) return 'open';
      if (status !== 'ready') return 'locked';
      if (pins.length && pins.at(-1) !== key) return 'changed';
      return 'sealed';
    }

    function sealedChannel(channelId) {
      const now = state(channelId);
      if (now === 'locked') throw new Error(LOCKED);
      if (now === 'changed') throw new Error(CHANGED);
      return now === 'sealed';
    }

    async function seal(channelId, payload) {
      const peer = peerOf(channels.get(channelId));
      const keys = await pairKeys(mine, peer, keyOf(peer));
      return ENVELOPE + toBase64(await encrypt(keys.message, utf8(JSON.stringify(payload)), utf8(`${channelId}:${me}`)));
    }

    // Пробуем все ключи, что знаем: переписка до смены ключа должна читаться.
    async function unseal(channelId, userId, envelope) {
      const channel = channels.get(channelId);
      if (!channel || !envelope.startsWith(ENVELOPE)) return null;
      const peer = peerOf(channel);
      const theirs = peer === me ? identities.map((i) => i.publicKey) : [...new Set([users.get(peer),
        ...identities.flatMap((i) => data.pins[`${i.publicKey}:${peer}`] || [])])].filter(Boolean);
      const bytes = fromBase64(envelope.slice(ENVELOPE.length));
      for (const identity of identities) {
        for (const key of theirs) {
          try {
            const keys = await pairKeys(identity, peer, key);
            return JSON.parse(new TextDecoder().decode(await decrypt(keys.message, bytes, utf8(`${channelId}:${userId}`))));
          } catch { /* не этот ключ */ }
        }
      }
      return null;
    }

    async function openMessage(message) {
      const channel = channels.get(message.channelId);
      if (channel?.kind !== 'dm' || opened.has(message)) return message;
      opened.add(message);
      const fileId = message.file?.id ?? null;
      let payload = { x: message.text };
      if (message.enc) {
        payload = await unseal(message.channelId, message.userId, message.enc);
        message.sealed = true;
        if (!payload) {
          Object.assign(message, { text: BROKEN, broken: true, file: null, sticker: null, poll: null, preview: null, media: null });
        } else {
          message.text = payload.x || '';
          message.sticker = payload.s || null;
          message.preview = payload.l || null;
          message.media = payload.m || null;
          message.duration = payload.d ?? null;
          if (message.poll && payload.p) {
            message.poll.question = payload.p.question;
            message.poll.options.forEach((option, i) => { option.text = payload.p.options[i] ?? ''; });
          }
          if (message.file && payload.f) {
            message.file = { id: fileId, name: payload.f.n, mime: payload.f.t, size: payload.f.s, e2e: { k: payload.f.k, iv: payload.f.iv } };
          }
        }
        delete message.enc;
      } else if (state(message.channelId) !== 'open' && state(message.channelId) !== 'none') {
        message.plain = true; // сервер мог прислать открытый текст от чужого имени — это должно быть видно
      }
      if (message.replyTo?.enc) {
        const quoted = await unseal(message.channelId, message.replyTo.userId, message.replyTo.enc);
        message.replyTo.text = quoted ? summary(quoted) : BROKEN;
        delete message.replyTo.enc;
      }
      seen.set(message.id, {
        channelId: message.channelId, payload, sealed: Boolean(message.sealed && payload), fileId,
        poll: Boolean(message.poll),
      });
      return message;
    }

    // Строка в списке чатов и закреп.
    async function openShort(item, channelId) {
      if (!item?.enc) return;
      const payload = await unseal(channelId, item.userId, item.enc);
      item.text = payload ? (payload.x || summary(payload)).slice(0, 200) : BROKEN;
      if (payload && !payload.x) item.label = summary(payload);
      if (payload?.f) item.fileName = payload.f.n;
      delete item.enc;
    }

    async function openChannel(channel) {
      setChannel(channel);
      if (channel.kind !== 'dm') return;
      if (remember(peerOf(channels.get(channel.id)))) await save();
      await openShort(channel.last, channel.id);
      await openShort(channel.pinnedMessage, channel.id);
    }

    async function publish(replace) {
      await deps.request('e2e_publish', { key: mine.publicKey, ...(replace ? { replace: true } : {}) });
      users.set(me, mine.publicKey);
      changed();
    }

    async function adopt(keys) {
      mine = keys;
      identities = [keys, ...identities.filter((i) => i.publicKey !== keys.publicKey)];
      data.codes = [keys.code, ...data.codes.filter((c) => c !== keys.code)];
      status = 'ready';
      for (const id of users.keys()) remember(id);
      await save();
    }

    async function start(msg) {
      enabled = msg.e2e === 1 && !msg.me.isBot;
      me = msg.me.id;
      users.clear();
      channels.clear();
      seen.clear();
      for (const user of msg.users) users.set(user.id, user.e2eKey || null);
      mine = null;
      identities = [];
      status = 'off';
      if (!enabled) return;
      const stored = await deps.load();
      data = { codes: stored?.codes || [], pins: stored?.pins || {} };
      for (const code of data.codes) identities.push(await keysFrom(code));
      const published = users.get(me);
      const found = published ? identities.find((i) => i.publicKey === published) : identities[0];
      if (published && !found) {
        // Ключ этого аккаунта создан на другом устройстве: сервер отдаёт его владельцу сам.
        status = 'need-code';
        publishing = recover(published).catch((error) => console.warn('e2e recover', error));
        return;
      }
      const fresh = !found;
      await adopt(found || await keysFrom(await newCode()));
      // Не ждём: ответ придёт той же очередью, что и это сообщение.
      if (!published) {
        users.set(me, mine.publicKey);
        publishing = publish(false)
          .then(() => store(false))
          .then(() => (fresh ? deps.onNewCode?.(mine.code) : null))
          .catch((error) => console.warn('e2e publish', error));
      } else {
        publishing = store(false).catch(() => {}); // у тех, кто завёл ключ раньше, на сервере его ещё нет
      }
    }

    const secretOf = (code) => code.replace(/-/g, '');
    const store = (replace) => deps.request('e2e_escrow_put', { secret: secretOf(mine.code), ...(replace ? { replace: true } : {}) });

    async function recover(published) {
      const { secret } = await deps.request('e2e_escrow_get', {});
      if (!secret) return;
      const keys = await keysFrom(secret);
      if (keys.publicKey !== published) return;
      await adopt(keys);
      deps.onRecovered?.();
    }

    return {
      status: () => status,
      state,
      code: () => (status === 'ready' ? mine.code : null),
      settled: () => publishing,
      onChange: (fn) => listeners.push(fn),

      /** Всё, что пришло от сервера, проходит здесь. request — на какой запрос это ответ. */
      async incoming(msg, request) {
        if (msg.t === 'ready') await start(msg);
        else {
          if (msg.user?.id !== undefined) await setUser(msg.user);
          for (const user of msg.users || []) if (user?.id !== undefined && 'e2eKey' in user) await setUser(user);
        }
        for (const channel of [...(msg.channels || []), ...(msg.channel ? [msg.channel] : [])]) {
          if (channel?.kind) await openChannel(channel);
        }
        if (msg.message?.channelId !== undefined) await openMessage(msg.message);
        for (const message of msg.messages || []) if (message?.createdAt !== undefined && message.channelId !== undefined) await openMessage(message);
        if (msg.t === 'message_deleted') {
          seen.delete(msg.messageId);
          await openShort(msg.last, msg.channelId);
        }
        if (request?.t === 'scheduled') {
          for (const item of msg.items || []) {
            if (!item.enc) continue;
            const payload = await unseal(request.data.channelId, me, item.enc);
            item.text = payload ? summary(payload) : BROKEN;
            delete item.enc;
          }
        }
        return msg;
      },

      /** Перед отправкой: -> {t, data} для сервера. */
      async outgoing(t, request = {}) {
        if (!enabled) return { t, data: request };
        if (t === 'send' && sealedChannel(request.channelId)) {
          const { channelId, text, fileId, sticker, poll, media, duration, preview, ...rest } = request;
          const payload = {
            x: text || undefined, s: sticker || undefined, p: poll, m: media || undefined, d: media ? duration : undefined,
            l: preview || undefined, f: pending.get(fileId),
          };
          const sent = { ...rest, channelId, enc: await seal(channelId, payload) };
          if (fileId) sent.fileId = fileId;
          if (poll) sent.poll = { n: poll.options.length, multi: poll.multi === true };
          return { t, data: sent };
        }
        if (t === 'edit') {
          const old = seen.get(request.messageId);
          if (old && (sealedChannel(old.channelId) || old.sealed)) {
            const payload = { ...old.payload, x: request.text };
            if (payload.l && !request.text.includes(payload.l.url)) delete payload.l;
            return { t, data: { messageId: request.messageId, enc: await seal(old.channelId, payload) } };
          }
        }
        if (t === 'forward') {
          const source = seen.get(request.messageId);
          const sealedTarget = sealedChannel(request.channelId);
          if (!source?.sealed && !sealedTarget) return { t, data: request };
          if (!source) throw new Error('Откройте чат с этим сообщением и перешлите его ещё раз');
          if (source.poll) throw new Error('Опрос переслать нельзя');
          const base = { channelId: request.channelId, forwardOf: request.messageId, nonce: request.nonce };
          const p = source.payload;
          if (sealedTarget) {
            const sent = { ...base, enc: await seal(request.channelId, p) };
            if (source.fileId) sent.fileId = source.fileId;
            return { t: 'send', data: sent };
          }
          const sent = { ...base, text: p.x || '', sticker: p.s, media: p.m, duration: p.d, preview: p.l };
          if (source.fileId) sent.fileId = p.f ? await deps.reupload(source.fileId, p.f) : source.fileId;
          return { t: 'send', data: sent };
        }
        if (t === 'report') {
          const source = seen.get(request.messageId);
          if (source?.sealed) return { t, data: { ...request, quote: summary(source.payload).slice(0, 4000) } };
        }
        return { t, data: request };
      },

      /** Сервер не видит зашифрованный текст, поэтому в личных чатах ищем сами. */
      async search(request, reply) {
        const needle = String(request.query || '').trim().toLowerCase();
        if (!enabled || !needle) return reply;
        const scoped = request.channelId ?? null;
        const targets = [...channels].filter(([id, c]) => c.kind === 'dm' && (scoped === null || id === scoped) && state(id) !== 'open');
        const found = new Map(reply.messages.map((m) => [m.id, m]));
        for (const [channelId] of targets) {
          let before;
          for (let page = 0; page < (scoped === null ? 2 : 20); page += 1) {
            const { messages, hasMore } = await deps.request('history', { channelId, limit: 100, ...(before ? { before } : {}) });
            for (const message of messages) {
              await openMessage(message);
              const haystack = `${message.text} ${message.poll?.question ?? ''}`.toLowerCase();
              if (message.sealed && !message.broken && haystack.includes(needle)) found.set(message.id, message);
            }
            if (!hasMore || !messages.length) break;
            before = messages[0].id;
          }
        }
        return { ...reply, messages: [...found.values()].sort((a, b) => b.id - a.id).slice(0, 50) };
      },

      /* ---------- файлы ---------- */

      /** -> null, если чат не шифруется. */
      async sealFile(channelId, file) {
        if (!sealedChannel(channelId)) return null;
        const raw = random(32);
        const key = await subtle.importKey('raw', raw, { name: 'AES-GCM' }, false, ['encrypt']);
        const packed = await encrypt(key, file.bytes);
        return {
          name: 'file.bin',
          type: 'application/octet-stream',
          bytes: packed.subarray(12),
          meta: { k: toBase64(raw), iv: toBase64(packed.subarray(0, 12)), n: file.name, t: file.type || 'application/octet-stream', s: file.bytes.byteLength },
        };
      },

      uploaded(fileId, meta) {
        pending.set(fileId, meta);
      },

      async openFile(file, buffer) {
        const keys = file.e2e || file; // из сообщения или из ключей пересылаемого файла
        const key = await subtle.importKey('raw', fromBase64(keys.k), { name: 'AES-GCM' }, false, ['decrypt']);
        return decrypt(key, join(fromBase64(keys.iv), new Uint8Array(buffer)));
      },

      /* ---------- личные звонки ---------- */

      async sealFrame(channelId, buffer) {
        const now = state(channelId);
        if (now === 'none' || now === 'open') return buffer;
        if (now !== 'sealed') return null;
        const peer = peerOf(channels.get(channelId));
        const keys = await pairKeys(mine, peer, keyOf(peer));
        const head = new Uint8Array(buffer.slice(0, FRAME_HEAD));
        head[1] |= SEALED_FRAME;
        const sender = new Uint8Array(4);
        new DataView(sender.buffer).setUint32(0, me);
        const body = await encrypt(keys.call, new Uint8Array(buffer, FRAME_HEAD), join(sender, head));
        return join(head, body).buffer;
      },

      /** buffer — как от сервера: номер отправителя, шапка, данные. -> то же открытым или null. */
      async openFrame(channelId, buffer) {
        const now = state(channelId);
        if (buffer.byteLength <= 4 + FRAME_HEAD) return null;
        const bytes = new Uint8Array(buffer);
        const sealed = Boolean(bytes[5] & SEALED_FRAME);
        if (now === 'none' || now === 'open') return sealed ? null : buffer;
        if (now !== 'sealed' || !sealed) return null;
        const peer = peerOf(channels.get(channelId));
        if (new DataView(buffer).getUint32(0) !== peer) return null;
        try {
          const keys = await pairKeys(mine, peer, keyOf(peer));
          const aad = bytes.subarray(0, 4 + FRAME_HEAD);
          const body = await decrypt(keys.call, bytes.subarray(4 + FRAME_HEAD), aad);
          const head = aad.slice();
          head[5] &= ~SEALED_FRAME;
          return join(head, body).buffer;
        } catch {
          return null;
        }
      },

      /* ---------- ключи ---------- */

      async enterCode(code) {
        const keys = await keysFrom(code);
        if (keys.publicKey !== users.get(me)) throw new Error('Этот код не подходит к вашему аккаунту');
        await adopt(keys);
        changed();
      },

      // Код потерян: новый ключ. Старая переписка на этом компьютере не прочитается.
      async startOver() {
        await adopt(await keysFrom(await newCode()));
        await publish(true);
        await store(true);
        deps.onNewCode?.(mine.code);
      },

      async trust(channelId) {
        const peer = peerOf(channels.get(channelId));
        const key = users.get(peer);
        if (!key) return;
        data.pins[`${mine.publicKey}:${peer}`] = [...pinsOf(peer).filter((k) => k !== key), key];
        await save();
        changed();
      },

      /** Одинаковый у обоих собеседников, пока никто не подменил ключи. */
      async fingerprint(channelId) {
        const channel = channels.get(channelId);
        const theirs = channel && keyOf(peerOf(channel));
        if (!theirs || status !== 'ready') return null;
        const digest = await sha256(utf8([mine.publicKey, theirs].sort().join('.')));
        const view = new DataView(digest.buffer);
        return Array.from({ length: 6 }, (_, i) => String(view.getUint32(i * 4) % 100000).padStart(5, '0')).join(' ');
      },
    };
  }

  Object.assign(exports, { createSession, seal: { newCode, keysFrom } });
})(typeof module === 'object' ? module.exports : (window.VG.e2eModule = {}));

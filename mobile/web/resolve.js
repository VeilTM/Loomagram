/* Поиск сервера по коду приглашения без Node: то же, что src/main/invite.js, rendezvous.js и resolve.js.
   Формат записи обязан совпадать с серверным — это проверяет test/mobile.test.js. */
(function (root, factory) {
  if (typeof module === 'object' && module.exports) module.exports = factory;
  else root.vibegramResolve = factory(root.NostrTools);
})(typeof window === 'undefined' ? globalThis : window, (nostr) => {
  'use strict';
  const RELAYS = ['wss://relay.snort.social', 'wss://nos.lol', 'wss://relay.primal.net', 'wss://nostr.mom', 'wss://offchain.pub'];
  const NTFY = 'https://ntfy.sh';
  const RECORD_KIND = 30078;
  const HELLO_KIND = 22242;
  const DIRECT = new Set(['lan', 'tailscale']);
  const utf8 = new TextEncoder();

  const toHex = (bytes) => Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
  const fromBase64 = (text) => Uint8Array.from(atob(text.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0));
  const bad = () => new Error('Это не похоже на код приглашения Loomagram. Скопируйте код целиком.');

  async function parseInvite(text) {
    const [prefix, key, secret, extra] = String(text || '').replace(/\s+/g, '').split('.');
    let publicKey;
    let secretBytes;
    try {
      publicKey = fromBase64(key || '');
      secretBytes = fromBase64(secret || '');
    } catch {
      throw bad();
    }
    if (prefix !== 'vg1' || extra !== undefined || publicKey.length !== 32 || secretBytes.length !== 16) throw bad();
    const hmac = await crypto.subtle.importKey('raw', secretBytes, { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']);
    const mac = async (label) => new Uint8Array(await crypto.subtle.sign('HMAC', hmac, utf8.encode(label)));
    return {
      publicKey: toHex(publicKey),
      accessToken: toHex(await mac('access')),
      encKey: await mac('rendezvous'),
      dTag: toHex(await mac('dtag')).slice(0, 32),
      ntfyTopic: 'vg' + toHex(await mac('ntfy')).slice(0, 32),
    };
  }

  function verifyHello(publicKey, nonce, sig) {
    if (typeof sig !== 'string' || !/^[0-9a-f]{128}$/.test(sig)) return false;
    const event = { kind: HELLO_KIND, created_at: 0, tags: [], content: `vibegram-hello:${nonce}`, pubkey: publicKey, sig };
    event.id = nostr.getEventHash(event);
    return nostr.verifyEvent(event);
  }

  // Запись: iv (12) | метка (16) | шифротекст. WebCrypto ждёт метку в конце.
  async function openRecord(invite, source) {
    try {
      const { id, pubkey, created_at, kind, tags, content, sig } = source;
      const event = { id, pubkey, created_at, kind, tags, content, sig };
      if (kind !== RECORD_KIND || pubkey !== invite.publicKey) return null;
      if (!tags.some((tag) => tag[0] === 'd' && tag[1] === invite.dTag)) return null;
      if (!nostr.verifyEvent(event)) return null;
      const raw = fromBase64(content);
      const sealed = new Uint8Array(raw.length - 12);
      sealed.set(raw.subarray(28));
      sealed.set(raw.subarray(12, 28), raw.length - 28);
      const key = await crypto.subtle.importKey('raw', invite.encKey, 'AES-GCM', false, ['decrypt']);
      const plain = await crypto.subtle.decrypt({ name: 'AES-GCM', iv: raw.subarray(0, 12) }, key, sealed);
      const data = JSON.parse(new TextDecoder().decode(plain));
      if (!Array.isArray(data.addresses)) return null;
      const addresses = data.addresses
        .filter((a) => a && typeof a.url === 'string' && /^https?:\/\//.test(a.url))
        .slice(0, 16);
      return { addresses, createdAt: created_at };
    } catch {
      return null;
    }
  }

  function withRelay(url, timeoutMs, onOpen, onMessage) {
    return new Promise((resolve) => {
      let socket;
      let finished = false;
      const done = () => {
        if (finished) return;
        finished = true;
        clearTimeout(timer);
        try { socket?.close(); } catch { /* уже закрыт */ }
        resolve();
      };
      const timer = setTimeout(done, timeoutMs);
      try {
        socket = new WebSocket(url);
      } catch {
        done();
        return;
      }
      socket.onopen = () => onOpen(socket);
      socket.onmessage = (message) => {
        try { onMessage(JSON.parse(message.data), done); } catch { /* мусор от реле */ }
      };
      socket.onerror = done;
      socket.onclose = done;
    });
  }

  // Самая свежая запись из всех источников; после первой ждём ещё немного.
  function fetchRecord(invite, { relays = RELAYS, ntfy = NTFY, timeoutMs = 8000, graceMs = 700 } = {}) {
    return new Promise((resolve) => {
      let best = null;
      let graceTimer = null;
      let settled = false;
      const finish = () => {
        if (settled) return;
        settled = true;
        clearTimeout(graceTimer);
        clearTimeout(hardTimer);
        resolve(best);
      };
      const hardTimer = setTimeout(finish, timeoutMs);
      const offers = [];
      const offer = (event) => offers.push(openRecord(invite, event).then((record) => {
        if (!record) return;
        if (!best || record.createdAt > best.createdAt) best = record;
        graceTimer ??= setTimeout(finish, graceMs);
      }));
      const sources = relays.map((url) => withRelay(url, timeoutMs,
        (socket) => socket.send(JSON.stringify(['REQ', 'vg',
          { kinds: [RECORD_KIND], authors: [invite.publicKey], '#d': [invite.dTag], limit: 1 }])),
        (msg, done) => {
          if (msg[0] === 'EVENT') offer(msg[2]);
          else if (msg[0] === 'EOSE' || msg[0] === 'CLOSED') done();
        }));
      if (ntfy) {
        sources.push(fetch(`${ntfy}/${invite.ntfyTopic}/json?poll=1&since=12h`, { signal: AbortSignal.timeout(timeoutMs) })
          .then((response) => (response.ok ? response.text() : ''))
          .then((text) => {
            for (const line of text.split('\n')) {
              try { offer(JSON.parse(JSON.parse(line).message)); } catch { /* служебная строка */ }
            }
          })
          .catch(() => {}));
      }
      Promise.all(sources).then(() => Promise.all(offers)).then(finish);
    });
  }

  async function probe(invite, address) {
    const nonce = toHex(crypto.getRandomValues(new Uint8Array(32)));
    const response = await fetch(`${address.url}/api/hello?nonce=${nonce}`, {
      signal: AbortSignal.timeout(address.via === 'internet' ? 6000 : 2500),
      redirect: 'error',
    });
    const body = await response.json();
    if (body.app !== 'vibegram' || !verifyHello(invite.publicKey, nonce, body.sig)) throw new Error('чужой сервер');
    return address;
  }

  async function resolveInvite(text, { cache, rendezvous, directWaitMs = 600, directUrl = null } = {}) {
    const invite = await parseInvite(text);
    if (directUrl) {
      try {
        const found = await probe(invite, { url: directUrl, via: 'internet' });
        return { url: found.url, via: found.via, accessToken: invite.accessToken };
      } catch (error) {
        if (error.message === 'чужой сервер') {
          throw new Error(`По адресу ${directUrl} отвечает сервер с другим ключом: эта программа собрана для другого сервера. Владельцу сервера нужно вернуть прежний файл ключа host.json.`);
        }
        throw new Error(`Сервер по адресу ${directUrl} сейчас не отвечает. Проверьте, что он включён и что адрес открыт.`);
      }
    }
    const cached = cache?.get(invite.publicKey);
    let sawRecord = false;
    const found = await new Promise((resolve) => {
      const tried = new Set();
      let pending = 1;
      let fallback = null;
      let waitTimer = null;
      let settled = false;
      const finish = (address) => {
        if (settled) return;
        settled = true;
        clearTimeout(waitTimer);
        resolve(address);
      };
      const settleOne = () => { if (--pending === 0) finish(fallback); };
      const tryAddress = (address) => {
        if (settled || tried.has(address.url)) return;
        tried.add(address.url);
        pending += 1;
        probe(invite, address)
          .then((ok) => {
            if (DIRECT.has(ok.via)) return finish(ok);
            fallback ??= ok;
            waitTimer ??= setTimeout(() => finish(fallback), directWaitMs);
          })
          .catch(() => {})
          .finally(settleOne);
      };
      if (cached?.url) tryAddress(cached);
      fetchRecord(invite, rendezvous)
        .then((record) => {
          sawRecord = Boolean(record);
          record?.addresses.forEach(tryAddress);
        })
        .finally(settleOne);
    });
    if (!found) {
      throw new Error(sawRecord
        ? 'Адрес найден, но сервер не отвечает. Скорее всего, он выключен.'
        : 'Не удалось найти сервер. Проверьте интернет; возможно, сервер ещё не включали.');
    }
    cache?.set(invite.publicKey, { url: found.url, via: found.via });
    return { url: found.url, via: found.via, accessToken: invite.accessToken };
  }

  return { parseInvite, verifyHello, openRecord, fetchRecord, resolveInvite };
});

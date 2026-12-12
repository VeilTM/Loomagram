'use strict';
// «Доска объявлений» для адреса: хост кладёт подписанную и зашифрованную запись в публичные
// Nostr-реле и в ntfy.sh, клиент читает её оттуда. Аккаунты и свой домен не нужны.
const crypto = require('node:crypto');
const { finalizeEvent, verifyEvent } = require('nostr-tools/pure');

const RELAYS = [
  'wss://relay.snort.social',
  'wss://nos.lol',
  'wss://relay.primal.net',
  'wss://nostr.mom',
  'wss://offchain.pub',
];
const NTFY = 'https://ntfy.sh';
const RECORD_KIND = 30078;

function encrypt(key, data) {
  const iv = crypto.randomBytes(12);
  const cipher = crypto.createCipheriv('aes-256-gcm', key, iv);
  const body = Buffer.concat([cipher.update(JSON.stringify(data), 'utf8'), cipher.final()]);
  return Buffer.concat([iv, cipher.getAuthTag(), body]).toString('base64');
}

function decrypt(key, text) {
  const raw = Buffer.from(text, 'base64');
  const decipher = crypto.createDecipheriv('aes-256-gcm', key, raw.subarray(0, 12), { authTagLength: 16 });
  decipher.setAuthTag(raw.subarray(12, 28));
  return JSON.parse(Buffer.concat([decipher.update(raw.subarray(28)), decipher.final()]).toString('utf8'));
}

function buildRecord(identity, addresses, now = Date.now()) {
  return finalizeEvent(
    {
      kind: RECORD_KIND,
      created_at: Math.floor(now / 1000),
      tags: [['d', identity.dTag]],
      content: encrypt(identity.encKey, { v: 1, addresses, ts: now }),
    },
    identity.secretKey,
  );
}

// Возвращает содержимое записи или null, если она чужая, поддельная или повреждённая.
function openRecord(invite, source) {
  try {
    // Только поля события: nostr-tools помечает проверенные объекты скрытым свойством,
    // и изменённая копия такого объекта прошла бы проверку без пересчёта подписи.
    const { id, pubkey, created_at, kind, tags, content, sig } = source;
    const event = { id, pubkey, created_at, kind, tags, content, sig };
    if (event.kind !== RECORD_KIND || event.pubkey !== invite.publicKey) return null;
    if (!event.tags.some((tag) => tag[0] === 'd' && tag[1] === invite.dTag)) return null;
    if (!verifyEvent(event)) return null;
    const data = decrypt(invite.encKey, event.content);
    if (!Array.isArray(data.addresses)) return null;
    const addresses = data.addresses
      .filter((a) => a && typeof a.url === 'string' && /^https?:\/\//.test(a.url))
      .slice(0, 16);
    return { addresses, createdAt: event.created_at };
  } catch {
    return null;
  }
}

// Открывает соединение с реле и закрывает его, когда обработчик вызовет done().
function withRelay(url, timeoutMs, onOpen, onMessage) {
  return new Promise((resolve) => {
    let socket;
    let finished = false;
    const done = (result) => {
      if (finished) return;
      finished = true;
      clearTimeout(timer);
      try { socket?.close(); } catch { /* уже закрыт */ }
      resolve(result);
    };
    const timer = setTimeout(() => done(false), timeoutMs);
    try {
      socket = new WebSocket(url);
    } catch {
      done(false);
      return;
    }
    socket.onopen = () => onOpen(socket);
    socket.onmessage = (message) => {
      try {
        onMessage(JSON.parse(message.data), done);
      } catch { /* мусор от реле игнорируем */ }
    };
    socket.onerror = () => done(false);
    socket.onclose = () => done(false);
  });
}

async function publishRecord(identity, addresses, { relays = RELAYS, ntfy = NTFY, timeoutMs = 6000 } = {}) {
  const event = buildRecord(identity, addresses);
  const toRelays = relays.map((url) =>
    withRelay(
      url,
      timeoutMs,
      (socket) => socket.send(JSON.stringify(['EVENT', event])),
      (msg, done) => {
        if (msg[0] === 'OK' && msg[1] === event.id) done(msg[2] === true);
      },
    ),
  );
  const toNtfy = ntfy
    ? fetch(`${ntfy}/${identity.ntfyTopic}`, {
        method: 'POST',
        body: JSON.stringify(event),
        signal: AbortSignal.timeout(timeoutMs),
      }).then((response) => response.ok, () => false)
    : Promise.resolve(false);
  const results = await Promise.all([...toRelays, toNtfy]);
  return results.filter(Boolean).length;
}

// Опрашивает все источники параллельно и берёт самую свежую запись.
// После первого ответа ждёт ещё graceMs: вдруг у кого-то запись новее.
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
    const offer = (event) => {
      const record = openRecord(invite, event);
      if (!record) return;
      if (!best || record.createdAt > best.createdAt) best = record;
      graceTimer ??= setTimeout(finish, graceMs);
    };

    const fromRelays = relays.map((url) =>
      withRelay(
        url,
        timeoutMs,
        (socket) => {
          const filter = { kinds: [RECORD_KIND], authors: [invite.publicKey], '#d': [invite.dTag], limit: 1 };
          socket.send(JSON.stringify(['REQ', 'vg', filter]));
        },
        (msg, done) => {
          if (msg[0] === 'EVENT') offer(msg[2]);
          else if (msg[0] === 'EOSE' || msg[0] === 'CLOSED') done(true);
        },
      ),
    );
    const fromNtfy = ntfy
      ? fetch(`${ntfy}/${invite.ntfyTopic}/json?poll=1&since=12h`, { signal: AbortSignal.timeout(timeoutMs) })
          .then((response) => (response.ok ? response.text() : ''))
          .then((text) => {
            for (const line of text.split('\n')) {
              try { offer(JSON.parse(JSON.parse(line).message)); } catch { /* пустая или служебная строка */ }
            }
          })
          .catch(() => {})
      : Promise.resolve();
    Promise.all([...fromRelays, fromNtfy]).then(finish);
  });
}

module.exports = { RELAYS, NTFY, buildRecord, openRecord, publishRecord, fetchRecord };

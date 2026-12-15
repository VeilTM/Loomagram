'use strict';
// Клиентская сторона: по коду приглашения найти живой адрес хоста.
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const { parseInvite, verifyHello } = require('./invite');
const { fetchRecord } = require('./rendezvous');

const DIRECT = new Set(['lan', 'tailscale']);

// Адрес годен, только если сервер подписал наш случайный nonce ключом из приглашения:
// так чужая машина с таким же локальным IP не получит ни пароль, ни токен доступа.
async function probe(invite, address, timeoutMs = address.via === 'internet' ? 6000 : 2500) {
  const nonce = crypto.randomBytes(32).toString('hex');
  const response = await fetch(`${address.url}/api/hello?nonce=${nonce}`, {
    signal: AbortSignal.timeout(timeoutMs),
    redirect: 'error',
  });
  const body = await response.json();
  if (body.app !== 'vibegram' || !verifyHello(invite.publicKey, nonce, body.sig)) {
    throw new Error('чужой сервер');
  }
  return address;
}

function readCache(file) {
  try {
    return JSON.parse(fs.readFileSync(file, 'utf8'));
  } catch {
    return {};
  }
}

// Первым делом пробует прошлый удачный адрес и параллельно читает свежую запись.
// Прямой адрес (LAN/Tailscale) выигрывает сразу, интернетный ждёт прямой ещё directWaitMs.
async function resolveInvite(text, { cacheDir, rendezvous, directWaitMs = 600, directUrl = null } = {}) {
  const invite = parseInvite(text);
  // Адрес вшит в программу: подключаемся к нему напрямую, без поиска по записям.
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
  const cacheFile = cacheDir ? path.join(cacheDir, 'known-hosts.json') : null;
  const cached = cacheFile ? readCache(cacheFile)[invite.publicKey] : null;
  let sawRecord = false;

  const found = await new Promise((resolve) => {
    const tried = new Set();
    let pending = 1; // ещё не получена запись с реле
    let fallback = null;
    let waitTimer = null;
    let settled = false;
    const finish = (address) => {
      if (settled) return;
      settled = true;
      clearTimeout(waitTimer);
      resolve(address);
    };
    const settleOne = () => {
      if (--pending === 0) finish(fallback);
    };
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
    throw new Error(
      sawRecord
        ? 'Адрес найден, но сервер не отвечает. Скорее всего, он выключен.'
        : 'Не удалось найти сервер. Проверьте интернет; возможно, сервер ещё не включали.',
    );
  }
  if (cacheFile) {
    const cache = readCache(cacheFile);
    cache[invite.publicKey] = { url: found.url, via: found.via };
    fs.mkdirSync(cacheDir, { recursive: true });
    fs.writeFileSync(cacheFile, JSON.stringify(cache));
  }
  return { url: found.url, via: found.via, accessToken: invite.accessToken };
}

module.exports = { resolveInvite, probe };

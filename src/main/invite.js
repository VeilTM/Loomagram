'use strict';
// Код приглашения = публичный ключ хоста + общий секрет. Из них выводится всё остальное:
// где искать адрес, чем его расшифровать и как убедиться, что на том конце именно хост.
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const { generateSecretKey, getPublicKey, finalizeEvent, verifyEvent, getEventHash } = require('nostr-tools/pure');

const PREFIX = 'vg1';
const HELLO_KIND = 22242;

const toHex = (bytes) => Buffer.from(bytes).toString('hex');

function formatInvite(publicKeyHex, secret) {
  return `${PREFIX}.${Buffer.from(publicKeyHex, 'hex').toString('base64url')}.${secret.toString('base64url')}`;
}

function parseInvite(text) {
  const [prefix, key, secret, extra] = String(text || '').replace(/\s+/g, '').split('.');
  const publicKey = Buffer.from(key || '', 'base64url');
  const secretBytes = Buffer.from(secret || '', 'base64url');
  if (prefix !== PREFIX || extra !== undefined || publicKey.length !== 32 || secretBytes.length !== 16) {
    throw new Error('Это не похоже на код приглашения Loomagram. Скопируйте код целиком.');
  }
  return { publicKey: publicKey.toString('hex'), secret: secretBytes, ...derive(secretBytes) };
}

function derive(secret) {
  const mac = (label) => crypto.createHmac('sha256', secret).update(label).digest();
  return {
    accessToken: mac('access').toString('hex'),
    encKey: mac('rendezvous'),
    dTag: mac('dtag').toString('hex').slice(0, 32),
    ntfyTopic: 'vg' + mac('ntfy').toString('hex').slice(0, 32),
  };
}

function helloTemplate(nonce) {
  return { kind: HELLO_KIND, created_at: 0, tags: [], content: `vibegram-hello:${nonce}` };
}

function signHello(secretKey, nonce) {
  return finalizeEvent(helloTemplate(nonce), secretKey).sig;
}

function verifyHello(publicKey, nonce, sig) {
  if (typeof sig !== 'string' || !/^[0-9a-f]{128}$/.test(sig)) return false;
  const event = { ...helloTemplate(nonce), pubkey: publicKey, sig };
  event.id = getEventHash(event);
  return verifyEvent(event);
}

// Постоянная личность хоста: благодаря ей код приглашения не меняется между запусками.
function loadIdentity(dataDir) {
  const file = path.join(dataDir, 'host.json');
  let saved;
  try {
    saved = JSON.parse(fs.readFileSync(file, 'utf8'));
  } catch (error) {
    if (error.code !== 'ENOENT') {
      throw new Error(`Не удалось прочитать ${file}: ${error.message}. Исправьте или удалите файл.`);
    }
    saved = {
      secretKey: toHex(generateSecretKey()),
      secret: crypto.randomBytes(16).toString('hex'),
      customUrl: '',
      tunnel: true,
      publishLocal: false,
    };
    fs.mkdirSync(dataDir, { recursive: true });
    fs.writeFileSync(file, JSON.stringify(saved, null, 2), { mode: 0o600 });
  }
  const secretKey = Uint8Array.from(Buffer.from(saved.secretKey, 'hex'));
  const secret = Buffer.from(saved.secret, 'hex');
  const publicKey = getPublicKey(secretKey);
  return {
    secretKey,
    publicKey,
    secret,
    customUrl: String(saved.customUrl || '').replace(/\/+$/, ''),
    tunnel: saved.tunnel !== false,
    // Сервер общий, поэтому домашние адреса по умолчанию никому не раздаём.
    publishLocal: saved.publishLocal === true,
    invite: formatInvite(publicKey, secret),
    ...derive(secret),
  };
}

module.exports = { formatInvite, parseInvite, loadIdentity, signHello, verifyHello };

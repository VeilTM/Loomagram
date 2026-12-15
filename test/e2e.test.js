'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');
const WebSocket = require('ws');
const { startServer } = require('../src/server');
const { openDb } = require('../src/server/db');
const { createSession, seal } = require('../src/renderer/js/e2e');

const ACCESS = 'secret-access-token';
const PASSWORD = 'пароль123';
const signChallenge = (nonce) => `sig:${nonce}`;

async function boot(t, dataDir, options) {
  const dir = dataDir ?? fs.mkdtempSync(path.join(os.tmpdir(), 'vibegram-test-'));
  const inbox = new Map(); // вместо почты: адрес -> последний код
  const mail = { down: false };
  const sendCode = async (email, code) => {
    if (mail.down) throw new Error('почта недоступна');
    inbox.set(email, code);
  };
  const server = await startServer({ dataDir: dir, port: 0, accessToken: ACCESS, signChallenge, sendCode, ...options });
  const env = { server, dir, port: server.port, url: `http://127.0.0.1:${server.port}`, clients: [], inbox, mail };
  t.after(async () => {
    env.clients.forEach((c) => c.ws.terminate());
    await server.close();
    if (!dataDir) fs.rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 });
  });
  return env;
}

async function post(env, route, body, headers = {}) {
  const res = await fetch(env.url + route, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', ...headers },
    body: typeof body === 'string' ? body : JSON.stringify(body),
  });
  return { status: res.status, body: await res.json() };
}

const mailOf = (name) => `${Buffer.from(name.toLowerCase()).toString('hex')}@mail.test`;

const askCode = (env, email, headers) => post(env, '/api/code', { email, accessToken: ACCESS }, headers);
const login = (env, email, extra, headers) =>
  post(env, '/api/login', { email, code: env.inbox.get(email), accessToken: ACCESS, ...extra }, headers);

/** Весь вход: письмо с кодом, затем код (и имя, если аккаунта ещё нет). */
async function enter(env, email, extra, headers) {
  const sent = await askCode(env, email, headers);
  return sent.status === 200 ? login(env, email, extra, headers) : sent;
}

async function register(env, username) {
  const res = await enter(env, mailOf(username), { username });
  assert.equal(res.status, 200, JSON.stringify(res.body));
  assert.ok(res.body.token, JSON.stringify(res.body));
  return res.body;
}

/** Аккаунт прежней версии: имя и пароль, без почты. */
function oldAccount(env, username, password) {
  const { openDb } = require('../src/server/db');
  const db = openDb(env.dir);
  const salt = require('node:crypto').randomBytes(16);
  const hash = require('node:crypto').scryptSync(password, salt, 64);
  const { lastInsertRowid } = db.run(
    `INSERT INTO users (username, username_lower, display_name, pass_salt, pass_hash, color, is_owner, created_at)
     VALUES (?, ?, ?, ?, ?, '#65aadd', 0, ?)`,
    username, username.toLowerCase(), username, salt, hash, Date.now(),
  );
  db.close();
  return Number(lastInsertRowid);
}

/** WS-клиент с очередью входящих событий. */
async function open(env) {
  const ws = new WebSocket(`ws://127.0.0.1:${env.port}/ws`);
  const queue = [];
  const waiters = new Set();
  let rid = 0;
  const client = {
    ws,
    queue,
    media: [], // бинарные кадры звука и экрана
    closed: new Promise((resolve) => ws.on('close', (code) => resolve(code))),
    next(match, label = 'event') {
      const index = queue.findIndex(match);
      if (index >= 0) return Promise.resolve(queue.splice(index, 1)[0]);
      return new Promise((resolve, reject) => {
        const waiter = { match, resolve };
        waiter.timer = setTimeout(() => reject(new Error(`timeout: ${label}`)), 3000);
        waiters.add(waiter);
      });
    },
    event: (type) => client.next((m) => m.t === type, type),
    raw: (value) => ws.send(value),
    request(t, params = {}) {
      const id = ++rid;
      ws.send(JSON.stringify({ ...params, t, rid: id }));
      return client.next((m) => m.rid === id, t);
    },
    async ok(t, params) {
      const reply = await client.request(t, params);
      assert.equal(reply.t, 'ok', `${t}: ${reply.error}`);
      return reply;
    },
    async fails(t, params) {
      const reply = await client.request(t, params);
      assert.equal(reply.t, 'error', `${t} должен был отказать`);
      assert.match(reply.error, /[а-яё]/i);
      return reply;
    },
    /** После ping все ранее отправленные сервером события уже получены. */
    async drain() {
      await client.ok('ping');
      queue.length = 0;
    },
    async none(type) {
      await client.ok('ping');
      assert.deepEqual(queue.filter((m) => m.t === type), [], `лишнее событие ${type}`);
    },
  };
  ws.on('message', (data, isBinary) => {
    if (isBinary) return client.media.push(data);
    const message = JSON.parse(data.toString());
    for (const waiter of waiters) {
      if (waiter.match(message)) {
        clearTimeout(waiter.timer);
        waiters.delete(waiter);
        waiter.resolve(message);
        return;
      }
    }
    queue.push(message);
  });
  ws.on('error', () => {});
  await new Promise((resolve, reject) => ws.once('open', resolve).once('error', reject));
  env.clients.push(client);
  return client;
}

async function connect(env, token, auth = { media: 1 }) {
  const client = await open(env);
  client.raw(JSON.stringify({ t: 'auth', token, ...auth }));
  client.ready = await client.event('ready');
  return client;
}

/** Регистрирует пользователей и подключает каждого. */
async function people(env, ...names) {
  const accounts = [];
  for (const name of names) accounts.push(await register(env, name));
  const clients = [];
  for (const account of accounts) {
    const client = await connect(env, account.token);
    client.id = account.user.id;
    client.token = account.token;
    clients.push(client);
  }
  for (const client of clients) await client.drain();
  return clients;
}

/** Группа или канал первого клиента, остальные в него вступают. */
async function chat(clients, type = 'group', name = 'Общалка') {
  const [first, ...rest] = clients;
  const { channel } = await first.ok('create_chat', { type, name });
  for (const client of rest) await client.ok('join_chat', { channelId: channel.id });
  for (const client of clients) await client.drain();
  return channel;
}

async function upload(env, token, body, name, type) {
  const res = await fetch(`${env.url}/api/upload`, {
    method: 'POST',
    headers: { Authorization: `Bearer ${token}`, 'X-File-Name': encodeURIComponent(name), 'Content-Type': type },
    body,
    duplex: 'half',
  });
  return { status: res.status, body: await res.json() };
}


/** Программа пользователя: сессия шифрования поверх тестового клиента. */
async function app(env, account, box = { codes: [], pins: {} }) {
  const client = await connect(env, account.token);
  const sent = [];
  const e2e = createSession({
    load: async () => structuredClone(box),
    save: async (next) => Object.assign(box, structuredClone(next)),
    request: (t, data) => client.ok(t, data),
  });
  await e2e.incoming(client.ready);
  await e2e.settled();
  const self = {
    client, e2e, box, id: account.user.id,
    async call(t, data) {
      const prepared = await e2e.outgoing(t, data);
      sent.push(prepared);
      const reply = await client.ok(prepared.t, prepared.data);
      const opened = await e2e.incoming(reply, { t, data });
      return t === 'search' ? e2e.search(data, opened) : opened;
    },
    async event(type) { return e2e.incoming(await client.event(type)); },
    // всё, что пришло о других людях и чатах, сессия должна увидеть
    async sync() {
      await client.ok('ping');
      for (const message of client.queue.splice(0)) await e2e.incoming(message);
    },
  };
  return self;
}

async function pair(env) {
  const a = await register(env, 'alice');
  const b = await register(env, 'bob');
  const alice = await app(env, a);
  const bob = await app(env, b);
  const { channel } = await alice.call('open_dm', { userId: bob.id });
  await alice.sync();
  await bob.sync();
  return { alice, bob, channel, accounts: [a, b] };
}

test('код восстановления: из него получается тот же ключ, опечатка отклоняется', async () => {
  const code = await seal.newCode();
  assert.match(code, /^([0-9A-HJKMNP-TV-Z]{4}-){6}[0-9A-HJKMNP-TV-Z]{4}$/);
  const one = await seal.keysFrom(code);
  const two = await seal.keysFrom(code.toLowerCase().replaceAll('-', ' '));
  assert.equal(one.publicKey, two.publicKey);
  const wrong = (code[0] === 'A' ? 'B' : 'A') + code.slice(1);
  await assert.rejects(seal.keysFrom(wrong), /код/i);
});

test('личная переписка: сервер видит только шифр, собеседник читает', async (t) => {
  const env = await boot(t);
  const { alice, bob, channel } = await pair(env);
  assert.equal(alice.e2e.state(channel.id), 'sealed');

  const { message } = await alice.call('send', { channelId: channel.id, text: 'секрет про пироги', nonce: 1 });
  assert.equal(message.text, 'секрет про пироги');
  const got = (await bob.event('message')).message;
  assert.equal(got.text, 'секрет про пироги');
  assert.equal(got.sealed, true);

  const reply = await bob.call('send', { channelId: channel.id, text: 'ответ', replyTo: message.id });
  assert.equal(reply.message.replyTo.text, 'секрет про пироги');

  await alice.call('edit', { messageId: message.id, text: 'новый секрет' });
  await bob.sync();
  const history = await bob.call('history', { channelId: channel.id });
  assert.deepEqual(history.messages.map((m) => m.text), ['новый секрет', 'ответ']);
  const found = await bob.call('search', { query: 'НОВЫЙ', channelId: channel.id });
  assert.deepEqual(found.messages.map((m) => m.text), ['новый секрет']);

  const db = openDb(env.dir);
  const stored = JSON.stringify(db.all('SELECT text, text_lower, extra FROM messages'));
  db.close();
  assert.ok(!/секрет|пироги|ответ/.test(stored), stored);
});

test('опрос, стикер и файл шифруются; пересылка в другую личку читается', async (t) => {
  const env = await boot(t);
  const { alice, bob, channel, accounts } = await pair(env);

  await alice.call('send', { channelId: channel.id, text: '', poll: { question: 'Куда идём?', options: ['В кино', 'В парк'] } });
  const poll = (await bob.event('message')).message;
  assert.equal(poll.poll.question, 'Куда идём?');
  await bob.call('vote', { messageId: poll.id, option: 1 });
  const voted = (await alice.event('message_updated')).message;
  assert.deepEqual(voted.poll.options[1], { text: 'В парк', userIds: [bob.id] });

  await alice.call('send', { channelId: channel.id, text: '', sticker: 'heart' });
  assert.equal((await bob.event('message')).message.sticker, 'heart');

  const plain = new TextEncoder().encode('содержимое тайного файла');
  const locked = await alice.e2e.sealFile(channel.id, { name: 'план.txt', type: 'text/plain', bytes: plain });
  assert.ok(!Buffer.from(locked.bytes).includes(Buffer.from('тайного')));
  const uploaded = await upload(env, accounts[0].token, Buffer.from(locked.bytes), locked.name, locked.type);
  alice.e2e.uploaded(uploaded.body.file.id, locked.meta);
  await alice.call('send', { channelId: channel.id, text: '', fileId: uploaded.body.file.id });
  const file = (await bob.event('message')).message.file;
  assert.equal(file.name, 'план.txt');
  assert.equal(file.mime, 'text/plain');
  const raw = await (await fetch(`${env.url}/files/${file.id}`)).arrayBuffer();
  assert.equal(new TextDecoder().decode(await bob.e2e.openFile(file, raw)), 'содержимое тайного файла');

  const carol = await app(env, await register(env, 'carol'));
  await bob.sync();
  const { channel: second } = await bob.call('open_dm', { userId: carol.id });
  await carol.sync();
  const source = (await bob.call('history', { channelId: channel.id })).messages.find((m) => m.file);
  await bob.call('forward', { messageId: source.id, channelId: second.id });
  const forwarded = (await carol.event('message')).message;
  assert.equal(forwarded.forwardedFrom, alice.id);
  assert.equal(forwarded.file.name, 'план.txt');
  assert.equal(new TextDecoder().decode(await carol.e2e.openFile(forwarded.file, raw)), 'содержимое тайного файла');
});

test('ключ: новый компьютер с кодом читает переписку, без кода — нет; смена ключа останавливает отправку', async (t) => {
  const env = await boot(t);
  const { alice, bob, channel, accounts } = await pair(env);
  await bob.call('send', { channelId: channel.id, text: 'до переезда' });

  // новое устройство получает ключ с сервера само, без кода
  const elsewhere = await app(env, accounts[1]);
  assert.equal(elsewhere.e2e.status(), 'ready');
  assert.equal(elsewhere.e2e.code(), bob.e2e.code());
  const history = await elsewhere.call('history', { channelId: channel.id });
  assert.equal(history.messages[0].text, 'до переезда');

  // если на сервере ключа нет (аккаунт заведён давно), остаётся ввод кода
  const store = openDb(env.dir);
  store.run('DELETE FROM e2e_escrow WHERE user_id = ?', accounts[1].user.id);
  store.close();
  const stranger = await app(env, accounts[1]);
  assert.equal(stranger.e2e.status(), 'need-code');
  await assert.rejects(stranger.call('send', { channelId: channel.id, text: 'нет' }), /код восстановления/);
  await assert.rejects(stranger.e2e.enterCode(await seal.newCode()), /не подходит/);
  await stranger.e2e.enterCode(bob.e2e.code());

  assert.equal(await alice.e2e.fingerprint(channel.id), await bob.e2e.fingerprint(channel.id));
  const lost = await app(env, accounts[1]);
  await lost.e2e.startOver();
  await alice.sync();
  assert.equal(alice.e2e.state(channel.id), 'changed');
  await assert.rejects(alice.call('send', { channelId: channel.id, text: 'нет' }), /сменился/);
  // старое по-прежнему читается, после согласия отправка возобновляется
  assert.equal((await alice.call('history', { channelId: channel.id })).messages[0].text, 'до переезда');
  await alice.e2e.trust(channel.id);
  await alice.call('send', { channelId: channel.id, text: 'снова' });
  await lost.sync();
  assert.equal((await lost.call('history', { channelId: channel.id })).messages.at(-1).text, 'снова');
});

test('сервер не подсунет чужой текст и не заставит писать открыто', async (t) => {
  const env = await boot(t);
  const { alice, bob, channel } = await pair(env);
  const { message } = await alice.call('send', { channelId: channel.id, text: 'моё' });
  const db = openDb(env.dir);
  db.run('UPDATE messages SET user_id = ? WHERE id = ?', bob.id, message.id);
  db.run('UPDATE users SET e2e_key = NULL WHERE id = ?', bob.id);
  db.close();
  const forged = (await bob.call('history', { channelId: channel.id })).messages[0];
  assert.notEqual(forged.text, 'моё');
  assert.equal(forged.broken, true);
  await alice.e2e.incoming({ t: 'user', user: { id: bob.id, e2eKey: null } });
  assert.equal(alice.e2e.state(channel.id), 'changed');
  await assert.rejects(alice.call('send', { channelId: channel.id, text: 'открыто?' }));
});

test('кадры личного звонка зашифрованы, подменённые отбрасываются', async (t) => {
  const env = await boot(t);
  const { alice, bob, channel } = await pair(env);
  const frame = new Uint8Array(14 + 6);
  frame.set([1, 1], 0);
  frame.set([9, 8, 7, 6, 5, 4], 14);
  const sealed = new Uint8Array(await alice.e2e.sealFrame(channel.id, frame.buffer));
  assert.notDeepEqual([...sealed.slice(-6)], [9, 8, 7, 6, 5, 4]);
  const relayed = (packet) => {
    const out = new Uint8Array(4 + packet.length);
    new DataView(out.buffer).setUint32(0, alice.id);
    out.set(packet, 4);
    return out.buffer;
  };
  const opened = new Uint8Array(await bob.e2e.openFrame(channel.id, relayed(sealed)));
  assert.deepEqual([...opened.slice(4 + 14)], [9, 8, 7, 6, 5, 4]);
  assert.equal(await bob.e2e.openFrame(channel.id, relayed(frame)), null);
  sealed[sealed.length - 1] ^= 1;
  assert.equal(await bob.e2e.openFrame(channel.id, relayed(sealed)), null);
});

test('жалоба на зашифрованное: текст со слов жалобщика, решает только человек', async (t) => {
  const env = await boot(t);
  const { alice, bob, channel } = await pair(env);
  await alice.call('send', { channelId: channel.id, text: 'обидные слова' });
  const got = (await bob.event('message')).message;
  await bob.call('report', { userId: alice.id, messageId: got.id, reason: 'spam' });
  const db = openDb(env.dir);
  const report = db.get('SELECT * FROM reports');
  db.close();
  assert.match(report.text, /обидные слова/);
  assert.match(report.text, /со слов/i);
  assert.equal(report.unverified, 1);
});

test('группы и боты без ключа остаются как были', async (t) => {
  const env = await boot(t);
  const { alice, bob } = await pair(env);
  const { channel } = await alice.call('create_chat', { type: 'group', name: 'Двор' });
  await bob.call('join_chat', { channelId: channel.id });
  await alice.sync();
  assert.equal(alice.e2e.state(channel.id), 'none');
  await alice.call('send', { channelId: channel.id, text: 'всем привет' });
  await alice.client.fails('send', { channelId: channel.id, enc: 'e2e1.' + 'A'.repeat(40) });
});

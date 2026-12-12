'use strict';
// Поиск адреса без интернета: вместо реле — локальный WebSocket-сервер, вместо мессенджера — /api/hello.
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const http = require('node:http');
const os = require('node:os');
const path = require('node:path');
const { WebSocketServer } = require('ws');
const { loadIdentity, parseInvite, signHello, verifyHello } = require('../src/main/invite');
const { buildRecord, openRecord, publishRecord, fetchRecord } = require('../src/main/rendezvous');
const { resolveInvite } = require('../src/main/resolve');
const { localAddresses } = require('../src/main/net-addresses');
const { URL_PATTERN } = require('../src/main/tunnel');

const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), 'vg-disc-'));

function fakeRelay(t) {
  const events = [];
  const server = new WebSocketServer({ port: 0, host: '127.0.0.1' });
  server.on('connection', (socket) => {
    socket.on('message', (raw) => {
      const msg = JSON.parse(raw);
      if (msg[0] === 'EVENT') {
        events.unshift(msg[1]);
        socket.send(JSON.stringify(['OK', msg[1].id, true, '']));
      } else {
        for (const event of events) socket.send(JSON.stringify(['EVENT', msg[1], event]));
        socket.send(JSON.stringify(['EOSE', msg[1]]));
      }
    });
  });
  t.after(() => server.close());
  return new Promise((resolve) => {
    server.on('listening', () => {
      resolve({ events, options: { relays: [`ws://127.0.0.1:${server.address().port}`], ntfy: null, graceMs: 50 } });
    });
  });
}

function fakeHost(t, secretKey) {
  const server = http.createServer((req, res) => {
    const nonce = new URL(req.url, 'http://x').searchParams.get('nonce');
    res.end(JSON.stringify({ app: 'vibegram', version: 1, sig: signHello(secretKey, nonce) }));
  });
  t.after(() => server.close());
  return new Promise((resolve) => {
    server.listen(0, '127.0.0.1', () => resolve(`http://127.0.0.1:${server.address().port}`));
  });
}

test('код приглашения стабилен между запусками и разбирается обратно', () => {
  const dir = tmp();
  const first = loadIdentity(dir);
  const second = loadIdentity(dir);
  assert.strictEqual(first.invite, second.invite);
  const parsed = parseInvite(` ${first.invite}\n`);
  assert.strictEqual(parsed.publicKey, first.publicKey);
  assert.strictEqual(parsed.accessToken, first.accessToken);
  assert.throws(() => parseInvite('vg1.abc.def'), /приглашения/);
});

test('подпись hello проверяется только ключом хоста и только для своего nonce', () => {
  const a = loadIdentity(tmp());
  const b = loadIdentity(tmp());
  const nonce = 'ab'.repeat(32);
  const sig = signHello(a.secretKey, nonce);
  assert.ok(verifyHello(a.publicKey, nonce, sig));
  assert.ok(!verifyHello(b.publicKey, nonce, sig));
  assert.ok(!verifyHello(a.publicKey, 'cd'.repeat(32), sig));
});

test('запись зашифрована, подделка и чужая запись отвергаются', () => {
  const identity = loadIdentity(tmp());
  const event = buildRecord(identity, [{ url: 'https://abc.trycloudflare.com', via: 'internet' }]);
  assert.ok(!JSON.stringify(event).includes('trycloudflare'));
  const invite = parseInvite(identity.invite);
  const plain = JSON.parse(JSON.stringify(event));
  assert.strictEqual(openRecord(invite, plain).addresses[0].url, 'https://abc.trycloudflare.com');
  assert.strictEqual(openRecord(invite, { ...plain, content: `${plain.content}AA` }), null);
  assert.strictEqual(openRecord(parseInvite(loadIdentity(tmp()).invite), plain), null);
});

test('после смены адреса клиент находит новый', async (t) => {
  const identity = loadIdentity(tmp());
  const relay = await fakeRelay(t);
  const cacheDir = tmp();

  const oldUrl = await fakeHost(t, identity.secretKey);
  await publishRecord(identity, [{ url: oldUrl, via: 'internet' }], relay.options);
  const first = await resolveInvite(identity.invite, { cacheDir, rendezvous: relay.options, directWaitMs: 50 });
  assert.strictEqual(first.url, oldUrl);

  // хост «переехал»: старый адрес мёртв, опубликован новый
  relay.events.length = 0;
  const newUrl = await fakeHost(t, identity.secretKey);
  const cacheFile = path.join(cacheDir, 'known-hosts.json');
  fs.writeFileSync(cacheFile, JSON.stringify({ [identity.publicKey]: { url: 'http://127.0.0.1:9', via: 'internet' } }));
  await publishRecord(identity, [{ url: newUrl, via: 'internet' }], relay.options);
  const second = await resolveInvite(identity.invite, { cacheDir, rendezvous: relay.options, directWaitMs: 50 });
  assert.strictEqual(second.url, newUrl);
});

test('сервер с чужим ключом не принимается', async (t) => {
  const identity = loadIdentity(tmp());
  const impostor = loadIdentity(tmp());
  const relay = await fakeRelay(t);
  const url = await fakeHost(t, impostor.secretKey);
  await publishRecord(identity, [{ url, via: 'lan' }], relay.options);
  await assert.rejects(
    resolveInvite(identity.invite, { rendezvous: relay.options }),
    /сервер не отвечает/,
  );
});

test('пустые реле дают понятную ошибку', async (t) => {
  const relay = await fakeRelay(t);
  const identity = loadIdentity(tmp());
  assert.strictEqual(await fetchRecord(parseInvite(identity.invite), relay.options), null);
  await assert.rejects(resolveInvite(identity.invite, { rendezvous: relay.options }), /Не удалось найти/);
});

test('локальные адреса: LAN и Tailscale берём, виртуальные пропускаем', () => {
  const ipv4 = (address) => [{ address, family: 'IPv4', internal: false }];
  const list = localAddresses(5000, {
    Ethernet: ipv4('192.168.1.10'),
    Tailscale: ipv4('100.101.102.103'),
    'vEthernet (WSL)': ipv4('172.20.0.1'),
    Public: ipv4('8.8.8.8'),
    'Radmin VPN': ipv4('26.10.20.30'),
    'quattro-tun': ipv4('172.19.0.1'),
  });
  assert.deepStrictEqual(list, [
    { url: 'http://192.168.1.10:5000', via: 'lan' },
    { url: 'http://100.101.102.103:5000', via: 'tailscale' },
    { url: 'http://26.10.20.30:5000', via: 'lan' },
  ]);
});

test('адрес туннеля вытаскивается из лога cloudflared', () => {
  assert.strictEqual(
    'INF |  https://big-red-fox.trycloudflare.com  |'.match(URL_PATTERN)[0],
    'https://big-red-fox.trycloudflare.com',
  );
  assert.strictEqual('Post "https://api.trycloudflare.com/tunnel"'.match(URL_PATTERN), null);
});

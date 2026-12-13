'use strict';
// Всё, что происходит по кнопке «Запустить сервер»: сервер, туннель, публикация адреса.
const path = require('node:path');
const { loadIdentity, signHello } = require('./invite');
const { publishRecord } = require('./rendezvous');
const { localAddresses } = require('./net-addresses');
const { createTunnel } = require('./tunnel');

const PREFERRED_PORT = 47600;
const REPUBLISH_MS = 10 * 60_000;
const ADDRESS_CHECK_MS = 20_000;

function createHost({ dataDir, cloudflaredPath, onStatus = () => {}, rendezvous, startServer, sendCode }) {
  let server = null;
  let tunnel = null;
  let identity = null;
  let starting = null;
  let timers = [];
  let publishing = false;
  let dirty = false;
  let lastPublish = 0;
  let status = idleStatus();

  function idleStatus() {
    return { running: false, port: null, publicUrl: null, tunnel: 'off', published: false, addresses: [], message: '' };
  }

  function update(patch) {
    status = { ...status, ...patch };
    onStatus(status);
  }

  function collectAddresses() {
    const list = identity.publishLocal ? localAddresses(status.port) : [];
    if (identity.customUrl) list.push({ url: identity.customUrl, via: 'custom' });
    if (status.publicUrl) list.push({ url: status.publicUrl, via: 'internet' });
    return list;
  }

  async function publish() {
    if (!server) return;
    if (publishing) {
      dirty = true;
      return;
    }
    publishing = true;
    try {
      do {
        dirty = false;
        const addresses = collectAddresses();
        update({ addresses });
        const accepted = await publishRecord(identity, addresses, rendezvous);
        lastPublish = Date.now();
        if (server) update({ published: accepted > 0 });
      } while (dirty && server);
    } finally {
      publishing = false;
    }
  }

  function refresh() {
    if (!server) return;
    const changed = JSON.stringify(collectAddresses()) !== JSON.stringify(status.addresses);
    const stale = Date.now() - lastPublish > (status.published ? REPUBLISH_MS : 60_000);
    if (changed || stale) publish();
  }

  async function launch() {
    const data = path.join(dataDir, 'server');
    identity = loadIdentity(dataDir);
    const start = startServer || require('../server').startServer;
    const options = {
      dataDir: data,
      accessToken: identity.accessToken,
      signChallenge: (nonce) => signHello(identity.secretKey, nonce),
      sendCode,
      llm: process.env.VIBEGRAM_LLM || 'http://127.0.0.1:1235', // LM Studio на этом же ПК
    };
    try {
      server = await start({ ...options, port: PREFERRED_PORT });
    } catch (error) {
      if (error.code !== 'EADDRINUSE' && error.code !== 'EACCES') throw error;
      server = await start({ ...options, port: 0 });
    }
    update({ running: true, port: server.port, message: '' });
    if (identity.tunnel) {
      tunnel = createTunnel({
        binary: cloudflaredPath,
        port: server.port,
        dataDir,
        onChange: ({ state, url, message }) => {
          update({ tunnel: state, publicUrl: url, message });
          publish();
        },
      });
    }
    publish();
    timers = [setInterval(refresh, ADDRESS_CHECK_MS)];
  }

  return {
    async start() {
      if (!server) {
        starting ??= launch().finally(() => { starting = null; });
        await starting;
      }
      return {
        invite: identity.invite,
        url: `http://127.0.0.1:${server.port}`,
        accessToken: identity.accessToken,
        status,
      };
    },
    async stop() {
      if (starting) await starting.catch(() => {});
      timers.forEach(clearInterval);
      tunnel?.stop();
      tunnel = null;
      const closing = server;
      server = null;
      status = idleStatus();
      onStatus(status);
      await closing?.close();
    },
    status: () => status,
    async backup(dir) {
      if (!server) throw new Error('Сервер не запущен');
      return server.backup(dir);
    },
    isRunning: () => Boolean(server),
    busy: () => Boolean(server?.busy?.()),
  };
}

module.exports = { createHost };

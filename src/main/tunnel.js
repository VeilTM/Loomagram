'use strict';
// Бесплатный quick tunnel cloudflared: адрес случайный, поэтому о каждой смене сообщаем наружу.
// Упавший или «тихо умерший» туннель перезапускается.
const { spawn } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');

const URL_PATTERN = /https:\/\/(?!api\.)[a-z0-9-]+\.trycloudflare\.com/;
const HEALTH_INTERVAL = 45_000;
const HEALTH_FAILURES = 3;
const CONNECT_TIMEOUT = 40_000;
const BLOCKED_MESSAGE =
  'Cloudflare не отвечает с этого ПК (обычно мешает VPN или провайдер). Отключите VPN либо добавьте ' +
  'cloudflared.exe в его исключения. Пока это не исправлено, из интернета к серверу никто не зайдёт.';

function createTunnel({ binary, port, dataDir, onChange }) {
  let child = null;
  let stopped = false;
  let restartTimer = null;
  let healthTimer = null;
  let delay = 3000;

  const emit = (state, url = null, message = '') => {
    if (!stopped) onChange({ state, url, message });
  };

  function launch() {
    if (stopped) return;
    if (!fs.existsSync(binary)) {
      emit('error', null, 'cloudflared.exe не найден: доступ только по локальной сети и Tailscale.');
      return;
    }
    emit('starting', null, 'Создаю туннель Cloudflare…');
    // Пустой конфиг: чужой ~/.cloudflared/config.yaml ломает quick tunnel.
    const config = path.join(dataDir, 'cloudflared.yml');
    fs.writeFileSync(config, '');
    const proc = spawn(
      binary,
      ['tunnel', '--config', config, '--no-autoupdate', '--url', `http://127.0.0.1:${port}`],
      { windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] },
    );
    child = proc;

    let url = null;
    let online = false;
    let tail = '';
    // cloudflared сам бесконечно повторяет попытки, поэтому о «не получается» сообщаем по таймеру.
    const connectTimer = setTimeout(() => {
      emit('error', null, BLOCKED_MESSAGE);
    }, CONNECT_TIMEOUT);
    proc.on('close', () => clearTimeout(connectTimer));
    const read = (chunk) => {
      tail = (tail + chunk).slice(-4000);
      url ??= tail.match(URL_PATTERN)?.[0] ?? null;
      if (!online && url && tail.includes('Registered tunnel connection')) {
        online = true;
        clearTimeout(connectTimer);
        delay = 3000;
        emit('online', url);
        watch(proc, url);
      }
    };
    proc.stdout.on('data', read);
    proc.stderr.on('data', read);
    proc.on('error', (error) => emit('error', null, `Не удалось запустить cloudflared: ${error.message}`));
    proc.on('close', () => {
      if (child !== proc) return;
      child = null;
      clearInterval(healthTimer);
      if (stopped) return;
      emit('error', null, 'Туннель Cloudflare отключился, перезапускаю…');
      restartTimer = setTimeout(launch, delay);
      delay = Math.min(delay * 2, 60_000);
    });
  }

  // Перезапуск только если адрес раньше отвечал: иначе блокировка trycloudflare на этом ПК
  // превратилась бы в бесконечную смену адресов.
  function watch(proc, url) {
    let worked = false;
    let failures = 0;
    clearInterval(healthTimer);
    healthTimer = setInterval(async () => {
      try {
        const response = await fetch(`${url}/api/hello?nonce=${'0'.repeat(64)}`, {
          signal: AbortSignal.timeout(10_000),
        });
        if (!response.ok) throw new Error(String(response.status));
        worked = true;
        failures = 0;
      } catch {
        if (worked && ++failures >= HEALTH_FAILURES) proc.kill();
      }
    }, HEALTH_INTERVAL);
  }

  launch();
  return {
    stop() {
      stopped = true;
      clearTimeout(restartTimer);
      clearInterval(healthTimer);
      child?.kill();
      child = null;
    },
  };
}

module.exports = { createTunnel, URL_PATTERN };

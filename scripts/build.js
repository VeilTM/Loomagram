'use strict';
// Две программы из одного кода:
//   Vibegram-Server.exe — для владельца сервера;
//   Vibegram-Setup.exe и Vibegram.exe — для всех, в них вшито, к какому серверу подключаться.
const fs = require('node:fs');
const path = require('node:path');
const builder = require('electron-builder');
const { loadIdentity } = require('../src/main/invite');

const root = path.join(__dirname, '..');
// Та же папка, которой пользуется Vibegram-Server.exe (см. main.js).
const serverData = path.join(process.env.APPDATA, 'vibegram-server');

function writeConfig(name, value) {
  const file = path.join(root, 'build', name);
  fs.writeFileSync(file, JSON.stringify(value));
  return file;
}

const { buildPtt } = require('./ptt');

function config({ appId, productName, win, extraResources, publish = null, folder = '', ...rest }) {
  return {
    publish, // откуда программа берёт обновления; null — не обновляется
    appId,
    productName,
    directories: { output: path.join(process.env.VIBEGRAM_OUT || 'dist', folder), buildResources: 'build' }, // своя папка — если программы из dist сейчас запущены
    files: ['src/**/*', 'package.json'],
    extraResources: [...extraResources, { from: 'build/ptt.exe', to: 'ptt.exe' }],
    win: { target: win, icon: 'build/icon.png', signExecutable: false },
    ...rest,
  };
}

async function main() {
  buildPtt();
  const identity = loadIdentity(serverData);
  // Только приглашение: открытый ключ и общий секрет. Приватный ключ остаётся в host.json.
  // Адрес сервера вшивается в программу: клиент подключается к нему напрямую, без поиска.
  const serverUrl = process.env.VIBEGRAM_SERVER_URL || 'https://loomagram.site';
  const clientFile = writeConfig('client.json', { mode: 'join', invite: identity.invite, url: serverUrl });
  const serverFile = writeConfig('server.json', { mode: 'host' });
  // Админская программа: тот же клиент, но сразу открывает панель. Права проверяет сервер по аккаунту.
  const adminFile = writeConfig('admin.json', { mode: 'join', invite: identity.invite, admin: true, url: serverUrl });

  await builder.build({
    publish: 'never', // релиз выкладывается вручную
    targets: builder.Platform.WINDOWS.createTarget(),
    config: config({
      appId: 'app.vibegram.server',
      productName: 'Loomagram Server',
      // своё имя, иначе установщик встанет в папку обычной программы
      extraMetadata: { name: 'vibegram-server' },
      win: ['portable', 'nsis'],
      // своя папка: у сервера свой latest.yml, и клиентский не должен его затирать
      folder: 'server',
      // приватный репозиторий: ключ владелец вводит уже в программе
      publish: [{ provider: 'github', owner: 'VeilTM', repo: 'loomagram-server', private: true }],
      extraResources: [
        { from: serverFile, to: 'vibegram.json' },
        { from: 'bin/cloudflared.exe', to: 'cloudflared.exe' },
      ],
      portable: { artifactName: 'Loomagram-Server.exe', unpackDirName: 'LoomagramServer' },
      nsis: { artifactName: 'Loomagram-Server-Setup.exe', oneClick: true, perMachine: false, include: 'build/installer-server.nsh' },
    }),
  });

  if (process.env.VIBEGRAM_ONLY === 'server') return;

  await builder.build({
    publish: 'never',
    targets: builder.Platform.WINDOWS.createTarget(),
    config: config({
      appId: 'app.vibegram.desktop',
      productName: 'Loomagram',
      win: ['portable', 'nsis'],
      extraResources: [{ from: clientFile, to: 'vibegram.json' }],
      portable: { artifactName: 'Loomagram.exe', unpackDirName: 'LoomagramClient' },
      nsis: { artifactName: 'Loomagram-Setup.exe', oneClick: true, perMachine: false, include: 'build/installer.nsh' },
      publish: [{ provider: 'github', owner: 'VeilTM', repo: 'Loomagram' }],
    }),
  });

  await builder.build({
    publish: 'never',
    targets: builder.Platform.WINDOWS.createTarget(),
    config: config({
      appId: 'app.vibegram.admin',
      productName: 'Loomagram Admin',
      win: ['portable'],
      extraResources: [{ from: adminFile, to: 'vibegram.json' }],
      portable: { artifactName: 'Loomagram-Admin.exe', unpackDirName: 'LoomagramAdmin' },
    }),
  });

  console.log(`\nГотово. Ключ вашего сервера: ${path.join(serverData, 'host.json')} — сделайте его копию.`);
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});

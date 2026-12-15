'use strict';
// Сборка для Linux (x64 и arm64): клиент и сервер, AppImage и deb. Запускается на Linux,
// обычно в контейнере electronuserland/builder. Ключ сервера сюда не нужен: build/client.json
// и build/server.json заранее готовит `npm run build` на компьютере сервера.
// VIBEGRAM_ONLY=client|server — собрать только одну программу.
const fs = require('node:fs');
const path = require('node:path');
const builder = require('electron-builder');

const root = path.join(__dirname, '..');
const out = process.env.VIBEGRAM_OUT || 'dist/linux';
const only = process.env.VIBEGRAM_ONLY;

function need(file, hint) {
  if (!fs.existsSync(path.join(root, file))) throw new Error(`нет ${file}: ${hint}`);
  return file;
}

function config({ appId, productName, executableName, artifact, repo, folder, extraResources, extraMetadata }) {
  return {
    appId,
    productName,
    extraMetadata: { homepage: 'https://github.com/VeilTM/Loomagram', ...extraMetadata },
    directories: { output: path.join(out, folder), buildResources: 'build' },
    files: ['src/**/*', 'package.json'],
    extraResources,
    publish: [{ provider: 'github', ...repo }],
    linux: {
      target: ['AppImage', 'deb'].map((target) => ({ target, arch: ['x64', 'arm64'] })),
      icon: 'build/icon.png',
      category: 'Network',
      executableName,
      maintainer: 'VeilTM <365970827+VeilTM@users.noreply.github.com>',
      artifactName: `${artifact}-\${arch}.\${ext}`,
    },
    deb: { packageName: executableName },
  };
}

async function build(options) {
  await builder.build({ publish: 'never', targets: builder.Platform.LINUX.createTarget(), config: config(options) });
}

async function main() {
  const fromWindows = 'сначала выполните `npm run build` на компьютере сервера';
  if (only !== 'server') {
    await build({
      appId: 'app.vibegram.desktop',
      productName: 'Loomagram',
      executableName: 'loomagram',
      artifact: 'Loomagram',
      folder: 'client',
      repo: { owner: 'VeilTM', repo: 'Loomagram' },
      extraResources: [{ from: need('build/client.json', fromWindows), to: 'vibegram.json' }],
    });
  }
  if (only !== 'client') {
    // cloudflared свой под каждую архитектуру: ${arch} подставляет electron-builder
    for (const arch of ['x64', 'arm64']) need(`bin/cloudflared-linux-${arch}`, 'скачайте его из релизов cloudflare/cloudflared');
    await build({
      appId: 'app.vibegram.server',
      productName: 'Loomagram Server',
      executableName: 'loomagram-server',
      artifact: 'Loomagram-Server',
      folder: 'server',
      extraMetadata: { name: 'vibegram-server' },
      repo: { owner: 'VeilTM', repo: 'loomagram-server', private: true },
      extraResources: [
        { from: need('build/server.json', fromWindows), to: 'vibegram.json' },
        { from: 'bin/cloudflared-linux-${arch}', to: 'cloudflared' },
      ],
    });
  }
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});

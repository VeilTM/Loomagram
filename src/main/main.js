'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const {
  app, BrowserWindow, Menu, Notification, Tray, clipboard, desktopCapturer, dialog, ipcMain, nativeImage, safeStorage,
  session, shell,
} = require('electron');
const { createHost, readSavedSettings, saveSettings } = require('./host');
const { createMailer, SCRIPT: MAIL_SCRIPT } = require('./mailer');
const { resolveInvite } = require('./resolve');
const { fetchPreview } = require('./preview');
const { createPtt } = require('./ptt');
const { isInstalled, createAutostart, createUpdater, startHidden, markHidden } = require('./updater');
const { createUpdateKey, REPO } = require('./update-key');

// Одна кодовая база, две сборки: сервер владельца и клиент для всех, в который вшит этот сервер.
// Что именно собрано, сказано в resources/vibegram.json; при запуске из исходников это сервер.
function readBuild() {
  if (!app.isPackaged) {
    const invite = process.env.VIBEGRAM_INVITE;
    const admin = process.env.VIBEGRAM_ADMIN === '1';
    return invite ? { mode: 'join', invite, admin } : { mode: 'host', invite: null, admin: false };
  }
  const config = JSON.parse(fs.readFileSync(path.join(process.resourcesPath, 'vibegram.json'), 'utf8'));
  return {
    mode: config.mode === 'join' ? 'join' : 'host',
    invite: config.invite || null,
    admin: config.admin === true,
    url: typeof config.url === 'string' && config.url ? config.url.replace(/\/+$/, '') : null,
  };
}
const build = readBuild();
const isHost = build.mode === 'host';
const isWindows = process.platform === 'win32';
const cloudflaredName = isWindows ? 'cloudflared.exe' : 'cloudflared';

// У сервера и клиента разные папки данных, поэтому их можно запустить на одном ПК.
// --profile=имя даёт ещё одну независимую копию (удобно для проверки).
const profile = process.argv.find((arg) => arg.startsWith('--profile='))?.slice(10);
const suffix = profile && /^[\w-]{1,32}$/.test(profile) ? `-${profile}` : '';
app.setPath('userData', path.join(app.getPath('appData'), `vibegram-${isHost ? 'server' : build.admin ? 'admin' : 'client'}${suffix}`));

const rendererFile = path.join(__dirname, '..', 'renderer', 'index.html');
const rendererUrl = pathToFileURL(rendererFile).href;
const iconFile = path.join(__dirname, 'icon.png');
const cloudflaredPath = app.isPackaged
  ? path.join(process.resourcesPath, cloudflaredName)
  : path.join(__dirname, '..', '..', 'bin', cloudflaredName);

let win = null;
let tray = null;
let host = null;
let quitting = false;
let screenChoice = null;
let trayHintShown = false;
let autostart = null;
let installing = false; // сервер остановлен ради обновления: не поднимать его заново
let updater = null;
let updateKey = null;
let mailer = null;

const send = (channel, value) => {
  if (win && !win.isDestroyed()) win.webContents.send(channel, value);
};

const ptt = createPtt({
  file: app.isPackaged ? path.join(process.resourcesPath, 'ptt.exe') : path.join(__dirname, '..', '..', 'build', 'ptt.exe'),
  onChange: (held) => send('ptt:state', held),
});

function isOwnPage(url) {
  return String(url || '').split(/[?#]/)[0] === rendererUrl;
}

// Ссылки из чата открываются в браузере, вложения скачиваются; само окно никуда не уходит.
function openLink(url) {
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    return;
  }
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return;
  if (/^\/files\/[0-9a-f]{32}$/.test(parsed.pathname)) win.webContents.downloadURL(url);
  else shell.openExternal(url);
}

function showWindow() {
  if (!win) return createWindow();
  if (win.isMinimized()) win.restore();
  win.show();
  win.focus();
}

function createWindow({ show = true } = {}) {
  win = new BrowserWindow({
    show,
    width: 1200,
    height: 780,
    minWidth: 800,
    minHeight: 560,
    backgroundColor: '#090b0f',
    title: 'Loomagram',
    icon: iconFile,
    autoHideMenuBar: true,
    webPreferences: {
      preload: path.join(__dirname, 'preload.js'),
      contextIsolation: true,
      sandbox: true,
      nodeIntegration: false,
      backgroundThrottling: false, // иначе в свёрнутом окне отстают уведомления и звонки
    },
  });
  win.setMenu(null);
  win.webContents.setWindowOpenHandler(({ url }) => {
    openLink(url);
    return { action: 'deny' };
  });
  win.webContents.on('will-navigate', (event, url) => {
    if (isOwnPage(url)) return;
    event.preventDefault();
    openLink(url);
  });
  win.webContents.on('before-input-event', (_event, input) => {
    if (input.type === 'keyDown' && input.key === 'F12') win.webContents.toggleDevTools();
  });
  // Крестик прячет окно в трей: клиент продолжает получать сообщения и звонки,
  // а у владельца не отваливаются друзья, пока ПК работает сервером.
  win.on('close', (event) => {
    if (quitting || (isHost && !host?.isRunning())) return;
    event.preventDefault();
    win.hide();
    if (!trayHintShown) {
      trayHintShown = true;
      hintBackground();
    }
  });
  win.on('session-end', () => { quitting = true; });
  win.on('closed', () => { win = null; });
  win.on('focus', () => win.flashFrame(false));
  win.loadFile(rendererFile);
}

// На Linux значка в трее может не быть (GNOME без расширения), поэтому подсказываем и другой путь назад.
function hintBackground() {
  const title = 'Loomagram работает в фоне';
  const first = isHost ? 'Сервер остаётся включённым.' : 'Сообщения и звонки продолжают приходить.';
  if (isWindows) tray.displayBalloon({ title, content: `${first} Выйти можно через значок в трее.` });
  else if (Notification.isSupported()) {
    new Notification({ title, body: `${first} Чтобы вернуть окно, запустите Loomagram ещё раз.` }).show();
  }
}

function createTray() {
  tray = new Tray(nativeImage.createFromPath(iconFile).resize({ width: 16, height: 16 }));
  tray.setToolTip('Loomagram');
  tray.setContextMenu(Menu.buildFromTemplate([
    { label: 'Открыть Loomagram', click: showWindow },
    { type: 'separator' },
    { label: 'Выйти', click: () => app.quit() },
  ]));
  tray.on('click', showWindow);
}

function handle(channel, fn) {
  ipcMain.handle(channel, async (event, ...args) => {
    try {
      if (!isOwnPage(event.senderFrame?.url)) throw new Error('Запрещено');
      return { ok: true, value: await fn(...args) };
    } catch (error) {
      console.error(channel, error);
      return { ok: false, error: error.message || String(error) };
    }
  });
}

// Папка копий запоминается: пока сервер работает, копия обновляется раз в сутки.
const backupSettings = () => path.join(app.getPath('userData'), 'backup.json');
function readBackupDir() {
  try {
    return JSON.parse(fs.readFileSync(backupSettings(), 'utf8')).dir || null;
  } catch {
    return null;
  }
}
function scheduleBackups() {
  const run = () => {
    const dir = readBackupDir();
    if (dir && host.isRunning()) host.backup(dir).catch((error) => console.error('backup', error));
  };
  setTimeout(run, 60 * 1000);
  setInterval(run, 24 * 60 * 60 * 1000);
}

function registerIpc() {
  handle('app:mode', () => build);
  handle('app:quit', () => app.quit());
  handle('host:start', () => {
    if (!isHost) throw new Error('Эта сборка только подключается к серверу');
    if (installing) throw new Error('Сервер обновляется');
    return host.start();
  });
  handle('host:stop', () => host.stop());
  handle('host:status', () => host.status());
  // Постоянный адрес и туннель из окна сервера: сохраняются сразу, применяются при следующем запуске.
  handle('host:address-get', () => {
    onlyHost();
    const saved = readSavedSettings(app.getPath('userData'));
    return { publicUrl: saved.VIBEGRAM_PUBLIC_URL, tunnelOff: saved.VIBEGRAM_TUNNEL === 'off', port: saved.VIBEGRAM_PORT || '' };
  });
  handle('host:address-save', (settings) => {
    onlyHost();
    return saveSettings(app.getPath('userData'), settings || {});
  });
  // Почта для писем с кодом — только у сервера; пароль наружу не отдаётся.
  const onlyHost = () => { if (!isHost) throw new Error('Почта настраивается на компьютере сервера'); };
  handle('mail:status', () => { onlyHost(); return { ...mailer.status(), code: MAIL_SCRIPT }; });
  handle('mail:save', (settings) => { onlyHost(); return mailer.save(settings); });
  handle('backup:run', async () => {
    onlyHost();
    const picked = await dialog.showOpenDialog(win, {
      title: 'Куда сохранять резервные копии', defaultPath: readBackupDir() || undefined,
      properties: ['openDirectory', 'createDirectory'],
    });
    if (picked.canceled) return null;
    const result = await host.backup(picked.filePaths[0]);
    fs.writeFileSync(backupSettings(), JSON.stringify({ dir: picked.filePaths[0] }));
    return result;
  });
  handle('ptt:watch', (key) => ptt.watch(key));
  handle('preview:fetch', (url) => fetchPreview(url));
  handle('invite:resolve', (invite) => resolveInvite(invite, { cacheDir: app.getPath('userData'), directUrl: build.url }));
  handle('clipboard:write', (text) => clipboard.writeText(String(text)));
  // Ключи переписки лежат на диске зашифрованными средствами системы.
  handle('e2e:load', () => {
    try {
      return JSON.parse(safeStorage.decryptString(fs.readFileSync(path.join(app.getPath('userData'), 'e2e.bin'))));
    } catch (error) {
      if (error.code === 'ENOENT') return null;
      throw new Error('Не удалось прочитать ключи переписки на этом компьютере');
    }
  });
  handle('e2e:save', (data) => {
    const file = path.join(app.getPath('userData'), 'e2e.bin');
    fs.writeFileSync(`${file}.tmp`, safeStorage.encryptString(JSON.stringify(data)));
    fs.renameSync(`${file}.tmp`, file);
  });
  handle('screen:sources', async () => {
    const sources = await desktopCapturer.getSources({
      types: ['screen', 'window'],
      thumbnailSize: { width: 320, height: 180 },
    });
    return sources.map((s) => ({ id: s.id, name: s.name, thumbnail: s.thumbnail.toDataURL() }));
  });
  handle('screen:select', (id, audio) => {
    screenChoice = { id: String(id), audio: Boolean(audio) };
  });
  handle('window:show', () => showWindow());
  handle('autostart:get', () => autostart.state());
  handle('autostart:set', (enabled) => autostart.set(Boolean(enabled)));
  handle('update:version', () => updater?.version() ?? null);
  handle('update:install', () => updater?.install());
  // Ключ обновлений сервера: вводится только здесь и наружу не отдаётся.
  const onlyServer = () => { if (!isHost) throw new Error('Это настраивается на компьютере сервера'); };
  handle('update:state', () => {
    onlyServer();
    return {
      current: app.getVersion(), installed: Boolean(updateKey), saved: Boolean(updateKey?.read()),
      ready: updater?.version() ?? null, error: updater?.error() ?? '',
    };
  });
  handle('update:key-save', async (token) => {
    onlyServer();
    if (!updateKey) throw new Error('Обновляется только установленная программа: поставьте её через Loomagram-Server-Setup.exe или запустите .AppImage');
    await updateKey.save(token);
    startServerUpdates();
  });
  handle('update:key-remove', () => {
    onlyServer();
    updateKey?.remove();
  });
  handle('update:check', () => {
    onlyServer();
    return updater?.check().then(() => {});
  });
  handle('badge:set', (count) => {
    const unread = Number(count) || 0;
    tray.setToolTip(unread ? `Loomagram — непрочитанных: ${unread}` : 'Loomagram');
    if (win && !win.isFocused()) win.flashFrame(unread > 0);
  });
}

function setupPermissions() {
  const allowed = new Set([
    'media', 'display-capture', 'notifications', 'clipboard-sanitized-write', 'fullscreen', 'speaker-selection',
  ]);
  const ses = session.defaultSession;
  ses.setPermissionRequestHandler((_wc, permission, callback, details) => {
    callback(allowed.has(permission) && isOwnPage(details.requestingUrl));
  });
  ses.setPermissionCheckHandler((wc, permission) => allowed.has(permission) && isOwnPage(wc?.getURL()));
  ses.setDisplayMediaRequestHandler(async (_request, callback) => {
    const choice = screenChoice;
    screenChoice = null;
    const sources = choice ? await desktopCapturer.getSources({ types: ['screen', 'window'] }) : [];
    const video = sources.find((s) => s.id === choice?.id);
    // звук компьютера Electron умеет забирать только в Windows
    if (video) callback({ video, ...(choice.audio && isWindows ? { audio: 'loopback' } : {}) });
    else {
      try { callback({}); } catch { /* отмена выбора экрана */ }
    }
  });
}

// Есть ли что терять при внезапном перезапуске: звонок, черновик или неотправленное.
async function isBusy() {
  if (!win || win.isDestroyed()) return false;
  try {
    return await win.webContents.executeJavaScript(`(() => {
      const v = window.VG;
      if (!v?.store) return false;
      return Boolean(v.voice?.channelId != null || v.store.outbox.length
        || document.getElementById('input')?.value.trim()
        || [...v.store.drafts.values()].some((d) => d.text.trim() || d.files.length));
    })()`);
  } catch {
    return true;
  }
}

// Сервер берёт обновления из приватного репозитория, поэтому без ключа не проверяет ничего.
function startServerUpdates() {
  const token = updateKey?.read();
  if (!token) return;
  const { autoUpdater } = require('electron-updater');
  autoUpdater.setFeedURL({ provider: 'github', ...REPO, private: true, token });
  if (updater) {
    updater.check();
    return;
  }
  const shown = () => Boolean(win?.isVisible());
  updater = createUpdater({
    autoUpdater,
    // окно сервера часто открыто — его это не держит; держат звонок и начатое сообщение
    isHidden: () => true,
    isBusy: async () => host.busy() || (shown() && isBusy()),
    beforeSilentInstall: () => { if (!shown()) markHidden(app.getPath('userData')); },
    beforeInstall: async () => {
      installing = true;
      // не установилось — поднимаем сервер обратно
      setTimeout(() => { installing = false; host.start().catch((e) => console.error('host', e)); }, 60_000).unref();
      await host.stop();
    },
    onReady: (version) => send('update:ready', version),
  });
  updater.start();
}

function setupUpdates() {
  if (isHost) {
    autostart = createAutostart({ app, available: false });
    if (!app.isPackaged || suffix || !isInstalled(process.execPath, ['Loomagram Server', 'Vibegram Server'])) return;
    updateKey = createUpdateKey({
      file: path.join(app.getPath('userData'), 'update.json'),
      encrypt: (text) => safeStorage.encryptString(text),
      decrypt: (data) => safeStorage.decryptString(data),
    });
    startServerUpdates();
    return;
  }
  // --profile — это проверочные копии: им нечего делать в автозагрузке.
  const installed = app.isPackaged && !build.admin && isInstalled(process.execPath);
  autostart = createAutostart({
    app, available: installed && !suffix, name: 'vibegram',
    legacyPaths: process.platform === 'win32' ? [path.join(path.dirname(process.execPath), 'Vibegram.exe')] : [],
  });
  autostart.setDefault();
  autostart.reapply();
  if (!installed) return;
  updater = createUpdater({
    autoUpdater: require('electron-updater').autoUpdater,
    isHidden: () => !win || !win.isVisible(),
    isBusy,
    beforeSilentInstall: () => markHidden(app.getPath('userData')),
    onReady: (version) => send('update:ready', version),
  });
  updater.start();
}

if (!app.requestSingleInstanceLock()) {
  app.quit();
} else {
  app.on('second-instance', showWindow);
  // Без этого Windows не показывает уведомления. У запуска из исходников id свой: иначе ярлык electron.exe,
  // который Windows заводит для уведомлений, подменяет значок настоящей программы на значок Electron.
  app.setAppUserModelId(`app.vibegram.${isHost ? 'server' : build.admin ? 'admin' : 'desktop'}${app.isPackaged ? '' : '.dev'}`);
  // Отдельный видеослой Windows на части видеокарт меняет цвета демонстрации и оставляет след курсора.
  app.commandLine.appendSwitch('disable-direct-composition-video-overlays');

  app.whenReady().then(() => {
    // Linux без связки ключей (gnome-keyring, KWallet): иначе ключи переписки и почту не сохранить вовсе.
    if (process.platform === 'linux' && !safeStorage.isEncryptionAvailable()) safeStorage.setUsePlainTextEncryption(true);
    mailer = createMailer({
      file: path.join(app.getPath('userData'), 'mail.json'),
      encrypt: (text) => safeStorage.encryptString(text),
      decrypt: (data) => safeStorage.decryptString(data),
    });
    host = createHost({
      dataDir: app.getPath('userData'),
      cloudflaredPath,
      onStatus: (status) => send('host:status-changed', status),
      sendCode: (email, code) => mailer.send(email, code),
    });
    setupPermissions();
    registerIpc();
    createTray();
    createWindow({ show: !startHidden(process.argv, app.getPath('userData')) });
    setupUpdates();
    if (isHost) scheduleBackups();
  });
  app.on('window-all-closed', () => app.quit());
  app.on('before-quit', (event) => {
    if (quitting) return;
    quitting = true;
    ptt.watch(null);
    if (!host?.isRunning()) return;
    event.preventDefault();
    host.stop().finally(() => app.quit());
  });
}

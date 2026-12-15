'use strict';
// Обновление из релизов GitHub и запуск вместе с системой (Windows или Linux). Работает только у установленной программы:
// переносная и запуск из исходников себя не обновляют и в автозагрузку не прописываются.
const fs = require('node:fs');
const path = require('node:path');

const CHECK_EVERY = 3 * 60 * 60 * 1000;
const RETRY = 5 * 60 * 1000; // сразу после входа в Windows сети может ещё не быть
const IDLE_EVERY = 60 * 1000;
const MARK_FRESH = 10 * 60 * 1000;

// На Linux обновляется и прописывается в автозагрузку только AppImage.
// name — одно имя или несколько: программа переименована из Vibegram в Loomagram, деинсталлятор может быть любым из них.
const isInstalled = (execPath, name = ['Loomagram', 'Vibegram'], { platform = process.platform, env = process.env } = {}) => (
  platform === 'linux' ? Boolean(env.APPIMAGE)
    : [].concat(name).some((n) => fs.existsSync(path.join(path.dirname(execPath), `Uninstall ${n}.exe`))));

const markFile = (userData) => path.join(userData, 'start-hidden');

/** Перед тихим обновлением: после перезапуска окно не должно выскочить само. */
function markHidden(userData, at = Date.now()) {
  fs.writeFileSync(markFile(userData), String(at));
}

function startHidden(argv, userData) {
  let marked = false;
  try {
    marked = Date.now() - Number(fs.readFileSync(markFile(userData), 'utf8')) < MARK_FRESH;
    fs.rmSync(markFile(userData), { force: true });
  } catch { /* отметки нет */ }
  return marked || argv.includes('--hidden');
}

function createAutostart({
  app, available, execPath = process.env.APPIMAGE || process.execPath, platform = process.platform, name = 'vibegram',
  legacyPaths = [],
}) {
  const entry = { path: execPath, args: ['--hidden'] };
  // Electron на Linux автозагрузку не умеет: это файл по стандарту XDG.
  const desktopFile = () => path.join(app.getPath('appData'), 'autostart', `${name}.desktop`);

  function state() {
    if (!available) return { available, enabled: false };
    if (platform === 'linux') return { available, enabled: fs.existsSync(desktopFile()) };
    const settings = app.getLoginItemSettings(entry);
    // executableWillLaunchAtLogin = false, если запуск выключили в диспетчере задач.
    return { available, enabled: settings.openAtLogin && settings.executableWillLaunchAtLogin !== false };
  }

  function set(enabled) {
    if (available && platform === 'linux') {
      if (enabled) {
        const quoted = `"${execPath.replace(/(["`$\\])/g, '\\$1')}"`;
        fs.mkdirSync(path.dirname(desktopFile()), { recursive: true });
        fs.writeFileSync(desktopFile(), `[Desktop Entry]\nType=Application\nName=Loomagram\nExec=${quoted} --hidden\n`);
      } else fs.rmSync(desktopFile(), { force: true });
    } else if (available) app.setLoginItemSettings({ openAtLogin: Boolean(enabled), ...entry });
    if (available) remember(Boolean(enabled));
    return state();
  }

  const choiceFile = () => path.join(app.getPath('userData'), 'autostart.json');
  function remember(enabled) {
    try { fs.writeFileSync(choiceFile(), JSON.stringify({ enabled })); } catch { /* не критично */ }
  }

  // После переименования файл программы другой (Vibegram.exe → Loomagram.exe, новое имя AppImage),
  // а запись автозапуска указывает на старый. Переписываем её на нынешний файл, если человек её не выключал.
  function reapply() {
    if (!available) return;
    let enabled;
    try {
      enabled = JSON.parse(fs.readFileSync(choiceFile(), 'utf8')).enabled === true;
    } catch {
      if (!fs.existsSync(path.join(app.getPath('userData'), 'autostart-set'))) return; // первый запуск: решит setDefault
      enabled = platform === 'linux' ? fs.existsSync(desktopFile())
        : state().enabled || legacyPaths.some((p) => app.getLoginItemSettings({ path: p, args: ['--hidden'] }).openAtLogin);
    }
    if (enabled) set(true);
    else remember(false);
  }

  /** Включить при первом запуске; дальше решает пользователь. */
  function setDefault() {
    if (!available) return;
    const flag = path.join(app.getPath('userData'), 'autostart-set');
    if (fs.existsSync(flag)) return;
    set(true);
    fs.writeFileSync(flag, '');
  }

  return { state, set, setDefault, reapply };
}

/**
 * autoUpdater — из electron-updater. Скрытое и незанятое окно обновляется само, иначе
 * onReady(version) предлагает перезапуск; в любом случае обновление встанет при выходе.
 */
function createUpdater({
  autoUpdater, isHidden, isBusy, beforeSilentInstall = () => {}, beforeInstall = () => {}, onReady = () => {},
  log = console.error,
}) {
  let version = null;
  let started = false;
  let lastError = '';
  const timers = new Set();
  const later = (fn, ms) => {
    const timer = setTimeout(() => { timers.delete(timer); fn(); }, ms);
    timer.unref?.();
    timers.add(timer);
  };
  const every = (fn, ms) => later(() => { fn(); every(fn, ms); }, ms);
  let retrying = false;

  function retry(error) {
    log('обновление:', error.message || error);
    lastError = String(error.message || error).split('\n')[0].slice(0, 200);
    if (retrying || version) return;
    retrying = true;
    later(() => { retrying = false; check(); }, RETRY);
  }

  const check = () => {
    lastError = '';
    return Promise.resolve(autoUpdater.checkForUpdates()).catch(retry);
  };

  // Серверу перед установкой надо остановиться; обычной программе ждать нечего.
  function install() {
    if (!version) return;
    const go = () => autoUpdater.quitAndInstall(true, true);
    const wait = beforeInstall();
    if (wait?.then) wait.then(go, retry);
    else go();
  }

  async function installIfIdle() {
    if (!version || !isHidden() || await isBusy() || !isHidden()) return;
    beforeSilentInstall();
    install();
  }

  function start() {
    if (started) return;
    started = true;
    autoUpdater.autoDownload = true;
    autoUpdater.autoInstallOnAppQuit = true;
    autoUpdater.on('error', retry);
    autoUpdater.on('update-downloaded', (info) => {
      version = info.version;
      onReady(version);
      installIfIdle();
    });
    check();
    every(check, CHECK_EVERY);
    every(installIfIdle, IDLE_EVERY);
  }

  function stop() {
    for (const timer of timers) clearTimeout(timer);
    timers.clear();
  }

  return { start, stop, install, check, version: () => version, error: () => lastError };
}

module.exports = { isInstalled, createAutostart, createUpdater, startHidden, markHidden };

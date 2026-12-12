'use strict';
// Обновление из релизов GitHub и запуск вместе с Windows. Работает только у установленной программы:
// переносная и запуск из исходников себя не обновляют и в автозагрузку не прописываются.
const fs = require('node:fs');
const path = require('node:path');

const CHECK_EVERY = 3 * 60 * 60 * 1000;
const RETRY = 5 * 60 * 1000; // сразу после входа в Windows сети может ещё не быть
const IDLE_EVERY = 60 * 1000;
const MARK_FRESH = 10 * 60 * 1000;

const isInstalled = (execPath) => fs.existsSync(path.join(path.dirname(execPath), 'Uninstall Vibegram.exe'));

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

function createAutostart({ app, available, execPath = process.execPath }) {
  const entry = { path: execPath, args: ['--hidden'] };

  function state() {
    if (!available) return { available, enabled: false };
    const settings = app.getLoginItemSettings(entry);
    // executableWillLaunchAtLogin = false, если запуск выключили в диспетчере задач.
    return { available, enabled: settings.openAtLogin && settings.executableWillLaunchAtLogin !== false };
  }

  function set(enabled) {
    if (available) app.setLoginItemSettings({ openAtLogin: Boolean(enabled), ...entry });
    return state();
  }

  /** Включить при первом запуске; дальше решает пользователь. */
  function setDefault() {
    if (!available) return;
    const flag = path.join(app.getPath('userData'), 'autostart-set');
    if (fs.existsSync(flag)) return;
    set(true);
    fs.writeFileSync(flag, '');
  }

  return { state, set, setDefault };
}

/**
 * autoUpdater — из electron-updater. Скрытое и незанятое окно обновляется само, иначе
 * onReady(version) предлагает перезапуск; в любом случае обновление встанет при выходе.
 */
function createUpdater({
  autoUpdater, isHidden, isBusy, beforeSilentInstall = () => {}, onReady = () => {}, log = console.error,
}) {
  let version = null;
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
    if (retrying || version) return;
    retrying = true;
    later(() => { retrying = false; check(); }, RETRY);
  }

  const check = () => Promise.resolve(autoUpdater.checkForUpdates()).catch(retry);

  function install() {
    if (version) autoUpdater.quitAndInstall(true, true);
  }

  async function installIfIdle() {
    if (!version || !isHidden() || await isBusy() || !isHidden()) return;
    beforeSilentInstall();
    install();
  }

  function start() {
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

  return { start, stop, install, version: () => version };
}

module.exports = { isInstalled, createAutostart, createUpdater, startHidden, markHidden };

'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { EventEmitter } = require('node:events');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { isInstalled, createAutostart, createUpdater, startHidden, markHidden } = require('../src/main/updater');
const { createUpdateKey } = require('../src/main/update-key');

const folder = (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'vibegram-updater-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  return dir;
};
const settle = () => new Promise((resolve) => setImmediate(resolve));

function fakeUpdater() {
  const updater = new EventEmitter();
  updater.installs = [];
  updater.checks = 0;
  updater.checkForUpdates = async () => { updater.checks += 1; };
  updater.quitAndInstall = (...args) => updater.installs.push(args);
  return updater;
}

function fakeApp(userData) {
  let login = false;
  return {
    calls: [],
    getPath: () => userData,
    getLoginItemSettings: () => ({ openAtLogin: login }),
    setLoginItemSettings(options) { this.calls.push(options); login = options.openAtLogin; },
  };
}

test('установленной считается только программа с деинсталлятором рядом', (t) => {
  const dir = folder(t);
  assert.equal(isInstalled(path.join(dir, 'Vibegram.exe'), 'Vibegram', { platform: 'win32' }), false);
  fs.writeFileSync(path.join(dir, 'Uninstall Vibegram.exe'), '');
  assert.equal(isInstalled(path.join(dir, 'Vibegram.exe'), 'Vibegram', { platform: 'win32' }), true);
});

test('автозапуск включается один раз, выключенный пользователем не возвращается', (t) => {
  const app = fakeApp(folder(t));
  const autostart = createAutostart({ app, available: true, execPath: 'C:\\V\\Vibegram.exe', platform: 'win32' });
  autostart.setDefault();
  assert.deepEqual(app.calls, [{ openAtLogin: true, path: 'C:\\V\\Vibegram.exe', args: ['--hidden'] }]);
  assert.deepEqual(autostart.state(), { available: true, enabled: true });
  assert.deepEqual(autostart.set(false), { available: true, enabled: false });
  autostart.setDefault();
  assert.equal(app.calls.length, 2);
});

test('переносная программа и запуск из исходников в автозагрузку не попадают', (t) => {
  const app = fakeApp(folder(t));
  const autostart = createAutostart({ app, available: false, execPath: 'x' });
  autostart.setDefault();
  assert.deepEqual(autostart.set(true), { available: false, enabled: false });
  assert.deepEqual(app.calls, []);
});

test('скрытое и незанятое окно обновляется само, открытое — только спрашивает', async (t) => {
  const run = async (hidden, busy) => {
    const autoUpdater = fakeUpdater();
    const seen = [];
    let marked = 0;
    const updater = createUpdater({
      autoUpdater, isHidden: () => hidden, isBusy: async () => busy,
      beforeSilentInstall: () => { marked += 1; }, onReady: (version) => seen.push(version),
    });
    t.after(() => updater.stop());
    updater.start();
    autoUpdater.emit('update-downloaded', { version: '9.9.9' });
    await settle();
    return { autoUpdater, updater, seen, marked };
  };

  const quiet = await run(true, false);
  assert.deepEqual([quiet.autoUpdater.installs, quiet.marked, quiet.seen], [[[true, true]], 1, ['9.9.9']]);
  assert.equal(quiet.autoUpdater.autoDownload, true);
  assert.equal(quiet.autoUpdater.autoInstallOnAppQuit, true);

  for (const [hidden, busy] of [[false, false], [true, true]]) {
    const { autoUpdater, updater, seen } = await run(hidden, busy);
    assert.deepEqual([autoUpdater.installs, seen, updater.version()], [[], ['9.9.9'], '9.9.9']);
    updater.install(); // кнопка «Перезапустить»
    assert.deepEqual(autoUpdater.installs, [[true, true]]);
  }
});

test('без скачанного обновления ставить нечего; сбой проверки не роняет программу', async (t) => {
  const autoUpdater = fakeUpdater();
  autoUpdater.checkForUpdates = async () => { throw new Error('нет сети'); };
  const updater = createUpdater({ autoUpdater, isHidden: () => true, isBusy: async () => false, log: () => {} });
  t.after(() => updater.stop());
  updater.start();
  autoUpdater.emit('error', new Error('обрыв'));
  await settle();
  updater.install();
  assert.deepEqual(autoUpdater.installs, []);
});

test('после тихого обновления программа запускается скрытой, но только один раз', (t) => {
  const dir = folder(t);
  assert.equal(startHidden(['app.exe'], dir), false);
  assert.equal(startHidden(['app.exe', '--hidden'], dir), true);
  markHidden(dir);
  assert.equal(startHidden(['app.exe'], dir), true);
  assert.equal(startHidden(['app.exe'], dir), false);
  markHidden(dir, Date.now() - 60 * 60 * 1000); // обновление не удалось: давнюю отметку не слушаем
  assert.equal(startHidden(['app.exe'], dir), false);
});

test('сервер: перед установкой сначала останавливается, установленность — по своему деинсталлятору', async (t) => {
  const dir = folder(t);
  fs.writeFileSync(path.join(dir, 'Uninstall Vibegram Server.exe'), '');
  assert.equal(isInstalled(path.join(dir, 'x.exe'), 'Vibegram Server', { platform: 'win32' }), true);
  assert.equal(isInstalled(path.join(dir, 'x.exe'), 'Vibegram', { platform: 'win32' }), false);

  const autoUpdater = fakeUpdater();
  const order = [];
  autoUpdater.quitAndInstall = () => order.push('install');
  const updater = createUpdater({
    autoUpdater, isHidden: () => true, isBusy: async () => false,
    beforeInstall: async () => { await settle(); order.push('stop'); },
  });
  t.after(() => updater.stop());
  updater.start();
  updater.start(); // повторный вызов не подписывается второй раз
  assert.equal(autoUpdater.listenerCount('update-downloaded'), 1);
  autoUpdater.emit('update-downloaded', { version: '2.0.0' });
  await settle();
  await settle();
  await settle();
  assert.deepEqual(order, ['stop', 'install']);
});

test('ключ обновлений: проверяется на GitHub и хранится только зашифрованным', async (t) => {
  const file = path.join(folder(t), 'update.json');
  let status = 200;
  const seen = [];
  const store = createUpdateKey({
    file,
    encrypt: (text) => Buffer.from([...text].reverse().join('')),
    decrypt: (data) => [...data.toString()].reverse().join(''),
    fetch: async (url, options) => { seen.push([url, options.headers.Authorization]); return { status, ok: status === 200 }; },
  });
  const key = 'github_pat_' + 'A1'.repeat(20);

  assert.equal(store.read(), null);
  await assert.rejects(store.save('пароль'), /не похоже на ключ/);
  assert.equal(seen.length, 0);
  status = 401;
  await assert.rejects(store.save(key), /не принял/);
  status = 404;
  await assert.rejects(store.save(key), /loomagram-server/);
  assert.equal(store.read(), null);
  status = 200;
  await store.save(`  ${key}\n`);
  assert.equal(store.read(), key);
  assert.ok(!fs.readFileSync(file, 'utf8').includes(key));
  assert.deepEqual(seen.at(-1), ['https://api.github.com/repos/VeilTM/loomagram-server/releases/latest', `Bearer ${key}`]);
  store.remove();
  assert.equal(store.read(), null);
});

test('на Linux установленной считается AppImage, а автозагрузка — файл XDG', () => {
  assert.equal(isInstalled('/usr/bin/x', 'Vibegram', { platform: 'linux', env: {} }), false);
  assert.equal(isInstalled('/tmp/.mount/x', 'Vibegram', { platform: 'linux', env: { APPIMAGE: '/a.AppImage' } }), true);
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'vg-xdg-'));
  const app = { getPath: () => dir };
  const autostart = createAutostart({ app, available: true, execPath: '/home/u/My Apps/Vibegram.AppImage', platform: 'linux' });
  assert.equal(autostart.state().enabled, false);
  assert.equal(autostart.set(true).enabled, true);
  const entry = fs.readFileSync(path.join(dir, 'autostart', 'vibegram.desktop'), 'utf8');
  assert.match(entry, /^Exec="\/home\/u\/My Apps\/Vibegram\.AppImage" --hidden$/m);
  assert.equal(autostart.set(false).enabled, false);
});

test('после переименования установленной считается программа с любым из деинсталляторов', (t) => {
  const dir = folder(t);
  fs.writeFileSync(path.join(dir, 'Uninstall Loomagram.exe'), '');
  assert.equal(isInstalled(path.join(dir, 'Loomagram.exe'), undefined, { platform: 'win32' }), true);
  assert.equal(isInstalled(path.join(dir, 'x.exe'), ['Loomagram Server', 'Vibegram Server'], { platform: 'win32' }), false);
});

test('автозапуск переезжает со старого Vibegram.exe на новый файл, выключенный не включается', (t) => {
  const make = (dir, enabledPaths) => ({
    calls: [],
    getPath: () => dir,
    getLoginItemSettings: ({ path: p }) => ({ openAtLogin: enabledPaths.has(p) }),
    setLoginItemSettings(o) { this.calls.push(o); if (o.openAtLogin) enabledPaths.add(o.path); else enabledPaths.delete(o.path); },
  });
  const old = 'C:\\P\\vibegram\\Vibegram.exe';
  const now = 'C:\\P\\vibegram\\Loomagram.exe';
  // был включён у старого файла
  const dirA = folder(t);
  fs.writeFileSync(path.join(dirA, 'autostart-set'), '');
  const appA = make(dirA, new Set([old]));
  const a = createAutostart({ app: appA, available: true, execPath: now, platform: 'win32', legacyPaths: [old] });
  a.reapply();
  assert.equal(a.state().enabled, true);
  assert.deepEqual(appA.calls.at(-1), { openAtLogin: true, path: now, args: ['--hidden'] });
  // человек выключал — после обновления остаётся выключенным
  const dirB = folder(t);
  fs.writeFileSync(path.join(dirB, 'autostart-set'), '');
  const appB = make(dirB, new Set());
  const b = createAutostart({ app: appB, available: true, execPath: now, platform: 'win32', legacyPaths: [old] });
  b.reapply();
  assert.equal(b.state().enabled, false);
  assert.deepEqual(appB.calls, []);
});

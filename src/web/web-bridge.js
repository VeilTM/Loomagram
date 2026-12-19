/* window.vibegram для браузера: веб-версию раздаёт сам сервер, поэтому адрес — этот же сайт. */
'use strict';
(function () {
  const unsupported = () => Promise.reject(new Error('В браузере это недоступно — поставьте программу Loomagram'));
  const none = async () => null;
  let config = null;
  const loadConfig = async () => (config ??= await (await fetch('/web.json', { cache: 'no-store' })).json());
  const SCREEN = 'data:image/svg+xml,' + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 180"><rect width="320" height="180" rx="14" fill="#1f1f21"/><rect x="70" y="40" width="180" height="100" rx="8" fill="none" stroke="#ededee" stroke-width="6"/></svg>');

  // Ключи переписки не лежат в localStorage открытым текстом: их шифрует ключ AES, который браузер хранит в IndexedDB
  // и не отдаёт наружу (его нельзя прочитать даже скриптом). От внедрённого на страницу кода это не спасает целиком,
  // поэтому главная защита от него — не давать ему появиться (CSP и вывод чужого текста только как текста).
  const KEYS = 'vg-e2e-keys';
  const wait = (request) => new Promise((ok, fail) => { request.onsuccess = () => ok(request.result); request.onerror = () => fail(request.error); });
  async function vaultKey() {
    const open = indexedDB.open('vg-vault', 1);
    open.onupgradeneeded = () => open.result.createObjectStore('keys');
    const db = await wait(open);
    const found = await wait(db.transaction('keys').objectStore('keys').get('e2e'));
    if (found) return found;
    const made = await crypto.subtle.generateKey({ name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt']);
    await wait(db.transaction('keys', 'readwrite').objectStore('keys').put(made, 'e2e'));
    return made;
  }
  const toB64 = (bytes) => { let s = ''; for (const b of new Uint8Array(bytes)) s += String.fromCharCode(b); return btoa(s); };
  const fromB64 = (text) => Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
  async function saveKeys(data) {
    try {
      const iv = crypto.getRandomValues(new Uint8Array(12));
      const sealed = await crypto.subtle.encrypt({ name: 'AES-GCM', iv }, await vaultKey(), new TextEncoder().encode(JSON.stringify(data)));
      localStorage.setItem(KEYS, JSON.stringify({ sealed: 1, iv: toB64(iv), data: toB64(sealed) }));
    } catch {
      // в приватном окне IndexedDB может быть недоступна: лучше сохранить ключи, чем потерять переписку
      localStorage.setItem(KEYS, JSON.stringify(data));
    }
  }
  async function loadKeys() {
    const stored = JSON.parse(localStorage.getItem(KEYS) || 'null');
    if (!stored) return null;
    if (!stored.sealed) {
      await saveKeys(stored); // прежние открытые ключи сразу переписываем в зашифрованном виде
      return stored;
    }
    try {
      const plain = await crypto.subtle.decrypt({ name: 'AES-GCM', iv: fromB64(stored.iv) }, await vaultKey(), fromB64(stored.data));
      return JSON.parse(new TextDecoder().decode(plain));
    } catch {
      return null; // ключ хранилища пропал: переписку вернёт код восстановления
    }
  }

  window.vibegram = {
    platform: 'web',
    getMode: async () => ({ mode: 'join', invite: 'web', admin: false }),
    resolveInvite: async () => ({ url: location.origin, via: 'custom', accessToken: (await loadConfig()).accessToken }),
    quit: none,
    startHost: unsupported,
    stopHost: unsupported,
    getHostStatus: unsupported,
    onHostStatus: () => {},
    // в браузере нет хранилища ключей системы: ключи переписки лежат в данных этого сайта, зашифрованными (см. выше)
    loadKeys,
    saveKeys,
    copyText: (text) => navigator.clipboard.writeText(String(text)),
    // окно выбора экрана показывает сам браузер
    getScreenSources: async () => [{ id: 'browser', name: 'Выбрать экран или окно', thumbnail: SCREEN }],
    selectScreenSource: none,
    setBadge: none,
    showWindow: async () => window.focus(),
    backup: unsupported,
    watchKey: async () => false,
    onKeyHeld: () => {},
    linkPreview: none,
    getMail: unsupported,
    saveMail: unsupported,
    getServerAddress: unsupported,
    saveServerAddress: unsupported,
    getAutostart: async () => ({ available: false, enabled: false }),
    setAutostart: async () => ({ available: false, enabled: false }),
    getUpdateVersion: none,
    installUpdate: none,
    getUpdateState: unsupported,
    saveUpdateKey: unsupported,
    removeUpdateKey: unsupported,
    checkUpdates: unsupported,
    onUpdateReady: () => {},
  };

  // разрешение на уведомления браузер даёт только в ответ на действие человека
  document.addEventListener('click', () => {
    if ('Notification' in window && Notification.permission === 'default') Notification.requestPermission().catch(() => {});
  }, { once: true, capture: true });
})();

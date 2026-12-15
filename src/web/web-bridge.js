/* window.vibegram для браузера: веб-версию раздаёт сам сервер, поэтому адрес — этот же сайт. */
'use strict';
(function () {
  const unsupported = () => Promise.reject(new Error('В браузере это недоступно — поставьте программу Loomagram'));
  const none = async () => null;
  let config = null;
  const loadConfig = async () => (config ??= await (await fetch('/web.json', { cache: 'no-store' })).json());
  const SCREEN = 'data:image/svg+xml,' + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 180"><rect width="320" height="180" rx="14" fill="#1f1f21"/><rect x="70" y="40" width="180" height="100" rx="8" fill="none" stroke="#ededee" stroke-width="6"/></svg>');

  window.vibegram = {
    platform: 'web',
    getMode: async () => ({ mode: 'join', invite: 'web', admin: false }),
    resolveInvite: async () => ({ url: location.origin, via: 'custom', accessToken: (await loadConfig()).accessToken }),
    quit: none,
    startHost: unsupported,
    stopHost: unsupported,
    getHostStatus: unsupported,
    onHostStatus: () => {},
    // в браузере нет хранилища ключей системы: ключи переписки лежат в данных этого сайта
    loadKeys: async () => JSON.parse(localStorage.getItem('vg-e2e-keys') || 'null'),
    saveKeys: async (data) => localStorage.setItem('vg-e2e-keys', JSON.stringify(data)),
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

/* window.vibegram для Android: то, что на компьютере делает главный процесс Electron. */
'use strict';
(function () {
  const native = () => window.Capacitor?.Plugins?.Vibegram;
  const unsupported = () => Promise.reject(new Error('На телефоне это недоступно'));
  const none = async () => null;

  const cache = {
    get(key) {
      try { return JSON.parse(localStorage.getItem('known-hosts'))?.[key]; } catch { return undefined; }
    },
    set(key, value) {
      let all = {};
      try { all = JSON.parse(localStorage.getItem('known-hosts')) || {}; } catch { /* пусто */ }
      localStorage.setItem('known-hosts', JSON.stringify({ ...all, [key]: value }));
    },
  };

  window.vibegram = {
    platform: 'android',
    getMode: async () => {
      const config = await (await fetch('vibegram.json')).json();
      return { mode: 'join', invite: config.invite, admin: false };
    },
    resolveInvite: async (invite) => {
      const config = await (await fetch('vibegram.json')).json();
      return window.vibegramResolve.resolveInvite(invite, { cache, directUrl: config.url || null });
    },
    quit: none,
    startHost: unsupported,
    stopHost: unsupported,
    getHostStatus: unsupported,
    onHostStatus: () => {},
    // ключи переписки шифрует Android Keystore
    loadKeys: async () => {
      const { value } = await native().secureLoad();
      return value ? JSON.parse(value) : null;
    },
    saveKeys: (data) => native().secureSave({ value: JSON.stringify(data) }),
    copyText: (text) => native().copy({ text: String(text) }),
    getScreenSources: unsupported,
    selectScreenSource: unsupported,
    setBadge: none,
    showWindow: none,
    backup: unsupported,
    watchKey: async () => false,
    onKeyHeld: () => {},
    linkPreview: none,
    getMail: unsupported,
    saveMail: unsupported,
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

  /* Уведомления: в WebView нет Notification. Приходят, пока приложение не выгружено. */
  let permission = 'default';
  class PhoneNotification {
    static get permission() { return permission; }

    static async requestPermission() {
      const reply = await native()?.askNotifications();
      permission = reply?.granted ? 'granted' : 'denied';
      return permission;
    }

    constructor(title, { body = '', tag = '' } = {}) {
      native()?.notify({ title: String(title), body: String(body), tag: String(tag) });
    }

    close() {}
  }
  window.Notification = PhoneNotification;
  document.addEventListener('DOMContentLoaded', () => { PhoneNotification.requestPermission().catch(() => {}); });

  /* Скачивание: WebView само не сохраняет ни blob, ни ссылки с download. */
  document.addEventListener('click', (event) => {
    const link = event.target.closest?.('a[download]');
    if (!link || !link.href) return;
    event.preventDefault();
    event.stopPropagation();
    const name = link.getAttribute('download') || 'file';
    (async () => {
      const blob = await (await fetch(link.href)).blob();
      const data = await new Promise((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(String(reader.result).split(',')[1] || '');
        reader.onerror = () => reject(reader.error);
        reader.readAsDataURL(blob);
      });
      await native().saveFile({ name, data, mime: blob.type || 'application/octet-stream' });
      window.VG.toast('Сохранено в «Загрузки»');
    })().catch((error) => window.VG.toast(`Не удалось сохранить: ${error.message}`, 'error'));
  }, true);
})();

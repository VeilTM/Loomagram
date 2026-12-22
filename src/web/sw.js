/* Уведомления, когда вкладка закрыта. Больше ничего этот скрипт не делает: страниц не хранит и запросы не трогает. */
'use strict';
self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', (event) => event.waitUntil(self.clients.claim()));

self.addEventListener('push', (event) => {
  let note = {};
  try { note = event.data.json(); } catch { /* пустое уведомление */ }
  event.waitUntil(self.registration.showNotification(note.title || 'Loomagram', {
    body: note.body || '', tag: note.tag, renotify: Boolean(note.tag), icon: '/phone/icon.png', badge: '/phone/icon.png', data: { url: note.url || '/' },
  }));
});

self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  // адрес только с этого же сайта
  const url = new URL(event.notification.data?.url || '/', self.location.origin);
  const target = url.origin === self.location.origin ? url.pathname + url.search : '/';
  event.waitUntil(self.clients.matchAll({ type: 'window', includeUncontrolled: true }).then((list) => {
    if (!list.length) return self.clients.openWindow(target);
    list[0].postMessage({ t: 'open', url: target });
    return list[0].focus();
  }));
});

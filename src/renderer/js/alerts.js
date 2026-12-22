/* Уведомления: раздел «кто оценил, ответил, подписался», пуши в браузере, ссылки наружу и приглашения друзей. */
'use strict';

(function (VG) {
  const { el, icon, avatar, store, net, storage } = VG;
  let unread = 0;
  let subscription = null;
  let active = null;
  let routed = false;

  const web = () => window.vibegram?.platform === 'web' && 'serviceWorker' in navigator && 'PushManager' in window && 'Notification' in window;
  const fail = (error) => VG.toast(error.message, 'error');

  const WORDS = {
    like: 'оценил(а) ваш пост', comment: 'комментирует ваш пост', reply: 'отвечает на ваш комментарий', comment_like: 'оценил(а) ваш комментарий',
    repost: 'делится вашим постом', follow: 'теперь читает вашу страницу', gift: 'дарит вам подарок', referral: 'теперь с нами. Вам обоим подарок',
  };

  /* ---------- раздел ---------- */

  function setUnread(count) {
    unread = count;
    VG.render('rail', 'social');
  }

  const open = (n) => (n.messageId ? VG.social.openPost(n.messageId, Boolean(n.commentId)) : VG.social.openPage(n.kind === 'gift' ? store.me.id : n.userId));

  function row(n) {
    const user = store.user(n.userId);
    return {
      key: 'n' + n.id,
      sig: JSON.stringify([user.displayName, user.avatarFileId, user.color]),
      make: () => el('button', { type: 'button', class: 'notice-row' + (n.seen ? '' : ' fresh'), onclick: () => open(n) },
        avatar(user, { size: 40 }),
        el('span', { class: 'notice-text' },
          el('span', {}, el('b', { text: user.displayName }), ` ${WORDS[n.kind] || 'есть новости'}`),
          n.text ? el('span', { class: 'notice-about', text: VG.plain(n.text) }) : null),
        el('time', { text: VG.when(n.createdAt) })),
    };
  }

  function seen() {
    if (!unread) return;
    setUnread(0);
    net.request('notices_seen', {}).catch(() => {});
  }

  /* ---------- пуши ---------- */

  const toBytes = (text) => Uint8Array.from(atob(text.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0));

  async function subscribe() {
    const { key } = await net.request('push_key', {});
    const worker = await navigator.serviceWorker.register('/sw.js');
    await navigator.serviceWorker.ready;
    let found = await worker.pushManager.getSubscription();
    const wanted = toBytes(key);
    const current = found?.options?.applicationServerKey && new Uint8Array(found.options.applicationServerKey);
    if (found && current && (current.length !== wanted.length || current.some((b, i) => b !== wanted[i]))) {
      await found.unsubscribe();
      found = null;
    }
    found ||= await worker.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: wanted });
    const data = found.toJSON();
    await net.request('push_add', { endpoint: data.endpoint, p256dh: data.keys.p256dh, auth: data.keys.auth });
    subscription = found;
  }

  async function unsubscribe() {
    const old = subscription || await (await navigator.serviceWorker?.getRegistration('/'))?.pushManager.getSubscription();
    subscription = null;
    if (!old) return;
    net.request('push_remove', { endpoint: old.endpoint }).catch(() => {});
    await old.unsubscribe();
  }

  // Выход из аккаунта: уведомления прежнего человека на это устройство приходить не должны.
  const forget = () => { if (web()) unsubscribe().catch(() => {}); };

  function settings() {
    const note = el('p', { class: 'hint' });
    const mark = el('span', { class: 'switch', 'aria-hidden': 'true' });
    const toggle = el('button', { type: 'button', class: 'menu-item', role: 'switch', onclick: flip }, icon('bell', 20), el('span', { text: 'Уведомления на это устройство' }), mark);
    const paint = () => {
      toggle.setAttribute('aria-checked', String(Boolean(subscription)));
      note.textContent = Notification.permission === 'denied'
        ? 'Браузер запретил уведомления для этого сайта. Разрешите их в настройках сайта: значок слева от адреса.'
        : 'Приходят, когда Loomagram закрыт или свёрнут. Текст личных сообщений в них не виден: он зашифрован, и сервер его не знает. Отключённые чаты молчат.';
    };
    async function flip() {
      toggle.disabled = true;
      try {
        if (subscription) {
          storage.set('push', false);
          await unsubscribe();
        } else if ((await Notification.requestPermission()) === 'granted') {
          storage.set('push', true);
          await subscribe();
        }
      } catch (error) { fail(error); }
      toggle.disabled = false;
      paint();
    }
    if (web()) paint();
    VG.modal({ title: 'Уведомления', body: web() ? [toggle, note] : [el('p', { class: 'hint', text: window.vibegram?.platform === 'web'
      ? 'Этот браузер не умеет показывать уведомления. На iPhone добавьте Loomagram на экран «Домой» и откройте оттуда.'
      : 'Программа показывает уведомления сама, пока запущена. Отключить чат можно в его меню.' })] });
  }

  /* ---------- смотрит ли человек сюда ---------- */

  function report() {
    const now = document.visibilityState === 'visible' && document.hasFocus();
    if (now === active || net.status !== 'online') return;
    active = now;
    net.request('active', { value: now }).catch(() => {});
  }

  /* ---------- ссылки ---------- */

  const base = () => (window.vibegram?.platform === 'web' ? location.origin : net.endpoint?.url || '').replace(/^(https?:\/\/)(web|api|files|calls)\./, '$1').replace(/\/$/, '');

  async function send(url, text) {
    if (navigator.share && window.matchMedia('(pointer: coarse)').matches) {
      try { await navigator.share({ title: 'Loomagram', text, url }); } catch { /* человек передумал */ }
    } else if (await VG.copy(url)) VG.toast('Ссылка скопирована');
  }

  async function share(what, text) {
    try { await send(base() + (await net.request('share', what)).path, text || ''); } catch (error) { fail(error); }
  }

  async function invite() {
    try {
      const r = await net.request('referral', {});
      const url = base() + r.path;
      VG.modal({
        title: 'Пригласить друга',
        body: [
          el('p', { text: 'Друг зарегистрируется по вашей ссылке, проведёт с нами сутки и напишет 5 сообщений — и вы оба получите подарок «Искра».' }),
          el('div', { class: 'copy-row' }, el('code', { text: url })),
          el('p', { class: 'hint', text: `Приглашено: ${r.invited}. Подарков получено: ${r.rewarded} из ${r.limit}.` }),
        ],
        actions: [el('button', { type: 'button', class: 'btn btn-primary', text: 'Поделиться', onclick: () => send(url, 'Присоединяйся ко мне в Loomagram') })],
      });
    } catch (error) { fail(error); }
  }

  // Адреса вида /?post=12: по ним приводят уведомления и ссылки.
  function route(search) {
    const query = new URLSearchParams(search);
    const id = (name) => Number(query.get(name)) || 0;
    if (id('post')) VG.social.openPost(id('post'));
    else if (id('user')) VG.social.openPage(id('user'));
    else if (store.channels.has(id('chat'))) {
      document.body.classList.remove('list-view');
      VG.chat.open(id('chat'));
    }
  }

  function onReady(msg) {
    setUnread(msg.notices || 0);
    active = null;
    report();
    if (web() && Notification.permission === 'granted' && storage.get('push', true)) subscribe().catch((e) => console.warn('пуши', e.message));
    if (routed || window.vibegram?.platform !== 'web') return;
    routed = true;
    if (!location.search) return;
    route(location.search);
    history.replaceState(null, '', location.pathname);
  }

  function init() {
    const ref = window.vibegram?.platform === 'web' && new URLSearchParams(location.search).get('ref');
    if (ref) storage.set('ref', ref.slice(0, 64));
    net.on('notice', ({ notice, unread: count }) => { setUnread(count); VG.social.onNotice(notice); });
    net.on('notices_seen', () => setUnread(0));
    for (const name of ['focus', 'blur', 'pageshow']) window.addEventListener(name, report);
    document.addEventListener('visibilitychange', report);
    navigator.serviceWorker?.addEventListener('message', ({ data }) => { if (data?.t === 'open' && store.me) route(new URL(data.url, location.origin).search); });
    // разрешение спрашивает web-bridge по первому щелчку: как только дали, подписываемся
    if (web()) navigator.permissions?.query({ name: 'notifications' }).then((p) => {
      p.onchange = () => { if (p.state === 'granted' && store.me && storage.get('push', true)) subscribe().catch(() => {}); };
    }).catch(() => {});
  }

  function reset() {
    unread = 0;
    active = null;
  }

  VG.alerts = { init, onReady, row, seen, share, invite, settings, forget, reset, unread: () => unread, pushing: () => Boolean(subscription), ref: () => storage.get('ref', undefined) };
})(window.VG);

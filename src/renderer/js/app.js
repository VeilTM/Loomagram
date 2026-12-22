/* Запуск и обработка событий сервера. */
'use strict';

(function (VG) {
  const { $, icon, store, net, storage } = VG;

  const TYPING_TTL = 5000;
  let started = false; // первый ready этой сессии уже был
  let badgeCount = -1;
  let rightMode = null;

  /* ---------- общее ---------- */

  function updateBadge() {
    const count = store.me ? store.totalUnread() : 0;
    if (count === badgeCount) return;
    badgeCount = count;
    document.title = count ? `(${count}) Loomagram` : 'Loomagram';
    window.vibegram.setBadge(count).catch(() => {});
  }

  function notify(title, body, channelId, tag) {
    if (VG.alerts.pushing()) return; // то же самое пришлёт сервер
    if (document.hasFocus() || !('Notification' in window) || Notification.permission !== 'granted') return;
    const note = new Notification(title, { body, tag: `${tag || 'msg'}-${channelId}` });
    note.onclick = () => {
      window.vibegram.showWindow().catch(() => {}); // окно может быть спрятано в трей
      window.focus();
      if (store.channels.has(channelId)) VG.chat.open(channelId);
      note.close();
    };
  }

  function togglePanel(name, force) {
    store.panel = !force && store.panel === name ? null : name;
    if (name === 'members' || store.panel === 'members') storage.set('members', store.panel === 'members');
    VG.render('right', 'header');
  }

  function renderRight() {
    const bar = $('rightbar');
    bar.hidden = !store.panel || !store.me;
    if (bar.hidden) return;
    if (rightMode !== store.panel) {
      rightMode = store.panel;
      VG.clear(bar);
    }
    if (store.panel === 'members') VG.sidebar.renderMembers(bar);
    else VG.search.mount(bar);
  }

  /* ---------- изменения состояния ---------- */

  function upsertUser(user) {
    store.users.set(user.id, { ...store.users.get(user.id), ...user });
    if (user.id === store.me?.id) store.me = { ...store.me, ...user };
    VG.render();
  }

  function upsertChannel(channel) {
    const known = store.channels.get(channel.id);
    if (known) {
      const { unread, lastReadId, lastMessageId } = known;
      Object.assign(known, channel, { unread, lastReadId, lastMessageId: Math.max(lastMessageId || 0, channel.lastMessageId || 0) || null });
    } else {
      store.channels.set(channel.id, { unread: 0, lastReadId: null, lastMessageId: null, members: [], ...channel });
    }
    VG.render('rail', 'sidebar', 'incoming', 'header', 'feed', 'right');
    updateBadge();
  }

  function stopTyping(channelId, userId) {
    const map = store.typing.get(channelId);
    if (!map?.has(userId)) return;
    clearTimeout(map.get(userId));
    map.delete(userId);
    VG.render('typing');
  }

  function receiveMessage(message, nonce) {
    const sent = nonce && store.outbox.find((i) => i.nonce === nonce);
    if (sent) VG.composer.drop(sent);
    const channel = store.channels.get(message.channelId);
    if (!channel) return;
    const entry = store.cache.get(channel.id);
    if (entry && (entry.loaded || entry.loading)) store.merge(entry, [message]);
    stopTyping(channel.id, message.userId);

    // ответ на send и событие message несут одно и то же — считаем только раз
    if (message.id > (channel.lastMessageId || 0)) {
      channel.lastMessageId = message.id;
      channel.last = {
        id: message.id,
        userId: message.userId,
        text: message.text,
        fileName: message.file?.name ?? null,
        label: message.sticker || message.poll || message.media ? store.preview(message) : null,
        createdAt: message.createdAt,
      };
      if (message.userId !== store.me.id) {
        if (!VG.chat.isWatching(channel.id)) {
          if (store.current === channel.id && store.unreadMarker === null && !document.hasFocus()) {
            store.unreadMarker = channel.lastReadId ?? 0;
          }
          channel.unread = (channel.unread || 0) + 1;
          if (VG.mentionsMe(message.text)) channel.mentions = (channel.mentions || 0) + 1;
        }
        const author = store.user(message.userId).displayName;
        const where = { dm: author, group: `${author} в «${channel.name}»`, channel: channel.name }[channel.kind];
        // Отключённый чат молчит, пока тебя в нём не позвали по юзернейму.
        if (!channel.muted || VG.mentionsMe(message.text)) notify(where, store.preview(message), channel.id);
      }
    }
    VG.render('rail', 'sidebar', 'feed');
    VG.flush();
    VG.chat.markRead();
    updateBadge();
  }

  function onReady(msg) {
    store.me = msg.me;
    store.users = new Map(msg.users.map((u) => [u.id, u]));
    store.canBlock = Array.isArray(msg.blocked);
    store.blocked = new Set(msg.blocked || []);
    store.users.set(msg.me.id, { ...store.users.get(msg.me.id), ...msg.me });
    store.channels = new Map(msg.channels.map((c) => [c.id, c]));
    store.voice = new Map(msg.voice.map((room) => [room.channelId, room.participants]));
    for (const id of [...VG.calls.dismissed]) if (!store.voice.get(id)?.length) VG.calls.dismissed.delete(id);
    for (const map of store.typing.values()) for (const timer of map.values()) clearTimeout(timer);
    store.typing.clear();

    const fresh = !started;
    started = true;
    if (fresh) VG.screens.show('app');

    const exists = store.channels.has(store.current);
    if (fresh || !exists) {
      const saved = storage.get('channel', null);
      const fallback = [...store.channels.values()][0];
      const target = !fresh && exists ? store.current : store.channels.has(saved) ? saved : fallback?.id;
      if (!exists) store.current = null;
      if (target !== undefined) VG.social.quietly(() => VG.chat.open(target));
    } else {
      const channel = store.channel();
      if (channel.unread > 0 && store.unreadMarker === null) store.unreadMarker = channel.lastReadId ?? 0;
      VG.chat.catchUp();
      VG.composer.paint();
    }

    VG.render();
    VG.composer.flush();
    VG.voice.ready();
    updateBadge();
  }

  function onUpdated({ message }) {
    VG.social.onUpdated(message);
    const channel = store.channels.get(message.channelId);
    if (channel?.last?.id === message.id) {
      channel.last = { ...channel.last, text: message.text };
      VG.render('sidebar');
    }
    if (channel?.pinnedMessage?.id === message.id) {
      channel.pinnedMessage = { ...channel.pinnedMessage, text: message.text };
      VG.render('header');
    }
    const entry = store.cache.get(message.channelId);
    if (!entry) return;
    entry.list = entry.list.map((m) => {
      if (m.id === message.id) return message;
      if (m.replyTo?.id === message.id) return { ...m, replyTo: { ...m.replyTo, text: message.text } };
      return m;
    });
    VG.render('feed');
  }

  function onDeleted({ channelId, messageId, last }) {
    VG.social.onDeleted(messageId);
    const channel = store.channels.get(channelId);
    if (channel && last !== undefined) channel.last = last;
    if (channel?.pinnedMessage?.id === messageId) {
      channel.pinnedMessage = null;
      VG.render('header');
    }
    const entry = store.cache.get(channelId);
    const gone = entry?.list.find((m) => m.id === messageId);
    if (entry) {
      entry.list = entry.list.filter((m) => m.id !== messageId)
        .map((m) => (m.replyTo?.id === messageId ? { ...m, replyTo: { ...m.replyTo, deleted: true, text: '' } } : m));
    }
    const wasUnread = channel && channel.unread > 0 && messageId > (channel.lastReadId || 0);
    if (wasUnread && gone?.userId !== store.me.id) channel.unread -= 1;
    VG.composer.forget(messageId);
    VG.render('feed', 'rail', 'sidebar');
    updateBadge();
  }

  function onTyping({ channelId, userId }) {
    if (userId === store.me.id) return;
    let map = store.typing.get(channelId);
    if (!map) store.typing.set(channelId, (map = new Map()));
    clearTimeout(map.get(userId));
    map.set(userId, setTimeout(() => stopTyping(channelId, userId), TYPING_TTL));
    VG.render('typing');
  }

  function onRead({ channelId, messageId }) {
    const channel = store.channels.get(channelId);
    if (!channel) return;
    channel.lastReadId = Math.max(channel.lastReadId || 0, messageId);
    channel.mentions = 0;
    if (messageId >= (channel.lastMessageId || 0)) {
      channel.unread = 0;
    } else {
      const list = store.cache.get(channelId)?.list;
      if (list) channel.unread = list.filter((m) => m.id > messageId && m.userId !== store.me.id).length;
    }
    VG.render('rail', 'sidebar');
    updateBadge();
  }

  function onPeerRead({ channelId, messageId }) {
    const channel = store.channels.get(channelId);
    if (!channel || messageId <= (channel.peerReadId || 0)) return;
    channel.peerReadId = messageId;
    VG.render('feed');
  }

  function onPrefs({ channelId, muted, pinned, folder }) {
    const channel = store.channels.get(channelId);
    if (!channel) return;
    Object.assign(channel, { muted, pinned, folder });
    if (String(store.space).startsWith('f:') && !store.inSpace(store.space).length) store.space = null;
    VG.render('rail', 'sidebar', 'header');
    updateBadge();
  }

  function onChannelDeleted({ channelId }) {
    VG.social.setJoined(channelId, false);
    if (!store.channels.has(channelId)) return;
    if (VG.voice.channelId === channelId) VG.voice.leave({ local: true });
    const wasCurrent = store.current === channelId;
    store.channels.delete(channelId);
    store.cache.delete(channelId);
    store.voice.delete(channelId);
    store.outbox = store.outbox.filter((i) => i.channelId !== channelId);
    if (wasCurrent) {
      VG.composer.reset();
      store.current = null;
      const next = [...store.channels.values()][0];
      if (next) VG.social.quietly(() => VG.chat.open(next.id));
      VG.toast('Чат убран из списка');
    }
    store.drafts.delete(channelId);
    VG.render();
    updateBadge();
  }

  function onPresence({ userId, online }) {
    const user = store.users.get(userId);
    if (!user) return;
    user.online = online;
    VG.render('sidebar', 'right', 'header');
  }

  // Выход из аккаунта или сервера: забыть всё, что относилось к сессии.
  function teardown() {
    VG.extras.stopRecording();
    VG.voice.leave();
    net.stop();
    VG.closePopover();
    for (const dialog of document.querySelectorAll('dialog[open]')) dialog.close();
    VG.composer.reset();
    store.reset();
    VG.calls.reset();
    VG.search.reset();
    VG.stories.reset();
    VG.social.reset();
    VG.alerts.reset();
    VG.packs.reset();
    VG.admin.reset();
    VG.sidebar.closeDrawer();
    for (const id of ['rail-list', 'side-list', 'feed-inner', 'rightbar', 'stage', 'callbar', 'incoming']) VG.clear($(id));
    $('chat-filter').value = '';
    $('stage').hidden = true;
    $('callbar').hidden = true;
    started = false;
    rightMode = null;
    VG.chat.forget();
    updateBadge();
  }

  /* ---------- запуск ---------- */

  function init() {
    for (const node of document.querySelectorAll('[data-icon]')) node.append(icon(node.dataset.icon));
    VG.screens.init();
    VG.chat.init();
    VG.composer.init();
    VG.extras.init();
    VG.sidebar.init();
    VG.stories.init();
    VG.social.init();
    VG.alerts.init();
    VG.onRender('right', renderRight);

    // Как в Telegram, правая панель открывается по щелчку на шапке, а не сама.
    store.panel = storage.get('members', false) && window.innerWidth >= 1200 ? 'members' : null;

    net.on('status', (status) => {
      if (status === 'offline') return;
      VG.screens.onStatus();
      if (store.me) VG.render('status', 'feed');
    });
    net.on('ready', (m) => { onReady(m); VG.admin.onReady(); VG.stories.load(); VG.alerts.onReady(m); });
    net.on('admin_changed', () => VG.admin.refresh());
    net.on('support', (m) => VG.admin.onSupport(m));
    net.on('lost', () => VG.voice.lost());
    net.on('auth-failed', () => VG.screens.expired());
    net.on('message', (m) => receiveMessage(m.message, m.nonce));
    net.on('message_updated', onUpdated);
    net.on('message_deleted', onDeleted);
    net.on('typing', onTyping);
    net.on('read', onRead);
    net.on('peer_read', onPeerRead);
    net.on('prefs', onPrefs);
    net.on('channel', (m) => upsertChannel(m.channel));
    net.on('channel_deleted', onChannelDeleted);
    net.on('presence', onPresence);
    net.on('user', (m) => upsertUser(m.user));
    net.on('voice_state', (m) => VG.voice.onState(m));
    net.on('voice_kicked', ({ reason }) => VG.voice.kicked(reason));
    net.on('blocks', ({ users }) => {
      store.blocked = new Set(users);
      VG.composer.paint();
      VG.render();
    });
    net.on('media', (packet) => VG.voice.onMedia(packet));

    window.vibegram.onHostStatus((status) => VG.dialogs.onHostStatus(status));

    window.addEventListener('focus', () => {
      net.check();
      VG.chat.markRead();
    });
    window.addEventListener('blur', () => { store.unreadMarker = null; });
    window.addEventListener('online', () => net.retryNow());

    document.addEventListener('keydown', (e) => {
      if ($('screen-app').hidden || document.querySelector('dialog[open]')) return;
      if (e.key === 'Escape') {
        if (VG.closePopover() || VG.sidebar.closeDrawer() || VG.calls.collapse() || VG.composer.cancelContext()) e.preventDefault();
        else if (store.panel === 'search') togglePanel(null);
        else VG.social.close();
      } else if ((e.ctrlKey || e.metaKey) && e.code === 'KeyF') {
        e.preventDefault();
        VG.search.toggle(true);
      } else if ((e.ctrlKey || e.metaKey) && e.code === 'KeyK') {
        e.preventDefault();
        VG.switcher.open();
      }
    });

    if ('Notification' in window && Notification.permission === 'default') Notification.requestPermission();
    VG.screens.begin();
  }

  VG.app = { updateBadge, notify, togglePanel, upsertUser, upsertChannel, receiveMessage, teardown };

  if (window.vibegram) {
    init();
  } else {
    VG.screens.show('boot');
    $('boot-title').textContent = 'Интерфейс запущен вне приложения';
    $('boot-note').textContent = 'Откройте Loomagram как программу: в браузере нет связи с сервером.';  }
})(window.VG);

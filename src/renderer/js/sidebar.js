/* Левая колонка (каналы, голосовые, личные чаты), участники и карточка пользователя. */
'use strict';

(function (VG) {
  const { $, el, icon, iconButton, avatar, reconcile, store, net } = VG;

  const badge = (count) => (count > 0 ? el('span', { class: 'badge', text: count > 99 ? '99+' : String(count) }) : null);

  function heading(key, text, label, onAdd) {
    return {
      key,
      sig: text,
      make: () => el('div', { class: 'group-head' }, el('h3', { text }), onAdd ? iconButton('plus', label, onAdd, 'small') : null),
    };
  }

  function channelRow(channel) {
    const current = store.current === channel.id;
    const deletable = store.canDeleteChannel(channel);
    const voice = channel.kind === 'voice';
    return {
      key: 'c' + channel.id,
      sig: JSON.stringify([channel.name, current, channel.unread, deletable, VG.voice.channelId === channel.id]),
      make: () => el('div', {
        class: 'nav-row' + (current ? ' current' : '') + (channel.unread ? ' unread' : '') + (VG.voice.channelId === channel.id ? ' joined' : ''),
      },
      el('button', {
        type: 'button',
        class: 'nav-main',
        'aria-current': current ? 'page' : null,
        title: voice ? 'Войти в голосовой канал' : channel.name,
        onclick: () => {
          VG.chat.open(channel.id);
          if (voice) VG.voice.join(channel.id);
        },
      }, icon(voice ? 'volume' : 'hash'), el('span', { class: 'nav-name', text: channel.name }), badge(channel.unread)),
      deletable ? iconButton('trash', 'Удалить канал', () => VG.dialogs.deleteChannel(channel), 'small row-action') : null),
    };
  }

  function voiceMembers(channel) {
    const participants = store.voice.get(channel.id) || [];
    if (!participants.length) return null;
    return {
      key: 'v' + channel.id,
      sig: JSON.stringify([participants, participants.map((p) => {
        const u = store.user(p.userId);
        return [u.displayName, u.color, u.avatarFileId];
      }), net.endpoint?.url]),
      make: () => el('div', { class: 'voice-members' }, participants.map((p) => {
        const user = store.user(p.userId);
        return el('button', {
          type: 'button',
          class: 'voice-member',
          dataset: { voiceUser: p.userId },
          onclick: (e) => userCard(user.id, e.currentTarget),
        },
        avatar(user, { size: 20 }),
        el('span', { class: 'nav-name', text: user.displayName }),
        p.screen ? el('span', { class: 'live-tag', text: 'экран' }) : null,
        p.muted ? icon('micOff', 14) : null,
        p.deafened ? icon('deaf', 14) : null);
      })),
    };
  }

  function dmRow(channel, saved) {
    const current = channel && store.current === channel.id;
    const peer = saved ? store.me : store.dmPeer(channel);
    const unread = channel?.unread || 0;
    const inCall = channel && (store.voice.get(channel.id) || []).length > 0;
    return {
      key: saved ? 'saved' : 'd' + channel.id,
      sig: JSON.stringify([current, unread, inCall, peer.displayName, peer.color, peer.avatarFileId, peer.online, net.endpoint?.url]),
      make: () => el('div', { class: 'nav-row dm-row' + (current ? ' current' : '') + (unread ? ' unread' : '') },
        el('button', {
          type: 'button',
          class: 'nav-main',
          'aria-current': current ? 'page' : null,
          onclick: () => (saved ? openDm(store.me.id) : VG.chat.open(channel.id)),
        },
        saved ? avatar(null, { size: 30, icon: 'star', class: 'saved' }) : avatar(peer, { size: 30, presence: true }),
        el('span', { class: 'nav-name', text: saved ? 'Избранное' : peer.displayName }),
        inCall ? el('span', { class: 'live-tag', text: 'звонок' }) : null,
        badge(unread))),
    };
  }

  function renderSidebar() {
    if (!store.me) return;
    const text = store.byKind('text');
    const voice = store.byKind('voice');
    const items = [
      heading('h-text', 'Каналы', 'Создать канал', store.me.isOwner ? () => VG.dialogs.createChannel('text') : null),
      ...text.map(channelRow),
      heading('h-voice', 'Голосовые', 'Создать голосовой канал', store.me.isOwner ? () => VG.dialogs.createChannel('voice') : null),
      ...voice.flatMap((c) => [channelRow(c), voiceMembers(c)]).filter(Boolean),
      heading('h-dm', 'Личные', 'Написать кому-нибудь', () => VG.dialogs.newDm()),
      dmRow(store.saved(), true),
      ...store.dms().map((c) => dmRow(c, false)),
    ];
    reconcile($('side-list'), items);
    VG.voice.paintSpeaking();
  }

  function renderMe() {
    if (!store.me) return;
    const me = store.me;
    reconcile($('mebar'), [{
      key: 'me',
      sig: JSON.stringify([me.displayName, me.username, me.color, me.avatarFileId, net.status === 'online', net.endpoint?.url]),
      make: () => el('button', { type: 'button', class: 'me', title: 'Настроить профиль', onclick: () => VG.dialogs.profile() },
        avatar({ ...me, online: net.status === 'online' }, { size: 36, presence: true }),
        el('span', { class: 'me-text' },
          el('span', { class: 'me-name', text: me.displayName }),
          el('span', { class: 'me-sub', text: '@' + me.username }))),
    }]);
  }

  const VIA = { lan: 'через локальную сеть', tailscale: 'через Tailscale', internet: 'через интернет', custom: 'по своему адресу', host: 'ваш сервер' };

  let liveHostStatus = null;

  function renderStatus() {
    const plate = $('status-plate');
    const online = net.status === 'online';
    const hosting = VG.screens.mode() === 'host';
    const tunnel = hosting ? (liveHostStatus || net.endpoint?.hostStatus)?.tunnel : null;
    // Хосту важнее всего знать, может ли вообще кто-то зайти из интернета.
    const hidden = tunnel === 'error';
    plate.className = 'status ' + (online && !hidden ? 'ok' : 'wait');
    plate.textContent = !online ? 'переподключаюсь…'
      : hidden ? 'сервер не виден из интернета'
        : `подключено · ${VIA[net.endpoint?.via] || 'к серверу'}`;
    plate.title = online ? net.endpoint?.url || '' : net.lastError;
    $('btn-server').hidden = !hosting;
  }

  function onHostStatus(status) {
    liveHostStatus = status;
    renderStatus();
  }

  function userRow(user) {
    return {
      key: 'u' + user.id,
      sig: JSON.stringify([user.displayName, user.color, user.avatarFileId, user.online, user.isOwner, user.banned, net.endpoint?.url]),
      make: () => el('button', {
        type: 'button',
        class: 'member' + (user.online ? '' : ' offline'),
        onclick: (e) => userCard(user.id, e.currentTarget),
      },
      avatar(user, { size: 32, presence: true }),
      el('span', { class: 'nav-name', text: user.banned ? `${user.displayName} (заблокирован)` : user.displayName }),
      user.isOwner ? el('span', { class: 'owner-tag', title: 'Владелец сервера' }, icon('server', 13)) : null),
    };
  }

  function renderMembers(container) {
    const channel = store.channel();
    let users = [...store.users.values()];
    if (channel?.kind === 'dm') users = users.filter((u) => channel.members.includes(u.id));
    else if (!store.me.isOwner) users = users.filter((u) => !u.banned);
    users.sort((a, b) => a.displayName.localeCompare(b.displayName, 'ru'));
    const online = users.filter((u) => u.online);
    const offline = users.filter((u) => !u.online);
    const items = [];
    if (online.length) items.push({ key: 'on', sig: String(online.length), make: () => el('h3', { text: `В сети — ${online.length}` }) }, ...online.map(userRow));
    if (offline.length) items.push({ key: 'off', sig: String(offline.length), make: () => el('h3', { text: `Не в сети — ${offline.length}` }) }, ...offline.map(userRow));
    reconcile(container, items);
  }

  async function openDm(userId) {
    const existing = [...store.channels.values()].find((c) => c.kind === 'dm'
      && (userId === store.me.id ? store.isSaved(c) : c.members.includes(userId)));
    if (existing) {
      VG.chat.open(existing.id);
      return existing;
    }
    try {
      const { channel } = await net.request('open_dm', { userId });
      VG.app.upsertChannel(channel);
      VG.chat.open(channel.id);
      return store.channels.get(channel.id);
    } catch (error) {
      VG.toast(error.message, 'error');
      return null;
    }
  }

  function userCard(userId, anchor) {
    const user = store.user(userId);
    const self = userId === store.me.id;
    VG.popover(anchor, [
      el('div', { class: 'card-top' },
        avatar(user, { size: 56, presence: true }),
        el('div', { class: 'card-names' },
          el('strong', { text: user.displayName }),
          el('span', { text: '@' + user.username }),
          el('span', { text: user.online ? 'В сети' : 'Не в сети' }),
          user.isOwner ? el('span', { text: 'Владелец сервера' }) : null,
          user.banned ? el('span', { text: 'Заблокирован' }) : null)),
      store.me.isOwner && !self && !user.isOwner
        ? el('button', {
          type: 'button',
          class: 'btn btn-danger',
          text: user.banned ? 'Разблокировать' : 'Заблокировать',
          onclick: async () => {
            VG.closePopover();
            if (!user.banned && !(await VG.confirmDialog(`Заблокировать ${user.displayName}?`,
              'Все сообщения этого пользователя будут удалены, а вход с его адреса закрыт.', 'Заблокировать'))) return;
            try {
              await net.request(user.banned ? 'unban' : 'ban', { userId: user.id, purge: true });
            } catch (error) {
              VG.toast(error.message, 'error');
            }
          },
        })
        : null,
      el('div', { class: 'row' },
        el('button', {
          type: 'button',
          class: 'btn btn-primary',
          text: self ? 'Открыть Избранное' : 'Написать',
          onclick: () => { VG.closePopover(); openDm(userId); },
        }),
        self ? null : el('button', {
          type: 'button',
          class: 'btn',
          text: 'Позвонить',
          onclick: async () => {
            VG.closePopover();
            const channel = await openDm(userId);
            if (channel) VG.voice.join(channel.id);
          },
        })),
    ], 'user-card');
  }

  VG.onRender('sidebar', renderSidebar);
  VG.onRender('me', renderMe);
  VG.onRender('status', renderStatus);
  VG.sidebar = { renderMembers, openDm, userCard, onHostStatus, VIA };
})(window.VG);

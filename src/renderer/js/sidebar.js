/* Колонка папок и серверов, список чатов, меню, участники и карточка пользователя. */
'use strict';

(function (VG) {
  const { $, el, icon, iconButton, avatar, reconcile, store, net } = VG;

  const badge = (count) => (count > 0 ? el('span', { class: 'badge', text: count > 99 ? '99+' : String(count) }) : null);
  const unreadOf = (channels) => channels.reduce((sum, c) => sum + (c.unread || 0), 0);
  let filter = ''; // то, что набрано в поиске по чатам

  /* ---------- колонка папок ---------- */

  function folder(key, label, face, active, unread, onclick) {
    return {
      key,
      sig: JSON.stringify([label, active, unread]),
      make: () => el('button', {
        type: 'button',
        class: 'folder' + (active ? ' active' : ''),
        title: label,
        'aria-current': active ? 'true' : null,
        onclick,
      }, face(), el('span', { class: 'folder-name', text: label }), badge(unread)),
    };
  }

  // Папки как в Telegram.
  const FOLDERS = [
    [null, 'Все', 'message'],
    ['dm', 'Личные', 'user'],
    ['group', 'Группы', 'users'],
    ['channel', 'Каналы', 'megaphone'],
  ];

  function renderRail() {
    if (!store.me) return;
    reconcile($('rail-list'), FOLDERS.map(([space, label, iconName]) => folder(String(space), label,
      () => icon(iconName, 22), store.space === space, unreadOf(store.inSpace(space)), () => showSpace(space))));
  }

  function showSpace(space) {
    store.space = space;
    filter = '';
    $('chat-filter').value = '';
    VG.render('rail', 'sidebar');
  }

  function menu(anchor, entries) {
    VG.popover(anchor, entries.filter(Boolean).map(([iconName, text, run, danger]) => el('button', {
      type: 'button',
      class: 'menu-item' + (danger ? ' danger' : ''),
      onclick: () => { VG.closePopover(); run(); },
    }, icon(iconName), el('span', { text }))), 'menu');
  }

  function composeMenu(anchor) {
    menu(anchor, [
      ['users', 'Новая группа', () => VG.dialogs.createChat('group')],
      ['megaphone', 'Новый канал', () => VG.dialogs.createChat('channel')],
      ['edit', 'Написать сообщение', () => VG.dialogs.newDm()],
      ['search', 'Найти группу или канал', () => VG.dialogs.findChats()],
    ]);
  }

  /* ---------- список чатов ---------- */

  function preview(channel) {
    const last = channel.last;
    if (!last) return 'Нет сообщений';
    const text = last.text ? last.text.replace(/\s+/g, ' ') : last.fileName ? `📎 ${last.fileName}` : 'Вложение';
    if (channel.kind === 'channel') return text;
    if (channel.kind === 'dm') return last.userId === store.me.id ? `Вы: ${text}` : text;
    return `${last.userId === store.me.id ? 'Вы' : store.user(last.userId).displayName}: ${text}`;
  }

  // Время в списке: сегодня — часы, раньше — дата.
  const shortDate = (ms) => (VG.dayKey(ms) === VG.dayKey(Date.now())
    ? VG.time(ms)
    : new Date(ms).toLocaleDateString('ru-RU', { day: '2-digit', month: '2-digit' }));

  function chatRow(channel) {
    const current = store.current === channel.id;
    const dm = channel.kind === 'dm';
    const saved = dm && store.isSaved(channel);
    const peer = dm && !saved ? store.dmPeer(channel) : null;
    const participants = store.voice.get(channel.id) || [];
    const title = store.title(channel);
    const sub = !participants.length ? preview(channel) : dm ? 'идёт звонок' : `голосовой чат: ${participants.length}`;
    const voiced = participants.length > 0 && channel.kind === 'group';
    const time = channel.last ? shortDate(channel.last.createdAt) : '';
    return {
      key: 'c' + channel.id,
      sig: JSON.stringify([title, sub, time, current, channel.unread, participants.length, VG.voice.channelId === channel.id,
        peer && [peer.color, peer.avatarFileId, peer.online], net.endpoint?.url]),
      make: () => el('button', {
        type: 'button',
        class: 'chat-row' + (current ? ' current' : '') + (VG.voice.channelId === channel.id ? ' joined' : '') + (voiced ? ' has-voice' : ''),
        'aria-current': current ? 'page' : null,
        onclick: () => VG.chat.open(channel.id),
      },
      VG.chatFace(channel, 46, true),
      el('span', { class: 'chat-row-text' },
        el('span', { class: 'chat-row-line' },
          el('span', { class: 'chat-row-name' }, VG.kindIcon(channel.kind, 14), el('span', { text: title })),
          el('span', { class: 'chat-row-time', text: time })),
        el('span', { class: 'chat-row-line' },
          el('span', { class: 'chat-row-sub' + (participants.length ? ' live' : ''), text: sub }),
          badge(channel.unread)))),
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
        avatar(user, { size: 26 }),
        el('span', { class: 'nav-name', text: user.displayName }),
        p.screen ? el('span', { class: 'live-tag', text: 'экран' }) : null,
        p.muted ? icon('micOff', 14) : null,
        p.deafened ? icon('deaf', 14) : null);
      })),
    };
  }

  /** Людей не перечисляем: находятся только по юзернейму, хотя бы по первым трём символам. */
  function findPeople(query) {
    const needle = query.trim().replace(/^@/, '').toLocaleLowerCase('ru');
    if (needle.length < 3) return [];
    const handle = (user) => user.username.toLocaleLowerCase('ru');
    return [...store.users.values()]
      .filter((u) => u.id !== store.me.id && !u.banned && handle(u).startsWith(needle))
      .sort((a, b) => Number(handle(b) === needle) - Number(handle(a) === needle) || handle(a).localeCompare(handle(b), 'ru'))
      .slice(0, 20);
  }

  /** По свежести последнего сообщения; пустые — новые выше. */
  function ordered(channels) {
    const stamp = (c) => c.last?.createdAt || 0;
    return channels.sort((a, b) => stamp(b) - stamp(a) || b.id - a.id);
  }

  function renderSidebar() {
    if (!store.me) return;
    const needle = filter.trim().toLocaleLowerCase('ru');
    // Поиск идёт по всем чатам сразу, без него — только по открытой папке.
    const channels = needle
      ? [...store.channels.values()].filter((c) => store.title(c).toLocaleLowerCase('ru').includes(needle)
        || (c.kind === 'dm' && !store.isSaved(c) && findPeople(needle).includes(store.dmPeer(c))))
      : store.inSpace(store.space).filter((c) => !(c.kind === 'dm' && store.isSaved(c) && !c.last && store.current !== c.id));
    const items = ordered(channels).flatMap((c) => [chatRow(c), c.kind === 'group' ? voiceMembers(c) : null]).filter(Boolean);

    if (needle && (store.space === null || store.space === 'dm')) {
      // Тех, кому ещё не писали, находим по юзернейму.
      const known = new Set(store.dms().map((c) => store.dmPeer(c).id));
      items.push(...findPeople(needle).filter((u) => !known.has(u.id)).map((u) => userRow(u, true)));
    }
    if (!items.length) {
      items.push({ key: 'none', sig: needle, make: () => el('p', { class: 'list-empty', text: needle ? 'Ничего не нашлось' : 'Здесь пока нет чатов' }) });
    }
    reconcile($('side-list'), items, true);
    VG.voice.paintSpeaking();
  }

  /* ---------- выезжающее меню ---------- */

  const VIA = { lan: 'через локальную сеть', tailscale: 'через Tailscale', internet: 'через интернет', custom: 'по своему адресу', host: 'ваш сервер' };

  let drawerTimer = null;

  function closeDrawer() {
    const drawer = $('drawer');
    if (drawer.hidden || drawer.classList.contains('closing')) return false;
    drawer.classList.add('closing'); // уезжает, потом убираем
    drawerTimer = setTimeout(() => {
      drawer.hidden = true;
      drawer.textContent = '';
      drawer.classList.remove('closing');
    }, 190);
    return true;
  }

  // Переключатель «вместе с Windows»: виден только у установленной программы.
  function autostartToggle() {
    const mark = el('span', { class: 'switch', 'aria-hidden': 'true' });
    const button = el('button', { type: 'button', class: 'menu-item', role: 'switch', hidden: true },
      icon('power', 20), el('span', { text: 'Запуск с Windows' }), mark);
    const paint = (state) => {
      button.hidden = !state.available;
      button.setAttribute('aria-checked', String(state.enabled));
    };
    button.addEventListener('click', () => {
      window.vibegram.setAutostart(button.getAttribute('aria-checked') !== 'true')
        .then(paint).catch((e) => VG.toast(e.message, 'error'));
    });
    window.vibegram.getAutostart().then(paint).catch(() => {});
    return button;
  }

  function openDrawer() {
    if (!store.me) return;
    const me = store.me;
    const item = (iconName, text, run, danger) => el('button', {
      type: 'button',
      class: 'menu-item' + (danger ? ' danger' : ''),
      onclick: () => { closeDrawer(); run(); },
    }, icon(iconName, 20), el('span', { text }));
    const drawer = $('drawer');
    clearTimeout(drawerTimer);
    drawer.classList.remove('closing');
    drawer.textContent = '';
    drawer.append(el('div', { class: 'drawer' },
      el('div', { class: 'drawer-top' },
        avatar({ ...me, online: net.status === 'online' }, { size: 56, presence: true }),
        el('strong', { text: me.displayName }),
        el('span', { text: `@${me.username}` }),
        el('span', { text: net.status === 'online' ? `подключено ${VIA[net.endpoint?.via] || ''}` : 'переподключаюсь…' })),
      item('user', 'Мой профиль', () => VG.dialogs.profile()),
      item('users', 'Создать группу', () => VG.dialogs.createChat('group')),
      item('megaphone', 'Создать канал', () => VG.dialogs.createChat('channel')),
      item('search', 'Найти группу или канал', () => VG.dialogs.findChats()),
      item('star', 'Избранное', () => openDm(me.id)),
      VG.screens.mode() === 'host' ? item('server', 'Доступ к моему ПК', () => VG.dialogs.serverPanel()) : null,
      VG.screens.mode() === 'host' ? item('mail', 'Почта для кодов', () => VG.dialogs.mailSetup()) : null,
      autostartToggle(),
      item('exit', 'Выйти из аккаунта', () => VG.screens.logout(), true)));
    drawer.hidden = false;
    drawer.querySelector('.menu-item')?.focus({ preventScroll: true });
  }

  /* ---------- состояние связи ---------- */

  let liveHostStatus = null;

  // Как в Telegram: строка видна, только когда что-то не так.
  function renderStatus() {
    const plate = $('status-plate');
    const online = net.status === 'online';
    const tunnel = VG.screens.mode() === 'host' ? (liveHostStatus || net.endpoint?.hostStatus)?.tunnel : null;
    // Хосту важнее всего знать, может ли вообще кто-то зайти из интернета.
    const unreachable = tunnel === 'error';
    plate.hidden = online && !unreachable;
    plate.className = 'status wait';
    plate.textContent = online ? 'сервер не виден из интернета' : 'Соединение…';
    plate.title = online ? '' : net.lastError;
  }

  function onHostStatus(status) {
    liveHostStatus = status;
    renderStatus();
  }

  /* ---------- участники ---------- */

  // found — строка из поиска: под именем юзернейм, щелчок сразу открывает переписку.
  function userRow(user, found) {
    return {
      key: 'u' + user.id,
      sig: JSON.stringify([found === true, user.username, user.displayName, user.color, user.avatarFileId, user.online, user.isOwner, user.banned, net.endpoint?.url]),
      make: () => el('button', {
        type: 'button',
        class: 'member' + (user.online ? '' : ' offline'),
        onclick: (e) => (found === true ? openDm(user.id) : userCard(user.id, e.currentTarget)),
      },
      avatar(user, { size: 40, presence: true }),
      el('span', { class: 'member-text' },
        el('span', { class: 'nav-name', text: user.banned ? `${user.displayName} (заблокирован)` : user.displayName }),
        el('span', { class: 'member-sub', text: found === true ? `@${user.username}` : user.online ? 'в сети' : 'не в сети' })),
      user.isOwner ? el('span', { class: 'owner-tag', title: 'Владелец сервера', text: 'админ' }) : null),
    };
  }

  function renderMembers(container) {
    const channel = store.channel();
    if (!channel) {
      VG.clear(container);
      return;
    }
    const users = [...store.users.values()].filter((u) => channel.members.includes(u.id));
    users.sort((a, b) => Number(b.online) - Number(a.online) || a.displayName.localeCompare(b.displayName, 'ru'));

    const title = store.title(channel);
    const peer = channel.kind === 'dm' && !store.isSaved(channel) ? store.dmPeer(channel) : null;
    const sub = peer ? (peer.online ? 'в сети' : 'не в сети')
      : channel.kind === 'dm' ? '' : channel.kind === 'channel' ? `подписчиков: ${channel.count}` : `участников: ${channel.count}`;
    // Подписчиков канала видит только тот, кто им управляет.
    const listed = channel.kind === 'group' || (channel.kind === 'channel' && store.canManage(channel));
    reconcile(container, [
      {
        key: 'head',
        sig: 'head',
        make: () => el('div', { class: 'panel-head' }, el('h2', { text: 'Информация' }),
          iconButton('close', 'Закрыть', () => VG.app.togglePanel(null))),
      },
      {
        key: 'card',
        sig: JSON.stringify([title, sub, peer && [peer.color, peer.avatarFileId], net.endpoint?.url]),
        make: () => el('div', { class: 'info-card' },
          VG.chatFace(channel, 96),
          el('strong', { text: title }),
          el('span', { text: sub }),
          peer ? el('span', { text: `@${peer.username}` }) : null),
      },
      ...(listed ? users.map((u) => userRow(u)) : []),
    ]);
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
          user.isOwner ? el('span', { text: 'Владелец' }) : null,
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

  function showUpdate(version) {
    if (!version) return;
    const bar = $('update-bar');
    bar.textContent = '';
    bar.append(el('strong', { text: `Готово обновление ${version}` }), el('span', { text: 'Перезапустить' }));
    bar.hidden = false;
  }

  function init() {
    $('update-bar').addEventListener('click', () => window.vibegram.installUpdate().catch((e) => VG.toast(e.message, 'error')));
    window.vibegram.onUpdateReady(showUpdate);
    window.vibegram.getUpdateVersion().then(showUpdate).catch(() => {});
    $('btn-menu').addEventListener('click', openDrawer);
    $('drawer').addEventListener('mousedown', (e) => { if (e.target === $('drawer')) closeDrawer(); });
    $('btn-compose').addEventListener('click', (e) => composeMenu(e.currentTarget));
    $('chat-filter').addEventListener('input', (e) => {
      filter = e.target.value;
      VG.render('sidebar');
    });
    $('chat-filter').addEventListener('keydown', (e) => {
      if (e.key === 'Enter') $('side-list').querySelector('.chat-row, .member')?.click();
      else if (e.key === 'Escape' && filter) {
        e.stopPropagation();
        showSpace(store.space);
      }
    });
  }

  VG.onRender('rail', renderRail);
  VG.onRender('sidebar', renderSidebar);
  VG.onRender('status', renderStatus);
  VG.sidebar = { init, findPeople, renderMembers, openDm, userCard, menu, closeDrawer, showSpace, onHostStatus, VIA };
})(window.VG);

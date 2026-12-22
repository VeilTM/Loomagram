/* Жалобы, поддержка и панель команды сервера. Все права проверяет сервер, здесь только интерфейс. */
'use strict';

(function (VG) {
  const { $, el, icon, iconButton, avatar, modal, store, net } = VG;

  const REASONS = [['spam', 'Спам или реклама'], ['insult', 'Оскорбления'], ['illegal', 'Запрещённый контент'], ['other', 'Другое']];
  const ACTIONS = { dismiss: 'отклонена', delete_message: 'удалено', ban: 'пользователь заблокирован' };

  const isStaff = () => Boolean(store.me && (store.me.isOwner || store.me.isAdmin));
  const button = (text, kind, onclick) => el('button', { type: 'button', class: 'btn ' + kind, text, onclick });
  const fail = (error) => VG.toast(error.message, 'error');
  const request = (t, params) => net.request(t, params).catch((e) => { fail(e); throw e; });

  let pending = 0; // сколько жалоб и обращений ждут ответа
  let supportUnread = false;
  let panel = null; // открытая админ-панель
  let chatView = null; // открытое окно переписки с поддержкой: {userId, list}

  /* ---------- переписка с поддержкой ---------- */

  function bubble(message, asStaff) {
    const mine = message.staff === asStaff;
    const from = message.staff ? 'Поддержка' : store.user(message.userId).displayName;
    return el('div', { class: 'ticket-msg' + (mine ? ' mine' : '') },
      mine ? null : el('b', { text: from }),
      el('span', { text: message.text }),
      el('time', { text: VG.when(message.createdAt) }));
  }

  // Общее для человека и команды: лента и поле ответа.
  function conversation(userId, asStaff, load, send, empty) {
    const list = el('div', { class: 'ticket-list' });
    const input = el('textarea', { rows: '2', maxlength: '2000', placeholder: 'Сообщение…', 'aria-label': 'Сообщение' });
    const submit = button('Отправить', 'btn-primary', async () => {
      const text = input.value.trim();
      if (!text) return;
      submit.disabled = true;
      try {
        await request(send, asStaff ? { userId, text } : { text });
        input.value = '';
      } catch { /* причина уже показана */ }
      submit.disabled = false;
      input.focus();
    });
    input.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && !e.shiftKey) {
        e.preventDefault();
        submit.click();
      }
    });
    const seen = new Set();
    const add = (message) => {
      if (seen.has(message.id)) return;
      seen.add(message.id);
      list.querySelector('.list-empty')?.remove();
      list.append(bubble(message, asStaff));
      list.scrollTop = list.scrollHeight;
    };
    const view = { userId, asStaff, add };
    request(load, asStaff ? { userId } : {}).then(({ messages }) => {
      if (!messages.length) list.append(el('p', { class: 'list-empty', text: empty }));
      messages.forEach(add);
    }).catch(() => {});
    view.node = el('div', { class: 'ticket' }, list, el('div', { class: 'ticket-form' }, input, submit));
    return view;
  }

  function support() {
    supportUnread = false;
    const view = conversation(store.me.id, false, 'support_history', 'support_send',
      'Напишите, что случилось. Ответ придёт сюда.');
    chatView = view;
    modal({ title: 'Поддержка', body: view.node, onClose: () => { if (chatView === view) chatView = null; } });
    view.node.querySelector('textarea').focus();
  }

  /* ---------- жалоба ---------- */

  function report(userId, message, story, remark) {
    const user = store.user(userId);
    const reason = el('select', { 'aria-label': 'Причина' },
      REASONS.map(([value, text]) => el('option', { value, text })));
    const comment = el('textarea', { rows: '3', maxlength: '500', placeholder: 'Что произошло (необязательно)' });
    const send = button('Отправить жалобу', 'btn-danger', async () => {
      send.disabled = true;
      try {
        await request('report', { userId, messageId: message?.id, storyId: story?.id, commentId: remark?.id, reason: reason.value, comment: comment.value.trim() });
        dialog.close();
        VG.toast('Жалоба отправлена');
      } catch {
        send.disabled = false;
      }
    });
    const dialog = modal({
      title: remark ? 'Пожаловаться на комментарий' : story ? 'Пожаловаться на историю' : message ? 'Пожаловаться на сообщение' : `Пожаловаться на ${user.displayName}`,
      body: [
        message || remark ? el('blockquote', { class: 'ticket-quote', text: remark ? remark.text : store.preview(message) }) : null,
        el('label', { class: 'field' }, 'Причина', reason),
        el('label', { class: 'field' }, 'Комментарий', comment),
        el('p', { class: 'hint', text: remark ? 'Команда сервера увидит этот комментарий.' : story ? 'Команда сервера увидит эту историю.' : message ? 'Команда сервера увидит это сообщение.' : 'Личную переписку команда не видит: опишите, что случилось.' }),
      ],
      actions: [button('Отмена', 'btn-ghost', () => dialog.close()), send],
    });
  }

  /* ---------- панель ---------- */

  const TABS = [['reports', 'Жалобы'], ['support', 'Поддержка'], ['people', 'Люди'], ['stats', 'Сводка']];

  const person = (userId) => {
    const user = store.user(userId);
    return el('span', { class: 'admin-person' }, avatar(user, { size: 28 }),
      el('span', {}, el('b', { text: user.displayName }), el('small', { text: '@' + user.username })));
  };

  function reportCard(r) {
    const open = r.status === 'open';
    const act = (action, text, kind, question) => button(text, kind, async () => {
      const warning = action === 'ban' && r.category ? 'Снять такой бан сможет только владелец. Сообщение удалится.' : 'Отменить это действие будет нельзя.';
      if (question && !(await VG.confirmDialog(question, warning, text))) return;
      await request('admin_report', { reportId: r.id, action }).catch(() => {});
    });
    return el('article', { class: 'admin-card' + (open ? '' : ' done') },
      el('header', {}, person(r.targetId),
        el('span', { class: 'admin-tag', text: REASONS.find(([v]) => v === r.reason)?.[1] || r.reason })),
      r.messageId ? el('blockquote', { class: 'ticket-quote', text: r.text || `Файл: ${r.fileName || 'без названия'}` }) : null,
      r.commentId ? el('blockquote', { class: 'ticket-quote', text: `Комментарий: ${r.text}` }) : null,
      r.storyId ? el('blockquote', { class: 'ticket-quote', text: `История${r.text ? ': ' + r.text : ''}` }) : null,
      r.storyFile ? VG.net.fileSrc(r.storyFile.mime.startsWith('video/') ? el('video', { class: 'lightbox', controls: true }) : el('img', { class: 'lightbox', alt: 'Файл истории' }), r.storyFile) : null,
      r.comment ? el('p', { text: r.comment }) : null,
      el('p', { class: 'hint', text: `Пожаловался ${store.user(r.reporterId).displayName}, ${VG.when(r.createdAt)}` }),
      open
        ? el('footer', {},
          act('dismiss', 'Отклонить', 'btn-ghost'),
          r.messageId ? act('delete_message', 'Удалить сообщение', '') : r.storyId ? act('delete_message', 'Удалить историю', '') : r.commentId ? act('delete_message', 'Удалить комментарий', '') : null,
          act('ban', r.category ? 'Бан навсегда' : 'Заблокировать', 'btn-danger',
            `Заблокировать ${store.user(r.targetId).displayName}${r.category ? ' навсегда' : ''}?`))
        : el('p', { class: 'hint', text: `Решено: ${ACTIONS[r.action] || r.action}, ${r.note ? 'автоматически' : store.user(r.resolvedBy).displayName}` }),
      r.note ? el('p', { class: 'admin-note', text: r.note }) : null,
      !open && r.action === 'ban' && store.user(r.targetId).banned && (store.me.isOwner || !store.user(r.targetId).bannedForever)
        ? el('footer', {}, button('Снять бан', '', () => request('unban', { userId: r.targetId }).then(refresh).catch(() => {})))
        : null);
  }

  // Выключатель нейронки и причина, если она сейчас не работает. Сервер без неё этого поля не присылает.
  function assistantBar(state) {
    if (!state) return null;
    const box = el('input', { type: 'checkbox', checked: state.enabled, disabled: !store.me.isOwner });
    box.addEventListener('change', () => request('set_assistant', { value: box.checked }).then(refresh).catch(() => { box.checked = state.enabled; }));
    return el('div', { class: 'admin-ai' },
      el('label', { class: 'check' }, box, 'Автоматически разбирать жалобы и отвечать в поддержку'),
      state.enabled && state.error ? el('p', { class: 'form-error', text: state.error }) : null);
  }

  function peopleRow(user) {
    const self = user.id === store.me.id;
    const protectedUser = user.isOwner || self || (user.isAdmin && !store.me.isOwner);
    const role = user.isOwner ? 'владелец' : user.isAdmin ? 'администратор' : user.bannedForever ? 'заблокирован навсегда' : user.banned ? 'заблокирован' : '';
    const run = (t, params) => request(t, params).then(refresh).catch(() => {});
    return el('div', { class: 'admin-row' }, person(user.id),
      el('span', { class: 'admin-tag', text: role, hidden: !role }),
      store.me.isOwner && !user.isOwner && !user.banned
        ? button(user.isAdmin ? 'Снять права' : 'Сделать администратором', 'btn-ghost',
          () => run('set_admin', { userId: user.id, value: !user.isAdmin }))
        : null,
      protectedUser || (user.bannedForever && !store.me.isOwner) ? null
        : button(user.banned ? 'Разблокировать' : 'Заблокировать', user.banned ? '' : 'btn-danger', async () => {
          if (!user.banned && !(await VG.confirmDialog(`Заблокировать ${user.displayName}?`,
            'Вход с этого аккаунта и его адреса будет закрыт, сообщения останутся.', 'Заблокировать'))) return;
          run(user.banned ? 'unban' : 'ban', { userId: user.id });
        }),
      store.me.isOwner && !user.isOwner && !self
        ? button('Удалить', 'btn-danger', async () => {
          if (!(await VG.confirmDialog(`Удалить ${user.displayName} насовсем?`,
            'Пропадут аккаунт, его боты, сообщения и личные чаты. Вернуть это нельзя.', 'Удалить'))) return;
          run('delete_user', { userId: user.id });
        })
        : null);
  }

  function paint() {
    if (!panel) return;
    const { data, tab, body, tabs } = panel;
    for (const node of tabs.children) node.setAttribute('aria-selected', String(node.dataset.tab === tab));
    body.textContent = '';
    if (!data) return body.append(el('p', { class: 'list-empty', text: 'Загрузка…' }));
    const none = (text) => el('p', { class: 'list-empty', text });
    if (tab === 'reports' || tab === 'support') {
      const bar = assistantBar(data.assistant);
      if (bar) body.append(bar);
    }

    if (tab === 'reports') {
      body.append(...(data.reports.length ? data.reports.map(reportCard) : [none('Жалоб нет')]));
    } else if (tab === 'support') {
      const list = el('div', { class: 'admin-tickets' }, data.tickets.map((t) => el('button', {
        type: 'button',
        class: 'admin-ticket' + (t.userId === panel.ticket ? ' active' : ''),
        onclick: () => { panel.ticket = t.userId; chatView = null; paint(); },
      }, person(t.userId), el('span', { class: 'member-sub', text: t.text }),
      t.waiting ? el('span', { class: 'admin-dot', title: 'Нет ответа' }) : null)));
      const side = el('div', { class: 'admin-thread' });
      if (panel.ticket) {
        if (chatView?.userId !== panel.ticket || !chatView.asStaff) {
          chatView = conversation(panel.ticket, true, 'admin_thread', 'admin_reply', 'Переписка пуста');
        }
        side.append(el('header', {}, person(panel.ticket),
          button('Закрыть', 'btn-ghost', () => request('admin_close', { userId: panel.ticket }).catch(() => {}))),
        chatView.node);
      } else {
        side.append(none(data.tickets.length ? 'Выберите обращение' : 'Обращений нет'));
      }
      body.append(el('div', { class: 'admin-split' }, list, side));
    } else if (tab === 'people') {
      body.append(...[...store.users.values()].map(peopleRow));
    } else {
      const s = data.stats;
      body.append(el('dl', { class: 'admin-stats' }, [
        ['Аккаунтов', s.users], ['Сейчас в сети', s.online], ['Заблокировано', s.banned],
        ['Групп и каналов', s.chats], ['Сообщений', s.messages], ['Файлы занимают', VG.fileSize(s.storage)],
      ].map(([label, value]) => el('div', {}, el('dt', { text: label }), el('dd', { text: String(value) })))));
    }
  }

  async function refresh() {
    if (!isStaff()) return;
    let data;
    try {
      data = await net.request('admin_overview');
    } catch {
      return; // старый сервер или нет связи: значок просто не обновится
    }
    pending = data.reports.filter((r) => r.status === 'open').length + data.tickets.filter((t) => t.waiting).length;
    if (panel) {
      panel.data = data;
      // Узел переписки переживает перерисовку вместе с набранным ответом — возвращаем только фокус.
      const focused = document.activeElement;
      paint();
      if (focused?.tagName === 'TEXTAREA' && focused.isConnected) focused.focus();
      const list = panel.body.querySelector('.ticket-list');
      if (list) list.scrollTop = list.scrollHeight;
    }
  }

  function close() {
    if (!panel) return false;
    panel.node.remove();
    panel = null;
    chatView = null;
    return true;
  }

  function open() {
    if (panel || !isStaff()) return;
    const tabs = el('nav', { class: 'admin-tabs', role: 'tablist' }, TABS.map(([tab, text]) => el('button', {
      type: 'button', role: 'tab', text, dataset: { tab },
      onclick: () => { panel.tab = tab; chatView = null; paint(); refresh(); },
    })));
    const body = el('div', { class: 'admin-body' });
    const only = VG.screens.isAdminApp();
    const node = el('section', { class: 'admin-panel', 'aria-label': 'Администрирование' },
      el('header', { class: 'admin-head' }, el('h2', { text: 'Администрирование' }), tabs,
        only ? button('Выйти из аккаунта', 'btn-ghost', () => VG.screens.logout())
          : iconButton('close', 'Закрыть', close)));
    node.append(body);
    $('screen-app').append(node);
    panel = { node, body, tabs, tab: 'reports', data: null, ticket: null };
    paint();
    refresh();
  }

  /* ---------- события сервера ---------- */

  function onSupport({ message }) {
    if (chatView && chatView.userId === message.userId) chatView.add(message);
    if (message.userId === store.me.id && message.staff) {
      if (chatView?.userId !== store.me.id) {
        supportUnread = true;
        VG.toast('Поддержка ответила — откройте меню');
      }
      VG.app.notify('Ответ поддержки', message.text, null, 'support');
    } else if (message.userId !== store.me.id && !message.staff && isStaff()) {
      VG.app.notify('Обращение в поддержку', message.text, null, 'support');
    }
  }

  // После входа: команде сразу показываем счётчик, а админской программе — панель.
  function onReady() {
    if (VG.screens.isAdminApp()) {
      if (!isStaff()) {
        VG.toast('У этого аккаунта нет прав администратора', 'error');
        VG.screens.logout();
        return;
      }
      open();
    }
    refresh();
  }

  function reset() {
    close();
    pending = 0;
    supportUnread = false;
    chatView = null;
  }

  VG.admin = {
    support, report, open, close, onReady, onSupport, refresh, reset, isStaff,
    pending: () => pending,
    supportUnread: () => supportUnread,
  };
})(window.VG);

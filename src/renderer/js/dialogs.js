/* Окна: профиль, сервер, каналы, новый личный чат, выбор экрана. */
'use strict';

(function (VG) {
  const { $, el, icon, iconButton, avatar, modal, store, net } = VG;

  const COLORS = ['#f2b14c', '#ef7d5b', '#e56b8a', '#c58be8', '#8f9cf0', '#5cb8e0', '#4fcfb4', '#8fca6b'];
  const TUNNEL = {
    starting: ['wait', 'Доступ из интернета настраивается…'],
    online: ['ok', 'Доступ из интернета работает'],
    error: ['bad', 'Доступ из интернета не работает'],
    off: ['', 'Доступ из интернета выключен'],
  };

  let serverView = null;
  let hostStatus = null;

  const button = (text, kind, onclick) => el('button', { type: 'button', class: 'btn ' + kind, text, onclick });

  function profile() {
    let avatarFileId = store.me.avatarFileId;
    let color = store.me.color || COLORS[0];
    let uploading = false;
    const name = el('input', { type: 'text', maxlength: '32', value: store.me.displayName });
    const error = el('p', { class: 'form-error', role: 'alert' });
    const face = el('div', { class: 'profile-face' });
    const picker = el('input', { type: 'file', accept: 'image/png,image/jpeg,image/gif,image/webp', hidden: true });
    const custom = el('input', { type: 'color', value: /^#[0-9a-f]{6}$/i.test(color) ? color : COLORS[0], 'aria-label': 'Свой цвет' });
    const swatches = el('div', { class: 'swatches' });
    const removeButton = button('Убрать фото', 'btn-ghost', () => { avatarFileId = null; paint(); });
    const saveButton = button('Сохранить', 'btn-primary', submit);

    function paint() {
      face.textContent = '';
      face.append(avatar({ ...store.me, color, avatarFileId, displayName: name.value || store.me.username }, { size: 88 }));
      removeButton.hidden = !avatarFileId;
      for (const node of swatches.children) node.classList.toggle('picked', node.dataset.color === color.toLowerCase());
    }

    swatches.append(...COLORS.map((c) => {
      const node = el('button', { type: 'button', class: 'swatch', title: c, 'aria-label': 'Цвет ' + c, dataset: { color: c }, onclick: () => { color = c; custom.value = c; paint(); } });
      node.style.background = c;
      return node;
    }), custom);
    custom.addEventListener('input', () => { color = custom.value; paint(); });

    picker.addEventListener('change', async () => {
      const file = picker.files[0];
      picker.value = '';
      if (!file) return;
      error.textContent = '';
      if (file.size > 8 * 1024 * 1024) {
        error.textContent = 'Выберите картинку меньше 8 МБ';
        return;
      }
      uploading = true;
      saveButton.disabled = true;
      saveButton.textContent = 'Загружаю фото…';
      try {
        avatarFileId = (await net.upload(file).promise).id;
      } catch (e) {
        error.textContent = e.message;
      }
      uploading = false;
      saveButton.disabled = false;
      saveButton.textContent = 'Сохранить';
      paint();
    });

    async function submit() {
      if (uploading) return;
      const displayName = name.value.trim();
      if (!displayName) {
        error.textContent = 'Имя не может быть пустым';
        return;
      }
      const change = {};
      if (displayName !== store.me.displayName) change.displayName = displayName;
      if (color !== store.me.color) change.color = color;
      if (avatarFileId !== store.me.avatarFileId) change.avatarFileId = avatarFileId;
      if (!Object.keys(change).length) {
        dialog.close();
        return;
      }
      saveButton.disabled = true;
      try {
        const { user } = await net.request('set_profile', change);
        VG.app.upsertUser(user);
        dialog.close();
        VG.toast('Профиль сохранён');
      } catch (e) {
        error.textContent = e.message;
        saveButton.disabled = false;
      }
    }

    name.addEventListener('keydown', (e) => { if (e.key === 'Enter') submit(); });
    const dialog = modal({
      title: 'Ваш профиль',
      body: [
        el('div', { class: 'profile-top' }, face,
          el('div', { class: 'column' }, button('Загрузить фото', '', () => picker.click()), removeButton, picker)),
        el('label', { class: 'field' }, 'Отображаемое имя', name),
        el('div', { class: 'field' }, 'Цвет имени', swatches),
        el('p', { class: 'hint', text: `Для входа используется имя «${store.me.username}».` }),
        error,
      ],
      actions: [
        button('Выйти из аккаунта', 'btn-danger push-left', () => { dialog.close(); VG.screens.logout(); }),
        saveButton,
      ],
    });
    paint();
  }

  function copyRow(value, label) {
    const copy = button('Копировать', 'small-btn', async () => {
      if (await VG.copy(value)) {
        copy.textContent = 'Скопировано';
        setTimeout(() => { copy.textContent = 'Копировать'; }, 1500);
      }
    });
    copy.setAttribute('aria-label', 'Копировать: ' + label);
    return el('div', { class: 'copy-row' }, el('code', { text: value }), copy);
  }

  function paintServer() {
    if (!serverView) return;
    const status = hostStatus || net.endpoint?.hostStatus;
    serverView.textContent = '';
    if (!status) {
      serverView.append(el('p', { class: 'hint', text: 'Узнаю состояние сервера…' }));
      return;
    }
    const [kind, label] = TUNNEL[status.tunnel] || TUNNEL.off;
    serverView.append(
      el('div', { class: 'status ' + kind, text: label }),
      status.message ? el('p', { class: 'hint', text: status.message }) : '',
      el('p', {
        class: 'hint',
        text: status.published && status.addresses?.length
          ? 'Сервер открыт: программа друзей сама найдёт его.'
          : 'Из интернета сервер пока недоступен.',
      }),
      el('h3', { text: 'Адреса' }),
      ...(status.addresses?.length
        ? status.addresses.map((a) => el('div', { class: 'address' },
          el('span', { class: 'address-via', text: { lan: 'Локальная сеть', tailscale: 'Tailscale', internet: 'Интернет', custom: 'Свой адрес' }[a.via] || a.via }),
          copyRow(a.url, a.url)))
        : [el('p', { class: 'hint', text: 'Адресов пока нет.' })]),
    );
  }

  async function serverPanel() {
    serverView = el('div', { class: 'server-status' });
    const dialog = modal({
      title: 'Сервер',
      body: [
        el('p', { class: 'hint', text: 'Раздавайте программу Vibegram-Setup.exe: ваш сервер в ней уже прописан. Зайти сможет любой, у кого она есть.' }),
        serverView,
      ],
      actions: [button('Выключить сервер и закрыть', 'btn-danger push-left', async () => {
        if (!(await VG.confirmDialog('Остановить сервер?', 'Все участники отключатся, пока вы не запустите сервер снова.', 'Остановить'))) return;
        dialog.close();
        VG.screens.stopServer();
      })],
      onClose: () => { serverView = null; },
    });
    paintServer();
    try {
      hostStatus = await window.vibegram.getHostStatus();
      paintServer();
    } catch (error) {
      VG.toast(error.message, 'error');
    }
  }

  function onHostStatus(status) {
    hostStatus = status;
    paintServer();
    VG.sidebar.onHostStatus(status);
  }

  function createChannel(initialKind) {
    const name = el('input', { type: 'text', maxlength: '48', placeholder: 'Например, игры' });
    const error = el('p', { class: 'form-error', role: 'alert' });
    const radio = (value, title) => el('label', { class: 'check' },
      el('input', { type: 'radio', name: 'kind', value, checked: value === initialKind }), title);
    const kinds = el('div', { class: 'radio-row' }, radio('text', 'Текстовый'), radio('voice', 'Голосовой'));
    const ok = button('Создать канал', 'btn-primary', submit);

    async function submit() {
      const value = name.value.trim();
      if (!value) {
        error.textContent = 'Введите название канала';
        name.focus();
        return;
      }
      ok.disabled = true;
      try {
        const kind = kinds.querySelector('input:checked').value;
        const { channel } = await net.request('create_channel', { name: value, kind });
        VG.app.upsertChannel(channel);
        dialog.close();
        if (kind === 'text') VG.chat.open(channel.id);
      } catch (e) {
        error.textContent = e.message;
        ok.disabled = false;
      }
    }

    name.addEventListener('keydown', (e) => { if (e.key === 'Enter') submit(); });
    const dialog = modal({
      title: 'Новый канал',
      body: [el('label', { class: 'field' }, 'Название', name), kinds, error],
      actions: [button('Отмена', 'btn-ghost', () => dialog.close()), ok],
    });
    name.focus();
  }

  async function deleteChannel(channel) {
    const what = channel.kind === 'text' ? 'Канал и вся переписка в нём исчезнут у всех.' : 'Голосовой канал исчезнет у всех.';
    if (!(await VG.confirmDialog(`Удалить «${channel.name}»?`, what, 'Удалить канал'))) return;
    net.request('delete_channel', { channelId: channel.id }).catch((e) => VG.toast(e.message, 'error'));
  }

  function newDm() {
    const others = [...store.users.values()]
      .filter((u) => u.id !== store.me.id && !u.banned)
      .sort((a, b) => Number(b.online) - Number(a.online) || a.displayName.localeCompare(b.displayName, 'ru'));
    const dialog = modal({
      title: 'Кому написать?',
      body: others.length
        ? el('div', { class: 'picker-list' }, others.map((u) => el('button', {
          type: 'button',
          class: 'member',
          onclick: () => { dialog.close(); VG.sidebar.openDm(u.id); },
        }, avatar(u, { size: 32, presence: true }), el('span', { class: 'nav-name', text: u.displayName }))))
        : el('p', { class: 'hint', text: 'Кроме вас здесь пока никого.' }),
    });
  }

  // -> Promise<{id, audio} | null>
  function pickScreen() {
    return new Promise((resolve) => {
      let choice = null;
      const grid = el('div', { class: 'sources' }, el('p', { class: 'hint', text: 'Ищу экраны и окна…' }));
      const audio = el('input', { type: 'checkbox' });
      const dialog = modal({
        title: 'Что показать?',
        wide: true,
        body: [grid, el('label', { class: 'check' }, audio, 'Передавать звук компьютера')],
        onClose: () => resolve(choice),
      });
      window.vibegram.getScreenSources().then((sources) => {
        grid.textContent = '';
        if (!sources.length) grid.append(el('p', { class: 'hint', text: 'Показывать нечего: ни экранов, ни окон не найдено.' }));
        grid.append(...sources.map((s) => el('button', {
          type: 'button',
          class: 'source',
          onclick: () => { choice = { id: s.id, audio: audio.checked }; dialog.close(); },
        }, el('img', { src: s.thumbnail, alt: '' }), el('span', { text: s.name }))));
      }).catch((error) => {
        grid.textContent = '';
        grid.append(el('p', { class: 'form-error', text: error.message }));
      });
    });
  }

  VG.dialogs = { profile, serverPanel, onHostStatus, createChannel, deleteChannel, newDm, pickScreen };
})(window.VG);

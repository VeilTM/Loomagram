/* Окна: профиль, сервер, группы и каналы, новый личный чат, выбор экрана. */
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

  // Заблокированные с кнопкой разблокировки; пока их нет, раздела не видно.
  function blockedList() {
    if (!store.blocked.size) return null;
    const rows = [...store.blocked].map((id) => {
      const user = store.user(id);
      const row = el('div', { class: 'blocked-row' }, avatar(user, { size: 28 }),
        el('span', { class: 'nav-name', text: user.displayName }),
        button('Разблокировать', 'small-btn', () => { row.remove(); setBlock(id, false); }));
      return row;
    });
    return el('div', { class: 'field' }, 'Заблокированные', ...rows);
  }

  function profile() {
    let avatarFileId = store.me.avatarFileId;
    let color = store.me.color || COLORS[0];
    let uploading = false;
    const name = el('input', { type: 'text', maxlength: '32', value: store.me.displayName });
    const handle = el('input', { type: 'text', maxlength: '24', spellcheck: 'false', value: store.me.username });
    const status = el('input', { type: 'text', maxlength: '70', value: store.me.status || '', placeholder: 'Что у вас нового' });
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
      const username = handle.value.trim().replace(/^@/, '');
      if (username !== store.me.username) change.username = username;
      if (status.value.trim() !== (store.me.status || '')) change.status = status.value.trim();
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
        if (change.username && user.username !== change.username) throw new Error('Сервер ещё не обновлён: юзернейм не изменился');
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
        el('label', { class: 'field' }, 'Юзернейм', el('span', { class: 'handle' }, el('b', { text: '@' }), handle)),
        el('label', { class: 'field' }, 'Статус', status),
        el('div', { class: 'field' }, 'Цвет имени', swatches),
        blockedList(),
        el('p', { class: 'hint', text: store.me.email ? `Для входа используется почта ${store.me.email}.`
          : 'Почта ещё не привязана: при следующем входе укажите её, а затем прежние имя и пароль.' }),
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
      serverView.append(el('p', { class: 'hint', text: 'Проверяю сервер…' }));
      return;
    }
    const [kind, label] = TUNNEL[status.tunnel] || TUNNEL.off;
    serverView.append(
      el('div', { class: 'status ' + kind, text: label }),
      status.portWarning ? el('p', { class: 'form-error', text: status.portWarning }) : '',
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

  // Обновления сервера лежат в приватном репозитории, поэтому нужен ключ GitHub только на чтение.
  function updatesBlock() {
    const box = el('div', { class: 'update-settings' });
    const error = el('p', { class: 'form-error', role: 'alert' });
    const attempt = async (work) => {
      error.textContent = '';
      try {
        await work();
        await paint();
      } catch (e) {
        error.textContent = e.message;
      }
    };

    async function paint() {
      const state = await window.vibegram.getUpdateState();
      box.textContent = '';
      box.append(el('h3', { text: `Обновления (сейчас версия ${state.current})` }));
      if (!state.installed) {
        box.append(el('p', { class: 'hint', text: `Обновляется сама только установленная программа: ${window.vibegram.platform === 'linux' ? 'запустите сервер из файла .AppImage' : 'поставьте сервер через Loomagram-Server-Setup.exe'}.` }));
        return;
      }
      if (!state.saved) {
        const input = el('input', { type: 'password', maxlength: '255', autocomplete: 'off', spellcheck: 'false', placeholder: 'github_pat_…' });
        box.append(
          el('p', { class: 'hint', text: 'GitHub → Settings → Developer settings → Fine-grained tokens: доступ только к репозиторию loomagram-server, право Contents: Read.' }),
          el('label', { class: 'field' }, 'Ключ GitHub', input),
          button('Сохранить ключ', 'btn-primary', () => attempt(() => window.vibegram.saveUpdateKey(input.value))),
        );
      } else {
        box.append(
          el('p', { class: 'hint', text: state.ready ? `Версия ${state.ready} скачана и встанет сама, когда никто не звонит.` : 'Сервер сам проверяет и ставит новые версии.' }),
          state.error ? el('p', { class: 'form-error', text: state.error }) : '',
          el('div', { class: 'row' },
            button('Проверить сейчас', '', () => attempt(() => window.vibegram.checkUpdates())),
            button('Убрать ключ', 'btn-ghost', () => attempt(() => window.vibegram.removeUpdateKey()))),
        );
      }
      box.append(error);
    }

    paint().catch(() => {});
    return box;
  }

  // Постоянный адрес (например, свой домен за Cloudflare Tunnel). Применяется при следующем запуске сервера.
  function addressBlock() {
    const box = el('div', { class: 'address-settings' });
    const error = el('p', { class: 'form-error', role: 'alert' });
    const input = el('input', { type: 'url', maxlength: '200', autocomplete: 'off', spellcheck: 'false', placeholder: 'https://api.example.com' });
    const tunnelOff = el('input', { type: 'checkbox' });
    const port = el('input', { type: 'number', min: '1', max: '65535', placeholder: '47600', inputmode: 'numeric' });
    const note = el('p', { class: 'hint' });
    window.vibegram.getServerAddress().then((saved) => {
      input.value = saved.publicUrl || '';
      tunnelOff.checked = saved.tunnelOff;
      port.value = saved.port || '';
    }).catch((e) => { error.textContent = e.message; });
    box.append(
      el('h3', { text: 'Постоянный адрес' }),
      el('p', { class: 'hint', text: 'Если у сервера уже есть свой адрес (например, через Cloudflare Tunnel), впишите его. Приложения подключатся по нему.' }),
      el('label', { class: 'field' }, 'Адрес', input),
      el('label', { class: 'check' }, tunnelOff, 'Не запускать временный туннель Cloudflare (trycloudflare.com)'),
      el('label', { class: 'field' }, 'Порт (пусто — 47600; туннель должен вести на этот порт)', port),
      note,
      error,
      button('Сохранить', 'btn-primary', async () => {
        error.textContent = '';
        try {
          await window.vibegram.saveServerAddress({ publicUrl: input.value.trim(), tunnelOff: tunnelOff.checked, port: port.value.trim() });
          note.textContent = 'Сохранено. Перезапустите сервер, чтобы адрес применился.';
        } catch (e) {
          error.textContent = e.message;
        }
      }));
    return box;
  }

  async function serverPanel() {
    serverView = el('div', { class: 'server-status' });
    const dialog = modal({
      title: 'Сервер',
      body: [
        el('p', { class: 'hint', text: 'Отправьте людям эту сборку Loomagram для Windows, Linux или Android. Адрес вашего сервера в ней уже есть. Зайти сможет любой, у кого есть сборка.' }),
        serverView,
        addressBlock(),
        updatesBlock(),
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

  // Только у хоста: ящик, с которого уходят письма с кодом. onSaved — продолжить прерванный вход.
  function mailSetup(onSaved) {
    const user = el('input', { type: 'email', maxlength: '254', spellcheck: 'false', placeholder: 'name@gmail.com' });
    const pass = el('input', { type: 'password', maxlength: '64', autocomplete: 'off', placeholder: 'xxxx xxxx xxxx xxxx' });
    const link = el('input', { type: 'text', maxlength: '300', spellcheck: 'false', placeholder: 'https://script.google.com/macros/s/…/exec' });
    const error = el('p', { class: 'form-error', role: 'alert' });
    const saveButton = button('Проверить и сохранить', 'btn-primary', submit);
    let code = '';
    const copy = button('Скопировать код скрипта', '', () => navigator.clipboard.writeText(code).then(() => VG.toast('Код скопирован')));

    async function submit() {
      error.textContent = '';
      saveButton.disabled = true;
      saveButton.textContent = 'Проверяю…';
      try {
        await window.vibegram.saveMail({ user: user.value, pass: pass.value, script: link.value });
        dialog.close();
        VG.toast('Почта настроена');
        onSaved?.();
      } catch (e) {
        error.textContent = e.message;
        saveButton.disabled = false;
        saveButton.textContent = 'Проверить и сохранить';
      }
    }

    for (const input of [pass, link]) input.addEventListener('keydown', (e) => { if (e.key === 'Enter') submit(); });
    const dialog = modal({
      title: 'Почта для кодов',
      body: [
        el('p', { class: 'hint', text: 'С этого ящика Gmail сервер будет отправлять коды для входа. Нужен пароль приложения, обычный пароль не подойдёт.' }),
        el('p', { class: 'hint' }, 'Включите двухэтапную проверку и создайте пароль на ',
          el('a', { href: 'https://myaccount.google.com/apppasswords', target: '_blank', rel: 'noopener noreferrer', text: 'странице паролей приложений Google' }), '.'),
        el('label', { class: 'field' }, 'Адрес Gmail', user),
        el('label', { class: 'field' }, 'Пароль приложения', pass),
        el('h3', { text: 'Если провайдер не пропускает почту' }),
        el('p', { class: 'hint', text: 'Тогда поля выше не нужны: письма отправит скрипт в вашем аккаунте Google.' }),
        el('ol', { class: 'hint steps' },
          el('li', {}, 'Откройте ', el('a', { href: 'https://script.google.com/home/projects/create', target: '_blank', rel: 'noopener noreferrer', text: 'новый проект Apps Script' }), '.'),
          el('li', { text: 'Замените весь код скопированным и сохраните.' }),
          el('li', { text: '«Начать развёртывание» → «Новое развёртывание» → тип «Веб-приложение».' }),
          el('li', { text: 'Запуск от имени: «Я». Доступ: «Все». Разрешите отправку писем.' }),
          el('li', { text: 'Скопируйте ссылку веб-приложения и вставьте сюда.' })),
        copy,
        el('label', { class: 'field' }, 'Ссылка скрипта Google', link),
        error,
      ],
      actions: [saveButton],
    });
    window.vibegram.getMail().then((mail) => {
      user.value = user.value || mail.user;
      code = mail.code;
      if (mail.viaScript) link.placeholder = 'Ссылка сохранена. Вставьте новую, чтобы заменить';
      else if (mail.configured) pass.placeholder = 'Пароль сохранён. Введите новый, чтобы заменить';
    }).catch(() => {});
  }

  /* ---------- боты ---------- */

  // Ключ показывается один раз: в нём приглашение (чтобы бот нашёл сервер) и токен самого бота.
  function botKey(bot, token) {
    modal({
      title: `Ключ бота @${bot.username}`,
      body: [
        el('p', { class: 'hint', text: 'Сохраните ключ сейчас, потом его не показать. Никому его не отправляйте: с ним можно писать от имени бота.' }),
        copyRow(`${net.endpoint.invite}#${token}`, 'Ключ'),
        el('p', { class: 'hint' }, 'Как написать бота: ',
          el('a', { href: 'https://github.com/VeilTM/Loomagram/tree/main/bot', target: '_blank', rel: 'noopener noreferrer', text: 'инструкция и пример' }), '.'),
      ],
    });
  }

  function bots() {
    const name = el('input', { type: 'text', maxlength: '32', placeholder: 'Например, Погода' });
    const handle = el('input', { type: 'text', maxlength: '24', spellcheck: 'false', placeholder: 'weather_bot' });
    const error = el('p', { class: 'form-error', role: 'alert' });
    const list = el('div', { class: 'picker-list' });
    const fail = (e) => { error.textContent = e.message; };

    async function load() {
      const mine = (await net.request('my_bots')).bots;
      list.textContent = '';
      for (const bot of mine) {
        list.append(el('div', { class: 'admin-row' },
          el('span', { class: 'member-text' }, el('span', { class: 'nav-name', text: bot.displayName }), el('span', { class: 'hint', text: '@' + bot.username })),
          button('Новый ключ', 'btn-ghost', async () => {
            if (!(await VG.confirmDialog(`Выдать новый ключ для @${bot.username}?`, 'Старый перестанет работать.', 'Выдать'))) return;
            net.request('bot_token', { botId: bot.id }).then(({ token }) => botKey(bot, token)).catch(fail);
          }),
          button('Удалить', 'btn-danger', async () => {
            if (!(await VG.confirmDialog(`Удалить @${bot.username}?`, 'Бот выйдет из всех чатов. Вернуть его нельзя.', 'Удалить'))) return;
            net.request('delete_bot', { botId: bot.id }).then(load).catch(fail);
          })));
      }
    }

    const create = button('Создать бота', 'btn-primary', async () => {
      error.textContent = '';
      try {
        const { bot, token } = await net.request('create_bot', { name: name.value, username: handle.value.trim().replace(/^@/, '') });
        VG.app.upsertUser(bot);
        name.value = handle.value = '';
        await load();
        botKey(bot, token);
      } catch (e) {
        fail(e);
      }
    });

    modal({
      title: 'Мои боты',
      body: [
        el('p', { class: 'hint', text: 'Бот отвечает в чатах. Напишите ему лично или добавьте в группу через меню «⋮».' }),
        list,
        el('label', { class: 'field' }, 'Имя', name),
        el('label', { class: 'field' }, 'Юзернейм (оканчивается на bot)', handle),
        error,
      ],
      actions: [create],
    });
    load().catch(fail);
  }

  /* Магазин: подарки с номерами и платная галочка. Оплата идёт на странице платёжного сервиса. */
  async function shop(toUserId) {
    const body = el('div', { class: 'shop' });
    const dialog = modal({ title: toUserId ? 'Подарок другу' : 'Подарки и галочка', body: [body] });
    let tab = 0;
    let data = null;
    let status = '';
    let payLink = null;

    async function pay(kind, item, method) {
      status = 'Готовим оплату…';
      payLink = null;
      paint();
      try {
        const { orderId } = await net.request('buy', { kind, item, method, toUserId: toUserId || undefined });
        for (let i = 0; i < 40; i++) {
          await new Promise((r) => setTimeout(r, 1200));
          const order = await net.request('order', { orderId });
          if (order.url) {
            status = 'Оплатите по ссылке — подарок или галочка появятся сами.';
            payLink = order.url;
            return paint();
          }
          if (order.status === 'failed' || order.status === 'expired') break;
        }
        status = 'Не удалось создать оплату, попробуйте ещё раз';
      } catch (e) {
        status = e.message;
      }
      paint();
    }

    function buttons(kind, item) {
      const row = el('div', { class: 'row' });
      if (data.card) row.append(button('Картой', '', () => pay(kind, item, 'card')));
      if (data.crypto) row.append(button('Криптой', '', () => pay(kind, item, 'crypto')));
      return row;
    }

    function paint() {
      body.textContent = '';
      if (!data) return;
      body.append(el('div', { class: 'row' },
        ...['Подарки', 'Галочка', 'Мои подарки'].map((label, i) => button(label, i === tab ? 'btn-primary' : '', () => { tab = i; paint(); }))));
      if (!data.card && !data.crypto && tab < 2) body.append(el('p', { class: 'hint', text: 'На этом сервере оплата пока не подключена.' }));
      if (status) body.append(el('p', { class: 'hint', text: status }));
      if (payLink) body.append(el('a', { class: 'btn btn-primary', href: payLink, target: '_blank', rel: 'noopener', text: 'Перейти к оплате' }));
      if (tab === 0) {
        for (const g of data.gifts) {
          body.append(el('div', { class: 'shop-item' },
            el('strong', { text: g.name }),
            el('span', { class: 'hint', text: `${g.rub} ₽ · осталось ${g.left} из ${g.supply}` }),
            g.left > 0 ? buttons('gift', g.id) : null));
        }
      } else if (tab === 1) {
        body.append(el('p', { text: `Галочка рядом с именем, ${data.badge.rub} ₽ на ${data.badge.days} дней. Она отличается от официальной отметки сервера.` }));
        if (data.badge.until > Date.now()) body.append(el('p', { class: 'hint', text: `Действует до ${new Date(data.badge.until).toLocaleDateString('ru')}` }));
        body.append(buttons('badge', ''));
      } else {
        if (!data.mine.length) body.append(el('p', { class: 'hint', text: 'Подарков пока нет' }));
        for (const g of data.mine) body.append(el('p', { text: `${g.name} №${g.serial} из ${g.supply}` }));
      }
    }

    try {
      data = await net.request('shop');
      paint();
    } catch (e) {
      dialog.close();
      VG.toast(e.message, 'error');
    }
  }

  function addBot(channel) {
    const input = el('input', { type: 'text', maxlength: '25', spellcheck: 'false', placeholder: '@weather_bot' });
    const error = el('p', { class: 'form-error', role: 'alert' });
    const submit = async () => {
      const wanted = input.value.trim().replace(/^@/, '').toLowerCase();
      const bot = [...store.users.values()].find((u) => u.isBot && !u.banned && u.username.toLowerCase() === wanted);
      if (!bot) {
        error.textContent = 'Бот с таким юзернеймом не найден';
        return;
      }
      try {
        await net.request('add_bot', { channelId: channel.id, userId: bot.id });
        dialog.close();
        VG.toast('Бот добавлен');
      } catch (e) {
        error.textContent = e.message;
      }
    };
    input.addEventListener('keydown', (e) => { if (e.key === 'Enter') submit(); });
    const dialog = modal({
      title: 'Добавить бота',
      body: [el('label', { class: 'field' }, 'Юзернейм бота', input), error],
      actions: [button('Добавить', 'btn-primary', submit)],
    });
    input.focus();
  }

  // Собеседника ищут по юзернейму: списка всех людей нет.
  function newDm() {
    const input = el('input', { type: 'search', maxlength: '25', spellcheck: 'false', placeholder: '@юзернейм', 'aria-label': 'Юзернейм собеседника' });
    const note = el('p', { class: 'hint' });
    const list = el('div', { class: 'picker-list' });
    const open = (user) => { dialog.close(); VG.sidebar.openDm(user.id); };

    function paint() {
      const found = VG.sidebar.findPeople(input.value);
      list.textContent = '';
      list.append(...found.map((u) => el('button', { type: 'button', class: 'member', onclick: () => open(u) },
        avatar(u, { size: 36, presence: true }),
        el('span', { class: 'member-text' },
          el('span', { class: 'nav-name', text: u.displayName }),
          el('span', { class: 'member-sub', text: `@${u.username}` })))));
      note.hidden = found.length > 0;
      note.textContent = input.value.trim().replace(/^@/, '').length < 3
        ? 'Введите юзернейм — хотя бы первые три символа.' : 'Такого юзернейма нет.';
    }

    input.addEventListener('input', paint);
    input.addEventListener('keydown', (e) => {
      const [first] = VG.sidebar.findPeople(input.value);
      if (e.key === 'Enter' && first) open(first);
    });
    const dialog = modal({ title: 'Кому написать?', body: [input, note, list] });
    paint();
    input.focus();
  }

  // Копия переписки, аккаунтов и файлов в выбранную папку; потом сервер обновляет её сам раз в сутки.
  async function backup() {
    try {
      const result = await window.vibegram.backup();
      if (result) VG.toast(`Копия сохранена: ${result.dir}`);
    } catch (error) {
      VG.toast(error.message, 'error');
    }
  }

  // Куда переслать: только чаты, в которые можно писать.
  function forward(message) {
    const list = el('div', { class: 'picker-list' }, [...store.channels.values()].filter((c) => store.canPost(c)).map((c) => el('button', {
      type: 'button',
      class: 'member',
      onclick: async () => {
        dialog.close();
        try {
          const reply = await net.request('forward', { messageId: message.id, channelId: c.id });
          VG.app.receiveMessage(reply.message);
          VG.chat.open(c.id);
        } catch (error) {
          VG.toast(error.message, 'error');
        }
      },
    }, VG.chatFace(c, 36), el('span', { class: 'member-text' }, el('span', { class: 'nav-name', text: store.title(c) })))));
    const dialog = modal({ title: 'Переслать', body: list });
  }

  function folder(channel, save) {
    const input = el('input', { type: 'text', maxlength: '20', value: channel.folder || '', placeholder: 'Например, «Работа»' });
    const done = (value) => { dialog.close(); save(value); };
    input.addEventListener('keydown', (e) => { if (e.key === 'Enter') done(input.value.trim()); });
    const dialog = modal({
      title: 'Папка для чата',
      body: [
        el('label', { class: 'field' }, 'Название папки', input),
        el('div', { class: 'choice-row' }, store.folders().map((name) => button(name, 'choice', () => done(name)))),
      ],
      actions: [
        channel.folder ? button('Убрать из папки', 'btn-ghost', () => done('')) : null,
        button('Сохранить', 'btn-primary', () => done(input.value.trim())),
      ].filter(Boolean),
    });
  }

  /* ---------- группы и каналы ---------- */

  const CHAT = {
    group: {
      title: 'Новая группа', placeholder: 'Например, наша компания', button: 'Создать группу', icon: 'users',
      hint: 'Писать и заходить в голосовой чат могут все участники.',
    },
    channel: {
      title: 'Новый канал', placeholder: 'Например, новости', button: 'Создать канал', icon: 'megaphone',
      hint: 'Писать будете только вы, остальные читают и ставят реакции.',
    },
  };

  // Ответ на создание или вступление: сам чат и кто сейчас в его голосовом.
  function enterChat({ channel, voice = [] }) {
    VG.app.upsertChannel(channel);
    const room = voice.find((r) => r.channelId === channel.id);
    if (room) store.voice.set(channel.id, room.participants);
    VG.chat.open(channel.id);
  }

  function createChat(type) {
    const text = CHAT[type];
    const name = el('input', { type: 'text', maxlength: '48', placeholder: text.placeholder });
    const error = el('p', { class: 'form-error', role: 'alert' });
    const ok = button(text.button, 'btn-primary', submit);
    const closed = el('input', { type: 'checkbox' });

    async function submit() {
      const value = name.value.trim();
      if (!value) {
        error.textContent = 'Введите название';
        name.focus();
        return;
      }
      ok.disabled = true;
      try {
        const result = await net.request('create_chat', { type, name: value, private: closed.checked });
        dialog.close();
        enterChat(result);
      } catch (e) {
        error.textContent = e.message;
        ok.disabled = false;
      }
    }

    name.addEventListener('keydown', (e) => { if (e.key === 'Enter') submit(); });
    const dialog = modal({
      title: text.title,
      body: [
        el('p', { class: 'hint', text: text.hint }), el('label', { class: 'field' }, 'Название', name),
        el('label', { class: 'check-row' }, closed, el('span', { text: 'Закрытая: вступить можно только по приглашению' })),
        error,
      ],
      actions: [button('Отмена', 'btn-ghost', () => dialog.close()), ok],
    });
    name.focus();
  }

  async function findChats() {
    const list = el('div', { class: 'picker-list' }, el('p', { class: 'hint', text: 'Ищу…' }));
    const code = el('input', { type: 'text', maxlength: '40', spellcheck: 'false', placeholder: 'Код приглашения vg+…', 'aria-label': 'Код приглашения' });
    const useCode = () => {
      const found = /[0-9a-f]{16}/.exec(code.value.trim().toLowerCase());
      if (found) VG.extras.join(found[0]);
      else VG.toast('Это не код приглашения', 'error');
    };
    code.addEventListener('keydown', (e) => { if (e.key === 'Enter') useCode(); });
    const dialog = modal({ title: 'Группы и каналы', body: [el('div', { class: 'copy-row' }, code, button('Вступить по коду', 'small-btn', useCode)), list] });

    const row = (chat) => el('div', { class: 'find-row' },
      VG.chatFace(chat, 40),
      el('span', { class: 'member-text' },
        el('span', { class: 'nav-name kinded' }, VG.kindIcon(chat.kind, 14), chat.name),
        el('span', { class: 'member-sub', text: `${chat.kind === 'channel' ? 'канал, подписчиков' : 'группа, участников'}: ${chat.count}` })),
      button(chat.joined ? 'Открыть' : chat.kind === 'channel' ? 'Подписаться' : 'Вступить',
        chat.joined ? 'small-btn' : 'btn-primary small-btn', async (e) => {
          if (chat.joined) {
            dialog.close();
            VG.chat.open(chat.id);
            return;
          }
          e.currentTarget.disabled = true;
          try {
            const result = await net.request('join_chat', { channelId: chat.id });
            dialog.close();
            enterChat(result);
          } catch (error) {
            VG.toast(error.message, 'error');
            dialog.close();
          }
        }));

    try {
      const { chats } = await net.request('find_chats');
      list.textContent = '';
      if (!chats.length) list.append(el('p', { class: 'hint', text: 'Пока пусто. Создайте группу или канал.' }));
      list.append(...chats.map(row));
    } catch (error) {
      list.textContent = '';
      list.append(el('p', { class: 'form-error', text: error.message }));
    }
  }

  async function leaveChat(channel) {
    const room = channel.kind === 'channel';
    const ok = await VG.confirmDialog(room ? `Отписаться от «${channel.name}»?` : `Выйти из «${channel.name}»?`,
      'Чат пропадёт из списка. Вернуться можно через поиск групп и каналов.', room ? 'Отписаться' : 'Выйти');
    if (ok) net.request('leave_chat', { channelId: channel.id }).catch((e) => VG.toast(e.message, 'error'));
  }

  async function setBlock(userId, value) {
    const name = store.user(userId).displayName;
    if (value && !(await VG.confirmDialog(`Заблокировать ${name}?`,
      'Этот человек не сможет писать вам в личку и звонить. В общих группах всё останется как есть.', 'Заблокировать'))) return;
    try {
      await net.request('set_block', { userId, value });
      VG.toast(value ? `${name}: сообщения и звонки закрыты` : `${name} снова может вам писать`);
    } catch (e) {
      VG.toast(e.message, 'error');
    }
  }

  async function clearDm(channel) {
    const ok = await VG.confirmDialog(`Удалить чат с ${store.title(channel)}?`,
      'Переписка пропадёт только у вас, у собеседника она останется. Вернуть её нельзя.', 'Удалить чат');
    if (ok) net.request('clear_dm', { channelId: channel.id }).catch((e) => VG.toast(e.message, 'error'));
  }

  // Выйти, заблокировать, удалить: одни и те же пункты в шапке, по правой кнопке и в «Информации».
  function exits(channel) {
    if (channel.kind === 'dm') {
      if (store.isSaved(channel) || !store.canBlock) return [];
      const peer = store.dmPeer(channel).id;
      const blocked = store.blocked.has(peer);
      return [
        ['block', blocked ? 'Разблокировать' : 'Заблокировать', () => setBlock(peer, !blocked), !blocked],
        ['trash', 'Удалить чат', () => clearDm(channel), true],
      ];
    }
    const room = channel.kind === 'channel';
    return [
      channel.createdBy !== store.me.id && ['exit', room ? 'Отписаться' : 'Выйти из группы', () => leaveChat(channel), true],
      store.owns(channel) && ['trash', room ? 'Удалить канал' : 'Удалить группу', () => deleteChannel(channel), true],
    ].filter(Boolean);
  }

  async function deleteChannel(channel) {
    const room = channel.kind === 'channel';
    const ok = await VG.confirmDialog(`Удалить «${channel.name}»?`,
      `${room ? 'Канал' : 'Группа'} и вся переписка исчезнут у всех.`, room ? 'Удалить канал' : 'Удалить группу');
    if (ok) net.request('delete_channel', { channelId: channel.id }).catch((e) => VG.toast(e.message, 'error'));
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
        body: [grid, window.vibegram.platform === 'win32'
          ? el('label', { class: 'check' }, audio, 'Передавать звук компьютера') : null],
        onClose: () => resolve(choice),
      });
      window.vibegram.getScreenSources().then((sources) => {
        grid.textContent = '';
        if (!sources.length) grid.append(el('p', { class: 'hint', text: 'Экранов и окон для показа не найдено.' }));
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

  VG.dialogs = { shop, backup, forward, folder,
    bots, addBot, profile, mailSetup, serverPanel, onHostStatus, createChat, findChats, exits, setBlock, newDm, pickScreen,
  };
})(window.VG);

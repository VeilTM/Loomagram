/* Лента, видео, комментарии и страница человека. Страница — канал с pageOf, посты в ней обычные сообщения. */
'use strict';

(function (VG) {
  const { $, el, icon, iconButton, avatar, reconcile, store, net } = VG;
  const HEART = '❤️';
  const MAX_FILE = 50 * 1024 * 1024;
  const TABS = [['following', 'Подписки'], ['popular', 'Популярное'], ['videos', 'Видео']];

  let view = null; // {tab, userId, posts, next, loading, loaded, error, info, gifts}
  let panel = null; // открытое окно комментариев
  let quiet = false; // чат открывается сам, а не по выбору человека: ленту не закрываем
  let sound = false;
  let watcher = null;

  const visible = () => view !== null;
  const fail = (error) => VG.toast(error.message, 'error');
  const button = (text, kind, onclick) => el('button', { type: 'button', class: `btn ${kind}`, text, onclick });

  function quietly(run) {
    quiet = true;
    try { run(); } finally { quiet = false; }
  }

  /* ---------- открытие и загрузка ---------- */

  function open(tab, userId) {
    view = { tab: tab || 'following', userId, posts: [], next: null, loading: false, loaded: false, error: '', info: null, gifts: null };
    VG.closePopover();
    VG.sidebar.closeDrawer();
    document.body.classList.remove('list-view');
    const box = $('social');
    box.hidden = false;
    watcher?.disconnect();
    const body = el('div', { class: view.tab === 'videos' ? 'clips' : 'social-body', tabIndex: 0 });
    body.addEventListener('scroll', () => { if (body.scrollHeight - body.scrollTop - body.clientHeight < 900) load(); });
    if (view.tab === 'videos') {
      watcher = new IntersectionObserver((entries) => entries.forEach(({ target, intersectionRatio }) => play(target, intersectionRatio > 0.6)), { root: body, threshold: [0, 0.6, 1] });
      body.addEventListener('keydown', (e) => {
        const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
        if (!step) return;
        e.preventDefault();
        body.scrollBy({ top: step * body.clientHeight, behavior: 'smooth' });
      });
    }
    box.replaceChildren(head(), body);
    body.focus({ preventScroll: true });
    VG.render('rail', 'social');
    load();
    if (userId) loadPage(view);
  }

  const openPage = (userId) => open('page', userId);

  function close() {
    if (quiet || !view) return false;
    view = null;
    watcher?.disconnect();
    watcher = null;
    $('social').hidden = true;
    $('social').replaceChildren();
    VG.render('rail');
    return true;
  }

  function head() {
    const back = el('button', { type: 'button', class: 'icon-btn phone-back', 'aria-label': 'К списку чатов', text: '‹', onclick: () => document.body.classList.add('list-view') });
    const title = view.userId
      ? el('h1', { text: view.userId === store.me.id ? 'Моя страница' : 'Страница' })
      : el('div', { class: 'tabs', role: 'tablist', 'aria-label': 'Лента' }, TABS.map(([key, text]) => el('button', {
        type: 'button', role: 'tab', 'aria-selected': String(view.tab === key), text, onclick: () => open(key),
      })));
    return el('header', { class: 'social-head' }, back, title, iconButton('close', 'Закрыть', () => { close(); document.body.classList.add('list-view'); }));
  }

  async function load() {
    const v = view;
    if (!v || v.loading || (v.loaded && !v.next)) return;
    v.loading = true;
    v.error = '';
    VG.render('social');
    try {
      const reply = await net.request('feed', { tab: v.tab, userId: v.userId, cursor: v.next ?? undefined });
      const known = new Set(v.posts.map((p) => p.message.id));
      v.posts.push(...reply.posts.filter((p) => !known.has(p.message.id)));
      v.next = reply.next;
      v.loaded = true;
    } catch (error) {
      v.error = error.message;
      v.next = null;
      v.loaded = true;
    }
    v.loading = false;
    if (view === v) VG.render('social');
  }

  async function loadPage(v) {
    const [info, gifts] = await Promise.all([
      net.request('page_info', { userId: v.userId }).catch(() => ({ page: null, posts: 0 })),
      net.request('user_gifts', { userId: v.userId }).catch(() => ({ gifts: [] })),
    ]);
    v.info = info;
    v.gifts = gifts.gifts;
    if (view === v) VG.render('social');
  }

  /* ---------- действия ---------- */

  // Обновляет пост в ленте и то же сообщение в открытой переписке.
  function patch(messageId, change) {
    if (view) view.posts = view.posts.map((p) => (p.message.id === messageId ? { ...p, message: { ...p.message, ...change } } : p));
    for (const entry of store.cache.values()) {
      if (entry.list.some((m) => m.id === messageId)) entry.list = entry.list.map((m) => (m.id === messageId ? { ...m, ...change } : m));
    }
    VG.render('social', 'feed');
  }

  function react(message, emoji) {
    net.request('react', { messageId: message.id, emoji }).then((r) => { if (r.message) patch(message.id, r.message); }).catch(fail);
  }

  function setJoined(channelId, joined) {
    if (!view) return;
    const fix = (c) => (c?.id === channelId && c.joined !== joined ? { ...c, joined, count: c.count + (joined ? 1 : -1) } : c);
    view.posts = view.posts.map((p) => ({ ...p, channel: fix(p.channel) }));
    if (view.info) view.info = { ...view.info, page: fix(view.info.page) };
    VG.render('social');
  }

  async function follow(channel) {
    try {
      if (channel.joined) {
        await net.request('leave_chat', { channelId: channel.id });
        setJoined(channel.id, false);
      } else {
        const reply = await net.request('join_chat', { channelId: channel.id });
        VG.app.upsertChannel(reply.channel);
        setJoined(channel.id, true);
      }
    } catch (error) { fail(error); }
  }

  const titleOf = (channel) => (channel.pageOf ? store.user(channel.pageOf).displayName : channel.name);
  const mineTo = (channel) => channel.ownerId === store.me.id || Boolean(store.me.isOwner) || Boolean(store.channels.get(channel.id)?.admins?.includes(store.me.id));

  function menuFor(anchor, { message, channel }) {
    const own = message.userId === store.me.id;
    VG.sidebar.menu(anchor, [
      store.channels.has(channel.id) && ['message', 'Открыть в канале', () => VG.chat.jumpTo(channel.id, message.id)],
      message.text && ['copy', 'Копировать текст', () => VG.copy(message.text)],
      (own || mineTo(channel)) && ['trash', 'Удалить пост', async () => {
        if (await VG.confirmDialog('Удалить пост?', 'Он исчезнет у всех вместе с комментариями.', 'Удалить')) net.request('delete', { messageId: message.id }).catch(fail);
      }, true],
      !own && ['warn', 'Пожаловаться', () => VG.admin.report(message.userId, message), true],
    ]);
  }

  /* ---------- пост ---------- */

  const heartOf = (message) => message.reactions?.find((r) => r.emoji === HEART)?.userIds || [];

  function likeButton(message) {
    const users = heartOf(message);
    const mine = users.includes(store.me.id);
    return el('button', { type: 'button', class: 'act' + (mine ? ' liked' : ''), 'aria-pressed': String(mine), 'aria-label': `Нравится: ${users.length}`, onclick: () => react(message, HEART) },
      icon('heart', 20), el('span', { text: users.length || '' }));
  }

  function commentButton(message, channel) {
    return el('button', { type: 'button', class: 'act', 'aria-label': `Комментарии: ${message.comments || 0}`, onclick: () => comments(message, mineTo(channel)) },
      icon('message', 20), el('span', { text: message.comments || '' }));
  }

  function followButton(channel, always) {
    if (channel.ownerId === store.me.id || (channel.joined && !always)) return null;
    return button(channel.joined ? 'Вы подписаны' : 'Подписаться', channel.joined ? '' : 'btn-primary', () => follow(channel));
  }

  function source(channel, size) {
    const openable = channel.pageOf || store.channels.has(channel.id);
    return el('button', { type: 'button', class: 'post-source', disabled: !openable, onclick: () => (channel.pageOf ? openPage(channel.pageOf) : VG.chat.open(channel.id)) },
      VG.chatFace({ ...channel, kind: 'channel' }, size), el('strong', { text: titleOf(channel) }));
  }

  function media(message) {
    if (!message.file) return null;
    if (message.media === 'voice') return VG.extras.voicePlayer(message);
    if (message.media === 'circle') return VG.extras.circlePlayer(message);
    return VG.chat.attachment(message.file);
  }

  function postItem(post) {
    const { message, channel } = post;
    return {
      key: 'p' + message.id,
      // счётчики сюда не входят: из-за реакции видео в посте не должно начинаться сначала
      sig: JSON.stringify([message.text, message.editedAt, message.poll, titleOf(channel), channel.joined, store.user(channel.pageOf).avatarFileId, net.endpoint?.url]),
      make: () => el('article', { class: 'post' },
        el('header', {}, source(channel, 40),
          el('time', { text: VG.when(message.createdAt) }),
          followButton(channel),
          iconButton('more', 'Ещё', (e) => menuFor(e.currentTarget, post))),
        message.text ? el('div', { class: 'post-text' }, VG.format(message.text)) : null,
        media(message),
        message.poll ? VG.extras.pollCard(message) : null,
        message.sticker ? VG.extras.sticker(message.sticker) : null,
        message.preview ? VG.extras.linkCard(message.preview) : null,
        el('footer', { class: 'post-foot' })),
      update: (node) => node.querySelector('.post-foot').replaceChildren(
        likeButton(message), commentButton(message, channel),
        ...(message.reactions || []).filter((r) => r.emoji !== HEART).map((r) => el('button', {
          type: 'button', class: 'reaction' + (r.userIds.includes(store.me.id) ? ' mine' : ''), onclick: () => react(message, r.emoji),
        }, el('span', { text: r.emoji }), el('b', { text: String(r.userIds.length) })))),
    };
  }

  /* ---------- видео ---------- */

  function play(node, on) {
    const video = node.querySelector('video');
    if (!on) { video.pause(); return; }
    video.muted = !sound;
    video.play().catch(() => { video.muted = true; video.play().catch(() => {}); });
    const next = node.nextElementSibling?.querySelector('video');
    if (next) next.preload = 'auto';
  }

  function clipItem(post) {
    const { message, channel } = post;
    return {
      key: 'v' + message.id,
      sig: JSON.stringify([net.endpoint?.url]),
      make: () => {
        const video = el('video', { src: net.fileUrl(message.file.id), loop: true, playsinline: true, preload: 'metadata' });
        video.muted = true;
        video.addEventListener('click', () => (video.paused ? video.play().catch(() => {}) : video.pause()));
        const node = el('section', { class: 'clip', 'aria-label': `Видео: ${titleOf(channel)}` },
          el('div', { class: 'clip-box' }, video, el('div', { class: 'clip-side' }), el('div', { class: 'clip-info' })));
        video.addEventListener('error', () => node.querySelector('.clip-info').prepend(el('p', { text: 'Видео не открывается в этом браузере' })));
        watcher?.observe(node);
        return node;
      },
      update: (node) => {
        const video = node.querySelector('video');
        const mute = iconButton(sound ? 'volume' : 'mute', sound ? 'Выключить звук' : 'Включить звук', () => {
          sound = !sound;
          video.muted = !sound;
          VG.render('social');
        });
        node.querySelector('.clip-side').replaceChildren(likeButton(message), commentButton(message, channel), mute, iconButton('more', 'Ещё', (e) => menuFor(e.currentTarget, post)));
        const follower = followButton(channel);
        node.querySelector('.clip-info').replaceChildren(el('div', { class: 'row' }, source(channel, 32), ...(follower ? [follower] : [])),
          ...(message.text ? [el('p', { text: VG.plain(message.text) })] : []));
      },
    };
  }

  /* ---------- комментарии ---------- */

  function comments(message, manage) {
    const list = el('div', { class: 'comments', role: 'log', 'aria-live': 'polite' });
    const older = el('button', { type: 'button', class: 'link-btn', text: 'Показать ранние', hidden: true, onclick: () => fetchPage() });
    const input = el('textarea', { rows: '1', maxlength: '1000', placeholder: 'Комментарий…', 'aria-label': 'Комментарий' });
    const send = el('button', { type: 'submit', class: 'btn btn-primary', text: 'Отправить' });
    const form = el('form', { class: 'comment-form' }, input, send);
    const items = new Map();
    let loaded = false;

    const paint = () => reconcile(list, items.size ? [...items.values()].sort((a, b) => a.id - b.id).map(row)
      : [{ key: 'none', sig: String(loaded), make: () => el('p', { class: 'list-empty', text: loaded ? 'Комментариев пока нет. Напишите первый.' : 'Загружаю…' }) }]);

    function row(c) {
      const user = store.user(c.userId);
      const own = c.userId === store.me.id;
      return {
        key: 'k' + c.id,
        sig: JSON.stringify([user.displayName, user.avatarFileId, user.color]),
        make: () => el('article', { class: 'comment' }, avatar(user, { size: 32 }),
          el('div', {}, el('header', {}, el('button', { type: 'button', class: 'comment-name', text: user.displayName, onclick: () => { dialog.close(); openPage(c.userId); } }),
            el('time', { text: VG.when(c.createdAt) })), el('p', {}, VG.format(c.text))),
          own || manage ? iconButton('trash', 'Удалить комментарий', () => drop(c), 'small') : iconButton('warn', 'Пожаловаться', () => VG.admin.report(c.userId, null, null, c), 'small')),
      };
    }

    async function drop(c) {
      if (!(await VG.confirmDialog('Удалить комментарий?', `«${c.text.slice(0, 120)}»`, 'Удалить'))) return;
      net.request('comment_delete', { id: c.id }).then(({ count }) => { items.delete(c.id); paint(); patch(message.id, { comments: count }); }).catch(fail);
    }

    async function fetchPage() {
      older.disabled = true;
      try {
        const reply = await net.request('comments', { messageId: message.id, before: items.size ? Math.min(...items.keys()) : undefined });
        const first = !loaded;
        loaded = true;
        for (const c of reply.comments) items.set(c.id, c);
        older.hidden = !reply.hasMore;
        paint();
        if (first) list.scrollTop = list.scrollHeight;
      } catch (error) { fail(error); }
      older.disabled = false;
    }

    form.addEventListener('submit', async (e) => {
      e.preventDefault();
      const text = input.value.trim();
      if (!text || send.disabled) return;
      send.disabled = true;
      try {
        const { comment, count } = await net.request('comment_add', { messageId: message.id, text });
        input.value = '';
        panel?.add(comment);
        list.scrollTop = list.scrollHeight;
        patch(message.id, { comments: count });
      } catch (error) { fail(error); }
      send.disabled = false;
      input.focus();
    });
    input.addEventListener('keydown', (e) => {
      if (e.key !== 'Enter' || e.shiftKey || e.isComposing) return;
      e.preventDefault();
      form.requestSubmit();
    });

    const dialog = VG.modal({ title: 'Комментарии', body: [older, list, form], onClose: () => { panel = null; } });
    dialog.node.classList.add('comments-modal');
    panel = {
      messageId: message.id,
      add: (c) => { items.set(c.id, c); paint(); },
      remove: (id) => { items.delete(id); paint(); },
      close: dialog.close,
    };
    paint();
    fetchPage();
    input.focus();
  }

  /* ---------- новый пост и страница ---------- */

  function composer() {
    let file = null;
    let url = null;
    const text = el('textarea', { rows: '2', maxlength: '4000', placeholder: 'Что нового?', 'aria-label': 'Новый пост' });
    const preview = el('div', { class: 'draft-media', hidden: true });
    const picker = el('input', { type: 'file', accept: 'image/*,video/mp4,video/webm,video/quicktime', hidden: true });
    const post = button('Опубликовать', 'btn-primary', publish);

    function setFile(next) {
      if (url) URL.revokeObjectURL(url);
      file = next;
      url = next ? URL.createObjectURL(next) : null;
      picker.value = '';
      preview.hidden = !next;
      preview.replaceChildren(...(next ? [next.type.startsWith('video/') ? el('video', { src: url, controls: true, playsinline: true }) : el('img', { src: url, alt: '' }),
        iconButton('close', 'Убрать файл', () => setFile(null), 'small')] : []));
      ready();
    }
    const ready = () => { post.disabled = !file && !text.value.trim(); };

    async function publish() {
      post.disabled = true;
      const body = text.value.trim();
      try {
        let page = [...store.channels.values()].find((c) => c.pageOf === store.me.id);
        if (!page) {
          page = (await net.request('page_create', {})).channel;
          VG.app.upsertChannel(page);
        }
        let fileId;
        if (file) fileId = (await net.uploadPlain(await VG.stories.shrink(file), (r) => { post.textContent = `Загружаю ${Math.round(r * 100)}%`; }).promise).id;
        const { message } = await net.request('send', { channelId: page.id, text: body, fileId });
        text.value = '';
        setFile(null);
        VG.app.receiveMessage(message);
        if (view && (view.tab === 'following' || view.userId === store.me.id)) {
          view.posts = [{ message, channel: { id: page.id, name: page.name, kind: 'channel', pageOf: store.me.id, ownerId: store.me.id, count: page.count, joined: true } },
            ...view.posts.filter((p) => p.message.id !== message.id)];
          view.error = '';
          if (view.userId) loadPage(view);
          VG.render('social');
        }
      } catch (error) {
        VG.toast(error.name === 'InvalidStateError' ? 'Это фото не открывается, выберите другое' : error.message, 'error');
      }
      post.textContent = 'Опубликовать';
      ready();
    }

    text.addEventListener('input', ready);
    picker.addEventListener('change', () => {
      const next = picker.files[0];
      if (!next) return;
      if (next.size > MAX_FILE) VG.toast('Файл больше 50 МБ', 'error');
      else setFile(next);
    });
    ready();
    return el('section', { class: 'new-post' }, avatar(store.me, { size: 40 }),
      el('div', {}, text, preview, el('div', { class: 'new-post-tools' }, iconButton('clip', 'Добавить фото или видео', () => picker.click()), picker, post)));
  }

  function pageItem() {
    const user = store.user(view.userId);
    const self = view.userId === store.me.id;
    const { info, gifts } = view;
    return {
      key: 'page',
      sig: JSON.stringify([user.displayName, user.username, user.status, user.avatarFileId, user.color, user.badge, info, gifts?.length, store.blocked.has(user.id)]),
      make: () => el('section', { class: 'page-card' },
        el('div', { class: 'page-top' }, avatar(user, { size: 88 }),
          el('div', { class: 'page-names' },
            el('h2', {}, user.displayName, user.badge ? el('span', { class: 'verified', text: '✔', title: 'Подтверждённый аккаунт' }) : null),
            el('span', { text: `@${user.username}` }),
            user.status ? el('p', { text: user.status }) : null)),
        el('div', { class: 'page-row' },
          el('span', {}, el('b', { text: String(info?.page?.count ?? 0) }), ` ${VG.plural(info?.page?.count ?? 0, 'подписчик', 'подписчика', 'подписчиков')}`),
          el('span', {}, el('b', { text: String(info?.posts ?? 0) }), ` ${VG.plural(info?.posts ?? 0, 'пост', 'поста', 'постов')}`),
          el('div', { class: 'row' }, ...(self
            ? [button('Изменить профиль', '', () => VG.dialogs.profile())]
            : [info?.page ? followButton(info.page, true) : null, button('Написать', '', () => VG.sidebar.openDm(user.id)), button('Подарить', '', () => VG.dialogs.shop(user.id))]).filter(Boolean))),
        gifts?.length ? el('div', { class: 'page-gifts', role: 'group', 'aria-label': 'Подарки' }, gifts.map((g) => VG.dialogs.giftArt(g.gift, g.color, 72, g.serial, true))) : null),
    };
  }

  /* ---------- отрисовка ---------- */

  function emptyItem() {
    const own = view.userId === store.me.id;
    const [title, text, action] = view.error ? ['Не загрузилось', view.error, button('Повторить', '', () => open(view.tab, view.userId))]
      : view.tab === 'following' ? ['Подписок пока нет', 'Здесь появятся посты каналов и людей, на которых вы подписаны.', button('Открыть популярное', '', () => open('popular'))]
        : view.tab === 'videos' ? ['Видео пока нет', 'Здесь появятся ролики из открытых каналов и со страниц людей.', null]
          : view.tab === 'page' ? ['Постов пока нет', own ? 'Напишите первый пост: его увидят ваши подписчики.' : 'Когда человек что-нибудь опубликует, это появится здесь.', null]
            : ['Пока тихо', 'Здесь появятся самые обсуждаемые посты за месяц.', null];
    return { key: 'empty', sig: title + text, make: () => el('div', { class: 'social-empty' }, el('h3', { text: title }), el('p', { text }), action) };
  }

  function render() {
    if (!view || !store.me) return;
    const body = $('social').lastChild;
    const items = [];
    if (view.userId) items.push(pageItem());
    if (view.tab === 'following' || view.userId === store.me.id) items.push({ key: 'compose', sig: 'x', make: composer });
    items.push(...view.posts.map(view.tab === 'videos' ? clipItem : postItem));
    if (view.loaded && !view.posts.length) items.push(emptyItem());
    if (view.loading) items.push({ key: 'wait', sig: 'x', make: () => el('div', { class: 'post-wait', 'aria-label': 'Загрузка' }, el('i'), el('i'), el('i')) });
    reconcile(body, items);
    if (view.next && !view.loading && body.scrollHeight <= body.clientHeight + 200) load();
  }

  function init() {
    VG.onRender('social', render);
    net.on('comment', ({ comment, count }) => {
      if (panel?.messageId === comment.messageId) panel.add(comment);
      patch(comment.messageId, { comments: count });
    });
    net.on('comment_deleted', ({ id, messageId, count }) => {
      if (panel?.messageId === messageId) panel.remove(id);
      patch(messageId, { comments: count });
    });
  }

  const onUpdated = (message) => { if (view?.posts.some((p) => p.message.id === message.id)) patch(message.id, message); };
  function onDeleted(messageId) {
    if (panel?.messageId === messageId) panel.close();
    if (!view) return;
    view.posts = view.posts.filter((p) => p.message.id !== messageId);
    VG.render('social');
  }

  function reset() {
    panel?.close();
    quiet = false;
    close();
  }

  VG.social = { init, open, openPage, close, quietly, visible, comments, patch, onUpdated, onDeleted, setJoined, reset };
})(window.VG);

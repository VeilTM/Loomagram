/* Лента, видео, комментарии и страница человека. Страница — канал с pageOf, посты в ней обычные сообщения. */
'use strict';

(function (VG) {
  const { $, el, icon, iconButton, avatar, reconcile, store, net } = VG;
  const HEART = '❤️';
  const MAX_FILE = 50 * 1024 * 1024;
  const TABS = [['following', 'Подписки'], ['popular', 'Для вас'], ['videos', 'Клипы']];

  let view = null; // {tab, userId, postId, q, posts, next, loading, loaded, error, info, gifts}
  let panel = null; // открытое окно комментариев
  let quiet = false; // чат открывается сам, а не по выбору человека: ленту не закрываем
  let sound = false;
  let watcher = null;

  // Просмотр — пост побыл на экране хотя бы на две трети. Отправляем пачкой раз в секунду.
  const viewed = new Set();
  let fresh = [];
  const eyes = new IntersectionObserver((entries) => {
    for (const { target, isIntersecting } of entries) if (isIntersecting) sawPost(Number(target.dataset.post));
  }, { threshold: [0.1, 0.66], rootMargin: '-15% 0px' });
  function sawPost(id) {
    if (!id || viewed.has(id)) return;
    viewed.add(id);
    if (!fresh.length) setTimeout(() => { net.request('viewed', { ids: fresh.splice(0, 50) }).catch(() => {}); }, 1000);
    fresh.push(id);
  }

  const visible = () => view !== null;
  const clips = () => view?.tab === 'videos';
  const fail = (error) => VG.toast(error.message, 'error');
  const button = (text, kind, onclick) => el('button', { type: 'button', class: `btn ${kind}`, text, onclick });

  function quietly(run) {
    quiet = true;
    try { run(); } finally { quiet = false; }
  }

  /* ---------- открытие и загрузка ---------- */

  function open(tab, userId, more) {
    view = { tab: tab || 'following', userId, ...more, posts: [], next: null, loading: false, loaded: false, error: '', info: null, gifts: null };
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
    if (view.tab === 'notices') VG.alerts.seen();
    const v = view;
    if (v.tab === 'following') net.request('suggest', {}).then(({ items }) => { v.suggest = items; if (view === v) VG.render('social'); }).catch(() => {});
  }

  const search = (q) => open('search', null, { q: q || '' });
  const openPost = (postId, withComments) => open('post', null, { postId, withComments });

  const openPage = (userId) => open('page', userId);
  const hasPage = () => [...store.channels.values()].some((c) => c.pageOf === store.me.id);

  // Своя страница из ленты; если её ещё нет, сервер заводит.
  async function openMine() {
    try {
      if (!hasPage()) VG.app.upsertChannel((await net.request('page_create', {})).channel);
      openPage(store.me.id);
    } catch (error) { fail(error); }
  }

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
    const title = view.userId || view.postId
      ? el('h1', { text: view.postId ? 'Пост' : view.userId === store.me.id ? 'Моя страница' : 'Страница' })
      : el('div', { class: 'tabs', role: 'tablist', 'aria-label': 'Лента' }, TABS.map(([key, text]) => el('button', {
        type: 'button', role: 'tab', 'aria-selected': String(view.tab === key), text, onclick: () => open(key),
      })));
    const news = VG.alerts.unread();
    return el('header', { class: 'social-head' }, back, title,
      iconButton('plus', 'Выложить на свою страницу', openMine),
      iconButton('search', 'Поиск по постам', () => search(), view.tab === 'search' ? 'active' : ''),
      el('span', { class: 'bell' }, iconButton('bell', 'Уведомления', () => open('notices'), view.tab === 'notices' ? 'active' : ''), news ? el('span', { class: 'badge', text: news > 99 ? '99+' : String(news) }) : null),
      iconButton('close', 'Закрыть', () => { close(); document.body.classList.add('list-view'); }));
  }

  async function load() {
    const v = view;
    if (!v || v.loading || (v.loaded && !v.next)) return;
    if (v.tab === 'search' && v.q.trim().length < 2) return;
    v.loading = true;
    v.error = '';
    VG.render('social');
    try {
      const reply = v.tab === 'notices' ? await net.request('notices', { before: v.next ?? undefined }).then((r) => ({ posts: [], notices: r.items, next: r.hasMore ? r.items.at(-1).id : null }))
        : v.postId ? await net.request('post', { messageId: v.postId }).then((r) => ({ posts: [r.post], next: null }))
          : await net.request('feed', { tab: v.tab, userId: v.userId, q: v.q, cursor: v.next ?? undefined });
      if (reply.notices) v.notices = [...(v.notices || []), ...reply.notices];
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
    if (view !== v) return;
    VG.render('social');
    if (v.withComments && v.posts[0]) comments(v.posts[0].message, mineTo(v.posts[0].channel));
    v.withComments = false;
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
    if (view.suggest) view.suggest = view.suggest.map(fix);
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

  async function repost(message) {
    if (!(await VG.confirmDialog('Поделиться у себя?', 'Пост появится на вашей странице со ссылкой на автора.', 'Поделиться'))) return;
    try {
      const reply = await net.request('repost', { messageId: message.id });
      if (view && (view.tab === 'following' || view.userId === store.me.id)) open(view.tab, view.userId);
      if (reply.message) VG.toast('Пост на вашей странице');
    } catch (error) { fail(error); }
  }

  // «Из канала»: откуда репост
  const repostLine = (from) => el('button', { type: 'button', class: 'repost-line', onclick: () => openPost(from.messageId) },
    icon('repost', 14), el('span', { text: `Из «${from.pageOf ? store.user(from.pageOf).displayName : from.name}»` }));

  const titleOf = (channel) => (channel.pageOf ? store.user(channel.pageOf).displayName : channel.name);
  const mineTo = (channel) => channel.ownerId === store.me.id || Boolean(store.me.isOwner) || Boolean(store.channels.get(channel.id)?.admins?.includes(store.me.id));

  function menuFor(anchor, { message, channel }) {
    const own = message.userId === store.me.id;
    VG.sidebar.menu(anchor, [
      store.channels.has(channel.id) && ['message', 'Открыть в канале', () => VG.chat.jumpTo(channel.id, message.id)],
      message.text && ['copy', 'Копировать текст', () => VG.copy(message.text)],
      !message.poll && channel.pageOf && !(message.repost ? message.repost.pageOf === store.me.id : channel.pageOf === store.me.id) && ['repost', 'Поделиться у себя', () => repost(message)],
      ['link', 'Поделиться ссылкой', () => VG.alerts.share({ messageId: message.id }, VG.plain(message.text || '').slice(0, 100))],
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

  const shareButton = (message) => el('button', { type: 'button', class: 'act', title: 'Поделиться', 'aria-label': 'Поделиться', onclick: () => VG.alerts.share({ messageId: message.id }, VG.plain(message.text || '').slice(0, 100)) }, icon('link', 20));

  function repostButton(message, channel) {
    if (message.poll || !channel.pageOf || channel.pageOf === store.me.id || message.repost?.pageOf === store.me.id) return null;
    return el('button', { type: 'button', class: 'act', title: 'Поделиться у себя', 'aria-label': 'Поделиться у себя', onclick: () => repost(message) }, icon('repost', 20));
  }

  const viewsMark = (message) => (message.views ? el('span', { class: 'post-views', title: 'Просмотры' }, icon('eye', 16), String(message.views)) : null);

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
      make: () => el('article', { class: 'post', dataset: { post: message.id } },
        el('header', {}, source(channel, 40),
          el('time', { text: VG.when(message.createdAt) }),
          followButton(channel),
          iconButton('more', 'Ещё', (e) => menuFor(e.currentTarget, post))),
        message.repost ? repostLine(message.repost) : null,
        message.text ? el('div', { class: 'post-text' }, VG.format(message.text)) : null,
        media(message),
        message.poll ? VG.extras.pollCard(message) : null,
        message.sticker ? VG.extras.sticker(message.sticker) : null,
        message.preview ? VG.extras.linkCard(message.preview) : null,
        el('footer', { class: 'post-foot' })),
      update: (node) => {
        eyes.observe(node);
        node.querySelector('.post-foot').replaceChildren(...[
        likeButton(message), commentButton(message, channel), repostButton(message, channel), shareButton(message),
        ...(message.reactions || []).filter((r) => r.emoji !== HEART).map((r) => el('button', {
          type: 'button', class: 'reaction' + (r.userIds.includes(store.me.id) ? ' mine' : ''), onclick: () => react(message, r.emoji),
        }, el('span', { text: r.emoji }), el('b', { text: String(r.userIds.length) }))),
        viewsMark(message)].filter(Boolean));
      },
    };
  }

  /* ---------- видео ---------- */

  function play(node, on) {
    const video = node.querySelector('video');
    if (!on) { video.pause(); return; }
    sawPost(Number(node.dataset.post));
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
        const node = el('section', { class: 'clip', dataset: { post: message.id }, 'aria-label': `Видео: ${titleOf(channel)}` },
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
        node.querySelector('.clip-side').replaceChildren(likeButton(message), commentButton(message, channel), shareButton(message), mute, iconButton('more', 'Ещё', (e) => menuFor(e.currentTarget, post)));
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
    const answering = el('div', { class: 'comment-to', hidden: true });
    const form = el('form', { class: 'comment-form' }, answering, input, send);
    const items = new Map();
    let loaded = false;
    let target = null;

    // ответы стоят под своим комментарием; если он ещё не подгружен — на общем уровне
    const thread = () => {
      const all = [...items.values()].sort((a, b) => a.id - b.id);
      return all.filter((c) => !items.has(c.replyTo)).flatMap((c) => [c, ...all.filter((r) => r.replyTo === c.id)]);
    };
    const paint = () => reconcile(list, items.size ? thread().map(row)
      : [{ key: 'none', sig: String(loaded), make: () => el('p', { class: 'list-empty', text: loaded ? 'Комментариев пока нет. Напишите первый.' : 'Загружаю…' }) }]);

    function row(c) {
      const user = store.user(c.userId);
      const own = c.userId === store.me.id;
      return {
        key: 'k' + c.id,
        sig: JSON.stringify([user.displayName, user.avatarFileId, user.color, c.likes, c.liked, items.has(c.replyTo)]),
        make: () => el('article', { class: 'comment' + (items.has(c.replyTo) ? ' nested' : '') }, avatar(user, { size: items.has(c.replyTo) ? 24 : 32 }),
          el('div', {}, el('header', {}, el('button', { type: 'button', class: 'comment-name', text: user.displayName, onclick: () => { dialog.close(); openPage(c.userId); } }),
            el('time', { text: VG.when(c.createdAt) })), el('p', {}, VG.format(c.text)),
            el('footer', {}, el('button', { type: 'button', class: 'comment-act', text: 'Ответить', onclick: () => answer(c) }),
              el('button', { type: 'button', class: 'comment-act' + (c.liked ? ' liked' : ''), 'aria-pressed': String(Boolean(c.liked)), 'aria-label': `Нравится: ${c.likes || 0}`, onclick: () => like(c) }, icon('heart', 14), c.likes ? String(c.likes) : null))),
          own || manage ? iconButton('trash', 'Удалить комментарий', () => drop(c), 'small') : iconButton('warn', 'Пожаловаться', () => VG.admin.report(c.userId, null, null, c), 'small')),
      };
    }

    function answer(c) {
      target = c;
      answering.hidden = !c;
      answering.replaceChildren(...(c ? [el('span', { text: `Ответ: ${store.user(c.userId).displayName}` }), iconButton('close', 'Не отвечать', () => answer(null), 'small')] : []));
      if (c) input.focus();
    }

    function like(c) {
      net.request('comment_like', { id: c.id }).then(({ comment }) => { items.set(comment.id, comment); paint(); }).catch(fail);
    }

    function remove(id) {
      for (const c of [...items.values()]) if (c.id === id || c.replyTo === id) items.delete(c.id);
      if (target && !items.has(target.id)) answer(null);
      paint();
    }

    async function drop(c) {
      if (!(await VG.confirmDialog('Удалить комментарий?', `«${c.text.slice(0, 120)}»`, 'Удалить'))) return;
      net.request('comment_delete', { id: c.id }).then(({ count }) => { remove(c.id); patch(message.id, { comments: count }); }).catch(fail);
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
        const { comment, count } = await net.request('comment_add', { messageId: message.id, text, replyTo: target?.id });
        input.value = '';
        answer(null);
        panel?.add(comment);
        if (!comment.replyTo) list.scrollTop = list.scrollHeight;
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
      remove,
      likes: (id, likes) => { if (items.has(id)) { items.set(id, { ...items.get(id), likes }); paint(); } },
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
            : [info?.page ? followButton(info.page, true) : null, button('Написать', '', () => VG.sidebar.openDm(user.id)), button('Подарить', '', () => VG.dialogs.shop(user.id))]).filter(Boolean), iconButton('link', 'Ссылка на страницу', () => VG.alerts.share({ userId: user.id }, user.displayName)))),
        gifts?.length ? el('div', { class: 'page-gifts', role: 'group', 'aria-label': 'Подарки' }, gifts.map((g) => VG.dialogs.giftArt(g.gift, g.color, 72, g.serial, true))) : null),
    };
  }

  /* ---------- отрисовка ---------- */

  // Кого почитать: новичку лента «Подписки» иначе пуста.
  function suggestItem() {
    const list = view.suggest.map((c) => ({ ...c, joined: c.joined || store.channels.has(c.id) }));
    return {
      key: 'suggest',
      sig: JSON.stringify(list.map((c) => [c.id, c.joined, c.count, titleOf(c)])),
      make: () => el('section', { class: 'suggest' }, el('h3', { text: 'Кого почитать' }), list.map((c) => el('div', { class: 'suggest-row' },
        source(c, 40), el('span', { class: 'suggest-about', text: c.about || `${c.count} ${VG.plural(c.count, 'подписчик', 'подписчика', 'подписчиков')}` }),
        button(c.joined ? 'Вы подписаны' : 'Подписаться', c.joined ? 'small-btn' : 'btn-primary small-btn', () => follow(c))))),
    };
  }

  function finder() {
    const input = el('input', { type: 'search', value: view.q, maxlength: '100', placeholder: 'Слово или #хештег', 'aria-label': 'Поиск по постам' });
    let timer = 0;
    input.addEventListener('input', () => {
      clearTimeout(timer);
      timer = setTimeout(() => {
        if (view?.tab !== 'search') return;
        view = { ...view, q: input.value, posts: [], next: null, loaded: false, loading: false, error: '' };
        VG.render('social');
        load();
      }, 350);
    });
    setTimeout(() => input.focus(), 0);
    return el('div', { class: 'finder' }, input);
  }

  function emptyItem() {
    const own = view.userId === store.me.id;
    const [title, text, action] = view.error ? ['Не загрузилось', view.error, button('Повторить', '', () => open(view.tab, view.userId, { q: view.q, postId: view.postId }))]
      : view.tab === 'following' ? ['Подписок пока нет', 'Здесь появятся посты людей, на которых вы подписаны.', button('Открыть популярное', '', () => open('popular'))]
        : view.tab === 'videos' ? ['Клипов пока нет', 'Выложите первый: его увидят все.', button('Выложить видео', '', openMine)]
          : view.tab === 'notices' ? ['Пока ничего нового', 'Здесь появятся отметки «нравится», комментарии и новые подписчики.', null]
          : view.tab === 'search' ? ['Ничего не нашлось', 'Попробуйте другое слово или хештег.', null]
          : view.tab === 'page' ? ['Постов пока нет', own ? 'Напишите первый пост: его увидят ваши подписчики.' : 'Когда человек что-нибудь опубликует, это появится здесь.', null]
            : ['Пока тихо', 'Здесь появятся самые обсуждаемые посты за месяц.', null];
    return { key: 'empty', sig: title + text, make: () => el('div', { class: 'social-empty' }, el('h3', { text: title }), el('p', { text }), action) };
  }

  function render() {
    if (!view || !store.me) return;
    const box = $('social');
    const body = box.lastChild;
    const news = String(VG.alerts.unread());
    if (box.dataset.news !== news) {
      box.dataset.news = news;
      box.firstChild.replaceWith(head());
    }
    const items = [];
    if (view.tab === 'search') items.push({ key: 'find', sig: 'x', make: finder });
    items.push(...(view.notices || []).map(VG.alerts.row));
    if (view.userId) items.push(pageItem());
    if (view.tab === 'following' || view.userId === store.me.id) items.push({ key: 'compose', sig: 'x', make: composer });
    if (['following', 'popular', 'videos'].includes(view.tab) && !hasPage()) items.unshift({ key: 'mypage', sig: 'x', make: () => el('section', { class: 'suggest' },
      el('h3', { text: 'Своя страница' }), el('p', { text: 'Выкладывайте видео и фото: их увидят все в ленте.' }), button('Создать страницу', 'btn-primary small-btn', openMine)) });
    if (view.suggest?.length && view.posts.length < 10) items.push(suggestItem());
    items.push(...view.posts.map(view.tab === 'videos' ? clipItem : postItem));
    if (view.loaded && !view.posts.length && !view.notices?.length) items.push(emptyItem());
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
    net.on('comment_likes', ({ id, messageId, likes }) => { if (panel?.messageId === messageId) panel.likes(id, likes); });
    net.on('comment_deleted', ({ id, messageId, count }) => {
      if (panel?.messageId === messageId) panel.remove(id);
      patch(messageId, { comments: count });
    });
  }

  // уведомление пришло, пока раздел открыт
  function onNotice(notice) {
    if (view?.tab !== 'notices') return;
    view.notices = [notice, ...(view.notices || [])];
    VG.alerts.seen();
    VG.render('social');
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

  VG.social = { init, repostLine, clips, open, openPage, openPost, search, onNotice, close, quietly, visible, comments, patch, onUpdated, onDeleted, setJoined, reset };
})(window.VG);

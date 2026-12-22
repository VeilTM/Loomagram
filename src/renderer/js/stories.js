/* Истории: кружки над чатами, просмотр на весь экран, публикация. */
'use strict';

(function (VG) {
  const { $, el, icon, iconButton, avatar, reconcile, store, net } = VG;
  const REACTIONS = ['❤️', '🔥', '😂', '😮', '😢', '🎉'];
  const STILL_MS = 6000; // сколько показывать фото и текст
  const MAX_SIDE = 1920;
  const BACKGROUNDS = ['#2b5278', '#1f6f54', '#8a3b52', '#5b4a9c', '#a3541f', '#20262d'];

  const stories = new Map(); // id -> история
  let known = false; // сервер прежней версии историй не знает
  let viewer = null;

  const alive = () => [...stories.values()].filter((s) => s.expiresAt > Date.now());

  // [[userId, истории по порядку]]: сначала с новыми, внутри — у кого свежее.
  function groups() {
    const by = new Map();
    for (const s of alive()) {
      if (s.userId === store.me.id) continue;
      if (!by.has(s.userId)) by.set(s.userId, []);
      by.get(s.userId).push(s);
    }
    const fresh = (list) => list.some((s) => !s.seen);
    return [...by].sort(([, a], [, b]) => fresh(b) - fresh(a) || b.at(-1).id - a.at(-1).id);
  }
  const mine = () => alive().filter((s) => s.userId === store.me.id);

  /* ---------- кружки ---------- */

  function circle(key, user, label, state, onclick, plus) {
    return {
      key,
      sig: JSON.stringify([user.displayName, user.color, user.avatarFileId, label, state, plus, net.endpoint?.url]),
      make: () => el('button', { type: 'button', class: `story-circle ${state}`, title: label, 'aria-label': plus ? label : `История: ${label}${state === 'new' ? ', новая' : ''}`, onclick },
        el('span', { class: 'story-ring' }, avatar(user, { size: 52 }), plus ? el('span', { class: 'story-plus' }, icon('plus', 14)) : null),
        el('span', { class: 'story-name', text: label })),
    };
  }

  function render() {
    const box = $('stories');
    box.hidden = !known || !store.me;
    if (box.hidden) return;
    const own = mine();
    const me = store.user(store.me.id);
    reconcile(box, [
      circle('add', me, 'Добавить', 'none', compose, true),
      ...(own.length ? [circle('me', me, 'Вы', 'seen', () => view(store.me.id))] : []),
      ...groups().map(([id, list]) => circle('u' + id, store.user(id), store.user(id).displayName, list.some((s) => !s.seen) ? 'new' : 'seen', () => view(id))),
    ]);
  }

  /* ---------- просмотр ---------- */

  function view(userId) {
    const order = userId === store.me.id ? [userId] : groups().map(([id]) => id);
    const node = el('dialog', { class: 'story-view', 'aria-label': 'История' });
    viewer = { node, order, person: order.indexOf(userId), index: 0, held: 0 };
    node.addEventListener('close', () => {
      cancelAnimationFrame(viewer?.frame);
      viewer = null;
      node.remove();
      VG.render('stories');
    });
    node.addEventListener('keydown', (e) => {
      if (e.target.closest('input')) return;
      if (e.key === 'ArrowRight') step(1);
      else if (e.key === 'ArrowLeft') step(-1);
    });
    document.body.append(node);
    node.showModal();
    start(userId);
  }

  const listOf = (userId) => alive().filter((s) => s.userId === userId);

  // Открывает человека с первой непросмотренной истории.
  function start(userId, last) {
    const list = listOf(userId);
    const fresh = list.findIndex((s) => !s.seen);
    viewer.index = last ? list.length - 1 : Math.max(0, fresh);
    show();
  }

  function step(delta) {
    if (!viewer) return;
    const list = listOf(viewer.order[viewer.person]);
    const next = viewer.index + delta;
    if (next >= 0 && next < list.length) {
      viewer.index = next;
      return show();
    }
    for (let p = viewer.person + delta; p >= 0 && p < viewer.order.length; p += delta) {
      if (!listOf(viewer.order[p]).length) continue;
      viewer.person = p;
      return start(viewer.order[p], delta < 0);
    }
    if (delta > 0) viewer.node.close();
    else show();
  }

  function show() {
    const v = viewer;
    cancelAnimationFrame(v.frame);
    const list = listOf(v.order[v.person]);
    const s = list[v.index];
    if (!s) return v.node.close();
    v.id = s.id;
    v.held = 0;
    const own = s.userId === store.me.id;
    const user = store.user(s.userId);
    const bars = list.map((_, i) => el('i', {}, el('b', { style: `width:${i < v.index ? 100 : 0}%` })));
    const media = s.file && (s.file.mime.startsWith('video/')
      ? el('video', { src: net.fileUrl(s.file.id), playsinline: true, autoplay: true })
      : el('img', { src: net.fileUrl(s.file.id), alt: '', draggable: 'false' }));
    let ready = !media;
    let failed = false;
    media?.addEventListener(media.tagName === 'VIDEO' ? 'loadeddata' : 'load', () => { ready = true; });
    media?.addEventListener('error', () => { ready = failed = true; stage.append(el('p', { class: 'story-error', text: 'Не удалось загрузить' })); });
    // звук без касания браузер может запретить: тогда показываем молча
    if (media?.tagName === 'VIDEO') media.play().catch(() => { media.muted = true; media.play().catch(() => {}); });

    const stage = el('div', { class: 'story-stage' + (media ? '' : ' plain'), style: media ? null : `background:${BACKGROUNDS[s.bg] || BACKGROUNDS[0]}` },
      media, s.text ? el('p', { class: 'story-text', text: s.text }) : null);
    let pressed = 0;
    stage.addEventListener('pointerdown', () => { pressed = Date.now(); v.held++; });
    const release = (e) => {
      if (!pressed) return;
      const tap = Date.now() - pressed < 250;
      pressed = 0;
      v.held--;
      if (!tap || e.type !== 'pointerup') return;
      const box = stage.getBoundingClientRect();
      step(e.clientX - box.left < box.width / 3 ? -1 : 1);
    };
    for (const type of ['pointerup', 'pointercancel', 'pointerleave']) stage.addEventListener(type, release);

    v.node.replaceChildren(el('div', { class: 'story-card' },
      stage,
      el('header', { class: 'story-head' },
        el('div', { class: 'story-bars' }, bars),
        el('div', { class: 'story-who' }, avatar(user, { size: 36 }),
          el('span', {}, el('b', { text: own ? 'Моя история' : user.displayName }), el('small', { text: VG.when(s.createdAt) })),
          own ? iconButton('trash', 'Удалить историю', () => remove(s)) : iconButton('warn', 'Пожаловаться', () => VG.admin.report(s.userId, null, s)),
          iconButton('close', 'Закрыть', () => v.node.close()))),
      own ? ownFoot(s) : replyFoot(s)));

    const bar = bars[v.index].firstChild;
    let spent = 0;
    let last = performance.now();
    const tick = (now) => {
      if (viewer !== v || v.id !== s.id) return;
      // открытое поверх окно, набор ответа и удержание пальцем ставят показ на паузу
      const pause = v.held > 0 || document.hidden || !ready || document.activeElement?.closest?.('.story-reply input') || [...document.querySelectorAll('dialog[open]')].pop() !== v.node;
      const video = !failed && media?.tagName === 'VIDEO' ? media : null;
      if (video && pause !== v.paused) { if (pause && ready) video.pause(); else video.play().catch(() => {}); }
      v.paused = pause;
      if (!pause) spent += now - last;
      last = now;
      const part = video ? (video.duration ? video.currentTime / video.duration : 0) : spent / STILL_MS;
      bar.style.width = `${Math.min(100, part * 100)}%`;
      if (part >= 1 || video?.ended) return step(1);
      v.frame = requestAnimationFrame(tick);
    };
    v.paused = undefined;
    v.frame = requestAnimationFrame(tick);

    if (!s.seen) {
      s.seen = true;
      net.request('story_view', { id: s.id }).catch(() => {});
    }
  }

  async function remove(s) {
    if (!(await VG.confirmDialog('Удалить историю?', 'Она исчезнет у всех.', 'Удалить'))) return;
    net.request('story_delete', { id: s.id }).catch((e) => VG.toast(e.message, 'error'));
  }

  const viewsLabel = (s) => (s.views ? `Просмотров: ${s.views}` : 'Пока никто не посмотрел');

  function ownFoot(s) {
    return el('footer', { class: 'story-foot' }, el('button', {
      type: 'button', class: 'story-views', text: viewsLabel(s),
      onclick: async () => {
        try {
          const { views } = await net.request('story_views', { id: s.id });
          if (!views.length) return;
          VG.modal({ title: 'Кто посмотрел', body: views.map((x) => el('div', { class: 'story-seen' }, avatar(store.user(x.userId), { size: 36 }),
            el('span', { text: store.user(x.userId).displayName }), x.emoji ? el('b', { text: x.emoji }) : null)) });
        } catch (e) { VG.toast(e.message, 'error'); }
      },
    }));
  }

  function replyFoot(s) {
    const input = el('input', { type: 'text', maxlength: '1000', placeholder: 'Ответить лично…', 'aria-label': 'Ответить лично' });
    const form = el('form', { class: 'story-reply' }, input, el('button', { type: 'submit', class: 'icon-btn', title: 'Отправить', 'aria-label': 'Отправить' }, icon('send')));
    form.addEventListener('submit', async (e) => {
      e.preventDefault();
      const text = input.value.trim();
      if (!text) return;
      input.value = '';
      input.blur();
      try {
        const channel = await dmWith(s.userId);
        const about = s.text ? `«${s.text.replace(/\s+/g, ' ').slice(0, 60)}»` : s.file?.mime.startsWith('video/') ? 'видео' : 'фото';
        VG.composer.send(channel.id, `Ответ на историю (${about}):\n${text}`);
        VG.toast('Ответ отправлен в личный чат');
      } catch (error) {
        input.value = text;
        VG.toast(error.message, 'error');
      }
    });
    const row = el('div', { class: 'story-reactions' }, REACTIONS.map((emoji) => el('button', {
      type: 'button', text: emoji, 'aria-label': `Реакция ${emoji}`, 'aria-pressed': String(s.emoji === emoji),
      onclick: async (e) => {
        const target = e.currentTarget;
        try {
          await net.request('story_view', { id: s.id, emoji });
          s.emoji = emoji;
          for (const b of target.parentNode.children) b.setAttribute('aria-pressed', String(b === target));
        } catch (error) { VG.toast(error.message, 'error'); }
      },
    })));
    return el('footer', { class: 'story-foot' }, row, form);
  }

  async function dmWith(userId) {
    const found = [...store.channels.values()].find((c) => c.kind === 'dm' && c.members.includes(userId));
    if (found) return found;
    const { channel } = await net.request('open_dm', { userId });
    VG.app.upsertChannel(channel);
    return channel;
  }

  /* ---------- публикация ---------- */

  // Фото уменьшаем: грузится быстрее, а координаты съёмки из файла пропадают.
  async function shrink(file) {
    if (!file.type.startsWith('image/') || file.type === 'image/gif') return file;
    const bitmap = await createImageBitmap(file);
    const k = Math.min(1, MAX_SIDE / Math.max(bitmap.width, bitmap.height));
    const canvas = el('canvas');
    canvas.width = Math.round(bitmap.width * k);
    canvas.height = Math.round(bitmap.height * k);
    const paint = canvas.getContext('2d');
    paint.fillStyle = '#ffffff'; // у JPEG нет прозрачности
    paint.fillRect(0, 0, canvas.width, canvas.height);
    paint.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
    bitmap.close();
    const blob = await new Promise((ok) => canvas.toBlob(ok, 'image/jpeg', 0.88));
    if (!blob) throw new Error('Не удалось обработать фото');
    return new File([blob], 'story.jpg', { type: 'image/jpeg' });
  }

  function compose() {
    let file = null;
    let bg = 0;
    let url = null;
    let upload = null;
    const text = el('textarea', { rows: '4', maxlength: '500', placeholder: 'Напишите что-нибудь…', 'aria-label': 'Текст истории' });
    const preview = el('div', { class: 'story-draft' });
    const picker = el('input', { type: 'file', accept: 'image/*,video/mp4,video/webm,video/quicktime', hidden: true });
    const colors = el('div', { class: 'story-colors', role: 'group', 'aria-label': 'Фон' }, BACKGROUNDS.map((c, i) => el('button', {
      type: 'button', style: `background:${c}`, 'aria-label': `Фон ${i + 1}`, onclick: () => { bg = i; paint(); },
    })));
    const pick = el('button', { type: 'button', class: 'btn', onclick: () => (file ? setFile(null) : picker.click()) });
    const post = el('button', { type: 'button', class: 'btn btn-primary', text: 'Опубликовать', onclick: publish });

    function setFile(next) {
      if (url) URL.revokeObjectURL(url);
      file = next;
      url = next ? URL.createObjectURL(next) : null;
      picker.value = '';
      paint();
    }
    function paint() {
      preview.style.background = file ? '#000' : BACKGROUNDS[bg];
      preview.classList.toggle('with-media', Boolean(file));
      preview.replaceChildren(...[file && (file.type.startsWith('video/') ? el('video', { src: url, muted: true, autoplay: true, loop: true, playsinline: true }) : el('img', { src: url, alt: '' })), text].filter(Boolean));
      colors.hidden = Boolean(file);
      [...colors.children].forEach((b, i) => b.setAttribute('aria-pressed', String(i === bg)));
      pick.textContent = file ? 'Убрать файл' : 'Фото или видео';
    }
    async function publish() {
      if (!file && !text.value.trim()) return VG.toast('Добавьте фото, видео или текст');
      post.disabled = pick.disabled = true;
      try {
        let fileId = null;
        if (file) {
          post.textContent = 'Загружаю…';
          upload = net.uploadPlain(await shrink(file), (r) => { post.textContent = `Загружаю ${Math.round(r * 100)}%`; });
          fileId = (await upload.promise).id;
        }
        const { story } = await net.request('story_post', { fileId, text: text.value, bg });
        put(story);
        dialog.close();
        VG.toast('История опубликована на 24 часа');
      } catch (error) {
        if (error.code === 'aborted') return;
        VG.toast(error.name === 'InvalidStateError' ? 'Это фото не открывается, выберите другое' : error.message, 'error');
        post.disabled = pick.disabled = false;
        post.textContent = 'Опубликовать';
      }
    }
    picker.addEventListener('change', () => {
      const next = picker.files[0];
      if (!next) return;
      if (next.size > 50 * 1024 * 1024) return VG.toast('Файл больше 50 МБ', 'error');
      setFile(next);
    });
    paint();
    const dialog = VG.modal({
      title: 'Новая история',
      body: [preview, colors, el('div', { class: 'story-tools' }, pick, picker),
        el('p', { class: 'hint', text: 'Увидят люди, которым вы писали в личных чатах, 24 часа. Истории не зашифрованы, в отличие от личных чатов.' })],
      actions: [post],
      onClose: () => { upload?.abort(); if (url) URL.revokeObjectURL(url); },
    });
    text.focus();
  }

  /* ---------- события ---------- */

  function put(story) {
    stories.set(story.id, story);
    VG.render('stories');
    const label = viewer?.id === story.id && viewer.node.querySelector('.story-views');
    if (label) label.textContent = viewsLabel(story);
  }

  function drop(id) {
    stories.delete(id);
    VG.render('stories');
    if (viewer?.id !== id) return;
    // на место удалённой встаёт следующая
    const list = listOf(viewer.order[viewer.person]);
    if (viewer.index < list.length) show();
    else { viewer.index = list.length - 1; step(1); }
  }

  async function load() {
    try {
      const reply = await net.request('stories', {});
      stories.clear();
      for (const s of reply.stories) stories.set(s.id, s);
      known = true;
    } catch { /* сервер без историй: полосы просто нет */ }
    VG.render('stories');
  }

  function reset() {
    stories.clear();
    known = false;
    VG.clear($('stories'));
    $('stories').hidden = true;
  }

  function init() {
    VG.onRender('stories', render);
    net.on('story', ({ story }) => put(story));
    net.on('story_deleted', ({ id }) => drop(id));
    setInterval(() => { if (known) VG.render('stories'); }, 60000); // отжившие уходят сами
  }

  VG.stories = { init, load, reset, shrink };
})(window.VG);

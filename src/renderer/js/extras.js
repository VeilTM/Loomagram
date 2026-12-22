/* Голосовые и кружки, стикеры и GIF, опросы, карточки ссылок, отложенные и исчезающие сообщения. */
'use strict';

(function (VG) {
  const { $, el, icon, iconButton, modal, store, net, storage } = VG;

  const request = (t, params) => net.request(t, params).catch((e) => { VG.toast(e.message, 'error'); throw e; });
  const button = (text, kind, onclick) => el('button', { type: 'button', class: 'btn ' + kind, text, onclick });
  const clock = (seconds) => `${Math.floor(seconds / 60)}:${String(Math.floor(seconds % 60)).padStart(2, '0')}`;

  /* ---------- стикеры: капля «Виби» в разных настроениях ---------- */

  const eyes = 'M36 46v4M64 46v4';
  const smile = 'M34 64q16 14 32 0';
  const STICKERS = {
    hello: ['Привет', eyes + smile + 'M82 40l8-14M86 46l12-6M78 32l2-14'],
    ok: ['Отлично', 'M31 48l5-6 5 6M59 48l5-6 5 6' + smile + 'M76 74l7 8 13-16'],
    love: ['Люблю', 'M36 52l-7-7a4.5 4.5 0 017-5 4.5 4.5 0 017 5zM64 52l-7-7a4.5 4.5 0 017-5 4.5 4.5 0 017 5z' + smile],
    laugh: ['Смешно', 'M30 44l10 5-10 5M70 44l-10 5 10 5M32 62h36q-4 20-18 20t-18-20z'],
    sad: ['Грустно', eyes + 'M36 74q14-14 28 0M30 56q-6 10 0 14t0-14z'],
    angry: ['Злюсь', 'M28 36l16 8M72 36l-16 8' + eyes + 'M36 72h28'],
    wow: ['Ого', 'M36 40a5 7 0 1010 0 5 7 0 10-10 0M54 40a5 7 0 1010 0 5 7 0 10-10 0M42 72a8 10 0 1016 0 8 10 0 10-16 0'],
    party: ['Ура', 'M31 48l5-6 5 6M59 48l5-6 5 6M32 62q18 24 36 0zM14 30l8 6M86 30l-8 6M20 12l4 9M80 12l-4 9'],
    sleep: ['Сплю', 'M30 48q6 5 12 0M58 48q6 5 12 0M44 70h12M74 24h12l-12 12h12M88 8h8l-8 8h8'],
    think: ['Думаю', eyes + 'M38 68l24-5M62 82q10-2 12-12M74 26q10-12 16-2t-8 14v4M82 50v1'],
  };

  function sticker(name, size) {
    const own = VG.packs.show(name);
    if (own) return own;
    const known = STICKERS[name];
    if (!known) return el('span', { class: 'sticker-unknown', text: 'Стикер из новой версии' });
    const ns = 'http://www.w3.org/2000/svg';
    const svg = document.createElementNS(ns, 'svg');
    const path = (d, cls) => {
      const node = document.createElementNS(ns, 'path');
      node.setAttribute('d', d);
      node.setAttribute('class', cls);
      svg.append(node);
    };
    svg.setAttribute('viewBox', '0 0 100 100');
    svg.setAttribute('width', size || 128);
    svg.setAttribute('height', size || 128);
    svg.setAttribute('class', 'sticker sticker-' + name);
    svg.setAttribute('role', 'img');
    svg.setAttribute('aria-label', known[0]);
    path('M50 6C78 6 92 30 92 56c0 26-18 38-42 38S8 82 8 56C8 30 22 6 50 6z', 'body');
    path(known[1], 'face');
    return svg;
  }

  function picker(anchor, onEmoji) {
    const box = el('div', { class: 'picker' });
    const body = el('div', { class: 'picker-body' });
    const tabs = el('div', { class: 'picker-tabs', role: 'tablist' });
    const pages = {
      'Эмодзи': () => VG.EMOJI.map((emoji) => el('button', { type: 'button', class: 'emoji', text: emoji, onclick: () => onEmoji(emoji) })),
      'Стикеры': () => [...Object.keys(STICKERS).map((name) => el('button', {
        type: 'button', class: 'sticker-pick', title: STICKERS[name][0],
        onclick: () => { VG.closePopover(); VG.composer.push({ extra: { sticker: name } }); },
      }, sticker(name, 62))), VG.packs.section((name) => { VG.closePopover(); VG.composer.push({ extra: { sticker: name } }); })],
      'GIF': gifPage,
    };
    const show = (name) => {
      for (const tab of tabs.children) tab.setAttribute('aria-selected', String(tab.textContent === name));
      body.className = 'picker-body ' + (name === 'Эмодзи' ? 'emoji-grid' : 'media-grid');
      body.textContent = '';
      body.append(...pages[name]());
    };
    tabs.append(...Object.keys(pages).map((name) => el('button', { type: 'button', role: 'tab', text: name, onclick: () => show(name) })));
    box.append(tabs, body);
    show('Эмодзи');
    VG.popover(anchor, [box], 'picker-pop');
  }

  /* GIF: свои файлы и сохранённые из переписки. Список хранится на этом компьютере. */
  const gifs = () => storage.get('gifs', []);
  const saveGif = (id) => {
    storage.set('gifs', [id, ...gifs().filter((g) => g !== id)].slice(0, 30));
    VG.toast('GIF сохранена');
  };

  async function sendGif(id) {
    try {
      const response = await fetch(net.fileUrl(id));
      if (!response.ok) throw new Error('gone');
      VG.composer.push({ file: new File([await response.blob()], 'animation.gif', { type: 'image/gif' }) });
    } catch {
      storage.set('gifs', gifs().filter((g) => g !== id));
      VG.toast('Эта GIF уже удалена с сервера', 'error');
    }
  }

  function gifPage() {
    const chooser = el('input', { type: 'file', accept: 'image/gif', hidden: true });
    chooser.addEventListener('change', () => {
      const file = chooser.files[0];
      if (!file) return;
      VG.closePopover();
      if (file.size > net.MAX_UPLOAD) VG.toast('Файл больше 50 МБ', 'error');
      else VG.composer.push({ file });
    });
    return [
      el('button', { type: 'button', class: 'gif-add', onclick: () => chooser.click() }, icon('plus', 24), el('span', { text: 'С компьютера' })),
      chooser,
      ...gifs().map((id) => el('button', { type: 'button', class: 'gif-pick', onclick: () => { VG.closePopover(); sendGif(id); } },
        el('img', { src: net.fileUrl(id), alt: 'GIF', loading: 'lazy' }))),
    ];
  }

  /* ---------- запись голосового и кружка ---------- */

  let recording = null; // {recorder, send}
  let starting = false;

  function stopRecording(send) {
    if (!recording) return;
    recording.send = send;
    if (recording.recorder.state !== 'inactive') recording.recorder.stop();
  }

  async function record(kind) {
    if (recording || starting) return;
    const channelId = store.current;
    const circle = kind === 'circle';
    let stream;
    starting = true;
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        audio: { echoCancellation: true, noiseSuppression: true },
        video: circle ? { width: 384, height: 384, aspectRatio: 1, facingMode: 'user' } : false,
      });
    } catch {
      VG.toast(circle ? 'Нет доступа к камере или микрофону' : 'Нет доступа к микрофону', 'error');
      return;
    } finally {
      starting = false;
    }
    if (store.current !== channelId) {
      stream.getTracks().forEach((t) => t.stop());
      return;
    }
    const type = circle ? 'video/webm' : 'audio/webm';
    const recorder = new MediaRecorder(stream, { mimeType: type, videoBitsPerSecond: 500000, audioBitsPerSecond: 48000 });
    const chunks = [];
    const timeText = el('b', { text: '0:00' });
    const view = circle ? el('video', { class: 'circle-live' }) : null;
    if (view) {
      view.muted = true;
      view.autoplay = true;
      view.srcObject = stream;
    }
    const node = el('div', { class: 'recorder' },
      view,
      el('div', { class: 'recorder-bar' },
        el('i', { class: 'rec-dot' }), timeText,
        el('span', { text: circle ? 'Запись кружка' : 'Запись голосового' }),
        button('Отмена', 'btn-ghost', () => stopRecording(false)),
        button('Отправить', 'btn-primary', () => stopRecording(true))));
    $('composer-wrap').append(node);
    const limit = circle ? 60 : 15 * 60;
    const started = Date.now();
    recording = { recorder, send: false };
    const timer = setInterval(() => {
      const seconds = (Date.now() - started) / 1000;
      timeText.textContent = clock(seconds);
      if (seconds >= limit) stopRecording(true);
      else if (store.current !== channelId || $('screen-app').hidden) stopRecording(false);
    }, 200);
    recorder.ondataavailable = (e) => { if (e.data.size) chunks.push(e.data); };
    recorder.onstop = () => {
      const { send } = recording;
      clearInterval(timer);
      stream.getTracks().forEach((t) => t.stop());
      node.remove();
      recording = null;
      if (!send || store.current !== channelId || !chunks.length) return;
      const file = new File(chunks, circle ? 'circle.webm' : 'voice.webm', { type });
      if (file.size > net.MAX_UPLOAD) {
        VG.toast('Запись получилась больше 50 МБ', 'error');
        return;
      }
      VG.composer.push({ file, extra: { media: kind, duration: Math.min(limit, Math.round((Date.now() - started) / 1000)) } });
    };
    recorder.start(500);
  }

  /* ---------- проигрывание ---------- */

  // Один проигрыватель на всё: сообщения могут перерисовываться, звук не прерывается.
  const audio = new Audio();
  const players = new Set(); // перерисовка кнопок тех голосовых, что сейчас на экране
  let playing = null; // id сообщения

  for (const name of ['timeupdate', 'play', 'pause', 'ended', 'emptied']) {
    audio.addEventListener(name, () => players.forEach((paint) => paint()));
  }

  function voicePlayer(message) {
    const fill = el('i');
    const time = el('span', { class: 'voice-time' });
    const toggle = el('button', { type: 'button', class: 'voice-play', 'aria-label': 'Слушать' });
    const track = el('button', { type: 'button', class: 'voice-track', 'aria-label': 'Перемотать' }, fill);
    const node = el('div', { class: 'voice-msg' }, toggle, track, time);
    const total = () => (Number.isFinite(audio.duration) && audio.duration ? audio.duration : message.duration || 1);
    let shown = false;
    const paint = () => {
      if (node.isConnected) shown = true;
      else if (shown) {
        players.delete(paint);
        return;
      }
      const mine = playing === message.id;
      toggle.textContent = mine && !audio.paused ? '❚❚' : '▶';
      fill.style.width = mine ? `${Math.min(100, (audio.currentTime / total()) * 100)}%` : '0';
      time.textContent = clock(mine && audio.currentTime ? audio.currentTime : message.duration || 0);
    };
    const start = () => {
      const run = () => audio.play().catch(() => VG.toast('Не удалось проиграть запись', 'error'));
      if (playing === message.id) return run();
      playing = message.id;
      if (!message.file.e2e) {
        audio.src = net.fileUrl(message.file.id);
        return run();
      }
      audio.removeAttribute('src');
      return net.blobUrl(message.file).then((url) => {
        if (playing !== message.id) return;
        audio.src = url;
        run();
      }, () => VG.toast('Не удалось проиграть запись', 'error'));
    };
    toggle.addEventListener('click', () => (playing === message.id && !audio.paused ? audio.pause() : start()));
    track.addEventListener('click', (e) => {
      const box = track.getBoundingClientRect();
      const ratio = e.detail ? (e.clientX - box.left) / box.width : 0;
      start();
      const seek = () => { audio.currentTime = ratio * total(); };
      if (audio.readyState > 0) seek();
      else audio.addEventListener('loadedmetadata', seek, { once: true });
    });
    players.add(paint);
    paint();
    return node;
  }

  function circlePlayer(message) {
    const video = net.fileSrc(el('video', { preload: 'metadata', playsinline: '' }), message.file);
    const node = el('button', { type: 'button', class: 'circle-msg', 'aria-label': 'Кружок' },
      video, el('span', { class: 'circle-time', text: clock(message.duration || 0) }));
    node.addEventListener('click', () => {
      if (video.paused) video.play().catch(() => {});
      else video.pause();
    });
    video.addEventListener('play', () => node.classList.add('playing'));
    video.addEventListener('pause', () => node.classList.remove('playing'));
    video.addEventListener('ended', () => { video.currentTime = 0; });
    return node;
  }

  /* ---------- опросы и ссылки ---------- */

  function pollCard(message) {
    const { poll } = message;
    const voters = new Set(poll.options.flatMap((o) => o.userIds)).size;
    return el('div', { class: 'poll' },
      el('strong', { text: poll.question }),
      el('span', { class: 'poll-kind', text: poll.multi ? 'Можно выбрать несколько' : 'Выберите один вариант' }),
      poll.options.map((option, i) => {
        const share = voters ? Math.round((option.userIds.length / voters) * 100) : 0;
        const mine = option.userIds.includes(store.me.id);
        const node = el('button', {
          type: 'button',
          class: 'poll-option' + (mine ? ' mine' : ''),
          'aria-pressed': String(mine),
          title: option.userIds.map((id) => store.user(id).displayName).join(', '),
          onclick: () => request('vote', { messageId: message.id, option: i }).then((r) => { if (r.message) VG.social.patch(message.id, r.message); }).catch(() => {}),
        }, el('span', { class: 'poll-text', text: (mine ? '✓ ' : '') + option.text }), el('b', { text: voters ? `${share}%` : '' }));
        node.style.setProperty('--share', `${share}%`);
        return node;
      }),
      el('span', { class: 'poll-kind', text: voters ? `Проголосовали: ${voters}` : 'Пока никто не голосовал' }));
  }

  function pollDialog() {
    const question = el('input', { type: 'text', maxlength: '200' });
    const rows = el('div', { class: 'poll-rows' });
    const multi = el('input', { type: 'checkbox' });
    const addRow = () => {
      if (rows.children.length >= 10) return;
      rows.append(el('input', { type: 'text', maxlength: '80', placeholder: `Вариант ${rows.children.length + 1}` }));
    };
    addRow();
    addRow();
    const create = button('Создать опрос', 'btn-primary', () => {
      const options = [...rows.children].map((n) => n.value.trim()).filter(Boolean);
      if (!question.value.trim() || options.length < 2) {
        VG.toast('Нужны вопрос и хотя бы два варианта', 'error');
        return;
      }
      dialog.close();
      VG.composer.push({ extra: { poll: { question: question.value.trim(), options, multi: multi.checked } } });
    });
    const dialog = modal({
      title: 'Новый опрос',
      body: [
        el('label', { class: 'field' }, 'Вопрос', question), rows,
        button('Добавить вариант', 'btn-ghost', addRow),
        el('label', { class: 'check-row' }, multi, el('span', { text: 'Можно выбрать несколько' })),
      ],
      actions: [create],
    });
  }

  function linkCard(preview) {
    let host = '';
    try { host = new URL(preview.url).hostname; } catch { return null; }
    return el('a', { class: 'link-card', href: preview.url, target: '_blank', rel: 'noopener noreferrer' },
      el('span', { class: 'link-host', text: host }),
      el('strong', { text: preview.title }),
      preview.description ? el('span', { text: preview.description }) : null);
  }

  /* ---------- отложенные и исчезающие ---------- */

  const TTL = [[0, 'Не удалять'], [5, '5 секунд'], [60, '1 минута'], [3600, '1 час'], [86400, '1 день'], [604800, '1 неделя']];

  function ttlDialog() {
    const draft = store.draft(store.current);
    const list = el('div', { class: 'choice-row' }, TTL.map(([value, text]) => {
      const node = button(text, 'choice', () => {
        draft.ttl = value || null;
        dialog.close();
        VG.composer.paint();
      });
      node.setAttribute('aria-pressed', String((draft.ttl || 0) === value));
      return node;
    }));
    const dialog = modal({
      title: 'Исчезающие сообщения',
      body: [el('p', { class: 'hint', text: 'Новые сообщения будут удаляться у всех через выбранное время. Так будет, пока вы не выключите.' }), list],
    });
  }

  function scheduleDialog() {
    const draft = store.draft(store.current);
    const pad = (n) => String(n).padStart(2, '0');
    const later = new Date(Date.now() + 60 * 60 * 1000);
    const when = el('input', {
      type: 'datetime-local',
      value: `${later.getFullYear()}-${pad(later.getMonth() + 1)}-${pad(later.getDate())}T${pad(later.getHours())}:${pad(later.getMinutes())}`,
    });
    const ok = button('Выбрать время', 'btn-primary', () => {
      const sendAt = new Date(when.value).getTime();
      if (!(sendAt > Date.now())) {
        VG.toast('Выберите время в будущем', 'error');
        return;
      }
      draft.sendAt = sendAt;
      dialog.close();
      VG.composer.paint();
    });
    const dialog = modal({
      title: 'Отправить позже',
      body: [el('p', { class: 'hint', text: 'Сообщение уйдёт в указанное время, даже если вы закроете приложение.' }), el('label', { class: 'field' }, 'Когда', when)],
      actions: [ok],
    });
  }

  function scheduledDialog() {
    const channelId = store.current;
    const list = el('div', { class: 'picker-list' });
    modal({ title: 'Отложенные сообщения', body: [list] });
    const paint = async () => {
      const { items } = await request('scheduled', { channelId });
      list.textContent = '';
      if (!items.length) list.append(el('p', { class: 'list-empty', text: 'Отложенных сообщений нет' }));
      list.append(...items.map((item) => el('div', { class: 'find-row' },
        el('span', { class: 'member-text' },
          el('span', { class: 'nav-name', text: item.text || 'Вложение' }),
          el('span', { class: 'member-sub', text: VG.when(item.sendAt) })),
        iconButton('trash', 'Отменить отправку', () => request('unschedule', { id: item.id }).then(paint).catch(() => {})))));
    };
    paint().catch(() => {});
  }

  function composerMenu(anchor) {
    VG.sidebar.menu(anchor, [
      ['poll', 'Опрос', pollDialog],
      ['clock', 'Отправить позже…', scheduleDialog],
      ['warn', 'Исчезающие сообщения…', ttlDialog],
      ['file', 'Отложенные сообщения', scheduledDialog],
    ]);
  }

  /* ---------- приглашения ---------- */

  async function join(code) {
    try {
      const { channel, voice } = await request('join_invite', { code });
      VG.app.upsertChannel(channel);
      for (const room of voice) store.voice.set(room.channelId, room.participants);
      for (const dialog of document.querySelectorAll('dialog[open]')) dialog.close();
      VG.chat.open(channel.id);
    } catch { /* причина уже показана */ }
  }

  async function invite(channel) {
    let code;
    try {
      ({ code } = await request('chat_invite', { channelId: channel.id }));
    } catch {
      return;
    }
    const text = `vg+${code}`;
    const dialog = modal({
      title: 'Приглашение',
      body: [
        el('p', { class: 'hint', text: 'Отправьте этот код человеку. Он вступит, если нажмёт на код в сообщении или вставит его в поиск.' }),
        el('div', { class: 'copy-row' }, el('code', { text }), button('Копировать', 'btn-primary', async () => { if (await VG.copy(text)) VG.toast('Скопировано'); })),
      ],
      actions: [button('Отозвать и выдать новый', 'btn-ghost', async () => {
        try {
          await request('chat_invite', { channelId: channel.id, reset: true });
        } catch {
          return;
        }
        dialog.close();
        invite(channel);
      })],
    });
  }

  function init() {
    $('btn-voice').addEventListener('click', () => record('voice'));
    $('btn-circle').addEventListener('click', () => record('circle'));
    $('btn-extra').addEventListener('click', (e) => composerMenu(e.currentTarget));
  }

  VG.extras = {
    init, picker, sticker, voicePlayer, circlePlayer, pollCard, linkCard, join, invite, saveGif, TTL,
    stopRecording: () => stopRecording(false),
  };
})(window.VG);

/* Поле ввода: черновики, ответы, редактирование, вложения, очередь отправки, «печатает». */
'use strict';

(function (VG) {
  const { $, el, icon, iconButton, store, net } = VG;

  const MAX_FILES = 10;
  const TYPING_EVERY = 3000;
  const input = () => $('input');
  const busy = new Set(); // каналы, в которых очередь сейчас отправляется
  let lastTyping = 0;
  let boundChannel = null; // чей черновик сейчас в поле

  const draft = () => (boundChannel === null ? null : store.draft(boundChannel));

  function save() {
    const d = draft();
    if (d) d.text = input().value;
  }

  function restore() {
    boundChannel = store.current;
    const d = draft();
    input().value = d?.text || '';
    lastTyping = 0;
    paint();
  }

  function focus() {
    if (!document.querySelector('dialog[open]')) input().focus({ preventScroll: true });
  }

  function resize() {
    const box = input();
    box.style.height = 'auto';
    if (box.scrollHeight) box.style.height = Math.min(box.scrollHeight, 180) + 'px';
    const length = box.value.length;
    $('counter').hidden = length < 3500;
    $('counter').textContent = `${length}/4000`;
    const d = draft();
    $('btn-send').disabled = !box.value.trim() && !d?.files.length && !d?.editing;
  }

  function paint() {
    const d = draft();
    const context = $('composer-context');
    const files = $('composer-files');
    context.textContent = '';
    files.textContent = '';
    const channel = store.channel();
    input().placeholder = !channel ? '' : store.isSaved(channel) ? 'Заметка для себя' : 'Сообщение';

    context.hidden = !(d?.editing || d?.replyTo);
    if (d?.editing) {
      context.append(icon('edit', 15), el('span', { class: 'context-text', text: 'Редактирование сообщения' }),
        iconButton('close', 'Отменить (Esc)', cancelContext, 'small'));
    } else if (d?.replyTo) {
      context.append(icon('reply', 15), el('span', { class: 'context-text' },
        el('strong', { text: `Ответ для ${store.user(d.replyTo.userId).displayName}: ` }), d.replyTo.text),
      iconButton('close', 'Отменить (Esc)', cancelContext, 'small'));
    }

    const list = d && !d.editing ? d.files : [];
    files.hidden = !list.length;
    for (const item of list) {
      files.append(el('div', { class: 'chip' },
        item.preview ? el('img', { src: item.preview, alt: '' }) : icon('file', 22),
        el('span', { class: 'file-text' },
          el('span', { class: 'file-name', text: item.file.name }),
          el('span', { class: 'file-size', text: VG.fileSize(item.file.size) })),
        iconButton('close', 'Убрать файл', () => {
          if (item.preview) URL.revokeObjectURL(item.preview);
          d.files.splice(d.files.indexOf(item), 1);
          paint();
        }, 'small')));
    }
    $('btn-attach').disabled = Boolean(d?.editing);
    for (const id of ['btn-voice', 'btn-circle', 'btn-extra']) $(id).disabled = Boolean(d?.editing);
    paintNotes(d);
    resize();
  }

  // Напоминание, что сообщение уйдёт не сейчас или не навсегда.
  function paintNotes(d) {
    const box = $('composer-notes');
    box.textContent = '';
    const note = (text, off) => box.append(el('div', { class: 'composer-note' }, el('span', { text }), iconButton('close', 'Отменить', off, 'small')));
    if (d?.sendAt) note(`Отправится: ${VG.when(d.sendAt)}`, () => { d.sendAt = null; paint(); });
    if (d?.ttl) note(`Исчезающие сообщения: ${VG.extras.TTL.find(([v]) => v === d.ttl)[1]}`, () => { d.ttl = null; paint(); });
  }

  // Стикер, опрос, запись или GIF уходят сразу, не трогая набранный текст.
  function push({ file, extra }) {
    const d = draft();
    const channel = store.channel();
    if (!d || d.editing || !channel || !store.canPost(channel)) return;
    enqueue(boundChannel, d, { text: '', file: file || null, extra });
    d.replyTo = null;
    d.sendAt = null;
    paint();
    VG.render('feed');
    VG.flush();
    VG.chat.toBottom();
    pump(boundChannel);
  }

  // Текст в любой чат, не открывая его и не трогая черновик (ответ на историю).
  function send(channelId, text) {
    enqueue(channelId, {}, { text });
    VG.render('feed');
    pump(channelId);
  }

  function enqueue(channelId, d, { text, file, extra, first = true }) {
    store.outbox.push({
      nonce: crypto.randomUUID(),
      channelId,
      text,
      file,
      extra: { ...extra, ...(d.ttl ? { ttl: d.ttl } : null), ...(d.sendAt ? { sendAt: d.sendAt } : null) },
      replyTo: first ? d.replyTo?.id ?? null : null,
      status: 'queued',
      progress: 0,
    });
  }

  function cancelContext() {
    const d = draft();
    if (!d) return false;
    if (d.editing) {
      input().value = d.editing.previous;
      d.editing = null;
    } else if (d.replyTo) {
      d.replyTo = null;
    } else {
      return false;
    }
    paint();
    focus();
    return true;
  }

  function reply(message) {
    const d = draft();
    if (!d) return;
    if (d.editing) cancelContext();
    d.replyTo = { id: message.id, userId: message.userId, text: store.preview(message) };
    paint();
    focus();
  }

  function edit(message) {
    const d = draft();
    if (!d) return;
    const previous = d.editing ? d.editing.previous : input().value;
    d.editing = { id: message.id, text: message.text, previous };
    d.replyTo = null;
    input().value = message.text;
    paint();
    focus();
    input().setSelectionRange(message.text.length, message.text.length);
  }

  // Сообщение, на которое отвечают или которое правят, удалили.
  function forget(messageId) {
    for (const d of store.drafts.values()) {
      if (d.replyTo?.id === messageId) d.replyTo = null;
      if (d.editing?.id === messageId) {
        if (d === draft()) input().value = d.editing.previous;
        else d.text = d.editing.previous;
        d.editing = null;
      }
    }
    if (draft()) paint();
  }

  function addFiles(list) {
    const d = draft();
    const channel = store.channel();
    if (!d || !channel || !store.canPost(channel)) return;
    if (d.editing) {
      VG.toast('Сначала закончите редактирование');
      return;
    }
    for (const file of list) {
      if (d.files.length >= MAX_FILES) {
        VG.toast(`За раз можно прикрепить не больше ${MAX_FILES} файлов`, 'error');
        break;
      }
      if (file.size > net.MAX_UPLOAD) {
        VG.toast(`«${file.name}» больше 50 МБ`, 'error');
        continue;
      }
      if (!file.size) {
        VG.toast(`«${file.name}» пустой или это папка`, 'error');
        continue;
      }
      const preview = /^image\/(png|jpe?g|gif|webp|bmp|avif)$/.test(file.type) ? URL.createObjectURL(file) : null;
      d.files.push({ file, preview });
    }
    paint();
    focus();
  }

  async function submit() {
    const d = draft();
    const channelId = boundChannel;
    if (!d) return;
    const text = input().value.trim();

    if (d.editing) {
      const editing = d.editing;
      if (!text) {
        VG.toast('Текст не может быть пустым. Чтобы убрать сообщение, удалите его');
        return;
      }
      if (text === editing.text) {
        cancelContext();
        return;
      }
      try {
        await net.request('edit', { messageId: editing.id, text });
      } catch (error) {
        VG.toast(error.message, 'error');
        return;
      }
      if (d.editing !== editing) return;
      d.editing = null;
      if (boundChannel === channelId) {
        input().value = editing.previous;
        paint();
      } else {
        d.text = editing.previous;
      }
      return;
    }

    if (!text && !d.files.length) return;
    const files = d.files.splice(0);
    const count = Math.max(1, files.length);
    for (let i = 0; i < count; i += 1) {
      if (files[i]?.preview) URL.revokeObjectURL(files[i].preview);
      enqueue(channelId, d, { text: i === 0 ? text : '', file: files[i]?.file || null, first: i === 0 });
    }
    d.replyTo = null;
    d.sendAt = null;
    d.text = '';
    input().value = '';
    lastTyping = 0;
    store.unreadMarker = null;
    paint();
    VG.render('feed');
    VG.flush();
    VG.chat.toBottom();
    pump(channelId);
  }

  // Отправляет очередь канала по порядку; без связи сообщения ждут.
  async function pump(channelId) {
    if (busy.has(channelId)) return;
    busy.add(channelId);
    try {
      for (;;) {
        const item = store.outbox.find((i) => i.channelId === channelId && i.status === 'queued');
        if (!item || net.status !== 'online') break;
        await deliver(item);
        if (item.status === 'queued') break;
      }
    } finally {
      busy.delete(channelId);
    }
  }

  async function deliver(item) {
    let requested = false;
    try {
      if (item.file && !item.fileId) {
        item.status = 'uploading';
        VG.render('feed');
        item.upload = net.upload(item.file, (ratio) => {
          item.progress = ratio;
          if (item.statusNode) item.statusNode.textContent = `загружается ${Math.round(ratio * 100)}%`;
        }, item.channelId);
        item.fileId = (await item.upload.promise).id;
        item.upload = null;
      }
      if (item.cancelled) return;
      item.status = 'sending';
      VG.render('feed');
      const data = { channelId: item.channelId, text: item.text, nonce: item.nonce };
      if (item.fileId) data.fileId = item.fileId;
      if (item.replyTo) data.replyTo = item.replyTo;
      Object.assign(data, item.extra);
      const url = /https?:\/\/[^\s<>"']*[^\s<>"'.,;:!?)\]»]/.exec(item.text)?.[0];
      if (url) data.preview = await window.vibegram.linkPreview(url).catch(() => null);
      if (item.cancelled) return;
      requested = true;
      const reply = await net.request('send', data);
      if (reply.scheduled) {
        drop(item);
        VG.toast(`Отправится ${VG.when(reply.scheduled.sendAt)}`);
      } else {
        VG.app.receiveMessage(reply.message, item.nonce);
      }
    } catch (error) {
      item.upload = null;
      if (item.cancelled || error.code === 'aborted') return;
      // 'offline' бросается до отправки; обрыв во время загрузки файла тоже значит, что сообщение не уходило
      if (error.code === 'offline' || (!requested && net.status !== 'online')) {
        item.status = 'queued';
      } else {
        item.status = 'failed';
        item.error = error.code === 'lost' || error.code === 'timeout'
          ? 'связь прервалась, проверьте, дошло ли оно'
          : error.message;
      }
      VG.render('feed');
    }
  }

  function drop(item) {
    const index = store.outbox.indexOf(item);
    if (index >= 0) store.outbox.splice(index, 1);
    VG.render('feed');
  }

  function cancel(item) {
    item.cancelled = true;
    item.upload?.abort();
    drop(item);
  }

  function retry(item) {
    item.status = 'queued';
    item.error = '';
    VG.render('feed');
    pump(item.channelId);
  }

  function flush() {
    new Set(store.outbox.map((i) => i.channelId)).forEach(pump);
  }

  function typing() {
    const channel = store.channel();
    if (!channel || draft()?.editing || !input().value.trim() || store.isSaved(channel)) return;
    const now = Date.now();
    if (now - lastTyping < TYPING_EVERY || net.status !== 'online') return;
    lastTyping = now;
    net.request('typing', { channelId: channel.id }).catch(() => {});
  }

  function insert(text) {
    const box = input();
    box.setRangeText(text, box.selectionStart, box.selectionEnd, 'end');
    resize();
    focus();
  }

  function editLast() {
    const list = store.cache.get(boundChannel)?.list || [];
    for (let i = list.length - 1; i >= 0; i -= 1) {
      if (list[i].userId === store.me.id && list[i].text) {
        edit(list[i]);
        return;
      }
    }
  }

  function init() {
    const box = input();
    box.addEventListener('input', () => { resize(); typing(); });
    box.addEventListener('keydown', (e) => {
      if (e.isComposing) return;
      if (e.key === 'Enter' && !e.shiftKey) {
        e.preventDefault();
        submit();
      } else if (e.key === 'ArrowUp' && !box.value && !draft()?.editing) {
        e.preventDefault();
        editLast();
      }
    });
    $('btn-send').addEventListener('click', () => { submit(); focus(); });
    $('btn-emoji').addEventListener('click', (e) => VG.extras.picker(e.currentTarget, insert));
    $('btn-attach').addEventListener('click', () => $('file-input').click());
    $('file-input').addEventListener('change', (e) => {
      addFiles([...e.target.files]);
      e.target.value = '';
    });

    document.addEventListener('paste', (e) => {
      if ($('screen-app').hidden || document.querySelector('dialog[open]')) return;
      const files = [...(e.clipboardData?.files || [])];
      if (!files.length) return;
      e.preventDefault();
      addFiles(files);
    });

    // Перетаскивание. Без preventDefault окно открыло бы брошенный файл вместо приложения.
    const hasFiles = (e) => [...(e.dataTransfer?.types || [])].includes('Files');
    const veil = $('drop-veil');
    let depth = 0;
    const main = $('main');
    const reset = () => { depth = 0; veil.hidden = true; };
    window.addEventListener('dragover', (e) => e.preventDefault());
    window.addEventListener('drop', (e) => { e.preventDefault(); reset(); });
    window.addEventListener('dragend', reset);
    main.addEventListener('dragenter', (e) => {
      if (!hasFiles(e) || $('composer-wrap').hidden) return;
      depth += 1;
      veil.hidden = false;
    });
    main.addEventListener('dragleave', (e) => {
      if (!hasFiles(e)) return;
      depth -= 1;
      if (depth <= 0) reset();
    });
    main.addEventListener('drop', (e) => {
      e.preventDefault();
      reset();
      addFiles([...(e.dataTransfer?.files || [])]);
    });
  }

  function reset() {
    boundChannel = null;
    input().value = '';
    paint();
  }

  VG.composer = { push, send, init, save, restore, focus, reply, edit, forget, cancelContext, retry, cancel, drop, flush, reset, paint };
})(window.VG);

/* Лента сообщений: история, отрисовка, прочтение, переход к сообщению. */
'use strict';

(function (VG) {
  const { $, el, icon, iconButton, avatar, reconcile, store, net } = VG;

  const GROUP_GAP = 5 * 60 * 1000;
  const IMAGE = /^image\/(png|jpe?g|gif|webp|bmp|avif)$/i;
  const feed = () => $('feed');
  let stick = true; // держаться низа ленты

  const hasText = (channel) => channel && channel.kind !== 'voice';
  const nearBottom = () => feed().scrollHeight - feed().scrollTop - feed().clientHeight < 80;

  function toBottom() {
    stick = true;
    feed().scrollTop = feed().scrollHeight;
    $('jump-down').hidden = true;
  }

  /* ---------- открытие и история ---------- */

  function open(channelId) {
    const channel = store.channels.get(channelId);
    if (!channel) return;
    VG.closePopover();
    const changed = store.current !== channelId;
    if (changed) {
      VG.composer.save();
      store.current = channelId;
      store.unreadMarker = channel.unread > 0 ? channel.lastReadId ?? 0 : null;
      VG.storage.set('channel', channelId);
      VG.clear($('feed-inner'));
      stick = true;
    }
    VG.render('sidebar', 'header', 'feed', 'typing', 'stage', 'right');
    VG.flush();
    if (changed) VG.composer.restore(); // после отрисовки: поле уже видно и измеримо
    if (hasText(channel)) {
      const entry = store.entry(channelId);
      if (!entry.loaded && !entry.loading) loadHistory(channelId);
      else if (changed) {
        const divider = feed().querySelector('.new-divider');
        if (divider) divider.scrollIntoView({ block: 'center' });
        else toBottom();
        stick = nearBottom();
        markRead();
      }
      if (changed) VG.composer.focus();
    }
  }

  async function loadHistory(channelId) {
    const entry = store.entry(channelId);
    if (entry.loading) return;
    entry.loading = true;
    entry.error = '';
    VG.render('feed');
    try {
      const reply = await net.request('history', { channelId, limit: 50 });
      if (store.cache.get(channelId) !== entry) return;
      store.merge(entry, reply.messages);
      entry.hasMore = reply.hasMore;
      entry.loaded = true;
    } catch (error) {
      entry.error = error.message;
    } finally {
      entry.loading = false;
    }
    if (store.current !== channelId || store.cache.get(channelId) !== entry) return;
    VG.render('feed');
    VG.flush();
    const divider = feed().querySelector('.new-divider');
    if (divider) {
      divider.scrollIntoView({ block: 'center' });
      stick = nearBottom();
    } else if (stick) toBottom();
    markRead();
  }

  // -> false, если подгрузить не удалось
  async function loadOlder(channelId) {
    const entry = store.cache.get(channelId);
    if (!entry || !entry.loaded || !entry.hasMore || entry.loading || !entry.list.length) return false;
    entry.loading = true;
    VG.render('feed');
    let ok = true;
    try {
      const reply = await net.request('history', { channelId, before: entry.list[0].id, limit: 100 });
      if (store.cache.get(channelId) !== entry) return false;
      store.merge(entry, reply.messages);
      entry.hasMore = reply.hasMore;
    } catch (error) {
      ok = false;
      if (error.code === 'server') VG.toast(error.message, 'error');
    } finally {
      entry.loading = false;
    }
    if (store.current === channelId) {
      const box = feed();
      const fromBottom = box.scrollHeight - box.scrollTop;
      VG.render('feed');
      VG.flush();
      box.scrollTop = box.scrollHeight - fromBottom;
    }
    return ok;
  }

  // После переподключения: догрузить всё пропущенное в открытом канале, остальное забыть.
  async function catchUp() {
    const channelId = store.current;
    const channel = store.channel();
    for (const id of [...store.cache.keys()]) if (id !== channelId) store.cache.delete(id);
    if (!hasText(channel)) return;
    const entry = store.cache.get(channelId);
    if (!entry || !entry.loaded) {
      store.cache.delete(channelId);
      loadHistory(channelId);
      return;
    }
    try {
      const lastKnown = entry.list.length ? entry.list[entry.list.length - 1].id : 0;
      let reply = await net.request('history', { channelId, limit: 100 });
      let fresh = reply.messages;
      let pages = 1;
      while (reply.hasMore && fresh.length && fresh[0].id > lastKnown && pages < 10) {
        reply = await net.request('history', { channelId, before: fresh[0].id, limit: 100 });
        fresh = reply.messages.concat(fresh);
        pages += 1;
      }
      if (store.cache.get(channelId) !== entry) return;
      const overlaps = fresh.length && fresh[0].id <= lastKnown;
      // Всё, что новее начала свежей выборки, берём только из неё: так уходят и удалённые.
      entry.list = overlaps ? entry.list.filter((m) => m.id < fresh[0].id) : [];
      if (!entry.list.length) entry.hasMore = reply.hasMore;
      store.merge(entry, fresh);
      VG.render('feed');
      VG.flush();
      if (stick) toBottom();
      markRead();
    } catch (error) {
      if (error.code === 'server') VG.toast(error.message, 'error');
    }
  }

  async function jumpTo(channelId, messageId) {
    open(channelId);
    const entry = store.entry(channelId);
    for (let i = 0; i < 100 && (entry.loading || !entry.loaded); i += 1) {
      if (entry.error) return;
      await new Promise((r) => setTimeout(r, 100));
    }
    while (store.current === channelId && entry.hasMore && entry.list.length && entry.list[0].id > messageId) {
      if (!(await loadOlder(channelId))) break;
    }
    if (store.current !== channelId) return;
    VG.render('feed');
    VG.flush();
    const node = feed().querySelector(`[data-mid="${Number(messageId)}"]`);
    if (!node) {
      VG.toast('Сообщение не найдено — возможно, его удалили');
      return;
    }
    stick = false;
    node.scrollIntoView({ block: 'center' });
    node.classList.remove('flash');
    void node.offsetWidth;
    node.classList.add('flash');
  }

  /* ---------- прочтение ---------- */

  function isWatching(channelId) {
    return store.current === channelId && document.hasFocus() && !document.hidden && nearBottom();
  }

  function markRead() {
    const channel = store.channel();
    if (!hasText(channel) || net.status !== 'online' || !isWatching(channel.id)) return;
    const list = store.cache.get(channel.id)?.list;
    if (!list?.length) return;
    const last = list[list.length - 1].id;
    const changed = channel.unread > 0 || (channel.lastReadId || 0) < last;
    if (!changed) return;
    channel.unread = 0;
    channel.lastReadId = last;
    net.request('read', { channelId: channel.id, messageId: last }).catch(() => {});
    VG.render('sidebar');
    VG.app.updateBadge();
  }

  /* ---------- действия над сообщением ---------- */

  function react(message, emoji) {
    net.request('react', { messageId: message.id, emoji }).catch((e) => VG.toast(e.message, 'error'));
  }

  async function remove(message) {
    const text = store.preview(message);
    if (!(await VG.confirmDialog('Удалить сообщение?', `«${text}» исчезнет у всех участников.`, 'Удалить'))) return;
    net.request('delete', { messageId: message.id }).catch((e) => VG.toast(e.message, 'error'));
  }

  /* ---------- отрисовка ---------- */

  function lightbox(file) {
    const url = net.fileUrl(file.id);
    VG.modal({
      title: file.name,
      wide: true,
      body: el('img', { class: 'lightbox', src: url, alt: file.name }),
      actions: [el('a', { class: 'btn', href: url, target: '_blank', rel: 'noopener', download: file.name, text: 'Скачать' })],
    });
  }

  function fileCard(file) {
    return el('a', { class: 'file-card', href: net.fileUrl(file.id), target: '_blank', rel: 'noopener', download: file.name },
      icon('file', 26),
      el('span', { class: 'file-text' },
        el('span', { class: 'file-name', text: file.name }),
        el('span', { class: 'file-size', text: VG.fileSize(file.size) })),
      icon('download'));
  }

  function attachment(file) {
    const mime = file.mime || '';
    const url = net.fileUrl(file.id);
    if (IMAGE.test(mime)) {
      const img = el('img', { src: url, alt: file.name, loading: 'lazy' });
      const button = el('button', { type: 'button', class: 'image', title: file.name, onclick: () => lightbox(file) }, img);
      img.addEventListener('error', () => button.replaceWith(fileCard(file)));
      return button;
    }
    if (mime.startsWith('video/')) return el('div', { class: 'media' }, el('video', { src: url, controls: true, preload: 'metadata' }), fileCard(file));
    if (mime.startsWith('audio/')) return el('div', { class: 'media' }, el('audio', { src: url, controls: true, preload: 'metadata' }), fileCard(file));
    return fileCard(file);
  }

  function quote(replyTo, channelId) {
    const author = store.user(replyTo.userId);
    const node = el('button', {
      type: 'button',
      class: 'quote',
      onclick: () => (replyTo.deleted ? null : jumpTo(channelId, replyTo.id)),
    },
    el('strong', { text: author.displayName }),
    el('span', { text: replyTo.deleted ? 'Сообщение удалено' : replyTo.text ? replyTo.text.replace(/\s+/g, ' ').slice(0, 140) : 'Вложение' }));
    node.style.setProperty('--c', author.color);
    return node;
  }

  function reactions(message) {
    if (!message.reactions?.length) return null;
    return el('div', { class: 'reactions' }, message.reactions.map((r) => el('button', {
      type: 'button',
      class: 'reaction' + (r.userIds.includes(store.me.id) ? ' mine' : ''),
      title: r.userIds.map((id) => store.user(id).displayName).join(', '),
      onclick: () => react(message, r.emoji),
    }, el('span', { text: r.emoji }), el('b', { text: String(r.userIds.length) }))));
  }

  function actions(message) {
    const own = message.userId === store.me.id;
    return el('div', { class: 'msg-actions' },
      iconButton('smile', 'Реакция', (e) => VG.emojiPicker(e.currentTarget, (emoji) => react(message, emoji)), 'small'),
      iconButton('reply', 'Ответить', () => VG.composer.reply(message), 'small'),
      own ? iconButton('edit', 'Изменить', () => VG.composer.edit(message), 'small') : null,
      store.canDeleteMessage(message) ? iconButton('trash', 'Удалить', () => remove(message), 'small') : null);
  }

  function messageNode(message, grouped) {
    const author = store.user(message.userId);
    const own = message.userId === store.me.id;
    const open = (e) => VG.sidebar.userCard(author.id, e.currentTarget);
    const name = el('button', { type: 'button', class: 'msg-author', text: author.displayName, onclick: open });
    name.style.color = author.color;
    return el('article', { class: 'msg' + (grouped ? ' grouped' : '') + (own ? ' own' : ''), dataset: { mid: message.id } },
      el('div', { class: 'msg-gutter' }, grouped
        ? el('time', { class: 'hover-time', text: VG.time(message.createdAt) })
        : el('button', { type: 'button', class: 'avatar-btn', title: author.displayName, onclick: open }, avatar(author, { size: 38 }))),
      el('div', { class: 'msg-body' },
        grouped ? null : el('div', { class: 'msg-head' }, name,
          el('time', { text: VG.time(message.createdAt), title: new Date(message.createdAt).toLocaleString('ru-RU') })),
        el('div', { class: 'bubble' },
          message.replyTo ? quote(message.replyTo, message.channelId) : null,
          message.text ? el('div', { class: 'msg-text' }, VG.linkify(message.text),
            message.editedAt ? el('span', { class: 'edited', text: ' (изменено)', title: new Date(message.editedAt).toLocaleString('ru-RU') }) : null) : null,
          message.file ? attachment(message.file) : null),
        reactions(message)),
      actions(message));
  }

  function outboxNode(item) {
    const label = {
      queued: net.status === 'online' ? 'в очереди' : 'отправится, когда вернётся связь',
      uploading: `загружается ${Math.round((item.progress || 0) * 100)}%`,
      sending: 'отправляется…',
      failed: `не отправлено: ${item.error}`,
    }[item.status];
    const status = el('span', { text: label });
    item.statusNode = status;
    return el('article', { class: 'msg own pending ' + item.status },
      el('div', { class: 'msg-gutter' }, avatar(store.me, { size: 38 })),
      el('div', { class: 'msg-body' },
        el('div', { class: 'bubble' },
          item.text ? el('div', { class: 'msg-text', text: item.text }) : null,
          item.file ? el('div', { class: 'file-card' }, icon('file', 26),
            el('span', { class: 'file-text' },
              el('span', { class: 'file-name', text: item.file.name }),
              el('span', { class: 'file-size', text: VG.fileSize(item.file.size) }))) : null),
        el('div', { class: 'pending-status' }, status,
          item.status === 'failed' ? el('button', { type: 'button', class: 'link-btn', text: 'Повторить', onclick: () => VG.composer.retry(item) }) : null,
          item.status === 'sending' ? null : el('button', { type: 'button', class: 'link-btn', text: item.status === 'failed' ? 'Убрать' : 'Отменить', onclick: () => VG.composer.cancel(item) }))));
  }

  const note = (key, sig, make) => ({ key, sig, make });

  function emptyState(title, text, button) {
    return el('div', { class: 'empty' }, el('h3', { text: title }), text ? el('p', { text }) : null, button || null);
  }

  function renderFeed() {
    const channel = store.channel();
    const inner = $('feed-inner');
    const textual = hasText(channel);
    $('feed-wrap').hidden = !textual;
    $('composer-wrap').hidden = !textual;
    $('main').classList.toggle('voice-only', channel?.kind === 'voice');
    inner.classList.toggle('dm', channel?.kind === 'dm');
    if (!textual) return;

    const entry = store.entry(channel.id);
    const wasBottom = stick;
    const items = [];

    if (!entry.loaded) {
      if (entry.error) {
        items.push(note('error', entry.error, () => emptyState('История не загрузилась', entry.error,
          el('button', { type: 'button', class: 'btn', text: 'Повторить', onclick: () => loadHistory(channel.id) }))));
      } else {
        items.push(note('loading', 'x', () => el('div', { class: 'skeleton', 'aria-label': 'Загрузка' },
          el('div'), el('div'), el('div'), el('div'))));
      }
    } else {
      if (entry.hasMore) {
        items.push(note('more', String(entry.loading), () => el('button', {
          type: 'button',
          class: 'link-btn more',
          text: entry.loading ? 'Загружаю…' : 'Показать ранние сообщения',
          onclick: () => loadOlder(channel.id),
        })));
      } else if (entry.list.length) {
        items.push(note('start', store.title(channel), () => el('div', { class: 'history-start', text: `Начало переписки: ${store.title(channel)}` })));
      }

      let previous = null;
      let dividerPlaced = false;
      for (const message of entry.list) {
        const newDay = !previous || VG.dayKey(previous.createdAt) !== VG.dayKey(message.createdAt);
        if (newDay) {
          const label = VG.day(message.createdAt);
          items.push(note('day' + message.id, label, () => el('div', { class: 'day' }, el('span', { text: label }))));
        }
        const isNew = !dividerPlaced && store.unreadMarker !== null && message.id > store.unreadMarker && message.userId !== store.me.id;
        if (isNew) {
          dividerPlaced = true;
          items.push(note('new', 'x', () => el('div', { class: 'new-divider' }, el('span', { text: 'Новые' }))));
        }
        const grouped = !newDay && !isNew && previous.userId === message.userId && !message.replyTo
          && message.createdAt - previous.createdAt < GROUP_GAP;
        const author = store.user(message.userId);
        items.push({
          key: 'm' + message.id,
          sig: JSON.stringify([message.text, message.editedAt, message.reactions, message.replyTo, message.file?.id, grouped,
            author.displayName, author.color, author.avatarFileId, store.canDeleteMessage(message), net.endpoint?.url,
            message.replyTo ? store.user(message.replyTo.userId).displayName : '']),
          make: () => messageNode(message, grouped),
        });
        previous = message;
      }
    }

    for (const item of store.outbox) {
      if (item.channelId !== channel.id) continue;
      items.push({ key: 'o' + item.nonce, sig: JSON.stringify([item.status, item.error, net.status === 'online']), make: () => outboxNode(item) });
    }

    if (entry.loaded && !entry.list.length && !store.outbox.some((i) => i.channelId === channel.id)) {
      const saved = store.isSaved(channel);
      items.push(note('empty', String(saved), () => emptyState(
        saved ? 'Ваше личное хранилище' : 'Здесь пока тихо',
        saved ? 'Сохраняйте сюда заметки, ссылки и файлы. Видите их только вы.' : 'Напишите первое сообщение или перетащите сюда файл.',
      )));
    }

    reconcile(inner, items);
    if (wasBottom) feed().scrollTop = feed().scrollHeight;
  }

  function renderHeader() {
    const channel = store.channel();
    const title = $('chat-title');
    const actionsBox = $('chat-actions');
    title.textContent = '';
    actionsBox.textContent = '';
    if (!channel) return;
    let sub = '';
    if (channel.kind === 'dm' && !store.isSaved(channel)) {
      const peer = store.dmPeer(channel);
      title.append(avatar(peer, { size: 30, presence: true }));
      sub = peer.online ? 'в сети' : 'не в сети';
    } else {
      title.append(channel.kind === 'dm' ? icon('star') : icon(channel.kind === 'voice' ? 'volume' : 'hash'));
    }
    title.append(el('h1', { text: store.title(channel) }), el('span', { class: 'chat-sub', text: sub }));

    const inThisCall = VG.voice.channelId === channel.id;
    if (channel.kind === 'dm' && !store.isSaved(channel) && !inThisCall) {
      actionsBox.append(iconButton('phone', 'Позвонить', () => VG.voice.join(channel.id)));
    }
    if (channel.kind === 'voice' && !inThisCall) {
      actionsBox.append(el('button', { type: 'button', class: 'btn btn-primary', text: 'Войти в голосовой', onclick: () => VG.voice.join(channel.id) }));
    }
    actionsBox.append(
      iconButton('search', 'Поиск (Ctrl+F)', () => VG.search.toggle(), store.panel === 'search' ? 'active' : ''),
      iconButton('users', 'Участники', () => VG.app.togglePanel('members'), store.panel === 'members' ? 'active' : ''),
    );
  }

  function renderTyping() {
    const map = store.typing.get(store.current);
    const names = map ? [...map.keys()].map((id) => store.user(id).displayName) : [];
    let text = '';
    if (names.length === 1) text = `${names[0]} печатает…`;
    else if (names.length === 2) text = `${names[0]} и ${names[1]} печатают…`;
    else if (names.length > 2) text = 'Несколько человек печатают…';
    $('typing').textContent = text;
  }

  function init() {
    feed().addEventListener('scroll', () => {
      stick = nearBottom();
      $('jump-down').hidden = feed().scrollHeight - feed().scrollTop - feed().clientHeight < 400;
      if (feed().scrollTop < 150) loadOlder(store.current);
      if (stick) markRead();
    });
    // Картинки и видео меняют высоту уже после отрисовки.
    const keep = new ResizeObserver(() => { if (stick) feed().scrollTop = feed().scrollHeight; });
    keep.observe($('feed-inner'));
    keep.observe(feed());
    $('jump-down').addEventListener('click', () => { toBottom(); markRead(); });
  }

  VG.onRender('feed', renderFeed);
  VG.onRender('header', renderHeader);
  VG.onRender('typing', renderTyping);
  VG.chat = { init, open, loadHistory, catchUp, jumpTo, markRead, isWatching, toBottom };
})(window.VG);

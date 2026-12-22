/* Лента сообщений: история, отрисовка, прочтение, переход к сообщению. */
'use strict';

(function (VG) {
  const { $, el, icon, iconButton, avatar, reconcile, store, net } = VG;

  const GROUP_GAP = 5 * 60 * 1000;
  const IMAGE = /^image\/(png|jpe?g|gif|webp|bmp|avif)$/i;
  const feed = () => $('feed');
  let stick = true; // держаться низа ленты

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
    VG.sidebar.closeDrawer();
    VG.social.close();
    const changed = store.current !== channelId;
    // Список переключается на ту папку, где лежит открытый чат.
    if (store.space !== null && !store.inSpace(store.space).includes(channel)) store.space = null;
    if (changed) {
      VG.composer.save();
      store.current = channelId;
      store.unreadMarker = channel.unread > 0 ? channel.lastReadId ?? 0 : null;
      VG.storage.set('channel', channelId);
      VG.clear($('feed-inner'));
      stick = true;
      const inner = $('feed-inner');
      inner.classList.remove('swap');
      void inner.offsetWidth; // перезапустить появление
      inner.classList.add('swap');
    }
    VG.render('rail', 'sidebar', 'header', 'feed', 'typing', 'stage', 'right');
    VG.flush();
    if (changed) VG.composer.restore(); // после отрисовки: поле уже видно и измеримо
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
    if (!channel) return;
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
    // list-view — телефон показывает список чатов, переписки на экране нет
    return store.current === channelId && !VG.social.visible() && document.hasFocus() && !document.hidden && nearBottom()
      && !(document.body.classList.contains('list-view') && window.matchMedia('(max-width: 700px)').matches);
  }

  function markRead() {
    const channel = store.channel();
    if (!channel || net.status !== 'online' || !isWatching(channel.id)) return;
    const list = store.cache.get(channel.id)?.list;
    if (!list?.length) return;
    const last = list[list.length - 1].id;
    const changed = channel.unread > 0 || (channel.lastReadId || 0) < last;
    if (!changed) return;
    channel.mentions = 0;
    channel.unread = 0;
    channel.lastReadId = last;
    net.request('read', { channelId: channel.id, messageId: last }).catch(() => {});
    VG.render('rail', 'sidebar');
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

  // Ссылка на файл. Расшифрованный скачивается из памяти, поэтому без target: открывать его окном нельзя.
  const fileLink = (file, props, ...children) => net.fileSrc(
    el('a', { ...props, ...(file.e2e ? {} : { target: '_blank', rel: 'noopener' }), download: file.name }, ...children), file, 'href');

  function lightbox(file) {
    VG.modal({
      title: file.name,
      wide: true,
      body: net.fileSrc(el('img', { class: 'lightbox', alt: file.name }), file),
      actions: [fileLink(file, { class: 'btn', text: 'Скачать' })],
    });
  }

  // «Медиа и файлы»: то же окно, что в приложении
  function mediaList(channel) {
    const list = el('div', { class: 'media-list' }, el('p', { text: 'Загрузка…' }));
    const more = el('button', { type: 'button', class: 'btn-ghost', text: 'Показать ещё', hidden: true });
    let before;
    const load = async () => {
      more.disabled = true;
      try {
        const reply = await net.request('media', { channelId: channel.id, before });
        if (!before) list.textContent = '';
        for (const message of reply.messages) {
          before = message.id;
          // у ссылки с точкой на конце linkify возвращает фрагмент: берём из него саму ссылку
          const links = VG.linkify(message.text || '').map((node) => (node.nodeName === '#document-fragment' ? node.firstChild : node)).filter((node) => node.nodeName === 'A');
          list.append(el('div', { class: 'media-item' },
            message.file ? attachment(message.file) : null,
            ...links,
            el('small', { text: VG.when(message.createdAt) })));
        }
        if (!list.childElementCount) list.append(el('p', { text: 'Здесь пока нет фото, файлов и ссылок' }));
        more.hidden = !reply.hasMore;
      } catch (error) {
        VG.toast(error.message, 'error');
      }
      more.disabled = false;
    };
    more.addEventListener('click', load);
    VG.modal({ title: 'Медиа и файлы', wide: true, body: [list, more] });
    load();
  }

  function fileCard(file) {
    return fileLink(file, { class: 'file-card' },
      icon('file', 26),
      el('span', { class: 'file-text' },
        el('span', { class: 'file-name', text: file.name }),
        el('span', { class: 'file-size', text: VG.fileSize(file.size) })),
      icon('download'));
  }

  function attachment(file) {
    const mime = file.mime || '';
    if (IMAGE.test(mime)) {
      const img = net.fileSrc(el('img', { alt: file.name, loading: 'lazy' }), file);
      const button = el('button', { type: 'button', class: 'image', title: file.name, onclick: () => lightbox(file) }, img);
      img.addEventListener('error', () => button.replaceWith(fileCard(file)));
      return button;
    }
    if (mime.startsWith('video/')) return el('div', { class: 'media' }, net.fileSrc(el('video', { controls: true, preload: 'metadata' }), file), fileCard(file));
    if (mime.startsWith('audio/')) return el('div', { class: 'media' }, net.fileSrc(el('audio', { controls: true, preload: 'metadata' }), file), fileCard(file));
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
    el('span', { text: replyTo.deleted ? 'Сообщение удалено' : replyTo.text ? VG.plain(replyTo.text).slice(0, 140) : 'Вложение' }));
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

  const canPin = (channel) => channel.kind === 'dm' || store.canManage(channel);

  function pin(channelId, messageId) {
    net.request('pin', { channelId, messageId }).catch((e) => VG.toast(e.message, 'error'));
  }

  function actions(message) {
    const own = message.userId === store.me.id;
    return el('div', { class: 'msg-actions' },
      iconButton('smile', 'Реакция', (e) => VG.emojiPicker(e.currentTarget, (emoji) => react(message, emoji)), 'small'),
      store.canPost(store.channel()) ? iconButton('reply', 'Ответить', () => VG.composer.reply(message), 'small') : null,
      own && !message.sticker && !message.poll && !message.media ? iconButton('edit', 'Изменить', () => VG.composer.edit(message), 'small') : null,
      store.canDeleteMessage(message) ? iconButton('trash', 'Удалить', () => remove(message), 'small') : null);
  }

  // Меню по правой кнопке мыши появляется там, где щёлкнули.
  function contextMenu(event, message) {
    if (event.target.closest('a, input, video, audio') || String(window.getSelection())) return;
    event.preventDefault();
    const { clientX: x, clientY: y } = event;
    const anchor = {
      getBoundingClientRect: () => ({ top: y, bottom: y, left: x, right: x + 220 }),
      contains: () => false,
    };
    const own = message.userId === store.me.id;
    VG.sidebar.menu(anchor, [
      store.canPost(store.channel()) && ['reply', 'Ответить', () => VG.composer.reply(message)],
      ['smile', 'Реакция', () => VG.emojiPicker(anchor, (emoji) => react(message, emoji))],
      message.text && ['copy', 'Копировать текст', () => VG.copy(message.text)],
      ['send', 'Переслать', () => VG.dialogs.forward(message)],
      canPin(store.channel()) && (store.channel().pinnedMessage?.id === message.id
        ? ['star', 'Открепить', () => pin(message.channelId, null)]
        : ['star', 'Закрепить', () => pin(message.channelId, message.id)]),
      own && !message.sticker && !message.poll && !message.media && ['edit', 'Изменить', () => VG.composer.edit(message)],
      message.file?.mime === 'image/gif' && !message.file.e2e && ['plus', 'Сохранить GIF', () => VG.extras.saveGif(message.file.id)],
      store.canDeleteMessage(message) && ['trash', 'Удалить', () => remove(message), true],
      !own && ['warn', 'Пожаловаться', () => VG.admin.report(message.userId, message), true],
    ]);
  }

  const edited = (message) => (message.editedAt ? 'изменено ' : '');

  // first — начинает серию сообщений одного человека, tail — заканчивает; solo — личный чат без имён и фото.
  function messageNode(message, { first, tail, solo }) {
    const author = store.user(message.userId);
    const own = message.userId === store.me.id;
    const card = (e) => VG.sidebar.userCard(author.id, e.currentTarget);
    let name = null;
    if (first && !own && !solo) {
      name = el('button', { type: 'button', class: 'msg-author', text: author.displayName, onclick: card });
      name.style.color = author.color;
    }
    const meta = el('span', {
      class: 'meta',
      title: new Date(message.editedAt || message.createdAt).toLocaleString('ru-RU'),
      text: edited(message) + VG.time(message.createdAt),
    });
    // Галочки у своих: одна — на сервере, две — прочитано. В «Избранном» читать некому.
    const channel = store.channels.get(message.channelId);
    if (own && channel && !store.isSaved(channel)) {
      const read = message.id <= (channel.peerReadId || 0);
      meta.append(el('span', { class: 'ticks' + (read ? ' seen' : ''), text: read ? '✓✓' : '✓', title: read ? 'Прочитано' : 'Отправлено' }));
    }
    if (message.plain) meta.prepend(el('span', { class: 'unsealed', text: 'не зашифровано ', title: 'Это сообщение сервер может прочитать' }));
    if (typeof message.views === 'number' && message.views > 0) meta.prepend(el('span', { class: 'views', title: 'Просмотры' }, icon('eye', 13), `${message.views} `));
    if (message.expiresAt) meta.prepend(el('span', { title: `Исчезнет ${VG.when(message.expiresAt)}`, text: '⏱ ' }));
    // Время стоит в конце последней строки текста; под вложением — отдельной строкой.
    const inline = Boolean(message.text) && !message.file && !message.reactions?.length && !message.poll && !message.preview;
    const bare = Boolean(message.sticker) || message.media === 'circle';
    return el('article', {
      class: 'msg' + (first ? ' first' : '') + (tail ? ' tail' : '') + (own ? ' own' : '') + (bare ? ' bare' : ''),
      dataset: { mid: message.id },
      oncontextmenu: (e) => contextMenu(e, message),
    },
    own || solo ? null : el('div', { class: 'msg-gutter' }, tail
      ? el('button', { type: 'button', class: 'avatar-btn', title: author.displayName, onclick: card }, avatar(author, { size: 36 }))
      : null),
    el('div', { class: 'bubble' },
      name,
      message.repost ? VG.social.repostLine(message.repost) : message.forwardedFrom ? el('div', { class: 'forwarded', text: `Переслано от ${store.user(message.forwardedFrom).displayName}` }) : null,
      message.replyTo ? quote(message.replyTo, message.channelId) : null,
      message.text ? el('div', { class: 'msg-text' }, VG.format(message.text), inline ? meta : null) : null,
      message.preview ? VG.extras.linkCard(message.preview) : null,
      message.sticker ? VG.extras.sticker(message.sticker) : null,
      message.poll ? VG.extras.pollCard(message) : null,
      message.file ? (message.media === 'voice' ? VG.extras.voicePlayer(message)
        : message.media === 'circle' ? VG.extras.circlePlayer(message) : attachment(message.file)) : null,
      inline ? null : el('div', { class: 'msg-foot' }, reactions(message), meta),
      typeof message.comments === 'number' ? el('button', {
        type: 'button', class: 'comments-line', onclick: () => VG.social.comments(message, store.canManage(channel)),
      }, icon('message', 16), message.comments ? `${message.comments} ${VG.plural(message.comments, 'комментарий', 'комментария', 'комментариев')}` : 'Комментировать') : null,
      actions(message)));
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
    return el('article', { class: 'msg own first tail pending ' + item.status },
      el('div', { class: 'bubble' },
        item.text ? el('div', { class: 'msg-text', text: item.text }) : null,
        item.file ? el('div', { class: 'file-card' }, icon('file', 26),
          el('span', { class: 'file-text' },
            el('span', { class: 'file-name', text: item.file.name }),
            el('span', { class: 'file-size', text: VG.fileSize(item.file.size) }))) : null,
        el('div', { class: 'pending-status' }, status,
          item.status === 'failed' ? el('button', { type: 'button', class: 'link-btn', text: 'Повторить', onclick: () => VG.composer.retry(item) }) : null,
          item.status === 'sending' ? null : el('button', { type: 'button', class: 'link-btn', text: item.status === 'failed' ? 'Убрать' : 'Отменить', onclick: () => VG.composer.cancel(item) }))));
  }

  const note = (key, sig, make) => ({ key, sig, make });

  function emptyState(title, text, button) {
    return el('div', { class: 'empty' }, el('h3', { text: title }), text ? el('p', { text }) : null, button || null);
  }

  // Ни одного чата: предлагаем, с чего начать.
  function welcome() {
    const option = (iconName, title, text, run) => el('button', { type: 'button', class: 'welcome-option', onclick: run },
      el('span', { class: 'welcome-icon' }, icon(iconName, 22)),
      el('span', { class: 'welcome-text' }, el('strong', { text: title }), el('span', { text })));
    return el('div', { class: 'welcome' },
      el('div', { class: 'mark mark-big', 'aria-hidden': 'true' }, el('i'), el('i'), el('i'), el('i')),
      el('h2', { text: 'Пока нет чатов' }),
      el('p', { text: 'С чего начнём?' }),
      option('users', 'Создать группу', 'Переписка и голосовой чат для своих', () => VG.dialogs.createChat('group')),
      option('megaphone', 'Создать канал', 'Пишете вы, остальные читают', () => VG.dialogs.createChat('channel')),
      option('search', 'Найти группу или канал', 'Вступить к тем, что уже есть', () => VG.dialogs.findChats()),
      option('edit', 'Написать сообщение', 'Лично одному человеку', () => VG.dialogs.newDm()));
  }

  // Самое свежее из уже показанного в каждом чате: всплывают только пришедшие после этого.
  const shown = new Map();
  const forget = () => shown.clear();

  function renderFeed() {
    const channel = store.channel();
    const inner = $('feed-inner');
    const writable = Boolean(channel) && store.canPost(channel);
    const closed = store.isClosed(channel);
    $('composer-wrap').hidden = !writable;
    $('blocked-bar').hidden = !closed;
    $('readonly').hidden = !channel || writable || closed;
    inner.classList.toggle('dm', channel?.kind === 'dm' || channel?.kind === 'channel');
    if (!channel) {
      inner.classList.add('center');
      reconcile(inner, [note('nochat', 'x', welcome)]);
      return;
    }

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

      // Сначала размечаем дни, черту «Новые» и серии, чтобы знать, где серия кончается.
      let previous = null;
      let dividerPlaced = false;
      const rows = entry.list.map((message) => {
        const newDay = !previous || VG.dayKey(previous.createdAt) !== VG.dayKey(message.createdAt);
        const isNew = !dividerPlaced && store.unreadMarker !== null && message.id > store.unreadMarker && message.userId !== store.me.id;
        if (isNew) dividerPlaced = true;
        const first = newDay || isNew || previous.userId !== message.userId || Boolean(message.replyTo)
          || message.createdAt - previous.createdAt >= GROUP_GAP;
        previous = message;
        return { message, newDay, isNew, first };
      });

      const latest = shown.get(channel.id);
      rows.forEach(({ message, newDay, isNew, first }, index) => {
        if (newDay) {
          const label = VG.day(message.createdAt);
          items.push(note('day' + message.id, label, () => el('div', { class: 'day' }, el('span', { text: label }))));
        }
        if (isNew) items.push(note('new', 'x', () => el('div', { class: 'new-divider' }, el('span', { text: 'Новые' }))));
        const shape = { first, tail: rows[index + 1]?.first !== false, solo: channel.kind !== 'group' };
        const author = store.user(message.userId);
        items.push({
          key: 'm' + message.id,
          sig: JSON.stringify([message.poll, message.comments, message.views, message.userId === store.me.id && message.id <= (channel.peerReadId || 0), message.text, message.editedAt, message.reactions, message.replyTo, message.file?.id, shape,
            author.displayName, author.color, author.avatarFileId, store.canDeleteMessage(message), net.endpoint?.url,
            message.replyTo ? store.user(message.replyTo.userId).displayName : '']),
          make: () => {
            const node = messageNode(message, shape);
            // своё уже всплыло, пока отправлялось
            if (latest !== undefined && message.id > latest && message.userId !== store.me.id) node.classList.add('enter');
            return node;
          },
        });
      });
      shown.set(channel.id, Math.max(latest || 0, entry.list.at(-1)?.id || 0));
    }

    for (const item of store.outbox) {
      if (item.channelId !== channel.id) continue;
      items.push({ key: 'o' + item.nonce, sig: JSON.stringify([item.status, item.error, net.status === 'online']), make: () => {
        const node = outboxNode(item);
        if (!item.shown) node.classList.add('enter');
        item.shown = true;
        return node;
      } });
    }

    if (entry.loaded && !entry.list.length && !store.outbox.some((i) => i.channelId === channel.id)) {
      const saved = store.isSaved(channel);
      const hint = store.canPost(channel) ? 'Напишите первое сообщение или перетащите сюда файл.' : 'Здесь появятся записи канала.';
      items.push(note('empty', String(saved) + hint, () => emptyState(
        saved ? 'Ваше личное хранилище' : 'Здесь пока тихо',
        saved ? 'Сохраняйте сюда заметки, ссылки и файлы. Видите их только вы.' : hint,
      )));
    }

    inner.classList.toggle('center', entry.loaded && !entry.list.length && !store.outbox.some((i) => i.channelId === channel.id));
    reconcile(inner, items);
    if (wasBottom) feed().scrollTop = feed().scrollHeight;
  }

  function subtitle(channel) {
    if (channel.kind === 'dm') {
      if (store.isSaved(channel)) return '';
      const peer = store.dmPeer(channel);
      return peer.status ? `${VG.seen(peer)} · ${peer.status}` : VG.seen(peer);
    }
    if (channel.kind === 'channel') return `${channel.count} ${VG.plural(channel.count, 'подписчик', 'подписчика', 'подписчиков')}`;
    const online = channel.members.filter((id) => store.user(id).online).length;
    return `участников: ${channel.count}, в сети: ${online}`;
  }

  function renderHeader() {
    const channel = store.channel();
    const title = $('chat-title');
    const actionsBox = $('chat-actions');
    title.textContent = '';
    actionsBox.textContent = '';
    title.closest('.chat-head').hidden = !channel;
    renderPinned(channel);
    if (!channel) return;
    const saved = store.isSaved(channel);
    const face = VG.chatFace(channel, 40);
    title.append(el('button', { type: 'button', class: 'title-btn', title: 'Информация', onclick: () => (channel.kind === 'dm' && !saved ? VG.dialogs.userProfile(store.dmPeer(channel).id) : VG.app.togglePanel('members')) },
      face,
      el('span', { class: 'title-text' },
        el('h1', { text: store.title(channel) + (channel.kind === 'dm' && !saved && store.dmPeer(channel)?.badge ? ' ✔' : '') }),
        el('span', { class: 'chat-sub', text: subtitle(channel) },
          channel.kind === 'dm' && !saved && !store.dmPeer(channel)?.isBot ? el('span', { class: 'sealed', text: ' · зашифровано', title: 'Сообщения в этом чате шифруются на устройствах. Сервер их прочитать не может.' }) : null))));

    const inThisCall = VG.voice.channelId === channel.id;
    const lock = VG.encryption.button(channel);
    if (lock) actionsBox.append(lock);
    actionsBox.append(iconButton('search', 'Поиск (Ctrl+F)', () => VG.search.toggle(), store.panel === 'search' ? 'active' : ''));
    if ((channel.kind === 'group' || (channel.kind === 'dm' && !saved && !store.dmPeer(channel)?.isBot)) && !inThisCall && !store.isClosed(channel)) {
      actionsBox.append(iconButton('phone', channel.kind === 'group' ? 'Голосовой чат' : 'Позвонить', () => VG.voice.join(channel.id)));
    }
    actionsBox.append(iconButton('more', 'Ещё', (e) => VG.sidebar.menu(e.currentTarget, [
      ['users', 'Информация', () => VG.app.togglePanel('members')],
      ['file', 'Медиа и файлы', () => mediaList(channel)],
      ...VG.sidebar.prefEntries(channel),
      channel.kind !== 'dm' && store.canManage(channel) && ['users', 'Пригласить', () => VG.extras.invite(channel)],
      channel.kind !== 'dm' && store.canManage(channel) && ['plus', 'Добавить бота', () => VG.dialogs.addBot(channel)],
      store.owns(channel) && !channel.pageOf && ['server', channel.private ? 'Сделать открытой' : 'Сделать закрытой', () => net.request('set_private', { channelId: channel.id, value: !channel.private }).catch((e) => VG.toast(e.message, 'error'))],
      store.owns(channel) && channel.kind === 'channel' && !channel.pageOf && ['feed', channel.inFeed ? 'Убрать из ленты' : 'Показывать в ленте', () => net.request('set_feed', { channelId: channel.id, value: !channel.inFeed }).then(() => VG.toast(channel.inFeed ? 'Посты канала убраны из ленты' : 'Посты канала видны в ленте')).catch((e) => VG.toast(e.message, 'error'))],
      ...VG.dialogs.exits(channel),
    ])));
  }

  function renderPinned(channel) {
    const bar = $('pinbar');
    const message = channel?.pinnedMessage;
    bar.hidden = !message;
    bar.textContent = '';
    if (!message) return;
    bar.append(el('button', { type: 'button', class: 'pin-text', onclick: () => jumpTo(channel.id, message.id) },
      el('b', { text: 'Закреплённое сообщение' }),
      el('span', { text: message.text ? VG.plain(message.text) : message.fileName || 'Вложение' })));
    if (canPin(channel)) bar.append(iconButton('close', 'Открепить', () => pin(channel.id, null), 'small'));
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
    $('btn-unblock').addEventListener('click', () => VG.dialogs.setBlock(store.dmPeer(store.channel()).id, false));
    feed().addEventListener('scroll', () => {
      stick = nearBottom();
      $('jump-down').hidden = feed().scrollHeight - feed().scrollTop - feed().clientHeight < 400;
      if (feed().scrollTop < 150) loadOlder(store.current);
      if (stick) markRead();
    });
    // Картинки и видео меняют высоту уже после отрисовки.
    const keep = new ResizeObserver(() => {
      if (stick) feed().scrollTop = feed().scrollHeight;
      else $('jump-down').hidden = feed().scrollHeight - feed().scrollTop - feed().clientHeight < 200;
    });
    keep.observe($('feed-inner'));
    keep.observe(feed());
    $('jump-down').addEventListener('click', () => { toBottom(); markRead(); });
  }

  VG.onRender('feed', renderFeed);
  VG.onRender('header', renderHeader);
  VG.onRender('typing', renderTyping);
  VG.chat = { init, attachment, open, loadHistory, catchUp, jumpTo, markRead, isWatching, toBottom, forget };
})(window.VG);

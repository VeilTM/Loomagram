/* Состояние клиента и всё, что из него выводится. */
'use strict';

(function (VG) {
  const store = {
    me: null,
    users: new Map(),
    channels: new Map(),
    space: null, // какая папка открыта в списке: null — все чаты, 'dm', 'group' или 'channel'
    voice: new Map(), // channelId -> Participant[]
    current: null, // id открытого канала
    cache: new Map(), // channelId -> {list, hasMore, loaded, loading, error}
    drafts: new Map(), // channelId -> {text, replyTo, editing, files}
    outbox: [], // неотправленные сообщения
    typing: new Map(), // channelId -> Map(userId -> timer)
    unreadMarker: null, // id, после которого рисуется черта «Новые»
    panel: null, // 'members' | 'search' | null

    reset() {
      store.me = null;
      store.current = null;
      store.unreadMarker = null;
      store.users.clear();
      store.channels.clear();
      store.space = null;
      store.voice.clear();
      store.cache.clear();
      store.drafts.clear();
      store.outbox.length = 0;
      for (const map of store.typing.values()) for (const timer of map.values()) clearTimeout(timer);
      store.typing.clear();
    },

    user(id) {
      return store.users.get(id) || { id, username: '?', displayName: 'Неизвестный', color: '#5c7a80', online: false, avatarFileId: null };
    },

    channel() {
      return store.channels.get(store.current) || null;
    },

    dmPeer(channel) {
      const other = (channel.members || []).find((id) => id !== store.me.id);
      return store.user(other === undefined ? store.me.id : other);
    },

    isSaved(channel) {
      return channel.kind === 'dm' && (channel.members || []).every((id) => id === store.me.id);
    },

    title(channel) {
      if (!channel) return '';
      if (channel.kind !== 'dm') return channel.name;
      return store.isSaved(channel) ? 'Избранное' : store.dmPeer(channel).displayName;
    },

    byKind(kind) {
      return [...store.channels.values()].filter((c) => c.kind === kind).sort((a, b) => a.id - b.id);
    },

    // Чаты одной папки.
    inSpace(space) {
      return [...store.channels.values()].filter((c) => space === null || c.kind === space);
    },

    // Группы, каналы и личные чаты: в канале пишет только его создатель.
    canPost(channel) {
      return channel.kind !== 'channel' || channel.createdBy === store.me.id;
    },

    // Создатель группы или канала, а также хозяин сервера.
    canManage(channel) {
      return channel.kind !== 'dm' && (Boolean(store.me.isOwner) || channel.createdBy === store.me.id);
    },

    dms() {
      return store.byKind('dm')
        .filter((c) => !store.isSaved(c))
        .sort((a, b) => (b.lastMessageId || 0) - (a.lastMessageId || 0) || store.title(a).localeCompare(store.title(b), 'ru'));
    },

    saved() {
      return store.byKind('dm').find((c) => store.isSaved(c)) || null;
    },

    totalUnread() {
      let total = 0;
      for (const channel of store.channels.values()) total += channel.unread || 0;
      return total;
    },

    canDeleteMessage(message) {
      if (message.userId === store.me.id) return true;
      const channel = store.channels.get(message.channelId);
      return Boolean(channel) && store.canManage(channel);
    },

    entry(channelId) {
      let entry = store.cache.get(channelId);
      if (!entry) {
        entry = { list: [], hasMore: false, loaded: false, loading: false, error: '' };
        store.cache.set(channelId, entry);
      }
      return entry;
    },

    // Добавляет или заменяет сообщения, порядок — по возрастанию id.
    merge(entry, messages) {
      const byId = new Map(entry.list.map((m) => [m.id, m]));
      for (const m of messages) byId.set(m.id, m);
      entry.list = [...byId.values()].sort((a, b) => a.id - b.id);
    },

    draft(channelId) {
      let draft = store.drafts.get(channelId);
      if (!draft) {
        draft = { text: '', replyTo: null, editing: null, files: [] };
        store.drafts.set(channelId, draft);
      }
      return draft;
    },

    // Краткое описание сообщения для цитат, поиска и уведомлений.
    preview(message) {
      if (message.text) return message.text.replace(/\s+/g, ' ').slice(0, 140);
      if (message.file) return (message.file.mime || '').startsWith('image/') ? 'Изображение' : `Файл: ${message.file.name}`;
      return message.file === undefined ? 'Вложение' : 'Сообщение';
    },
  };

  VG.store = store;
})(window.VG);

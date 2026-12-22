/* Общие помощники: DOM, значки, форматирование, всплывающие окна. */
'use strict';

window.VG = window.VG || {};

(function (VG) {
  const $ = (id) => document.getElementById(id);

  // el('div', {class, text, title, onclick, dataset, ...}, ...children) — строки всегда идут как текст.
  function el(tag, props, ...children) {
    const node = document.createElement(tag);
    for (const [key, value] of Object.entries(props || {})) {
      if (value === undefined || value === null || value === false) continue;
      if (key === 'class') node.className = value;
      else if (key === 'text') node.textContent = value;
      else if (key === 'dataset') Object.assign(node.dataset, value);
      else if (key.startsWith('on')) node.addEventListener(key.slice(2), value);
      else if (key in node && typeof value !== 'string') node[key] = value;
      else node.setAttribute(key, value === true ? '' : value);
    }
    for (const child of children.flat()) {
      if (child === undefined || child === null || child === false) continue;
      node.append(child);
    }
    return node;
  }

  const ICONS = {
    lock: 'M6 11h12v9H6zM8.5 11V8a3.5 3.5 0 017 0v3',
    clock: 'M12 3a9 9 0 100 18 9 9 0 000-18zM12 7v5l3 2',
    camera: 'M3 7h4l2-3h6l2 3h4v13H3zM12 10a3.5 3.5 0 100 7 3.5 3.5 0 000-7z',
    poll: 'M5 20V10M12 20V4M19 20v-7',
    megaphone: 'M4 10v4h3l9 5V5L7 10H4zM7 14l1.5 6H11l-1.5-5M19.5 9a4 4 0 010 6',
    user: 'M12 12a4 4 0 100-8 4 4 0 000 8zM4.5 20a7.5 7.5 0 0115 0',
    hash: 'M5 9h15M4 15h15M10 4L8 20M16 4l-2 16',
    power: 'M12 3v9M7 6.5a8 8 0 1010 0',
    mail: 'M3 6h18v12H3zM3.5 7l8.5 6 8.5-6',
    volume: 'M4 9v6h4l5 4V5L8 9H4zM16 9a4 4 0 010 6M19 6a8 8 0 010 12',
    plus: 'M12 5v14M5 12h14',
    close: 'M6 6l12 12M18 6L6 18',
    trash: 'M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5',
    server: 'M4 4h16v7H4zM4 13h16v7H4zM8 7.5h.01M8 16.5h.01',
    clip: 'M20 11l-8 8a5 5 0 01-7-7l9-9a3.5 3.5 0 015 5l-9 9a2 2 0 01-3-3l8-8',
    smile: 'M12 3a9 9 0 100 18 9 9 0 000-18zM8 14a5 5 0 008 0M9 9h.01M15 9h.01',
    send: 'M4 12l16-8-6 16-3-7-7-1zM11 13l9-9',
    reply: 'M10 7L5 12l5 5M5 12h8a6 6 0 016 6',
    edit: 'M4 20h4L19 9l-4-4L4 16v4zM13 7l4 4',
    search: 'M11 4a7 7 0 100 14 7 7 0 000-14zM16 16l5 5',
    users: 'M9 11a3.5 3.5 0 100-7 3.5 3.5 0 000 7zM3 20a6 6 0 0112 0M16 4.5a3.5 3.5 0 010 6.5M18 14.5a6 6 0 013 5.5',
    phone: 'M5 4h4l2 5-3 2a11 11 0 005 5l2-3 5 2v4a1 1 0 01-1 1A16 16 0 014 5a1 1 0 011-1z',
    hangup: 'M3 15c5-6 13-6 18 0l-2.5 2.5-3.5-2v-3a12 12 0 00-6 0v3l-3.5 2L3 15z',
    mic: 'M12 3a3 3 0 00-3 3v5a3 3 0 006 0V6a3 3 0 00-3-3zM6 11a6 6 0 0012 0M12 17v4',
    micOff: 'M4 4l16 16M9 9v2a3 3 0 004.5 2.6M15 9V6a3 3 0 00-5.7-1.3M6 11a6 6 0 009.5 4.9M18 11v1M12 17v4',
    headphones: 'M4 15v-3a8 8 0 0116 0v3M4 14h3v6H5a1 1 0 01-1-1zM20 14h-3v6h2a1 1 0 001-1z',
    deaf: 'M4 4l16 16M4 15v-3a8 8 0 012-5.3M9 4.6A8 8 0 0120 12v2M4 14h3v6H5a1 1 0 01-1-1zM17 17v3h2',
    screen: 'M3 5h18v12H3zM8 21h8M12 17v4',
    screenOff: 'M3 5h18v12H3zM8 21h8M12 17v4M9 8l6 6M15 8l-6 6',
    file: 'M6 3h8l5 5v13H6zM14 3v5h5',
    download: 'M12 4v11M7 11l5 5 5-5M5 20h14',
    star: 'M12 4l2.5 5 5.5.8-4 3.9 1 5.5-5-2.6-5 2.6 1-5.5-4-3.9 5.5-.8z',
    copy: 'M9 9h11v11H9zM5 15H4V4h11v1',
    back: 'M15 5l-7 7 7 7',
    expand: 'M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5',
    message: 'M4 5h16v11H9l-5 4z',
    warn: 'M12 4l9 16H3zM12 10v4M12 17h.01',
    menu: 'M4 6h16M4 12h16M4 18h16',
    more: 'M12 4.5a1 1 0 100 2 1 1 0 000-2zM12 11a1 1 0 100 2 1 1 0 000-2zM12 17.5a1 1 0 100 2 1 1 0 000-2z',
    down: 'M6 9l6 6 6-6',
    exit: 'M14 4H5v16h9M10 12h11M17 8l4 4-4 4',
    block: 'M12 3a9 9 0 100 18 9 9 0 000-18zM5.7 5.7l12.6 12.6',
    bell: 'M5 17h14l-1.500-2.500V10a5.500 5.500 0 00-11 0v4.500zM10 20h4',
    eye: 'M2.500 12S6 5.500 12 5.500 21.500 12 21.500 12 18 18.500 12 18.500 2.500 12 2.500 12zM12 9a3 3 0 100 6 3 3 0 000-6z',
    repost: 'M4 12V9.500A2.500 2.500 0 016.500 7H19M16 4l3 3-3 3M20 12v2.500a2.500 2.500 0 01-2.500 2.500H5M8 20l-3-3 3-3',
    link: 'M10 14a4 4 0 005.700 0l3.300-3.300a4 4 0 00-5.700-5.700L12 6.300M14 10a4 4 0 00-5.700 0L5 13.300A4 4 0 0010.700 19L12 17.700',
    heart: 'M12 20C5 15 3 11.500 3 8.500A4.500 4.500 0 0112 7a4.500 4.500 0 019 1.500c0 3-2 6.500-9 11.500z',
    clips: 'M8 3h8a2 2 0 012 2v14a2 2 0 01-2 2H8a2 2 0 01-2-2V5a2 2 0 012-2zM10 9l5 3-5 3z',
    mute: 'M4 9v6h4l5 4V5L8 9H4zM17 9.500l5 5M22 9.500l-5 5',
    feed: 'M4 5h16v7H4zM4 16h16M4 20h10',
    shrink: 'M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5',
  };

  function icon(name, size) {
    const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    svg.setAttribute('viewBox', '0 0 24 24');
    svg.setAttribute('width', size || 18);
    svg.setAttribute('height', size || 18);
    svg.setAttribute('aria-hidden', 'true');
    svg.classList.add('icon');
    const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
    path.setAttribute('d', ICONS[name] || '');
    svg.append(path);
    return svg;
  }

  function iconButton(name, label, onclick, extra) {
    return el('button', { type: 'button', class: 'icon-btn ' + (extra || ''), title: label, 'aria-label': label, onclick }, icon(name));
  }

  const still = window.matchMedia('(prefers-reduced-motion: reduce)');
  const EASE = 'cubic-bezier(.2,.8,.2,1)';

  // Строки, сменившие место, доезжают до него, новые — выплывают.
  function glide(entries, before) {
    for (const [key, { node }] of entries) {
      const from = before.get(key);
      if (from === undefined) {
        node.animate([{ opacity: 0, transform: 'translateX(-14px)' }, {}], { duration: 240, easing: EASE });
      } else if (from !== node.offsetTop) {
        node.animate([{ transform: `translateY(${from - node.offsetTop}px)` }, {}], { duration: 260, easing: EASE });
      }
    }
  }

  // Обновляет список детей по ключам: неизменившиеся узлы не пересоздаются.
  function reconcile(container, items, animate) {
    const old = container._nodes || new Map();
    const before = animate && old.size && !still.matches
      ? new Map([...old].map(([key, { node }]) => [key, node.offsetTop])) : null;
    const next = new Map();
    items.forEach((item, index) => {
      let entry = old.get(item.key);
      if (!entry || entry.sig !== item.sig) {
        const node = item.make();
        if (entry && entry.node.parentNode === container) entry.node.replaceWith(node);
        entry = { node, sig: item.sig };
      }
      next.set(item.key, entry);
      if (item.update) item.update(entry.node);
      const current = container.childNodes[index];
      if (current !== entry.node) container.insertBefore(entry.node, current || null);
    });
    while (container.childNodes.length > items.length) container.lastChild.remove();
    container._nodes = next;
    if (before) glide(next, before);
  }

  function clear(container) {
    container.textContent = '';
    container._nodes = new Map();
  }

  const timeFmt = new Intl.DateTimeFormat('ru-RU', { hour: '2-digit', minute: '2-digit' });
  const dayFmt = new Intl.DateTimeFormat('ru-RU', { day: 'numeric', month: 'long' });
  const dayYearFmt = new Intl.DateTimeFormat('ru-RU', { day: 'numeric', month: 'long', year: 'numeric' });

  const time = (ms) => timeFmt.format(ms);
  const dayKey = (ms) => new Date(ms).toDateString();

  function day(ms) {
    const date = new Date(ms);
    const now = new Date();
    if (date.toDateString() === now.toDateString()) return 'Сегодня';
    const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1);
    if (date.toDateString() === yesterday.toDateString()) return 'Вчера';
    return (date.getFullYear() === now.getFullYear() ? dayFmt : dayYearFmt).format(date);
  }

  const when = (ms) => (dayKey(ms) === dayKey(Date.now()) ? time(ms) : `${day(ms)}, ${time(ms)}`);

  // 1 пост, 2 поста, 5 постов
  function plural(n, one, few, many) {
    const tens = n % 100;
    const ones = n % 10;
    return tens > 10 && tens < 20 ? many : ones === 1 ? one : ones > 1 && ones < 5 ? few : many;
  }

  function fileSize(bytes) {
    if (bytes < 1024) return `${bytes} Б`;
    if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} КБ`;
    return `${(bytes / 1024 / 1024).toFixed(1).replace('.', ',')} МБ`;
  }

  // Текст сообщения: только текстовые узлы и ссылки http(s).
  function linkify(text) {
    const parts = String(text).split(/(https?:\/\/[^\s<>"']+)/g);
    return parts.map((part, i) => {
      if (i % 2 === 0) return document.createTextNode(part);
      const tail = /[.,;:!?)\]»]+$/.exec(part);
      const url = tail ? part.slice(0, -tail[0].length) : part;
      const link = el('a', { href: url, target: '_blank', rel: 'noopener noreferrer', text: url });
      if (!tail) return link;
      const fragment = document.createDocumentFragment();
      fragment.append(link, tail[0]);
      return fragment;
    });
  }

  function readableOn(hex) {
    const m = /^#?([0-9a-f]{6})$/i.exec(hex || '');
    if (!m) return '#ffffff';
    const n = parseInt(m[1], 16);
    const lum = 0.299 * (n >> 16) + 0.587 * ((n >> 8) & 255) + 0.114 * (n & 255);
    return lum > 150 ? '#10191c' : '#ffffff';
  }

  function avatar(user, opts) {
    const o = opts || {};
    const name = o.name || user?.displayName || user?.username || '?';
    const node = el('span', { class: 'avatar ' + (o.class || ''), 'aria-hidden': 'true' });
    if (o.size) node.style.setProperty('--size', o.size + 'px');
    if (o.icon) {
      node.classList.add('avatar-icon');
      node.append(icon(o.icon, Math.round((o.size || 32) * 0.55)));
    } else {
      const color = user?.color || '#5c7a80';
      node.style.setProperty('--c', color);
      node.style.setProperty('--on', readableOn(color));
      node.append(el('span', { class: 'initial', text: Array.from(name.trim())[0]?.toUpperCase() || '?' }));
      const url = user?.avatarFileId && VG.net.fileUrl(user.avatarFileId);
      if (url) {
        const img = el('img', { src: url, alt: '', draggable: 'false' });
        img.addEventListener('error', () => img.remove());
        node.append(img);
      }
    }
    if (o.presence) node.append(el('span', { class: 'presence' + (user?.online ? ' on' : '') }));
    return node;
  }

  // Лицо чата: собеседник, звезда «Избранного» или цветной кружок с буквой названия.
  const PALETTE = ['#f2b14c', '#ef7d5b', '#e56b8a', '#c58be8', '#8f9cf0', '#5cb8e0', '#4fcfb4', '#8fca6b'];
  function chatFace(channel, size, presence) {
    if (channel.pageOf) return avatar(VG.store.user(channel.pageOf), { size });
    if (channel.kind !== 'dm') return avatar({ color: PALETTE[channel.id % PALETTE.length] }, { name: channel.name, size });
    if (VG.store.isSaved(channel)) return avatar(null, { size, icon: 'star' });
    return avatar(VG.store.dmPeer(channel), { size, presence });
  }
  const kindIcon = (kind, size) => (kind === 'group' ? icon('users', size) : kind === 'channel' ? icon('megaphone', size) : null);

  // «Chrome, Windows»: так человек узнает своё устройство в списке
  function device() {
    const ua = navigator.userAgent;
    const system = /iPhone/.test(ua) ? 'iPhone' : /iPad/.test(ua) ? 'iPad' : /Android/.test(ua) ? 'Android' : /Windows/.test(ua) ? 'Windows' : /Mac OS/.test(ua) ? 'macOS' : 'Linux';
    if (window.vibegram?.platform !== 'web') return `Программа, ${system}`;
    const browser = /YaBrowser/.test(ua) ? 'Яндекс Браузер' : /Edg/.test(ua) ? 'Edge' : /OPR|Opera/.test(ua) ? 'Opera' : /Firefox|FxiOS/.test(ua) ? 'Firefox' : /Chrome|CriOS/.test(ua) ? 'Chrome' : 'Safari';
    return `${browser}, ${system}`;
  }

  const storage = {
    get(key, fallback) {
      try {
        const raw = localStorage.getItem('vibegram.' + key);
        return raw === null ? fallback : JSON.parse(raw);
      } catch {
        return fallback;
      }
    },
    set(key, value) {
      try {
        if (value === null || value === undefined) localStorage.removeItem('vibegram.' + key);
        else localStorage.setItem('vibegram.' + key, JSON.stringify(value));
      } catch { /* переполнение или запрет — настройка просто не сохранится */ }
    },
  };

  function toast(message, kind) {
    const box = $('toasts');
    // не копим одинаковые сообщения
    for (const node of box.children) if (node.dataset.message === message) node.remove();
    const node = el('div', { class: 'toast ' + (kind || ''), text: message, dataset: { message } });
    box.append(node);
    while (box.children.length > 4) box.firstChild.remove();
    setTimeout(() => node.remove(), kind === 'error' ? 6000 : 3500);
  }

  // Модальное окно на <dialog>: фокус и Esc браузер берёт на себя.
  function modal({ title, body, actions, onClose, wide }) {
    const dialog = el('dialog', { class: 'modal' + (wide ? ' wide' : '') });
    const close = () => { if (dialog.open) dialog.close(); };
    dialog.append(
      el('header', { class: 'modal-head' }, el('h2', { text: title }), iconButton('close', 'Закрыть', close)),
      el('div', { class: 'modal-body' }, body),
    );
    if (actions?.length) dialog.append(el('footer', { class: 'modal-actions' }, actions));
    dialog.addEventListener('close', () => {
      dialog.remove();
      onClose?.();
    });
    dialog.addEventListener('mousedown', (e) => { if (e.target === dialog) close(); });
    document.body.append(dialog);
    dialog.showModal();
    // фокус на первое поле или на «Отмена», а не на крестик
    dialog.tabIndex = -1;
    (dialog.querySelector('.modal-body input:not([type="file"]):not([type="checkbox"]), .modal-actions .btn-ghost') || dialog).focus();
    return { node: dialog, close };
  }

  function confirmDialog(title, text, okLabel) {
    return new Promise((resolve) => {
      let answer = false;
      const dialog = modal({
        title,
        body: el('p', { text }),
        actions: [
          el('button', { type: 'button', class: 'btn btn-ghost', text: 'Отмена', onclick: () => dialog.close() }),
          el('button', { type: 'button', class: 'btn btn-danger', text: okLabel, onclick: () => { answer = true; dialog.close(); } }),
        ],
        onClose: () => resolve(answer),
      });
    });
  }

  let pop = null;
  function closePopover() {
    if (!pop) return false;
    pop.node.remove();
    document.removeEventListener('mousedown', pop.outside, true);
    pop = null;
    return true;
  }

  function popover(anchor, content, className) {
    closePopover();
    const node = el('div', { class: 'popover ' + (className || '') }, content);
    document.body.append(node);
    const a = anchor.getBoundingClientRect();
    const r = node.getBoundingClientRect();
    let top = a.top - r.height - 6;
    if (top < 8) top = Math.min(a.bottom + 6, window.innerHeight - r.height - 8);
    const left = Math.max(8, Math.min(a.right - r.width, window.innerWidth - r.width - 8));
    node.style.top = Math.max(8, top) + 'px';
    node.style.left = left + 'px';
    const outside = (e) => { if (!node.contains(e.target) && !anchor.contains(e.target)) closePopover(); };
    document.addEventListener('mousedown', outside, true);
    pop = { node, outside };
    node.querySelector('button, input')?.focus({ preventScroll: true });
    return node;
  }

  const EMOJI = ['👍', '👎', '❤️', '🔥', '😂', '🤣', '😊', '😉', '😍', '😘', '😎', '🤔', '😮', '😢', '😭', '😡',
    '🙏', '👏', '🤝', '💪', '👀', '🎉', '✨', '💯', '✅', '❌', '🚀', '🍕', '☕', '🎮', '🎵', '🤡'];

  function emojiPicker(anchor, onPick) {
    popover(anchor, EMOJI.map((emoji) => el('button', {
      type: 'button',
      class: 'emoji',
      text: emoji,
      onclick: () => { closePopover(); onPick(emoji); },
    })), 'emoji-grid');
  }

  async function copy(text) {
    try {
      await window.vibegram.copyText(text);
      return true;
    } catch {
      toast('Не удалось скопировать', 'error');
      return false;
    }
  }

  // Перерисовка пачкой: несколько событий подряд дают один проход.
  const renderers = {};
  const dirty = new Set();
  let scheduled = false;

  function onRender(name, fn) { renderers[name] = fn; }

  function render(...names) {
    (names.length ? names : Object.keys(renderers)).forEach((n) => dirty.add(n));
    if (scheduled) return;
    scheduled = true;
    queueMicrotask(flush);
  }

  function flush() {
    scheduled = false;
    const list = [...dirty];
    dirty.clear();
    for (const name of list) {
      try {
        renderers[name]?.();
      } catch (error) {
        console.error('render', name, error);
      }
    }
  }

  Object.assign(VG, {
    $, el, icon, iconButton, reconcile, clear, time, when, day, dayKey, plural, device, fileSize, linkify, avatar,
    chatFace, kindIcon, readableOn, storage, toast, modal, confirmDialog, popover, closePopover, emojiPicker, copy,
    onRender, render, flush, EMOJI,
  });
})(window.VG);

/* Быстрый переход по чатам: Ctrl+K, пара букв, Enter. */
'use strict';

(function (VG) {
  const { el, store, modal } = VG;
  const SHOWN = 8;

  // Сначала те, чьё название начинается с набранного, внутри — свежие выше.
  function matches(query) {
    const needle = query.trim().toLowerCase().replace(/^@/, '');
    const found = [];
    for (const channel of store.channels.values()) {
      const title = store.title(channel).toLowerCase();
      const peer = channel.kind === 'dm' && !store.isSaved(channel) ? store.dmPeer(channel).username.toLowerCase() : '';
      const at = title.startsWith(needle) || (peer && peer.startsWith(needle)) ? 0
        : title.includes(needle) || peer.includes(needle) ? 1 : -1;
      if (at >= 0) found.push({ channel, at });
    }
    found.sort((a, b) => a.at - b.at || (b.channel.lastMessageId || 0) - (a.channel.lastMessageId || 0));
    return found.slice(0, SHOWN).map((item) => item.channel);
  }

  function open() {
    if (!store.me) return;
    const input = el('input', { type: 'text', spellcheck: 'false', autocomplete: 'off', placeholder: 'Название чата или @юзернейм', 'aria-label': 'Перейти в чат' });
    const list = el('div', { class: 'switch-list', role: 'listbox' });
    let found = [];
    let index = 0;

    const go = (channel) => {
      dialog.close();
      VG.chat.open(channel.id);
    };
    function paint() {
      list.textContent = '';
      if (!found.length) list.append(el('p', { class: 'hint', text: 'Такого чата нет' }));
      found.forEach((channel, i) => {
        const row = el('button', {
          type: 'button',
          class: 'switch-row' + (i === index ? ' picked' : ''),
          role: 'option',
          'aria-selected': String(i === index),
          onclick: () => go(channel),
        }, VG.chatFace(channel, 28), el('span', { class: 'nav-name', text: store.title(channel) }),
        channel.unread ? el('span', { class: 'badge', text: String(channel.unread) }) : null);
        list.append(row);
      });
    }
    function search() {
      found = matches(input.value);
      index = 0;
      paint();
    }

    input.addEventListener('input', search);
    input.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault();
        if (found.length) index = (index + (e.key === 'ArrowDown' ? 1 : found.length - 1)) % found.length;
        paint();
      } else if (e.key === 'Enter' && found[index]) {
        e.preventDefault();
        go(found[index]);
      }
    });
    const dialog = modal({ title: 'Перейти в чат', body: [input, list] });
    search();
    input.focus();
  }

  VG.switcher = { open };
})(window.VG);

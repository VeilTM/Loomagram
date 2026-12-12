/* Поиск по сообщениям в правой колонке. */
'use strict';

(function (VG) {
  const { el, iconButton, store, net } = VG;

  let view = null; // {node, input, scope, results}
  let timer = null;
  let ticket = 0;

  // Фрагмент вокруг совпадения с подсветкой — только текстовыми узлами.
  function highlight(text, query) {
    const low = text.toLocaleLowerCase('ru');
    const at = low.indexOf(query.toLocaleLowerCase('ru'));
    if (at < 0) return [text.slice(0, 180)];
    const from = Math.max(0, at - 50);
    return [
      (from ? '…' : '') + text.slice(from, at),
      el('mark', { text: text.slice(at, at + query.length) }),
      text.slice(at + query.length, at + query.length + 130),
    ];
  }

  function status(text) {
    view.results.textContent = '';
    view.results.append(el('p', { class: 'hint', text }));
  }

  async function run() {
    const query = view.input.value.trim();
    const mine = ++ticket;
    if (!query) {
      status('Введите слово или фразу.');
      return;
    }
    status('Ищу…');
    const data = { query };
    if (view.scope.checked && store.current !== null) data.channelId = store.current;
    try {
      const { messages } = await net.request('search', data);
      if (mine !== ticket) return;
      if (!messages.length) {
        status('Ничего не нашлось. Попробуйте другое слово.');
        return;
      }
      view.results.textContent = '';
      view.results.append(...messages.map((m) => {
        const channel = store.channels.get(m.channelId);
        const where = !channel ? '' : channel.kind === 'dm' ? store.title(channel) : '#' + channel.name;
        return el('button', { type: 'button', class: 'result', onclick: () => VG.chat.jumpTo(m.channelId, m.id) },
          el('span', { class: 'result-meta' },
            el('strong', { text: store.user(m.userId).displayName }),
            el('span', { text: VG.when(m.createdAt) })),
          el('span', { class: 'result-where', text: where }),
          el('span', { class: 'result-text' }, m.text ? highlight(m.text, query) : store.preview(m)));
      }));
    } catch (error) {
      if (mine === ticket) status(error.message);
    }
  }

  function later() {
    clearTimeout(timer);
    timer = setTimeout(run, 300);
  }

  function build() {
    const input = el('input', { type: 'search', placeholder: 'Что найти?', 'aria-label': 'Поиск сообщений', maxlength: '200', oninput: later });
    const scope = el('input', { type: 'checkbox', checked: true, onchange: run });
    const results = el('div', { class: 'results' });
    const node = el('div', { class: 'search' },
      el('div', { class: 'panel-head' }, el('h2', { text: 'Поиск' }), iconButton('close', 'Закрыть', () => VG.app.togglePanel(null))),
      input,
      el('label', { class: 'check' }, scope, 'Только в этом чате'),
      results);
    view = { node, input, scope, results };
    status('Введите слово или фразу.');
  }

  function mount(container) {
    if (!view) build();
    if (container.firstChild !== view.node) {
      VG.clear(container);
      container.append(view.node);
    }
  }

  function toggle(forceOpen) {
    const open = forceOpen || store.panel !== 'search';
    VG.app.togglePanel(open ? 'search' : null, true);
    if (open) {
      VG.flush();
      view?.input.focus();
      view?.input.select();
    }
  }

  function reset() {
    ticket += 1;
    clearTimeout(timer);
    view = null;
  }

  VG.search = { mount, toggle, reset };
})(window.VG);

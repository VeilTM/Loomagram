/* Оформление: тема и фон переписки. Хранится на этом устройстве. */
'use strict';

(function (VG) {
  const { el, modal, storage } = VG;

  const THEMES = [['dark', 'Тёмная'], ['light', 'Светлая'], ['system', 'Как в системе']];
  // ключ dusk оставлен прежним, чтобы не сбросить выбор; в чёрно-белой палитре это «Дымка»
  const WALLS = [['none', 'Без фона'], ['dots', 'Точки'], ['waves', 'Волны'], ['grid', 'Клетка'], ['dusk', 'Дымка']];
  const pick = (list, value) => (list.some(([key]) => key === value) ? value : list[0][0]);
  const systemLight = window.matchMedia?.('(prefers-color-scheme: light)');

  function apply() {
    const theme = pick(THEMES, storage.get('theme', 'dark'));
    document.documentElement.dataset.theme = theme === 'system' ? (systemLight?.matches ? 'light' : 'dark') : theme;
    document.documentElement.dataset.wall = pick(WALLS, storage.get('wall', 'none'));
  }
  systemLight?.addEventListener?.('change', apply);

  const mini = (mode) => el('span', { class: 'look-mini', dataset: { mode } },
    el('i', { class: 's-side' }),
    el('i', { class: 's-feed' }, el('b'), el('b', { class: 'out' }), el('b', { class: 'short' })));

  function group(title, className, list, key, fallback, face) {
    const grid = el('div', { class: `look-grid ${className}`, role: 'group', 'aria-label': title });
    const paint = () => {
      const current = pick(list, storage.get(key, fallback));
      for (const node of grid.children) node.setAttribute('aria-pressed', String(node.dataset.value === current));
    };
    grid.append(...list.map(([value, text]) => el('button', {
      type: 'button', class: className === 'look-walls' ? 'look-wall' : 'look-card', dataset: { value },
      onclick: () => { storage.set(key, value); apply(); paint(); },
    }, face(value), el('span', { class: 'look-name', text }))));
    paint();
    return el('section', { class: 'look-group' }, el('h3', { class: 'look-title', text: title }), grid);
  }

  function dialog() {
    modal({
      title: 'Оформление',
      body: [el('div', { class: 'look' },
        group('Тема', 'look-themes', THEMES, 'theme', 'dark',
          (value) => el('span', { class: 'look-shot' }, ...(value === 'system' ? [mini('dark'), mini('light')] : [mini(value)]))),
        group('Фон переписки', 'look-walls', WALLS, 'wall', 'none',
          (value) => el('span', { class: 'look-swatch', dataset: { wall: value } })))],
    });
  }

  apply();
  VG.look = { dialog, apply };
})(window.VG);

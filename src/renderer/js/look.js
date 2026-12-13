/* Оформление: тема и фон переписки. Хранится на этом компьютере. */
'use strict';

(function (VG) {
  const { el, modal, storage } = VG;

  const THEMES = [['dark', 'Тёмная'], ['light', 'Светлая']];
  const WALLS = [['none', 'Без фона'], ['dots', 'Точки'], ['waves', 'Волны'], ['grid', 'Клетка'], ['dusk', 'Закат']];
  const pick = (list, value) => (list.some(([key]) => key === value) ? value : list[0][0]);

  function apply() {
    document.documentElement.dataset.theme = pick(THEMES, storage.get('theme', 'dark'));
    document.documentElement.dataset.wall = pick(WALLS, storage.get('wall', 'none'));
  }

  function choose(name, list, key, fallback) {
    const row = el('div', { class: 'choice-row', role: 'group', 'aria-label': name });
    const paint = () => {
      for (const node of row.children) node.setAttribute('aria-pressed', String(node.dataset.value === pick(list, storage.get(key, fallback))));
    };
    row.append(...list.map(([value, text]) => el('button', {
      type: 'button', class: 'btn choice', text, dataset: { value },
      onclick: () => { storage.set(key, value); apply(); paint(); },
    })));
    paint();
    return el('div', { class: 'field' }, name, row);
  }

  function dialog() {
    modal({
      title: 'Оформление',
      body: [choose('Тема', THEMES, 'theme', 'dark'), choose('Фон переписки', WALLS, 'wall', 'none')],
    });
  }

  apply();
  VG.look = { dialog, apply };
})(window.VG);

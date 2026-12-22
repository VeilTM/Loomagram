/* Разметка сообщений: **жирный**, __курсив__, ~~зачёркнутый~~, ||спойлер||, `код`, ```блок```, ссылки, @юзернейм.
   Только текстовые узлы и элементы: HTML из сообщения не разбирается никогда. */
'use strict';

(function (VG) {
  const { el, store } = VG;

  const PAIRS = [['**', 'b'], ['__', 'i'], ['~~', 's'], ['||', 'span']];
  const TOKEN = /```([\s\S]+?)```|`([^`\n]+)`|(https?:\/\/[^\s<>"']+)|(\*\*|__|~~|\|\|)(?=\S)([\s\S]*?\S)\4|(?<![\p{L}\p{N}_.-])@([\p{L}\p{N}_.-]{3,24})|(?<![\p{L}\p{N}_&/])#([\p{L}\p{N}_]{2,50})|(?<![\p{L}\p{N}])vg\+([0-9a-f]{16})(?![0-9a-f])/gu;

  function link(raw) {
    const tail = /[.,;:!?)\]»]+$/.exec(raw);
    const url = tail ? raw.slice(0, -tail[0].length) : raw;
    const node = el('a', { href: url, target: '_blank', rel: 'noopener noreferrer', text: url });
    return tail ? [node, tail[0]] : [node];
  }

  function mention(raw) {
    // точка в конце предложения к юзернейму не относится
    const name = raw.replace(/[.-]+$/, '');
    const user = [...store.users.values()].find((u) => u.username.toLocaleLowerCase('ru') === name.toLocaleLowerCase('ru'));
    if (!user) return ['@' + raw];
    const node = el('button', {
      type: 'button',
      class: 'mention' + (user.id === store.me?.id ? ' me' : ''),
      text: '@' + name,
      onclick: (e) => { e.stopPropagation(); VG.sidebar.userCard(user.id, e.currentTarget); },
    });
    return [node, raw.slice(name.length)];
  }

  function spoiler(children) {
    const node = el('span', { class: 'spoiler', role: 'button', tabindex: '0', title: 'Показать' }, children);
    const reveal = (e) => {
      if (node.classList.contains('open')) return;
      e.preventDefault();
      e.stopPropagation();
      node.classList.add('open');
    };
    node.addEventListener('click', reveal, true);
    node.addEventListener('keydown', (e) => { if (e.key === 'Enter' || e.key === ' ') reveal(e); });
    return node;
  }

  function format(text, depth = 0) {
    const source = String(text);
    const out = [];
    let last = 0;
    for (const m of source.matchAll(TOKEN)) {
      if (m.index > last) out.push(source.slice(last, m.index));
      last = m.index + m[0].length;
      const [whole, block, code, url, pair, inner, name, tag, invite] = m;
      if (block) out.push(el('pre', { class: 'code-block', text: block.replace(/^\n|\n$/g, '') }));
      else if (code) out.push(el('code', { text: code }));
      else if (url) out.push(...link(url));
      else if (pair && depth < 3) {
        const kind = PAIRS.find(([mark]) => mark === pair)[1];
        const children = format(inner, depth + 1);
        out.push(pair === '||' ? spoiler(children) : el(kind, {}, children));
      } else if (name) out.push(...mention(name));
      else if (tag) out.push(el('button', { type: 'button', class: 'mention', text: '#' + tag, onclick: (e) => { e.stopPropagation(); VG.social.search('#' + tag); } }));
      else if (invite) out.push(el('button', { type: 'button', class: 'mention', text: 'Вступить по приглашению', onclick: () => VG.extras.join(invite) }));
      else out.push(whole);
    }
    if (last < source.length) out.push(source.slice(last));
    return out.filter((part) => part !== '');
  }

  // Для списка чатов, цитат и уведомлений: без значков разметки, спойлер не выдаётся.
  const plain = (text) => String(text)
    .replace(/\|\|(?=\S)[\s\S]*?\S\|\|/g, '▒▒▒')
    .replace(/```([\s\S]+?)```/g, '$1')
    .replace(/(\*\*|__|~~)(?=\S)([\s\S]*?\S)\1/g, '$2')
    .replace(/`([^`\n]+)`/g, '$1')
    .replace(/\s+/g, ' ')
    .trim();

  const mentionsMe = (text) => format(text).some((n) => n.classList?.contains('mention') && n.classList.contains('me'));

  // «был(а) в сети 5 минут назад»
  function seen(user) {
    if (user.online) return 'в сети';
    if (!user.lastSeen) return 'не в сети';
    const minutes = Math.floor((Date.now() - user.lastSeen) / 60000);
    if (minutes < 1) return 'был(а) в сети только что';
    if (minutes < 60) return `был(а) в сети ${minutes} мин назад`;
    return `был(а) в сети: ${VG.when(user.lastSeen).toLocaleLowerCase('ru')}`;
  }

  Object.assign(VG, { format, plain, mentionsMe, seen });
})(window.VG);

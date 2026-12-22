/* Свои наборы стикеров: выбор, создание, набор из чужого сообщения. */
'use strict';

(function (VG) {
  const { el, icon, iconButton, store, net } = VG;
  const SIDE = 512;
  const MAX_ITEMS = 30;
  const MAX_BYTES = 512 * 1024;
  let packs = null; // загружаются при первом открытии

  const fail = (error) => VG.toast(error.message, 'error');
  const button = (text, kind, onclick) => el('button', { type: 'button', class: `btn ${kind}`, text, onclick });
  const own = (name) => (/^f[0-9a-f]{32}$/.test(name || '') ? name.slice(1) : null);

  async function load(force) {
    if (!packs || force) packs = (await net.request('packs', {})).packs;
    return packs;
  }
  function put(pack) {
    packs = [...(pack.added ? [pack] : []), ...(packs || []).filter((p) => p.id !== pack.id)];
  }

  function picture(file, size) {
    const img = el('img', { class: 'own-sticker', src: net.fileUrl(file), alt: 'Стикер', loading: 'lazy', draggable: 'false' });
    img.style.maxWidth = img.style.maxHeight = `${size}px`;
    return img;
  }

  // Стикер в сообщении: по нажатию — весь набор.
  function show(name) {
    const file = own(name);
    if (!file) return null;
    const node = el('button', { type: 'button', class: 'sticker-open', title: 'Открыть набор', onclick: () => view(name) }, picture(file, 160));
    node.firstChild.addEventListener('error', () => node.replaceWith(el('span', { class: 'sticker-unknown', text: 'Стикер удалён' })));
    return node;
  }

  async function view(name) {
    try { dialog((await net.request('pack_of', { sticker: name })).pack); } catch (error) { fail(error); }
  }

  function dialog(pack) {
    const mine = pack.ownerId === store.me.id;
    const change = (run) => async (e) => {
      const target = e.currentTarget;
      target.disabled = true;
      try { await run(); } catch (error) { fail(error); target.disabled = false; }
    };
    const box = VG.modal({
      title: pack.title,
      body: [el('p', { class: 'hint', text: mine ? 'Ваш набор' : `Автор: ${store.user(pack.ownerId).displayName}` }),
        el('div', { class: 'pack-grid' }, pack.items.map((file) => picture(file, 72)))],
      actions: [
        mine ? button('Удалить набор', 'btn-danger push-left', change(async () => {
          if (!(await VG.confirmDialog('Удалить набор?', 'Он исчезнет у всех, а в старых сообщениях останется подпись «Стикер удалён».', 'Удалить'))) throw new Error('Набор остался');
          await net.request('pack_delete', { id: pack.id });
          packs = (packs || []).filter((p) => p.id !== pack.id);
          box.close();
        })) : null,
        mine && pack.items.length < MAX_ITEMS ? button('Добавить стикеры', '', () => { box.close(); compose(pack); }) : null,
        mine ? null : button(pack.added ? 'Убрать у себя' : 'Добавить себе', pack.added ? '' : 'btn-primary', change(async () => {
          put((await net.request('pack_follow', { id: pack.id, value: !pack.added })).pack);
          VG.toast(pack.added ? 'Набор убран' : 'Набор добавлен');
          box.close();
        })),
      ].filter(Boolean),
    });
  }

  // Картинку вписываем в 512 точек, прозрачность сохраняется.
  async function shrink(file) {
    const bitmap = await createImageBitmap(file);
    const k = Math.min(1, SIDE / Math.max(bitmap.width, bitmap.height));
    const canvas = el('canvas');
    canvas.width = Math.max(1, Math.round(bitmap.width * k));
    canvas.height = Math.max(1, Math.round(bitmap.height * k));
    canvas.getContext('2d').drawImage(bitmap, 0, 0, canvas.width, canvas.height);
    bitmap.close();
    for (const [type, quality] of [['image/webp', 0.9], ['image/webp', 0.6]]) {
      const blob = await new Promise((ok) => canvas.toBlob(ok, type, quality));
      if (blob && blob.size <= MAX_BYTES) return new File([blob], blob.type === 'image/webp' ? 'sticker.webp' : 'sticker.png', { type: blob.type });
    }
    throw new Error('Картинка слишком сложная, выберите другую');
  }

  function compose(pack) {
    const files = [];
    const room = MAX_ITEMS - (pack?.items.length || 0);
    const title = el('input', { type: 'text', maxlength: '32', placeholder: 'Например, Мой кот' });
    const grid = el('div', { class: 'pack-grid' });
    const picker = el('input', { type: 'file', accept: 'image/png,image/jpeg,image/webp,image/gif', multiple: true, hidden: true });
    const save = button(pack ? 'Добавить' : 'Создать набор', 'btn-primary', publish);
    const paint = () => {
      grid.replaceChildren(...files.map((f) => el('span', { class: 'pack-item' }, el('img', { class: 'own-sticker', src: f.url, alt: '' }),
        iconButton('close', 'Убрать', () => { URL.revokeObjectURL(f.url); files.splice(files.indexOf(f), 1); paint(); }, 'small'))),
      ...(files.length < room ? [el('button', { type: 'button', class: 'pack-add', title: 'Выбрать картинки', 'aria-label': 'Выбрать картинки', onclick: () => picker.click() }, icon('plus', 24))] : []));
      save.disabled = !files.length || (!pack && !title.value.trim());
    };
    picker.addEventListener('change', async () => {
      const chosen = [...picker.files].slice(0, room - files.length);
      picker.value = '';
      for (const file of chosen) {
        try {
          const ready = await shrink(file);
          files.push({ file: ready, url: URL.createObjectURL(ready) });
        } catch (error) { VG.toast(error.name === 'InvalidStateError' ? `«${file.name}» не открывается` : error.message, 'error'); }
      }
      paint();
    });
    title.addEventListener('input', paint);
    async function publish() {
      save.disabled = true;
      try {
        const ids = [];
        for (const { file } of files) {
          save.textContent = `Загружаю ${ids.length + 1} из ${files.length}`;
          ids.push((await net.uploadPlain(file).promise).id);
        }
        const reply = pack ? await net.request('pack_add', { id: pack.id, files: ids }) : await net.request('pack_create', { title: title.value, files: ids });
        put(reply.pack);
        box.close();
        VG.toast(pack ? 'Стикеры добавлены' : 'Набор готов: он появился в стикерах');
      } catch (error) {
        fail(error);
        save.textContent = pack ? 'Добавить' : 'Создать набор';
        paint();
      }
    }
    const box = VG.modal({
      title: pack ? `Добавить в «${pack.title}»` : 'Новый набор стикеров',
      body: [pack ? null : el('label', { class: 'field' }, 'Название', title), grid, picker,
        el('p', { class: 'hint', text: 'До 30 картинок. Лучше всего PNG или WebP с прозрачным фоном.' })].filter(Boolean),
      actions: [save],
      onClose: () => files.forEach((f) => URL.revokeObjectURL(f.url)),
    });
    paint();
  }

  // Вкладка «Стикеры» под встроенными.
  function section(send) {
    const box = el('div', { class: 'own-packs' });
    const paint = () => box.replaceChildren(
      ...(packs || []).map((pack) => el('section', {},
        el('header', {}, el('b', { text: pack.title }), iconButton('more', 'Набор', () => { VG.closePopover(); dialog(pack); }, 'small')),
        el('div', { class: 'pack-grid' }, pack.items.map((file) => el('button', { type: 'button', class: 'sticker-pick', 'aria-label': 'Отправить стикер', onclick: () => send('f' + file) }, picture(file, 62)))))),
      el('button', { type: 'button', class: 'btn', text: 'Создать свой набор', onclick: () => { VG.closePopover(); compose(); } }));
    paint();
    load().then(paint).catch(() => {});
    return box;
  }

  VG.packs = { show, section, reset: () => { packs = null; } };
})(window.VG);

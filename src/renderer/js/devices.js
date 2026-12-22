/* Свои устройства и удаление своего аккаунта. */
'use strict';

(function (VG) {
  const { el, store, net } = VG;
  const fail = (error) => VG.toast(error.message, 'error');
  const button = (text, kind, onclick) => el('button', { type: 'button', class: `btn ${kind}`, text, onclick });

  async function dialog() {
    const list = el('div', { class: 'device-list' }, el('p', { class: 'hint', text: 'Загружаю…' }));
    const others = button('Выйти на всех остальных', 'btn-danger', async () => {
      if (await VG.confirmDialog('Выйти на остальных устройствах?', 'Там придётся снова войти по коду из письма.', 'Выйти')) drop({ others: true });
    });
    VG.modal({ title: 'Мои устройства', body: [list], actions: [others] });
    async function drop(what) {
      try {
        await net.request('session_drop', what);
        VG.toast('Готово: там аккаунт закрыт');
        load();
      } catch (error) { fail(error); }
    }
    async function load() {
      try {
        const { items } = await net.request('sessions', {});
        others.parentNode.hidden = items.length < 2;
        list.replaceChildren(...items.map((s) => el('div', { class: 'device-row' },
          el('div', {}, el('b', { text: s.device || 'Неизвестное устройство' }),
            el('span', { text: s.current ? 'Это устройство' : `Был вход ${VG.when(s.seenAt || s.createdAt)}` })),
          s.current ? null : button('Выйти', 'small-btn', () => drop({ id: s.id })))));
      } catch (error) { list.replaceChildren(el('p', { class: 'form-error', text: error.message })); }
    }
    load();
  }

  function remove() {
    const name = store.me.username;
    const input = el('input', { type: 'text', autocomplete: 'off', spellcheck: 'false', placeholder: name });
    const error = el('p', { class: 'form-error', role: 'alert' });
    const go = button('Удалить навсегда', 'btn-danger', async () => {
      go.disabled = true;
      try {
        await net.request('delete_me', { username: input.value });
        box.close();
        VG.toast('Аккаунт удалён');
        VG.screens.logout();
      } catch (failure) {
        error.textContent = failure.message;
        go.disabled = false;
      }
    });
    go.disabled = true;
    input.addEventListener('input', () => { go.disabled = input.value.trim().replace(/^@/, '').toLowerCase() !== name.toLowerCase(); });
    const box = VG.modal({
      title: 'Удалить аккаунт',
      body: [
        el('p', { text: 'Исчезнут профиль, страница, ваши сообщения, подарки и личные чаты, в том числе у собеседников. Вернуть ничего нельзя.' }),
        el('label', { class: 'field' }, `Чтобы подтвердить, введите свой юзернейм: ${name}`, input), error,
      ],
      actions: [button('Отмена', 'btn-ghost', () => box.close()), go],
    });
  }

  VG.devices = { dialog, remove };
})(window.VG);

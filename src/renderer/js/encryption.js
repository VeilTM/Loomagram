/* Окна сквозного шифрования: замок в шапке чата, код восстановления, код безопасности. */
'use strict';

(function (VG) {
  const { el, iconButton, modal, net, store } = VG;
  let asked = false; // код просим сам только один раз за запуск

  const button = (text, kind, onclick) => el('button', { type: 'button', class: 'btn ' + (kind || ''), text, onclick });
  const hint = (text) => el('p', { class: 'hint', text });

  function showCode(code, fresh) {
    if (!code) return;
    const dialog = modal({
      title: 'Код восстановления',
      body: [
        hint(fresh
          ? 'Личные чаты и звонки теперь зашифрованы. Запишите этот код: он понадобится, чтобы прочитать переписку на другом компьютере.'
          : 'С этим кодом личная переписка откроется на другом компьютере.'),
        el('p', { class: 'recovery-code', text: code }),
        hint('Никому его не отправляйте. Если вы потеряете и код, и этот компьютер, старую переписку не сможет восстановить никто, даже владелец сервера.'),
      ],
      actions: [
        button('Скопировать', 'btn-ghost', () => VG.copy(code)),
        button('Я записал', '', () => dialog.close()),
      ],
    });
  }

  // Ключ сменился — переписку на экране надо расшифровать заново.
  const reload = () => location.reload();

  function enterDialog() {
    const input = el('input', { type: 'text', autocomplete: 'off', spellcheck: 'false', placeholder: 'XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XXXX' });
    const error = el('p', { class: 'hint form-error', role: 'alert' });
    const enter = async () => {
      try {
        await net.e2e.enterCode(input.value);
        reload();
      } catch (problem) {
        error.textContent = problem.message;
      }
    };
    input.addEventListener('keydown', (e) => { if (e.key === 'Enter') enter(); });
    const dialog = modal({
      title: 'Введите код восстановления',
      body: [
        hint('Личная переписка зашифрована. Чтобы читать её здесь, введите код. Он есть на прежнем компьютере: меню → «Шифрование».'),
        el('label', { class: 'field' }, 'Код', input),
        error,
      ],
      actions: [
        button('Код потерян', 'btn-ghost', async () => {
          const sure = await VG.confirmDialog('Начать с новым ключом?',
            'Старые личные сообщения на этом компьютере больше не прочитать. Собеседники увидят, что ваш ключ сменился.', 'Начать заново');
          if (!sure) return;
          try {
            await net.e2e.startOver();
            dialog.close();
          } catch (problem) {
            error.textContent = problem.message;
          }
        }),
        button('Открыть переписку', '', enter),
      ],
    });
  }

  function settings() {
    const status = net.e2e.status();
    if (status === 'need-code') enterDialog();
    else if (status === 'ready') showCode(net.e2e.code(), false);
    else VG.toast('Сервер пока не поддерживает шифрование: его нужно обновить');
  }

  const TITLES = {
    sealed: 'Переписка зашифрована',
    open: 'Этот чат пока не зашифрован',
    changed: 'Ключ собеседника сменился',
    locked: 'Введите код восстановления',
  };

  async function chatDialog(channel) {
    const state = net.e2e.state(channel.id);
    if (state === 'locked') return enterDialog();
    const saved = store.isSaved(channel);
    const peer = saved ? null : store.dmPeer(channel);
    const body = [];
    if (state === 'open') {
      body.push(hint(peer.isBot
        ? 'Переписка с ботами не шифруется: администратор сервера может её прочитать.'
        : `${peer.displayName} пользуется старой версией Loomagram. Пока она не обновится, сервер может читать эту переписку.`));
    } else {
      const code = saved ? null : await net.e2e.fingerprint(channel.id);
      body.push(hint(state === 'changed'
        ? `Так бывает, если ${peer.displayName} начинает с новым ключом. Но так же выглядит и подмена ключа сервером. Сверьте код по телефону или при встрече.`
        : saved ? 'Заметки в «Избранном» можете прочитать только вы.'
          : 'Сообщения, файлы и звонки этого чата хранятся зашифрованными.'));
      if (code) {
        body.push(el('p', { class: 'recovery-code', text: code }),
          hint(`Код безопасности. Если у собеседника (${peer.displayName}) такой же код, переписка не перехвачена.`));
      }
    }
    let dialog = null;
    if (state === 'changed') {
      body.push(button('Доверять новому ключу', '', async () => {
        await net.e2e.trust(channel.id);
        dialog.close();
      }));
    }
    dialog = modal({ title: TITLES[state], body });
    return dialog;
  }

  // Замок в шапке личного чата.
  VG.encryption = {
    settings,
    button(channel) {
      if (channel.kind !== 'dm') return null;
      const state = net.e2e.state(channel.id);
      if (state === 'none') return null;
      return iconButton('lock', TITLES[state], () => chatDialog(channel), state === 'sealed' ? 'lock-ok' : 'lock-warn');
    },
  };

  // Ключ создаётся и привязывается к аккаунту сам: человеку ничего показывать и вводить не нужно.
  net.on('e2e-recovered', reload);
  net.on('ready', async () => {
    await net.e2e.settled();
    if (net.e2e.status() !== 'need-code' || asked) return;
    asked = true;
    enterDialog(); // запасной путь: на сервере ключа нет
  });
  net.e2e.onChange(() => VG.render('header', 'feed', 'sidebar'));
})(window.VG);

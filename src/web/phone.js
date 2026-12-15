/* Телефонная раскладка: на экране либо список чатов, либо переписка. */
'use strict';
(function (VG) {
  const narrow = () => window.matchMedia('(max-width: 700px)').matches;
  const list = () => document.body.classList.add('list-view');
  const chat = () => document.body.classList.remove('list-view');
  list();

  // Чат открывается только по действию человека: при запуске показываем список.
  const open = VG.chat.open;
  VG.chat.open = (channelId) => {
    if (navigator.userActivation?.isActive) chat();
    return open(channelId);
  };
  document.addEventListener('click', (event) => {
    if (event.target.closest('.chat-row')) chat();
  });

  const back = document.createElement('button');
  back.type = 'button';
  back.className = 'icon-btn phone-back';
  back.setAttribute('aria-label', 'К списку чатов');
  back.textContent = '‹';
  back.onclick = list;
  document.querySelector('.chat-head').prepend(back);

  /** Кнопка «назад» Android. -> false, если закрывать уже нечего. */
  window.vgBack = () => {
    const dialog = [...document.querySelectorAll('dialog[open]')].pop();
    if (dialog) { dialog.close(); return true; }
    if (VG.closePopover() || VG.sidebar.closeDrawer() || VG.calls.collapse() || VG.composer.cancelContext()) return true;
    if (VG.store.panel) { VG.app.togglePanel(null); return true; }
    if (narrow() && !document.body.classList.contains('list-view')) { list(); return true; }
    return false;
  };
})(window.VG);

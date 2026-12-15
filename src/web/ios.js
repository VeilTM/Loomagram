/* На iPhone и iPad веб-версия работает только с экрана «Домой»: там она открывается как программа. */
'use strict';
(function () {
  const ios = /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1);
  const standalone = navigator.standalone === true || window.matchMedia('(display-mode: standalone)').matches;
  if (!ios || standalone) return;
  const show = () => {
    const box = document.createElement('div');
    box.className = 'ios-install';
    box.innerHTML = `
      <div class="ios-card">
        <img src="/phone/icon.png" alt="" width="72" height="72">
        <h1>Добавьте Loomagram на экран «Домой»</h1>
        <p>На iPhone Loomagram работает как программа с экрана «Домой».</p>
        <ol>
          <li>Нажмите <b>«Поделиться»</b> <span class="ios-share" aria-hidden="true"></span> внизу Safari.</li>
          <li>Выберите <b>«На экран „Домой“»</b>.</li>
          <li>Откройте Loomagram со значка на экране.</li>
        </ol>
      </div>`;
    document.body.append(box);
  };
  if (document.body) show();
  else document.addEventListener('DOMContentLoaded', show);
})();

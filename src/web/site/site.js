/* Подсвечивает платформу посетителя и ведёт главную кнопку прямо к его файлу. */
'use strict';
(function () {
  const ua = navigator.userAgent;
  const os = /iPhone|iPad|iPod/.test(ua) || (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1) ? 'ios'
    : /Android/.test(ua) ? 'android'
      : /Windows/.test(ua) ? 'windows'
        : /Linux|X11|CrOS/.test(ua) ? 'linux' : 'web';
  const row = document.querySelector(`.platform[data-os="${os}"]`);
  if (!row) return;
  row.classList.add('is-yours');
  const main = row.querySelector('.file-main');
  const cta = document.getElementById('cta-main');
  const names = { windows: 'Скачать для Windows', linux: 'Скачать для Linux', android: 'Скачать для Android', ios: 'Открыть на iPhone', web: 'Открыть в браузере' };
  if (main && cta) { cta.href = main.href; cta.textContent = names[os]; }
})();

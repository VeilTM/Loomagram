/* Экраны до чата: вход и регистрация, ожидание связи. Сервер задан сборкой, выбирать нечего. */
'use strict';

(function (VG) {
  const { $, storage, net } = VG;

  const USERNAME = /^[a-zA-Zа-яА-ЯёЁ0-9_.-]{3,24}$/;
  const SCREENS = ['auth', 'boot'];
  const RETRY_MS = 3000;

  let build = null; // {mode: 'host'|'join', invite} — из сборки приложения
  let session = storage.get('session', null); // {mode, invite, token}
  let pendingEndpoint = null; // куда отправлять вход/регистрацию
  let authTab = 'login';
  let flow = 0; // отменяет результаты брошенных попыток
  let retryBoot = null;

  function show(name) {
    for (const id of SCREENS) $('screen-' + id).hidden = id !== name;
    $('screen-app').hidden = name !== 'app';
  }

  const current = () => (!$('screen-app').hidden ? 'app' : SCREENS.find((id) => !$('screen-' + id).hidden));

  function saveSession(next) {
    session = next;
    storage.set('session', next);
  }

  function boot(title, noteText, canRetry) {
    $('boot-title').textContent = title;
    $('boot-note').textContent = noteText || '';
    $('boot-retry').hidden = !canRetry;
    show('boot');
  }

  /* ---------- подключение с сохранённым токеном ---------- */

  function connect(next) {
    flow += 1;
    saveSession(next);
    retryBoot = () => net.retryNow();
    boot(next.mode === 'host' ? 'Запускаю сервер…' : 'Подключаюсь…');
    net.start(next);
  }

  function onStatus() {
    if (current() !== 'boot' || net.status === 'offline') return;
    if (net.lastError) boot('Пока не получается подключиться', `${net.lastError}. Пробую ещё раз…`.replace('..', '.'), true);
  }

  /* ---------- поиск сервера (или запуск своего) перед входом ---------- */

  // Сервер может быть выключен, поэтому пробуем снова и снова, пока не найдётся.
  async function find(message) {
    const mine = ++flow;
    const hosting = build.mode === 'host';
    net.stop();
    retryBoot = () => find(message);
    boot(hosting ? 'Запускаю сервер…' : 'Ищу сервер…');
    try {
      const endpoint = await net.resolve(build.mode, build.invite);
      if (mine === flow) showAuth(endpoint, message);
    } catch (error) {
      if (mine !== flow) return;
      if (hosting) {
        boot('Сервер не запустился', error.message, true);
        return;
      }
      boot('Сервер сейчас недоступен', `${error.message} Пробую ещё раз…`, true);
      setTimeout(() => { if (mine === flow) find(message); }, RETRY_MS);
    }
  }

  /* ---------- вход и регистрация ---------- */

  function setTab(tab) {
    authTab = tab;
    const login = tab === 'login';
    $('tab-login').setAttribute('aria-selected', String(login));
    $('tab-register').setAttribute('aria-selected', String(!login));
    $('auth-rules').hidden = login;
    $('auth-password').setAttribute('autocomplete', login ? 'current-password' : 'new-password');
    $('auth-submit').textContent = login ? 'Войти' : 'Создать аккаунт';
    $('auth-error').textContent = '';
  }

  function showAuth(endpoint, message) {
    pendingEndpoint = endpoint;
    $('auth-server').textContent = build.mode === 'host' ? 'Ваш сервер запущен. Войдите или заведите аккаунт.'
      : `Сервер найден ${VG.sidebar.VIA[endpoint.via] || ''}.`;
    setTab(storage.get('username', '') ? 'login' : 'register');
    $('auth-username').value = storage.get('username', '');
    $('auth-password').value = '';
    $('auth-error').textContent = message || '';
    $('auth-submit').disabled = false;
    show('auth');
    ($('auth-username').value ? $('auth-password') : $('auth-username')).focus();
  }

  async function authorize(e) {
    e.preventDefault();
    const username = $('auth-username').value.trim();
    const password = $('auth-password').value;
    const error = $('auth-error');
    if (!username || !password) {
      error.textContent = 'Введите имя пользователя и пароль';
      return;
    }
    if (authTab === 'register') {
      if (!USERNAME.test(username)) {
        error.textContent = 'Имя: 3–24 символа — буквы, цифры, точка, дефис, подчёркивание';
        return;
      }
      if (password.length < 6) {
        error.textContent = 'Пароль должен быть не короче 6 символов';
        return;
      }
    }
    const mine = ++flow;
    const path = authTab === 'login' ? '/api/login' : '/api/register';
    const body = () => ({ username, password, accessToken: pendingEndpoint.accessToken });
    error.textContent = '';
    $('auth-submit').disabled = true;
    try {
      let reply;
      try {
        reply = await net.post(pendingEndpoint, path, body());
      } catch (failure) {
        if (failure.code !== 'network') throw failure;
        // адрес мог смениться, пока заполняли форму
        pendingEndpoint = await net.resolve(build.mode, build.invite);
        reply = await net.post(pendingEndpoint, path, body());
      }
      if (mine !== flow) return;
      storage.set('username', username);
      $('auth-password').value = '';
      connect({ mode: build.mode, invite: build.invite, token: reply.token });
    } catch (failure) {
      if (mine !== flow) return;
      error.textContent = failure.message;
      $('auth-submit').disabled = false;
    }
  }

  // Снова показать вход (выход из аккаунта, протухшая сессия или блокировка).
  function reauth(message) {
    saveSession({ mode: build.mode, invite: build.invite, token: null });
    return find(message);
  }

  function logout() {
    VG.app.teardown();
    reauth();
  }

  function expired() {
    VG.app.teardown();
    reauth('Сессия закончилась. Войдите снова.');
  }

  // Только у хоста: выключить сервер и закрыть приложение. Вход при следующем запуске сохраняется.
  async function stopServer() {
    VG.app.teardown();
    flow += 1;
    boot('Выключаю сервер…');
    try {
      await window.vibegram.stopHost();
      await window.vibegram.quit();
    } catch (error) {
      VG.toast(error.message, 'error');
    }
  }

  function init() {
    $('auth-form').addEventListener('submit', authorize);
    $('tab-login').addEventListener('click', () => setTab('login'));
    $('tab-register').addEventListener('click', () => setTab('register'));
    $('boot-retry').addEventListener('click', () => retryBoot?.());
  }

  async function begin() {
    boot('Запускаюсь…');
    build = await window.vibegram.getMode();
    // Токен от другого сервера (клиент пересобрали) не годится.
    const same = session?.mode === build.mode && (build.mode === 'host' || session.invite === build.invite);
    if (same && session.token) connect(session);
    else find();
  }

  VG.screens = {
    init, begin, show, current, onStatus, logout, expired, stopServer,
    mode: () => build?.mode,
  };
})(window.VG);

/* Экраны до чата: вход и регистрация, ожидание связи. Сервер задан сборкой, выбирать нечего. */
'use strict';

(function (VG) {
  const { $, storage, net } = VG;

  const USERNAME = /^[a-zA-Zа-яА-ЯёЁ0-9_.-]{3,24}$/;
  const SCREENS = ['auth', 'boot'];
  const RETRY_MS = 3000;

  let build = null; // {mode: 'host'|'join', invite, admin} — из сборки приложения
  let session = storage.get('session', null); // {mode, invite, token}
  let pendingEndpoint = null; // куда отправлять вход/регистрацию
  let step = 'email';
  let resendTimer = null;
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

  /* ---------- вход по коду из письма ---------- */

  const SUBMIT = { email: 'Получить код', code: 'Войти', name: 'Создать аккаунт', old: 'Привязать к почте' };
  const FOCUS = { email: 'auth-email', code: 'auth-code', name: 'auth-display', old: 'auth-old-username' };
  const value = (id) => $(id).value.trim();

  function setStep(next) {
    step = next;
    for (const node of document.querySelectorAll('.auth-step')) node.hidden = node.dataset.step !== next;
    $('auth-submit').textContent = SUBMIT[next];
    $('auth-submit').disabled = false;
    $('auth-error').textContent = '';
    $(FOCUS[next]).focus();
  }

  // Повторное письмо — не чаще раза в минуту: сервер всё равно откажет.
  function countdown(seconds) {
    clearTimeout(resendTimer);
    const link = $('auth-resend');
    link.disabled = seconds > 0;
    link.textContent = seconds > 0 ? `Отправить ещё раз через ${seconds} с` : 'Отправить ещё раз';
    if (seconds > 0) resendTimer = setTimeout(() => countdown(seconds - 1), 1000);
  }

  function showAuth(endpoint, message) {
    pendingEndpoint = endpoint;
    $('auth-server').textContent = build.mode === 'host' ? 'Ваш сервер запущен.'
      : `Сервер найден ${VG.sidebar.VIA[endpoint.via] || ''}.`;
    $('auth-mail').hidden = build.mode !== 'host';
    $('auth-email').value = storage.get('email', '');
    for (const id of ['auth-code', 'auth-display', 'auth-username', 'auth-old-username', 'auth-old-password']) $(id).value = '';
    countdown(0);
    show('auth');
    setStep('email');
    $('auth-error').textContent = message || '';
  }

  async function post(path, data) {
    const body = () => ({ ...data, accessToken: pendingEndpoint.accessToken });
    try {
      return await net.post(pendingEndpoint, path, body());
    } catch (failure) {
      if (failure.code !== 'network') throw failure;
      // адрес мог смениться, пока заполняли форму
      pendingEndpoint = await net.resolve(build.mode, build.invite);
      return net.post(pendingEndpoint, path, body());
    }
  }

  async function sendCode(email) {
    // Владельцу сервера сначала нужно настроить почту: иначе письму неоткуда уйти.
    if (build.mode === 'host' && !(await window.vibegram.getMail()).configured) {
      VG.dialogs.mailSetup(() => $('auth-form').requestSubmit());
      return false;
    }
    try {
      await post('/api/code', { email });
    } catch (failure) {
      if (failure.message === 'Не найдено') throw new Error('Сервер ещё не обновлён: вход по почте пока не работает');
      // код уже в пути — просто даём его ввести
      if (!failure.message.startsWith('Код уже отправлен')) throw failure;
    }
    storage.set('email', email);
    $('auth-sent').textContent = `Код отправлен на ${email}`;
    countdown(60);
    return true;
  }

  async function finish(extra) {
    const reply = await post('/api/login', { email: value('auth-email'), code: value('auth-code'), device: VG.device(), ...extra });
    if (reply.needName) return false;
    $('auth-old-password').value = '';
    clearTimeout(resendTimer);
    connect({ mode: build.mode, invite: build.invite, token: reply.token });
    return true;
  }

  const STEPS = {
    async email() {
      const email = value('auth-email');
      if (!/^\S+@\S+\.\S{2,}$/.test(email)) throw new Error('Проверьте адрес почты');
      if (await sendCode(email)) {
        $('auth-code').value = '';
        setStep('code');
      }
    },
    async code() {
      if (!/^\d{6}$/.test(value('auth-code'))) throw new Error('Введите шесть цифр из письма');
      if (!(await finish())) setStep('name');
    },
    async name() {
      const username = value('auth-username').replace(/^@/, '');
      if (!USERNAME.test(username)) throw new Error('Юзернейм: 3–24 символа — буквы, цифры, точка, дефис, подчёркивание');
      await finish({ username, displayName: value('auth-display') || undefined, ref: VG.alerts.ref() });
    },
    async old() {
      const oldUsername = value('auth-old-username');
      const oldPassword = $('auth-old-password').value;
      if (!oldUsername || !oldPassword) throw new Error('Введите прежние имя и пароль');
      await finish({ oldUsername, oldPassword });
    },
  };

  async function authorize(e) {
    e?.preventDefault();
    const button = $('auth-submit');
    if (button.disabled) return;
    const mine = flow;
    const error = $('auth-error');
    error.textContent = '';
    button.disabled = true;
    try {
      await STEPS[step]();
    } catch (failure) {
      if (mine === flow) error.textContent = failure.message;
    }
    button.disabled = false;
  }

  async function resend() {
    $('auth-resend').disabled = true;
    try {
      await sendCode(value('auth-email'));
      $('auth-error').textContent = '';
    } catch (failure) {
      $('auth-error').textContent = failure.message;
      countdown(0);
    }
  }

  // Снова показать вход (выход из аккаунта, протухшая сессия или блокировка).
  function reauth(message) {
    saveSession({ mode: build.mode, invite: build.invite, token: null });
    return find(message);
  }

  function logout() {
    VG.alerts.forget();
    // сервер забывает токен: украденная копия после выхода не пустит
    if (session.token && net.endpoint) net.post(net.endpoint, '/api/logout', { token: session.token }).catch(() => {});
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
    $('auth-code').addEventListener('input', () => {
      const code = $('auth-code');
      code.value = code.value.replace(/\D/g, '').slice(0, 6);
      if (code.value.length === 6) authorize(); // последняя цифра — сразу входим
    });
    $('auth-back').addEventListener('click', () => setStep('email'));
    $('auth-resend').addEventListener('click', resend);
    $('auth-have').addEventListener('click', () => setStep('old'));
    $('auth-fresh').addEventListener('click', () => setStep('name'));
    $('auth-mail').addEventListener('click', () => VG.dialogs.mailSetup());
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

  VG.screens = { isAdminApp: () => Boolean(build?.admin),
    init, begin, show, current, onStatus, logout, expired, stopServer,
    mode: () => build?.mode,
  };
})(window.VG);

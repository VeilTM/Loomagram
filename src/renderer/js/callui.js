/* Интерфейс звонков: плашка в колонке, «сцена» с участниками, входящий вызов. */
'use strict';

(function (VG) {
  const { $, el, icon, iconButton, avatar, reconcile, store } = VG;
  const voice = VG.voice;

  const dismissed = new Set(); // личные звонки, на которые не нужно снова звонить
  const notified = new Set();
  let ringTimer = null;
  let ringContext = null;

  function controls() {
    const joined = voice.state === 'joined';
    const screen = iconButton(voice.screen ? 'screenOff' : 'screen', voice.screen ? 'Остановить демонстрацию' : 'Показать экран',
      () => voice.toggleScreen(), 'ctl' + (voice.screen ? ' on' : ''));
    screen.disabled = !joined;
    return el('div', { class: 'controls' },
      iconButton(voice.muted ? 'micOff' : 'mic', voice.muted ? 'Включить микрофон' : 'Выключить микрофон',
        () => voice.toggleMute(), 'ctl' + (voice.muted ? ' off' : '')),
      iconButton(voice.deafened ? 'deaf' : 'headphones', voice.deafened ? 'Включить звук' : 'Оглушить (выключить звук и микрофон)',
        () => voice.toggleDeafen(), 'ctl' + (voice.deafened ? ' off' : '')),
      screen,
      iconButton('hangup', 'Отключиться', () => voice.leave(), 'ctl hang'));
  }

  const controlSig = () => [voice.state, voice.muted, voice.deafened, Boolean(voice.screen)];

  function renderCallbar() {
    const bar = $('callbar');
    const channel = store.channels.get(voice.channelId);
    bar.hidden = !channel;
    if (!channel) {
      VG.clear(bar);
      return;
    }
    const problem = voice.trouble().length > 0;
    const label = voice.state === 'joining' ? 'Подключаю голос…'
      : voice.state === 'waiting' ? 'Жду связи с сервером…'
        : problem ? 'Есть проблемы с соединением'
          : channel.kind === 'dm' ? 'Идёт звонок' : 'Голос подключён';
    reconcile(bar, [{
      key: 'bar',
      sig: JSON.stringify([channel.id, store.title(channel), label, problem, ...controlSig()]),
      make: () => el('div', {},
        el('button', { type: 'button', class: 'call-info' + (voice.state === 'joined' && !problem ? '' : ' warn'), onclick: () => VG.chat.open(channel.id) },
          el('strong', { text: label }),
          el('span', { text: store.title(channel) })),
        controls()),
    }]);
  }

  function tile(participant, mine) {
    const user = store.user(participant.userId);
    const video = mine && participant.screen ? voice.videoFor(user.id) : null;
    const problem = mine && voice.trouble().includes(user.id);
    return {
      key: 'p' + user.id,
      sig: JSON.stringify([user.displayName, user.color, user.avatarFileId, participant.muted, participant.deafened,
        participant.screen, Boolean(video), video?.srcObject?.id, problem, VG.net.endpoint?.url]),
      make: () => el('div', { class: 'tile' + (video ? ' has-video' : '') + (problem ? ' problem' : ''), dataset: { voiceUser: user.id } },
        video
          ? el('button', {
            type: 'button',
            class: 'video-box',
            title: 'Развернуть на весь экран',
            onclick: () => (document.fullscreenElement ? document.exitFullscreen() : video.requestFullscreen()),
          }, video)
          : avatar(user, { size: 64 }),
        el('div', { class: 'tile-name' },
          el('span', { text: user.displayName }),
          participant.muted ? icon('micOff', 14) : null,
          participant.deafened ? icon('deaf', 14) : null,
          participant.screen && !video ? el('span', { class: 'live-tag', text: 'экран' }) : null)),
      update: () => { if (video?.paused) video.play().catch(() => {}); },
    };
  }

  function renderStage() {
    const stage = $('stage');
    const channel = store.channel();
    const participants = channel ? store.voice.get(channel.id) || [] : [];
    const mine = Boolean(channel) && voice.channelId === channel.id;
    const show = channel && (channel.kind === 'voice' || (channel.kind === 'dm' && (participants.length > 0 || mine)));
    stage.hidden = !show;
    if (!show) {
      VG.clear(stage);
      return;
    }

    const items = [];
    const trouble = mine ? voice.trouble() : [];
    if (trouble.length) {
      const names = trouble.map((id) => store.user(id).displayName).join(', ');
      items.push({
        key: 'trouble',
        sig: names,
        make: () => el('div', { class: 'notice' }, icon('warn'),
          el('div', {},
            el('strong', { text: `Не получается соединиться напрямую: ${names}` }),
            el('p', { text: 'Так бывает за строгими роутерами и мобильным интернетом. Установите Tailscale на оба компьютера, войдите в одну сеть Tailscale и подключитесь снова.' }))),
      });
    }

    const sharing = mine && participants.some((p) => p.screen);
    stage.classList.toggle('sharing', sharing);
    stage.classList.toggle('full', channel.kind === 'voice');

    if (participants.length) {
      items.push({
        key: 'tiles',
        sig: String(channel.id),
        make: () => el('div', { class: 'tiles' }),
        update: (node) => reconcile(node, participants.map((p) => tile(p, mine))),
      });
    }

    let text = '';
    if (!participants.length) text = mine ? 'Подключаюсь…' : 'В канале пока никого.';
    else if (mine && channel.kind === 'dm' && participants.every((p) => p.userId === store.me.id)) {
      text = `Звоним: ждём, когда ${store.title(channel)} ответит…`;
    } else if (!mine && channel.kind === 'dm') text = 'Идёт звонок';
    if (text) items.push({ key: 'note', sig: text, make: () => el('p', { class: 'stage-note', text }) });

    if (mine) {
      items.push({ key: 'controls', sig: JSON.stringify(controlSig()), make: controls });
    } else {
      const label = channel.kind === 'dm' ? 'Присоединиться к звонку' : 'Войти в голосовой';
      items.push({
        key: 'join',
        sig: label + channel.id,
        make: () => el('button', { type: 'button', class: 'btn btn-primary stage-join', text: label, onclick: () => voice.join(channel.id) }),
      });
    }
    reconcile(stage, items);
    voice.paintSpeaking();
  }

  /* ---------- входящий звонок ---------- */

  function beep() {
    try {
      ringContext ||= new AudioContext();
      ringContext.resume();
      [[523, 0], [659, 0.18]].forEach(([frequency, delay]) => {
        const osc = ringContext.createOscillator();
        const gain = ringContext.createGain();
        const at = ringContext.currentTime + delay;
        osc.frequency.value = frequency;
        gain.gain.setValueAtTime(0.0001, at);
        gain.gain.exponentialRampToValueAtTime(0.12, at + 0.03);
        gain.gain.exponentialRampToValueAtTime(0.0001, at + 0.3);
        osc.connect(gain).connect(ringContext.destination);
        osc.start(at);
        osc.stop(at + 0.35);
      });
    } catch { /* без звука тоже можно */ }
  }

  function ring(on) {
    if (on && !ringTimer) {
      beep();
      ringTimer = setInterval(beep, 2000);
    } else if (!on && ringTimer) {
      clearInterval(ringTimer);
      ringTimer = null;
    }
  }

  function ringing() {
    if (!store.me) return [];
    return [...store.channels.values()].filter((channel) => {
      if (channel.kind !== 'dm' || voice.channelId === channel.id || dismissed.has(channel.id)) return false;
      const participants = store.voice.get(channel.id) || [];
      return participants.length > 0 && !participants.some((p) => p.userId === store.me.id);
    });
  }

  function renderIncoming() {
    const box = $('incoming');
    const calls = ringing();
    for (const id of [...notified]) if (!calls.some((c) => c.id === id)) notified.delete(id);
    const channel = calls[0];
    box.hidden = !channel;
    ring(Boolean(channel));
    if (!channel) {
      VG.clear(box);
      return;
    }
    const peer = store.dmPeer(channel);
    if (!notified.has(channel.id)) {
      notified.add(channel.id);
      VG.app.notify('Входящий звонок', peer.displayName, channel.id, 'call');
    }
    reconcile(box, [{
      key: 'call' + channel.id,
      sig: JSON.stringify([peer.displayName, peer.color, peer.avatarFileId, VG.net.endpoint?.url]),
      make: () => el('div', { class: 'incoming-card' },
        avatar(peer, { size: 48 }),
        el('div', { class: 'incoming-text' }, el('strong', { text: peer.displayName }), el('span', { text: 'Входящий звонок' })),
        el('button', {
          type: 'button',
          class: 'btn btn-accept',
          text: 'Принять',
          onclick: () => {
            VG.chat.open(channel.id);
            voice.join(channel.id);
          },
        }),
        el('button', {
          type: 'button',
          class: 'btn btn-danger',
          text: 'Отклонить',
          onclick: () => {
            dismissed.add(channel.id);
            VG.render('incoming');
          },
        })),
    }]);
  }

  function reset() {
    dismissed.clear();
    notified.clear();
    ring(false);
    $('incoming').hidden = true;
  }

  VG.onRender('callbar', renderCallbar);
  VG.onRender('stage', renderStage);
  VG.onRender('incoming', renderIncoming);
  VG.calls = { dismissed, reset };
})(window.VG);

/* Голос и демонстрация экрана. Всё идёт через сервер тем же соединением, что и чат:
   прямые соединения между участниками за VPN и чужими роутерами часто не устанавливаются. */
'use strict';

(function (VG) {
  const { el, store, net, media, storage } = VG;

  const ALONE_TIMEOUT = 12000; // собеседник мог просто переподключаться
  const SPEAK_LEVEL = 0.035;

  const remotes = new Map(); // userId -> {players: Map<вид, проигрыватель>, video, packets}
  const meters = new Map(); // userId -> {analyser, source, data, until, peak}
  const speaking = new Set();
  let audioContext = null;
  let output = null; // общий выход: «оглушить» выключает его
  let meterTimer = null;
  let ticket = 0;
  let mutedBeforeDeafen = false;
  let hadCompany = false;
  let aloneTimer = null;
  let present = new Set(); // кто уже был в комнате
  let stopMic = null;
  let stopScreenAudio = null;
  let screenSender = null;
  let cameraSender = null;
  let watched = false; // следит ли за клавишей отдельная программа

  const voice = {
    channelId: null,
    state: 'idle', // idle | joining | joined | waiting
    muted: false,
    deafened: false,
    mic: null,
    screen: null,
    camera: null,
    talking: false,
  };

  /* «Говорить по нажатию»: {on, key, label} */
  const pushToTalk = () => storage.get('ptt', { on: false, key: null, label: '' });
  const holding = () => pushToTalk().on && pushToTalk().key !== null;
  // Слышно ли сейчас микрофон.
  const open = () => !voice.muted && (!holding() || voice.talking);

  function applyMic() {
    const track = voice.mic?.getAudioTracks()[0];
    if (track) track.enabled = open();
  }

  function setTalking(value) {
    if (voice.talking === value) return;
    voice.talking = value;
    applyMic();
    VG.render('callbar', 'stage');
  }

  // Клавиша отслеживается только во время звонка.
  async function watchKey() {
    const { key } = pushToTalk();
    const wanted = voice.channelId !== null && holding() ? key : null;
    watched = await window.vibegram.watchKey(wanted).catch(() => false);
    // вне Windows это обычное поведение, а не сбой — хватит подсказки в окне настройки
    if (wanted !== null && !watched && window.vibegram.platform === 'win32') VG.toast('Клавиша будет работать, только пока окно Loomagram открыто перед вами', 'error');
  }

  // Запасной путь: клавиша в самом окне.
  function domKey(down) {
    return (event) => {
      if (watched || !holding() || voice.channelId === null) return;
      const key = event.type.startsWith('mouse') ? { 3: 5, 4: 6 }[event.button] : event.keyCode;
      if (key === pushToTalk().key) setTalking(down);
    };
  }

  /* громкость каждого собеседника, в процентах */
  const volumeOf = (userId) => storage.get('volumes', {})[userId] ?? 100;
  function setVolume(userId, percent) {
    storage.set('volumes', { ...storage.get('volumes', {}), [userId]: percent });
    const entry = remotes.get(userId);
    if (entry?.gain) entry.gain.gain.value = percent / 100;
  }

  const redraw = () => VG.render('callbar', 'stage', 'sidebar', 'header', 'incoming');
  const joined = () => voice.state === 'joined';
  // Кадры личного звонка шифруются; очереди держат порядок, без него рассыпается видео.
  let outgoing = Promise.resolve();
  let incoming = Promise.resolve();

  function send(packet) {
    const channelId = voice.channelId;
    if (net.e2e.state(channelId) === 'none') return net.sendMedia(packet);
    const sealed = net.e2e.sealFrame(channelId, packet);
    outgoing = outgoing.then(async () => {
      const frame = await sealed;
      if (frame && voice.channelId === channelId) net.sendMedia(frame);
    }).catch((error) => console.warn('seal frame', error));
  }

  function context() {
    if (!audioContext) {
      audioContext = new AudioContext({ sampleRate: 48000, latencyHint: 'interactive' });
      output = audioContext.createGain();
      output.connect(audioContext.destination);
    }
    audioContext.resume();
    output.gain.value = voice.deafened ? 0 : 1;
    return audioContext;
  }

  /* ---------- индикатор говорящего ---------- */

  function paintSpeaking() {
    for (const node of document.querySelectorAll('[data-voice-user]')) {
      node.classList.toggle('speaking', speaking.has(Number(node.dataset.voiceUser)));
    }
  }

  function watch(userId, analyser, source) {
    unwatch(userId);
    meters.set(userId, { analyser, source, data: new Uint8Array(analyser.fftSize), until: 0, peak: 0 });
    meterTimer ||= setInterval(measure, 100);
  }

  function unwatch(userId) {
    meters.get(userId)?.source?.disconnect();
    meters.delete(userId);
    if (speaking.delete(userId)) paintSpeaking();
    if (!meters.size) {
      clearInterval(meterTimer);
      meterTimer = null;
    }
  }

  function measure() {
    const now = Date.now();
    let changed = false;
    for (const [userId, meter] of meters) {
      meter.analyser.getByteTimeDomainData(meter.data);
      let sum = 0;
      for (const sample of meter.data) sum += ((sample - 128) / 128) ** 2;
      const level = Math.sqrt(sum / meter.data.length);
      meter.peak = Math.max(meter.peak, level);
      const silenced = userId === store.me?.id && !open();
      if (!silenced && level > SPEAK_LEVEL) meter.until = now + 300;
      const active = !silenced && meter.until > now;
      if (active !== speaking.has(userId)) {
        speaking[active ? 'add' : 'delete'](userId);
        changed = true;
      }
    }
    if (changed) paintSpeaking();
  }

  /* ---------- микрофон ---------- */

  async function openMic() {
    try {
      return await navigator.mediaDevices.getUserMedia({
        audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true },
      });
    } catch (error) {
      console.warn('mic', error);
      VG.toast('Микрофон недоступен — вы только слушаете. Проверьте, что он подключён и разрешён в системе.', 'error');
      return null;
    }
  }

  function closeMic() {
    stopMic?.();
    stopMic = null;
    voice.mic?.getTracks().forEach((t) => { t.onended = null; t.stop(); });
    voice.mic = null;
    if (store.me) unwatch(store.me.id);
  }

  function setMic(stream) {
    voice.mic = stream;
    const track = stream?.getAudioTracks()[0];
    if (!track) return;
    track.enabled = open();
    track.onended = () => {
      closeMic();
      voice.muted = true;
      VG.toast('Микрофон отключился', 'error');
      sendState();
      redraw();
    };
    stopMic = media.sendAudio({
      track, kind: media.KIND.mic, bitrate: 40000, active: () => joined() && open(), send, context: context(),
    });
    const source = context().createMediaStreamSource(stream);
    const analyser = audioContext.createAnalyser();
    analyser.fftSize = 512;
    source.connect(analyser);
    watch(store.me.id, analyser, source);
  }

  /* ---------- что приходит от участников ---------- */

  function remote(userId) {
    let entry = remotes.get(userId);
    if (!entry) {
      entry = { players: new Map(), video: null, cam: null, gain: null, packets: 0 };
      remotes.set(userId, entry);
    }
    return entry;
  }

  function dropScreen(userId) {
    const entry = remotes.get(userId);
    if (!entry) return;
    entry.video?.close();
    entry.video = null;
    entry.players.get(media.KIND.screenAudio)?.close();
    entry.players.delete(media.KIND.screenAudio);
  }

  function dropRemote(userId) {
    const entry = remotes.get(userId);
    if (!entry) return;
    for (const player of entry.players.values()) player.close();
    entry.video?.close();
    entry.cam?.close();
    entry.gain?.disconnect();
    remotes.delete(userId);
    unwatch(userId);
  }

  function dropCamera(userId) {
    const entry = remotes.get(userId);
    entry?.cam?.close();
    if (entry) entry.cam = null;
  }

  const dropAll = () => {
    [...remotes.keys()].forEach(dropRemote);
    present = new Set();
  };

  function onMedia(buffer) {
    const channelId = voice.channelId;
    if (net.e2e.state(channelId) === 'none') return play(buffer);
    const opened = net.e2e.openFrame(channelId, buffer);
    incoming = incoming.then(async () => {
      const frame = await opened;
      if (frame && voice.channelId === channelId) play(frame);
    }).catch((error) => console.warn('open frame', error));
  }

  function play(buffer) {
    if (!joined()) return;
    const packet = media.unpack(buffer);
    if (!packet || !present.has(packet.userId)) return; // запоздавшие кадры вышедших
    const entry = remote(packet.userId);
    entry.packets += 1;
    if (packet.kind === media.KIND.screen) {
      entry.video ||= media.videoPlayer(() => VG.render('stage'));
      entry.video.push(packet);
      return;
    }
    if (packet.kind === media.KIND.camera) {
      entry.cam ||= media.videoPlayer(() => VG.render('stage'));
      entry.cam.push(packet);
      return;
    }
    let player = entry.players.get(packet.kind);
    if (player?.channels !== packet.channels) {
      player?.close();
      if (!entry.gain) {
        entry.gain = context().createGain();
        entry.gain.gain.value = volumeOf(packet.userId) / 100;
        entry.gain.connect(output);
      }
      player = media.audioPlayer(context(), entry.gain, packet.channels);
      entry.players.set(packet.kind, player);
      if (packet.kind === media.KIND.mic) watch(packet.userId, player.analyser);
    }
    player.push(packet);
  }

  function sync(participants) {
    const others = new Map(participants.filter((p) => p.userId !== store.me.id).map((p) => [p.userId, p]));
    for (const userId of [...remotes.keys()]) {
      const participant = others.get(userId);
      if (!participant) dropRemote(userId);
      else {
        if (!participant.screen) dropScreen(userId);
        if (!participant.camera) dropCamera(userId);
      }
    }
    const fresh = [...others.keys()].some((userId) => !present.has(userId));
    present = new Set(others.keys());
    if (fresh) { // новому участнику нужен ключевой кадр
      screenSender?.refresh();
      cameraSender?.refresh();
    }
  }

  /* ---------- вход и выход ---------- */

  function sendState() {
    if (!joined()) return;
    net.request('voice_update', {
      muted: voice.muted, deafened: voice.deafened, screen: Boolean(voice.screen), camera: Boolean(voice.camera),
    }).catch(() => {});
  }

  async function enter(channelId) {
    const mine = ++ticket;
    voice.state = 'joining';
    redraw();
    context();
    try {
      await media.ready();
    } catch (error) {
      console.warn('opus', error);
      VG.toast('Звонок не запустился: браузер не поддерживает нужный кодек', 'error');
      leave();
      return;
    }
    if (!voice.mic) {
      const stream = await openMic();
      if (mine !== ticket) {
        stream?.getTracks().forEach((t) => t.stop());
        return;
      }
      if (!stream) voice.muted = true;
      try {
        setMic(stream);
      } catch (error) {
        console.warn('mic setup', error);
        VG.toast('Не удалось включить микрофон в этом браузере', 'error');
        leave();
        return;
      }
    }
    try {
      const { participants } = await net.request('voice_join', { channelId });
      if (mine !== ticket) return;
      voice.state = 'joined';
      store.voice.set(channelId, participants);
      sync(participants);
      company(participants);
      if (voice.muted || voice.deafened || voice.screen || voice.camera) sendState();
      screenSender?.refresh();
      cameraSender?.refresh();
      watchKey();
      if (!net.media) VG.toast('Сервер ещё не обновлён — голос не заработает, пока не обновят программу сервера', 'error');
    } catch (error) {
      if (mine !== ticket) return;
      if (error.code === 'lost' || error.code === 'offline') {
        voice.state = 'waiting';
      } else {
        VG.toast(error.message, 'error');
        leave();
        return;
      }
    }
    redraw();
  }

  async function join(channelId) {
    if (voice.channelId === channelId && voice.state !== 'idle') return;
    if (!media.supported()) {
      VG.toast('В этом браузере звонки не работают: ему не хватает возможностей для звука. Позвоните из приложения Loomagram или с компьютера.', 'error');
      return;
    }
    if (net.status !== 'online') {
      VG.toast('Нет связи с сервером, попробуйте через пару секунд', 'error');
      return;
    }
    if (voice.channelId !== null) {
      dismissIfCall(voice.channelId);
      stopScreen();
      dropAll();
    }
    clearAlone();
    voice.channelId = channelId;
    VG.calls.dismissed.delete(channelId);
    await enter(channelId);
  }

  const dismissIfCall = (channelId) => {
    if (store.channels.get(channelId)?.kind === 'dm') VG.calls.dismissed.add(channelId);
  };

  function clearAlone() {
    hadCompany = false;
    clearTimeout(aloneTimer);
    aloneTimer = null;
  }

  // В личном звонке: если собеседник повесил трубку, завершаем и у себя.
  function company(participants) {
    if (store.channels.get(voice.channelId)?.kind !== 'dm') return;
    if (participants.some((p) => p.userId !== store.me.id)) {
      hadCompany = true;
      clearTimeout(aloneTimer);
      aloneTimer = null;
    } else if (hadCompany && !aloneTimer) {
      aloneTimer = setTimeout(() => {
        VG.toast('Звонок завершён');
        leave();
      }, ALONE_TIMEOUT);
    }
  }

  function closeScreen() {
    screenSender?.stop();
    screenSender = null;
    stopScreenAudio?.();
    stopScreenAudio = null;
    voice.screen?.getTracks().forEach((t) => { t.onended = null; t.stop(); });
    voice.screen = null;
  }

  function closeCamera() {
    cameraSender?.stop();
    cameraSender = null;
    voice.camera?.getTracks().forEach((t) => { t.onended = null; t.stop(); });
    voice.camera = null;
  }

  // local: сервер уже сам нас убрал, говорить ему об этом не нужно
  function leave(options) {
    ticket += 1;
    const channelId = voice.channelId;
    if (channelId === null) return;
    if (!options?.local && net.status === 'online') net.request('voice_leave').catch(() => {});
    dismissIfCall(channelId);
    clearAlone();
    dropAll();
    closeScreen();
    closeCamera();
    closeMic();
    if (store.me) {
      // убрать себя из списка, не дожидаясь события
      const rest = (store.voice.get(channelId) || []).filter((p) => p.userId !== store.me.id);
      store.voice.set(channelId, rest);
    }
    voice.channelId = null;
    voice.state = 'idle';
    voice.muted = false;
    voice.deafened = false;
    voice.talking = false;
    watchKey();
    redraw();
  }

  // Связь с сервером пропала: сервер считает нас вышедшими, микрофон и экран держим.
  function lost() {
    if (voice.channelId === null) return;
    ticket += 1;
    voice.state = 'waiting';
    dropAll();
    clearTimeout(aloneTimer);
    aloneTimer = null;
    redraw();
  }

  function ready() {
    if (voice.channelId === null) return;
    if (!store.channels.has(voice.channelId)) {
      leave({ local: true });
      return;
    }
    dropAll();
    enter(voice.channelId);
  }

  function onState({ channelId, participants }) {
    store.voice.set(channelId, participants);
    if (!participants.length) VG.calls.dismissed.delete(channelId);
    if (channelId === voice.channelId && joined() && participants.some((p) => p.userId === store.me.id)) {
      sync(participants);
      company(participants);
    }
    redraw();
  }

  function kicked(reason) {
    if (voice.channelId === null) return;
    leave({ local: true });
    VG.toast(reason === 'blocked' ? 'Звонок прерван: переписка закрыта блокировкой'
      : 'Вы зашли в голосовой с другого устройства — здесь звонок отключён');
  }

  /* ---------- кнопки ---------- */

  function setDeafened(value) {
    voice.deafened = value;
    if (output) output.gain.value = value ? 0 : 1;
  }

  async function toggleMute() {
    if (voice.channelId === null) return;
    if (!voice.mic) {
      const stream = await openMic();
      if (!stream || voice.channelId === null) {
        stream?.getTracks().forEach((t) => t.stop());
        return;
      }
      voice.muted = false;
      setMic(stream);
    } else {
      voice.muted = !voice.muted;
    }
    if (!voice.muted && voice.deafened) setDeafened(false);
    applyMic();
    sendState();
    redraw();
  }

  function toggleDeafen() {
    if (voice.channelId === null) return;
    if (!voice.deafened) {
      mutedBeforeDeafen = voice.muted;
      voice.muted = true;
      setDeafened(true);
    } else {
      setDeafened(false);
      voice.muted = voice.mic ? mutedBeforeDeafen : true;
    }
    applyMic();
    sendState();
    redraw();
  }

  async function toggleCamera() {
    if (typeof VideoEncoder !== 'function' || typeof MediaStreamTrackProcessor !== 'function') {
      VG.toast('В этом браузере видео и экран недоступны, звук работает', 'error');
      return;
    }
    if (voice.camera) {
      closeCamera();
      sendState();
      redraw();
      return;
    }
    const channelId = voice.channelId;
    if (channelId === null || !joined()) return;
    let stream;
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        video: { width: { ideal: 640 }, height: { ideal: 480 }, frameRate: { max: 15 } },
      });
    } catch (error) {
      console.warn('camera', error);
      VG.toast('Камера недоступна. Проверьте, что она подключена, разрешена в системе и не занята другой программой.', 'error');
      return;
    }
    if (voice.channelId !== channelId || voice.camera) {
      stream.getTracks().forEach((t) => t.stop());
      return;
    }
    voice.camera = stream;
    const video = stream.getVideoTracks()[0];
    video.onended = () => { closeCamera(); sendState(); redraw(); };
    sendState(); // сначала объявляем камеру, потом шлём кадры
    cameraSender = media.sendVideo({
      track: video, kind: media.KIND.camera, bitrate: 700_000, active: joined, backlog: () => net.mediaBacklog(), send,
    });
    redraw();
  }

  function stopScreen() {
    if (!voice.screen) return;
    closeScreen();
    sendState();
    redraw();
  }

  async function toggleScreen() {
    if (typeof VideoEncoder !== 'function' || typeof MediaStreamTrackProcessor !== 'function') {
      VG.toast('В этом браузере видео и экран недоступны, звук работает', 'error');
      return;
    }
    if (voice.screen) {
      stopScreen();
      return;
    }
    const channelId = voice.channelId;
    if (channelId === null || !joined()) return;
    const choice = await VG.dialogs.pickScreen();
    if (!choice || voice.channelId !== channelId) return;
    let stream;
    try {
      await window.vibegram.selectScreenSource(choice.id, choice.audio);
      stream = await navigator.mediaDevices.getDisplayMedia({
        video: { frameRate: { max: 15 }, width: { max: 1600 }, height: { max: 900 } },
        // Без этого в захват попадают голоса из самого Vibegram, и собеседники слышат себя.
        audio: choice.audio && { restrictOwnAudio: true },
      });
    } catch (error) {
      console.warn('screen', error);
      VG.toast('Не получилось показать экран. Попробуйте выбрать другое окно.', 'error');
      return;
    }
    if (voice.channelId !== channelId || voice.screen) {
      stream.getTracks().forEach((t) => t.stop());
      return;
    }
    voice.screen = stream;
    const video = stream.getVideoTracks()[0];
    video.contentHint = 'detail';
    video.onended = stopScreen;
    sendState(); // сначала объявляем экран, потом шлём кадры
    screenSender = media.sendVideo({ track: video, active: joined, backlog: () => net.mediaBacklog(), send });
    const audio = stream.getAudioTracks()[0];
    if (audio) {
      stopScreenAudio = media.sendAudio({ track: audio, kind: media.KIND.screenAudio, bitrate: 96000, active: joined, send });
    }
    redraw();
  }

  // Картинка участника (экран или камера): своя — <video>, чужая — <canvas> с декодированными кадрами.
  const own = {};
  function videoFor(userId, kind) {
    if (userId === store.me.id) {
      const track = voice[kind]?.getVideoTracks()[0];
      if (!track) return null;
      if (own[kind]?.track !== track) {
        const node = el('video', { autoplay: true, muted: true, playsInline: true });
        node.srcObject = new MediaStream([track]);
        own[kind] = { track, node };
      }
      return own[kind].node;
    }
    const entry = remotes.get(userId);
    const player = kind === 'camera' ? entry?.cam : entry?.video;
    return player?.frames ? player.canvas : null;
  }

  // Участники со старой версией программы: звук через сервер они не понимают.
  const outdated = () => (store.voice.get(voice.channelId) || [])
    .filter((p) => p.outdated && p.userId !== store.me.id)
    .map((p) => p.userId);

  // Что реально пришло от каждого участника — для проверки.
  const stats = () => [...remotes].map(([userId, entry]) => ({
    userId, packets: entry.packets, frames: entry.video?.frames || 0, camera: entry.cam?.frames || 0,
    volume: entry.gain?.gain.value ?? null, peak: meters.get(userId)?.peak || 0,
  }));

  window.addEventListener('keydown', domKey(true));
  window.addEventListener('keyup', domKey(false));
  window.addEventListener('mousedown', domKey(true));
  window.addEventListener('mouseup', domKey(false));
  window.addEventListener('blur', () => { if (!watched) setTalking(false); });
  window.vibegram.onKeyHeld((held) => { if (watched && voice.channelId !== null) setTalking(held); });

  /* настройка «говорить по нажатию» */
  function settings() {
    let state = pushToTalk();
    let waiting = false;
    const save = (next) => {
      state = next;
      storage.set('ptt', next);
      voice.talking = false;
      applyMic();
      watchKey();
      paint();
      redraw();
    };
    const toggle = el('input', { type: 'checkbox', onchange: () => save({ ...state, on: toggle.checked }) });
    const key = el('button', { type: 'button', class: 'btn choice', onclick: () => { waiting = true; paint(); } });
    function paint() {
      toggle.checked = state.on;
      key.textContent = waiting ? 'Нажмите клавишу или боковую кнопку мыши…' : state.label || 'Назначить клавишу';
    }
    const capture = (event) => {
      if (!waiting) return;
      const mouse = event.type === 'mousedown';
      if (mouse && event.button < 3) return;
      event.preventDefault();
      event.stopPropagation();
      waiting = false;
      if (!mouse && event.key === 'Escape') return paint();
      const code = mouse ? { 3: 5, 4: 6 }[event.button] : event.keyCode;
      const label = mouse ? `Боковая кнопка мыши ${event.button - 2}`
        : event.code.replace(/^Key|^Digit/, '').replace(/(Left|Right)$/, '');
      save({ ...state, on: true, key: code, label });
    };
    key.addEventListener('keydown', capture);
    key.addEventListener('mousedown', capture);
    paint();
    VG.modal({
      title: 'Звонки',
      body: [
        el('label', { class: 'check-row' }, toggle, el('span', { text: 'Говорить по нажатию' })),
        el('p', { class: 'hint', text: 'Микрофон включён, пока вы держите клавишу. Работает и в играх, только во время звонка.' }),
        key,
        el('p', { class: 'hint', text: 'Громкость собеседника меняется в его карточке: нажмите на имя.' }),
      ],
    });
  }

  Object.assign(voice, {
    toggleCamera, settings, volumeOf, setVolume, holding, keyLabel: () => pushToTalk().label,
    join, leave, lost, ready, onState, onMedia, kicked, toggleMute, toggleDeafen, toggleScreen,
    videoFor, outdated, stats, paintSpeaking,
  });
  VG.voice = voice;
})(window.VG);

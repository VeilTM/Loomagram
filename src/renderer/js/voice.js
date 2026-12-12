/* Голос и демонстрация экрана: WebRTC-сетка «каждый с каждым», perfect negotiation. */
'use strict';

(function (VG) {
  const { $, el, store, net } = VG;

  const RTC_CONFIG = {
    iceServers: [{ urls: 'stun:stun.l.google.com:19302' }, { urls: 'stun:stun.cloudflare.com:3478' }],
  };
  const CONNECT_TIMEOUT = 15000;
  const ALONE_TIMEOUT = 12000; // собеседник мог просто переподключаться
  const SPEAK_LEVEL = 0.035;

  const peers = new Map(); // userId -> peer
  const meters = new Map(); // userId -> {source, analyser, data, until}
  const speaking = new Set();
  let audioContext = null;
  let meterTimer = null;
  let ticket = 0;
  let sid = ''; // меняется, когда мои соединения надо построить заново
  let mutedBeforeDeafen = false;
  let hadCompany = false;
  let aloneTimer = null;

  const voice = {
    channelId: null,
    state: 'idle', // idle | joining | joined | waiting
    muted: false,
    deafened: false,
    mic: null,
    screen: null,
  };

  const redraw = () => VG.render('callbar', 'stage', 'sidebar', 'header', 'incoming');

  /* ---------- индикатор говорящего ---------- */

  function paintSpeaking() {
    for (const node of document.querySelectorAll('[data-voice-user]')) {
      node.classList.toggle('speaking', speaking.has(Number(node.dataset.voiceUser)));
    }
  }

  function watch(userId, track) {
    unwatch(userId);
    try {
      audioContext ||= new AudioContext();
      audioContext.resume();
      const source = audioContext.createMediaStreamSource(new MediaStream([track]));
      const analyser = audioContext.createAnalyser();
      analyser.fftSize = 512;
      source.connect(analyser);
      meters.set(userId, { source, analyser, data: new Uint8Array(analyser.fftSize), until: 0 });
      meterTimer ||= setInterval(measure, 100);
    } catch (error) {
      console.warn('meter', error);
    }
  }

  function unwatch(userId) {
    meters.get(userId)?.source.disconnect();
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
      const silenced = userId === store.me?.id && voice.muted;
      if (!silenced && Math.sqrt(sum / meter.data.length) > SPEAK_LEVEL) meter.until = now + 300;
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
      const stream = await navigator.mediaDevices.getUserMedia({
        audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true },
      });
      return stream;
    } catch (error) {
      console.warn('mic', error);
      VG.toast('Микрофон недоступен — вы только слушаете. Проверьте, что он подключён и разрешён в Windows.', 'error');
      return null;
    }
  }

  function setMic(stream) {
    voice.mic = stream;
    const track = stream?.getAudioTracks()[0];
    if (!track) return;
    track.enabled = !voice.muted;
    track.onended = () => {
      voice.mic = null;
      voice.muted = true;
      unwatch(store.me.id);
      VG.toast('Микрофон отключился', 'error');
      sendState();
      redraw();
    };
    watch(store.me.id, track);
  }

  /* ---------- соединения с участниками ---------- */

  function signal(peer, data) {
    net.request('signal', { to: peer.userId, data: { channelId: voice.channelId, sid, ...data } }).catch(() => {});
  }

  function setProblem(peer, problem) {
    if (peer.closed || peer.problem === problem) return;
    peer.problem = problem;
    VG.render('stage', 'callbar');
  }

  function addRemoteAudio(peer, track, stream, fromScreen) {
    const audio = el('audio', { autoplay: true });
    audio.srcObject = new MediaStream([track]);
    audio.muted = voice.deafened;
    $('audio-sink').append(audio);
    peer.audios.set(track.id, audio);
    audio.play().catch(() => {});
    if (!fromScreen) watch(peer.userId, track);
    const drop = () => {
      audio.remove();
      peer.audios.delete(track.id);
    };
    track.addEventListener('ended', drop);
    stream?.addEventListener('removetrack', (e) => { if (e.track === track) drop(); });
  }

  function createPeer(userId) {
    const pc = new RTCPeerConnection(RTC_CONFIG);
    const peer = {
      userId,
      pc,
      polite: store.me.id > userId,
      makingOffer: false,
      ignoreOffer: false,
      remoteSid: null,
      chain: Promise.resolve(),
      audios: new Map(),
      videoTrack: null,
      videoEl: null,
      screenSenders: [],
      problem: false,
      restarted: false,
      closed: false,
      timer: null,
    };
    peers.set(userId, peer);

    pc.onnegotiationneeded = async () => {
      try {
        peer.makingOffer = true;
        await pc.setLocalDescription();
        if (!peer.closed) signal(peer, { description: pc.localDescription.toJSON() });
      } catch (error) {
        console.warn('offer', error);
      } finally {
        peer.makingOffer = false;
      }
    };
    pc.onicecandidate = ({ candidate }) => { if (candidate) signal(peer, { candidate: candidate.toJSON() }); };
    pc.ontrack = ({ track, streams }) => {
      const stream = streams[0];
      if (track.kind === 'audio') {
        addRemoteAudio(peer, track, stream, Boolean(stream?.getVideoTracks().length));
        return;
      }
      peer.videoTrack = track;
      peer.videoEl = null;
      track.addEventListener('unmute', () => VG.render('stage'));
      VG.render('stage');
    };
    pc.onconnectionstatechange = () => {
      const state = pc.connectionState;
      if (state === 'connected') {
        clearTimeout(peer.timer);
        peer.restarted = false;
        setProblem(peer, false);
      } else if (state === 'failed') {
        setProblem(peer, true);
        if (!peer.restarted) {
          peer.restarted = true;
          pc.restartIce();
        }
      }
    };
    peer.timer = setTimeout(() => { if (pc.connectionState !== 'connected') setProblem(peer, true); }, CONNECT_TIMEOUT);

    const micTrack = voice.mic?.getAudioTracks()[0];
    if (micTrack) pc.addTrack(micTrack, voice.mic);
    else pc.addTransceiver('audio', { direction: 'sendrecv' });
    if (voice.screen) peer.screenSenders = voice.screen.getTracks().map((t) => pc.addTrack(t, voice.screen));
    return peer;
  }

  function closePeer(userId) {
    const peer = peers.get(userId);
    if (!peer) return;
    peer.closed = true;
    clearTimeout(peer.timer);
    peer.pc.onnegotiationneeded = peer.pc.onicecandidate = peer.pc.ontrack = peer.pc.onconnectionstatechange = null;
    peer.pc.close();
    for (const audio of peer.audios.values()) audio.remove();
    unwatch(userId);
    peers.delete(userId);
  }

  const closeAll = () => [...peers.keys()].forEach(closePeer);

  function sync(participants) {
    const ids = new Set(participants.map((p) => p.userId).filter((id) => id !== store.me.id));
    for (const id of [...peers.keys()]) if (!ids.has(id)) closePeer(id);
    for (const id of ids) if (!peers.has(id)) createPeer(id);
  }

  async function handleSignal(peer, data) {
    const { pc } = peer;
    if (peer.closed) return;
    if (data.description) {
      const collision = data.description.type === 'offer' && (peer.makingOffer || pc.signalingState !== 'stable');
      peer.ignoreOffer = !peer.polite && collision;
      if (peer.ignoreOffer) return;
      await pc.setRemoteDescription(data.description);
      if (data.description.type === 'offer') {
        await pc.setLocalDescription();
        if (!peer.closed) signal(peer, { description: pc.localDescription.toJSON() });
      }
    } else if (data.candidate) {
      try {
        await pc.addIceCandidate(data.candidate);
      } catch (error) {
        if (!peer.ignoreOffer) console.warn('candidate', error);
      }
    }
  }

  function onSignal({ from, data }) {
    if (!data || data.channelId !== voice.channelId || (voice.state !== 'joined' && voice.state !== 'joining')) return;
    let peer = peers.get(from);
    // Собеседник перезашёл — прежнее соединение уже не оживить.
    if (peer?.remoteSid && peer.remoteSid !== data.sid) {
      closePeer(from);
      peer = null;
    }
    peer ||= createPeer(from);
    peer.remoteSid = data.sid;
    peer.chain = peer.chain.then(() => handleSignal(peer, data)).catch((error) => console.warn('signal', error));
  }

  /* ---------- вход и выход ---------- */

  function sendState() {
    if (voice.state !== 'joined') return;
    net.request('voice_update', { muted: voice.muted, deafened: voice.deafened, screen: Boolean(voice.screen) }).catch(() => {});
  }

  async function enter(channelId) {
    const mine = ++ticket;
    voice.state = 'joining';
    redraw();
    if (!voice.mic) {
      const stream = await openMic();
      if (mine !== ticket) {
        stream?.getTracks().forEach((t) => t.stop());
        return;
      }
      if (!stream) voice.muted = true;
      setMic(stream);
    }
    sid = crypto.randomUUID();
    try {
      const { participants } = await net.request('voice_join', { channelId });
      if (mine !== ticket) return;
      voice.state = 'joined';
      store.voice.set(channelId, participants);
      sync(participants);
      company(participants);
      if (voice.muted || voice.deafened || voice.screen) sendState();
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
    if (net.status !== 'online') {
      VG.toast('Нет связи с сервером, попробуйте через пару секунд', 'error');
      return;
    }
    if (voice.channelId !== null) {
      dismissIfCall(voice.channelId);
      stopScreen();
      closeAll();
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

  // local: сервер уже сам нас убрал, говорить ему об этом не нужно
  function leave(options) {
    ticket += 1;
    const channelId = voice.channelId;
    if (channelId === null) return;
    if (!options?.local && net.status === 'online') net.request('voice_leave').catch(() => {});
    dismissIfCall(channelId);
    clearAlone();
    closeAll();
    voice.screen?.getTracks().forEach((t) => t.stop());
    voice.screen = null;
    voice.mic?.getTracks().forEach((t) => { t.onended = null; t.stop(); });
    voice.mic = null;
    if (store.me) {
      unwatch(store.me.id);
      // убрать себя из списка, не дожидаясь события
      const rest = (store.voice.get(channelId) || []).filter((p) => p.userId !== store.me.id);
      store.voice.set(channelId, rest);
    }
    voice.channelId = null;
    voice.state = 'idle';
    voice.muted = false;
    voice.deafened = false;
    redraw();
  }

  // Связь с сервером пропала: сервер считает нас вышедшими, микрофон и экран держим.
  function lost() {
    if (voice.channelId === null) return;
    ticket += 1;
    voice.state = 'waiting';
    closeAll();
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
    closeAll();
    enter(voice.channelId);
  }

  function onState({ channelId, participants }) {
    store.voice.set(channelId, participants);
    if (!participants.length) VG.calls.dismissed.delete(channelId);
    if (channelId === voice.channelId && voice.state === 'joined' && participants.some((p) => p.userId === store.me.id)) {
      sync(participants);
      company(participants);
    }
    redraw();
  }

  function kicked() {
    if (voice.channelId === null) return;
    leave({ local: true });
    VG.toast('Вы зашли в голосовой с другого устройства — здесь звонок отключён');
  }

  /* ---------- кнопки ---------- */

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
      // Микрофон появился посреди разговора: строим соединения заново.
      if (voice.state === 'joined') {
        sid = crypto.randomUUID();
        closeAll();
        sync(store.voice.get(voice.channelId) || []);
      }
    } else {
      voice.muted = !voice.muted;
    }
    if (!voice.muted && voice.deafened) setDeafened(false);
    const track = voice.mic?.getAudioTracks()[0];
    if (track) track.enabled = !voice.muted;
    sendState();
    redraw();
  }

  function setDeafened(value) {
    voice.deafened = value;
    for (const peer of peers.values()) for (const audio of peer.audios.values()) audio.muted = value;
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
    const track = voice.mic?.getAudioTracks()[0];
    if (track) track.enabled = !voice.muted;
    sendState();
    redraw();
  }

  function stopScreen() {
    if (!voice.screen) return;
    for (const peer of peers.values()) {
      for (const sender of peer.screenSenders) peer.pc.removeTrack(sender);
      peer.screenSenders = [];
    }
    voice.screen.getTracks().forEach((t) => { t.onended = null; t.stop(); });
    voice.screen = null;
    sendState();
    redraw();
  }

  async function toggleScreen() {
    if (voice.screen) {
      stopScreen();
      return;
    }
    const channelId = voice.channelId;
    if (channelId === null || voice.state !== 'joined') return;
    const choice = await VG.dialogs.pickScreen();
    if (!choice || voice.channelId !== channelId) return;
    let stream;
    try {
      await window.vibegram.selectScreenSource(choice.id, choice.audio);
      stream = await navigator.mediaDevices.getDisplayMedia({ video: true, audio: choice.audio });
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
    for (const peer of peers.values()) peer.screenSenders = stream.getTracks().map((t) => peer.pc.addTrack(t, stream));
    sendState();
    redraw();
  }

  // <video> с экраном участника: создаётся один раз на дорожку.
  let ownVideo = null;
  function videoFor(userId) {
    const make = (track) => {
      const video = el('video', { autoplay: true, muted: true, playsInline: true });
      video.srcObject = new MediaStream([track]);
      return video;
    };
    if (userId === store.me.id) {
      const track = voice.screen?.getVideoTracks()[0];
      if (!track) return null;
      if (ownVideo?.track !== track) ownVideo = { track, node: make(track) };
      return ownVideo.node;
    }
    const peer = peers.get(userId);
    if (!peer?.videoTrack || peer.videoTrack.readyState === 'ended') return null;
    peer.videoEl ||= make(peer.videoTrack);
    return peer.videoEl;
  }

  const trouble = () => [...peers.values()].filter((p) => p.problem).map((p) => p.userId);

  Object.assign(voice, {
    join, leave, lost, ready, onState, onSignal, kicked, toggleMute, toggleDeafen, toggleScreen,
    videoFor, trouble, paintSpeaking,
  });
  VG.voice = voice;
})(window.VG);

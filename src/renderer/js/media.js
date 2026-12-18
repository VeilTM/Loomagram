/* Кодеки звука и видео (WebCodecs) и кадры, в которых они идут через сервер. */
'use strict';

(function (VG) {
  const KIND = { mic: 1, screen: 2, screenAudio: 3, camera: 4 };
  const KEY = 1;
  const STEREO = 2;
  // VP8 не хранит, в каком диапазоне цвета картинки. Без этих двух пометок получатель искажает полутона.
  const FULL_RANGE = 4;
  const BT601 = 8;
  const HEAD = 14; // вид, флаги, номер, время

  const JITTER = 0.1; // запас перед проигрыванием, сек
  const MAX_LAG = 0.6; // накопилось больше — пропускаем, чтобы задержка не росла
  const KEY_EVERY = 2000;
  const STILL_AFTER = 1000; // экран не меняется — повторяем кадр, чтобы вошедший его увидел
  const MAX_BACKLOG = 1024 * 1024; // интернет не успевает — не кодируем новое видео

  /* ---------- кадры ---------- */

  function pack(kind, flags, seq, chunk) {
    const packet = new ArrayBuffer(HEAD + chunk.byteLength);
    const view = new DataView(packet);
    view.setUint8(0, kind);
    view.setUint8(1, flags);
    view.setUint32(2, seq >>> 0);
    view.setFloat64(6, chunk.timestamp);
    chunk.copyTo(new Uint8Array(packet, HEAD));
    return packet;
  }

  // От сервера перед кадром стоит ещё номер отправителя.
  function unpack(buffer) {
    if (buffer.byteLength <= 4 + HEAD) return null;
    const view = new DataView(buffer);
    const flags = view.getUint8(5);
    return {
      userId: view.getUint32(0),
      kind: view.getUint8(4),
      key: Boolean(flags & KEY),
      channels: flags & STEREO ? 2 : 1,
      fullRange: Boolean(flags & FULL_RANGE),
      matrix: flags & BT601 ? 'smpte170m' : 'bt709',
      seq: view.getUint32(6),
      timestamp: view.getFloat64(10),
      data: new Uint8Array(buffer, 4 + HEAD),
    };
  }

  // Читает несжатые кадры дорожки, пока её не остановят.
  function pump(track, onFrame) {
    const reader = new MediaStreamTrackProcessor({ track }).readable.getReader();
    (async () => {
      for (;;) {
        const { value, done } = await reader.read();
        if (done) return;
        onFrame(value);
      }
    })().catch((error) => console.warn('capture', error));
    return () => reader.cancel().catch(() => {});
  }

  const close = (codec) => { if (codec && codec.state !== 'closed') codec.close(); };

  /* ---------- отправка ---------- */

  // Запасной путь: звук берём из AudioContext, режем на кадры по 20 мс и кодируем Opus на WebAssembly.
  function sendAudioSoft({ track, kind, bitrate, active, send, context }) {
    const encoder = new window.VGOpus.Encoder({ channels: 1, sample_rate: 48000, application: 'voip' });
    encoder.bitrate(bitrate);
    const source = context.createMediaStreamSource(new MediaStream([track]));
    const tap = context.createScriptProcessor(2048, 1, 1);
    const mute = context.createGain();
    mute.gain.value = 0; // без этого обработчик не запускается, а звук в динамик идти не должен
    source.connect(tap);
    tap.connect(mute);
    mute.connect(context.destination);
    const step = context.sampleRate / 48000;
    const frame = new Int16Array(SOFT_FRAME);
    let filled = 0;
    let at = 0; // дробная позиция при пересчёте частоты
    let seq = 0;
    let time = 0;
    tap.onaudioprocess = (event) => {
      const input = event.inputBuffer.getChannelData(0);
      if (!active()) {
        filled = 0;
        return;
      }
      for (; at < input.length; at += step) {
        const sample = Math.max(-1, Math.min(1, input[Math.floor(at)]));
        frame[filled++] = sample < 0 ? sample * 32768 : sample * 32767;
        if (filled === SOFT_FRAME) {
          filled = 0;
          try {
            const data = encoder.encode(frame);
            send(pack(kind, KEY, seq++, { byteLength: data.length, timestamp: time, copyTo: (to) => to.set(data) }));
          } catch (error) {
            console.warn('opus encode', error);
          }
          time += 20000;
        }
      }
      at -= input.length;
    };
    return () => {
      tap.onaudioprocess = null;
      source.disconnect();
      tap.disconnect();
      mute.disconnect();
      encoder.drop();
    };
  }

  function sendAudio(options) {
    if (!native()) return sendAudioSoft(options);
    const { track, kind, bitrate, active, send } = options;
    let encoder = null;
    let shape = '';
    let seq = 0;
    const stop = pump(track, (data) => {
      try {
        if (!active()) return;
        const next = `${data.sampleRate}/${data.numberOfChannels}`;
        if (next !== shape || encoder.state === 'closed') {
          close(encoder);
          shape = next;
          const channels = Math.min(2, data.numberOfChannels);
          const flags = KEY | (channels > 1 ? STEREO : 0);
          encoder = new AudioEncoder({
            output: (chunk) => send(pack(kind, flags, seq++, chunk)),
            error: (error) => console.warn('audio encode', error),
          });
          encoder.configure({ codec: 'opus', sampleRate: data.sampleRate, numberOfChannels: channels, bitrate });
        }
        encoder.encode(data);
      } finally {
        data.close();
      }
    });
    return () => { stop(); close(encoder); };
  }

  function sendVideo({ track, kind = KIND.screen, bitrate = 2_000_000, active, backlog, send }) {
    let encoder = null;
    let size = '';
    let seq = 0;
    let still = null; // копия последнего кадра
    let sentAt = 0;
    let keyAt = 0;
    let wantKey = true;
    let stopped = false;
    let colorFlags = 0;

    function output(chunk, meta) {
      const color = meta?.decoderConfig?.colorSpace;
      if (color) colorFlags = (color.fullRange ? FULL_RANGE : 0) | (color.matrix === 'smpte170m' ? BT601 : 0);
      send(pack(kind, (chunk.type === 'key' ? KEY : 0) | colorFlags, seq++, chunk));
    }

    function encode(frame) {
      try {
        if (stopped || !active() || encoder?.encodeQueueSize > 2 || backlog() > MAX_BACKLOG) return;
        const width = frame.displayWidth & ~1;
        const height = frame.displayHeight & ~1;
        if (!width || !height) return;
        const next = `${width}x${height}`;
        if (next !== size || encoder.state === 'closed') {
          close(encoder);
          size = next;
          wantKey = true;
          encoder = new VideoEncoder({ output, error: (error) => console.warn('video encode', error) });
          encoder.configure({ codec: 'vp8', width, height, bitrate, framerate: 15, latencyMode: 'realtime' });
        }
        const now = performance.now();
        const keyFrame = wantKey || now - keyAt > KEY_EVERY;
        if (keyFrame) {
          keyAt = now;
          wantKey = false;
        }
        sentAt = now;
        encoder.encode(frame, { keyFrame });
      } finally {
        frame.close();
      }
    }

    const stop = pump(track, (frame) => {
      still?.close();
      still = frame.clone();
      encode(frame);
    });
    const timer = setInterval(() => {
      if (still && performance.now() - sentAt > STILL_AFTER) encode(still.clone());
    }, STILL_AFTER / 2);

    return {
      refresh: () => { wantKey = true; sentAt = 0; },
      stop: () => {
        stopped = true;
        clearInterval(timer);
        stop();
        still?.close();
        still = null;
        close(encoder);
      },
    };
  }

  /* ---------- приём ---------- */

  // Один поток звука одного участника: декодер, очередь проигрывания и анализатор громкости.
  function audioPlayer(context, output, channels) {
    const input = context.createGain();
    const analyser = context.createAnalyser();
    analyser.fftSize = 512;
    input.connect(analyser);
    analyser.connect(output);
    let playAt = 0;

    function schedule(data) {
      try {
        const now = context.currentTime;
        if (playAt < now) playAt = now + JITTER;
        if (playAt - now > MAX_LAG) return;
        const buffer = context.createBuffer(data.numberOfChannels, data.numberOfFrames, data.sampleRate);
        for (let i = 0; i < data.numberOfChannels; i++) {
          data.copyTo(buffer.getChannelData(i), { planeIndex: i, format: 'f32-planar' });
        }
        const source = context.createBufferSource();
        source.buffer = buffer;
        source.connect(input);
        source.start(playAt);
        playAt += buffer.duration;
      } finally {
        data.close();
      }
    }

    if (!native()) {
      const decoder = new window.VGOpus.Decoder({ channels, sample_rate: 48000 });
      return {
        channels,
        analyser,
        push(packet) {
          try {
            const pcm = decoder.decode(packet.data);
            const frames = pcm.length / channels;
            const now = context.currentTime;
            if (playAt < now) playAt = now + JITTER;
            if (playAt - now > MAX_LAG) return;
            const buffer = context.createBuffer(channels, frames, 48000);
            for (let c = 0; c < channels; c++) {
              const out = buffer.getChannelData(c);
              for (let i = 0; i < frames; i++) out[i] = pcm[i * channels + c] / 32768;
            }
            const source = context.createBufferSource();
            source.buffer = buffer;
            source.connect(input);
            source.start(playAt);
            playAt += buffer.duration;
          } catch (error) {
            console.warn('opus decode', error);
          }
        },
        close() {
          decoder.drop();
          input.disconnect();
          analyser.disconnect();
        },
      };
    }

    const make = () => {
      const decoder = new AudioDecoder({ output: schedule, error: (error) => console.warn('audio decode', error) });
      decoder.configure({ codec: 'opus', sampleRate: 48000, numberOfChannels: channels });
      return decoder;
    };
    let decoder = make();

    return {
      channels,
      analyser,
      push(packet) {
        if (decoder.state === 'closed') decoder = make();
        decoder.decode(new EncodedAudioChunk({ type: 'key', timestamp: packet.timestamp, data: packet.data }));
      },
      close() {
        close(decoder);
        input.disconnect();
        analyser.disconnect();
      },
    };
  }

  // Экран участника рисуется на <canvas>.
  function videoPlayer(onFirstFrame) {
    const canvas = document.createElement('canvas');
    // Обычная память вместо видеослоя: в полноэкранном режиме слой даёт другие цвета и следы от курсора.
    const paint = canvas.getContext('2d', { alpha: false, willReadFrequently: true });
    let configured = '';
    let decoder = null;
    let last = 0;
    let broken = false;

    const player = {
      canvas,
      frames: 0,
      push(packet) {
        if (typeof VideoDecoder !== 'function') return;
        // Сервер мог выбросить кадры: без них картинка рассыплется, ждём ключевой.
        if (!packet.key && (!decoder || broken || packet.seq !== (last + 1) >>> 0)) {
          broken = true;
          return;
        }
        const color = `${packet.fullRange}/${packet.matrix}`;
        if (!decoder || decoder.state === 'closed' || (packet.key && color !== configured)) {
          if (!packet.key) return;
          close(decoder);
          configured = color;
          decoder = new VideoDecoder({
            output: (frame) => {
              if (canvas.width !== frame.displayWidth || canvas.height !== frame.displayHeight) {
                canvas.width = frame.displayWidth;
                canvas.height = frame.displayHeight;
              }
              paint.drawImage(frame, 0, 0);
              frame.close();
              player.frames += 1;
              if (player.frames === 1) onFirstFrame();
            },
            error: (error) => console.warn('video decode', error),
          });
          decoder.configure({
            codec: 'vp8',
            optimizeForLatency: true,
            colorSpace: { primaries: 'bt709', transfer: 'iec61966-2-1', matrix: packet.matrix, fullRange: packet.fullRange },
          });
        }
        broken = false;
        last = packet.seq;
        decoder.decode(new EncodedVideoChunk({ type: packet.key ? 'key' : 'delta', timestamp: packet.timestamp, data: packet.data }));
      },
      close: () => close(decoder),
    };
    return player;
  }

  // Звонок строится на WebCodecs и MediaStreamTrackProcessor. В Safari на iPhone их нет (или только в самых новых версиях).
  const native = () => typeof AudioEncoder === 'function' && typeof AudioDecoder === 'function'
    && typeof EncodedAudioChunk === 'function' && typeof MediaStreamTrackProcessor === 'function';
  // Без WebCodecs (iPhone) звук кодирует Opus на WebAssembly: тот же формат, что у остальных программ. Видео и экран там недоступны.
  const soft = () => !native() && typeof WebAssembly === 'object' && Boolean(window.VGOpus);
  const supported = () => native() || soft();
  const ready = () => (native() ? Promise.resolve() : window.VGOpus.ready);
  const SOFT_FRAME = 960; // 20 мс при 48 кГц

  VG.media = { supported, ready, KIND, unpack, sendAudio, sendVideo, audioPlayer, videoPlayer };
})(window.VG);

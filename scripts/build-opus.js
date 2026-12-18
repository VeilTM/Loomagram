// Собирает src/renderer/js/opus.js: кодек Opus (WebAssembly, пакет @evan/opus, MIT) для браузеров без WebCodecs, то есть для iPhone.
// Использование: node scripts/build-opus.js <папка с @evan/opus>
'use strict';
const fs = require('fs');
const path = require('path');

const dir = process.argv[2];
if (!dir) throw new Error('Укажите папку пакета @evan/opus');
const wasm = fs.readFileSync(path.join(dir, 'wasm', 'opus.wasm')).toString('base64');

const out = `/* Opus для браузеров без WebCodecs (iPhone). Библиотека libopus собрана в WebAssembly пакетом @evan/opus (MIT).
   Файл создаёт scripts/build-opus.js, руками его не правят. */
'use strict';

(function () {
  const WASM = '${wasm}';
  const PTR_SIZE = 2 ** 13;
  const BUF_SIZE = 2 ** 15;
  let wasm = null;
  let u8 = null;
  let pptr = 0;
  let bptr = 0;
  let pptrs = null;
  let bptrs = null;

  function views() {
    u8 = new Uint8Array(wasm.memory.buffer);
    pptrs = u8.subarray(pptr, pptr + PTR_SIZE);
    bptrs = u8.subarray(bptr, bptr + BUF_SIZE);
  }

  function fail(code) {
    if (code < 0) throw new Error('opus ' + code);
    return code;
  }

  class Decoder {
    constructor({ channels, sample_rate }) {
      this.channels = channels || 1;
      this.ptr = wasm.malloc(wasm.opus_decoder_get_size(this.channels));
      fail(wasm.opus_decoder_init(this.ptr, sample_rate || 48000, this.channels));
    }

    drop() { if (this.ptr) { wasm.free(this.ptr); this.ptr = 0; } }

    // Пакет Opus -> 16-битные отсчёты, каналы вперемешку.
    decode(data) {
      const bytes = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
      if (bytes.length > PTR_SIZE) throw new Error('opus: пакет слишком большой');
      pptrs.set(bytes);
      const frames = fail(wasm.opus_decode(this.ptr, pptr, bytes.length, bptr, 5760, 0));
      return new Int16Array(bptrs.slice(0, 2 * this.channels * frames).buffer);
    }
  }

  class Encoder {
    constructor({ channels, sample_rate, application }) {
      this.channels = channels || 1;
      this.ptr = wasm.malloc(wasm.opus_encoder_get_size(this.channels));
      const mode = { voip: 2048, audio: 2049, restricted_lowdelay: 2051 }[application || 'voip'];
      fail(wasm.opus_encoder_init(this.ptr, sample_rate || 48000, this.channels, mode));
    }

    drop() { if (this.ptr) { wasm.free(this.ptr); this.ptr = 0; } }

    bitrate(value) { fail(wasm.opus_encoder_ctl_set(this.ptr, 4002, value)); }

    // 16-битные отсчёты (целое число 20-миллисекундных кадров) -> пакет Opus.
    encode(samples) {
      const bytes = new Uint8Array(samples.buffer, samples.byteOffset, samples.byteLength);
      if (bytes.length > BUF_SIZE) throw new Error('opus: кадр слишком большой');
      bptrs.set(bytes);
      return pptrs.slice(0, fail(wasm.opus_encode(this.ptr, bptr, bytes.length / 2 / this.channels, pptr, PTR_SIZE)));
    }
  }

  const bytes = Uint8Array.from(atob(WASM), (c) => c.charCodeAt(0));
  const ready = WebAssembly.instantiate(bytes, {
    wasi_snapshot_preview1: { fd_seek() {}, fd_write() {}, fd_close() {}, proc_exit() {} },
    env: { emscripten_notify_memory_growth() { views(); } },
  }).then(({ instance }) => {
    wasm = instance.exports;
    pptr = wasm.malloc(PTR_SIZE);
    bptr = wasm.malloc(BUF_SIZE);
    views();
    return true;
  });

  // ready: ждать перед первым использованием; если браузер не умеет WebAssembly, обещание отклонится.
  window.VGOpus = { ready, Encoder, Decoder };
})();
`;
fs.writeFileSync(path.join(__dirname, '..', 'src', 'renderer', 'js', 'opus.js'), out);
console.log('готово', (out.length / 1024).toFixed(0), 'КБ');

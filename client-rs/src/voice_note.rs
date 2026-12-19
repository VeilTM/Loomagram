//! Голосовые сообщения: запись с микрофона в WebM/Opus (как веб-версия) и проигрывание WebM/Opus и Ogg/Opus.
//!
//! Веб-версия шлёт с сообщением только `media: "voice"` и `duration` (целые секунды); форма волны
//! не передаётся, её каждая сторона считает сама из звука.
// TODO: убрать, когда интерфейс начнёт вызывать модуль.

use crate::call::{build_input, build_output, by_format, Resampler};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

pub(crate) const RATE: u32 = 48_000;
/// Отсчётов в одном пакете Opus (20 мс).
pub(crate) const FRAME: usize = 960;
/// Предел записи: столько же принимает сервер.
pub const MAX_SECONDS: u32 = 15 * 60;
/// Чужой файл длиннее этого не распаковываем: иначе небольшой файл займёт всю память.
const MAX_DECODED: usize = (MAX_SECONDS as usize + 60) * RATE as usize;
/// Число столбиков в форме волны.
pub const BARS: usize = 64;
pub const MIME: &str = "audio/webm";
pub const FILE_NAME: &str = "voice.webm";

/// Готовая запись.
pub struct VoiceNote {
    /// Файл целиком: WebM с одной дорожкой Opus.
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    pub name: &'static str,
    /// Секунды, округлённые так же, как в веб-версии.
    pub duration: u32,
    /// `BARS` значений 0..=255.
    pub waveform: Vec<u8>,
}

// ---------- кодирование ----------

pub(crate) struct Encoding {
    encoder: opus::Encoder,
    pub(crate) skip: usize,
    pending: Vec<f32>,
    pub(crate) packets: Vec<Vec<u8>>,
    levels: Vec<f32>,
    pub(crate) samples: usize,
}

impl Encoding {
    pub(crate) fn new() -> Result<Self, String> {
        let fail = |e: opus::Error| format!("Кодек Opus не запустился: {e}");
        let mut encoder = opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip).map_err(fail)?;
        encoder.set_bitrate(opus::Bitrate::Bits(48_000)).map_err(fail)?;
        let skip = encoder.get_lookahead().map_err(fail)?.max(0) as usize;
        Ok(Self { encoder, skip, pending: vec![], packets: vec![], levels: vec![], samples: 0 })
    }

    /// Звук 48 кГц, моно. Всё сверх `MAX_SECONDS` отбрасывается.
    pub(crate) fn push(&mut self, pcm: &[f32]) -> Result<(), String> {
        let room = (MAX_SECONDS * RATE) as usize - self.samples;
        let pcm = &pcm[..pcm.len().min(room)];
        self.samples += pcm.len();
        self.pending.extend_from_slice(pcm);
        let mut done = 0;
        while self.pending.len() - done >= FRAME {
            self.packet(done)?;
            done += FRAME;
        }
        self.pending.drain(..done);
        Ok(())
    }

    fn packet(&mut self, from: usize) -> Result<(), String> {
        let frame = &self.pending[from..from + FRAME];
        let mut out = [0u8; 1500];
        let len = self.encoder.encode_float(frame, &mut out).map_err(|e| format!("Звук не закодировался: {e}"))?;
        self.levels.push(rms(frame.iter().copied()));
        self.packets.push(out[..len].to_vec());
        Ok(())
    }

    /// Дописывает хвост; возвращает, сколько отсчётов в конце последнего пакета лишние.
    pub(crate) fn flush(&mut self) -> Result<usize, String> {
        let real_frames = self.samples.div_ceil(FRAME);
        // кодер отстаёт на `skip` отсчётов: тишиной в конце выталкиваем из него хвост записи
        let frames = (self.skip + self.samples).div_ceil(FRAME);
        while self.packets.len() < frames {
            self.pending.resize(FRAME, 0.0);
            self.packet(0)?;
            self.pending.clear();
        }
        self.levels.truncate(real_frames);
        Ok(frames * FRAME - self.skip - self.samples)
    }

    fn finish(mut self) -> Result<VoiceNote, String> {
        if self.samples == 0 {
            return Err("Запись пустая: микрофон не дал звука".into());
        }
        let padding = self.flush()?;
        Ok(VoiceNote {
            bytes: write_webm(&self.packets, self.skip, self.samples, padding),
            mime: MIME,
            name: FILE_NAME,
            duration: (self.samples as f64 / RATE as f64).round() as u32,
            waveform: bars(&self.levels),
        })
    }
}

/// Собирает голосовое из готового звука (48 кГц, моно).
pub fn encode(pcm: &[f32]) -> Result<VoiceNote, String> {
    let mut encoding = Encoding::new()?;
    encoding.push(pcm)?;
    encoding.finish()
}

pub(crate) fn rms(samples: impl ExactSizeIterator<Item = f32>) -> f32 {
    let n = samples.len().max(1) as f32;
    (samples.map(|s| s * s).sum::<f32>() / n).sqrt()
}

/// Сжимает громкости кусочков до `BARS` столбиков; самый громкий получает 255.
fn bars(levels: &[f32]) -> Vec<u8> {
    let top = levels.iter().copied().fold(0.0f32, f32::max);
    if top <= 0.0 {
        return vec![0; BARS];
    }
    (0..BARS)
        .map(|i| {
            let from = i * levels.len() / BARS;
            let to = ((i + 1) * levels.len() / BARS).max(from + 1);
            let peak = levels[from..to].iter().copied().fold(0.0f32, f32::max);
            (peak / top * 255.0).round() as u8
        })
        .collect()
}

// ---------- запись с микрофона ----------

#[derive(Default)]
struct Meter {
    stop: AtomicBool,
    cancel: AtomicBool,
    samples: AtomicU64,
    level: AtomicU32,
}

/// Идущая запись. Уничтожение без `stop` отменяет её.
pub struct Recorder {
    meter: Arc<Meter>,
    worker: Option<thread::JoinHandle<Result<VoiceNote, String>>>,
}

impl Recorder {
    /// Открывает микрофон. Ошибка — текст, который можно показать человеку.
    pub fn start() -> Result<Recorder, String> {
        let meter = Arc::new(Meter::default());
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let shared = meter.clone();
        // потоки cpal нельзя передавать между потоками, поэтому микрофон живёт в своём
        let worker = thread::spawn(move || record(shared, ready_tx));
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Recorder { meter, worker: Some(worker) }),
            Ok(Err(error)) => Err(error),
            Err(_) => Err("Запись не запустилась".into()),
        }
    }

    /// Сколько уже записано.
    pub fn seconds(&self) -> f32 {
        self.meter.samples.load(Ordering::Relaxed) as f32 / RATE as f32
    }

    /// Текущая громкость 0..=1 для индикатора.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.meter.level.load(Ordering::Relaxed))
    }

    /// Набрано 15 минут: пора вызывать `stop`.
    pub fn full(&self) -> bool {
        self.meter.samples.load(Ordering::Relaxed) >= (MAX_SECONDS * RATE) as u64
    }

    pub fn cancel(self) {}

    /// То же, что в веб-версии, где файл готов не сразу.
    pub fn finish(self, done: impl FnOnce(Result<VoiceNote, String>)) {
        done(self.stop())
    }

    /// Останавливает запись и отдаёт файл.
    pub fn stop(mut self) -> Result<VoiceNote, String> {
        self.meter.stop.store(true, Ordering::Relaxed);
        let worker = self.worker.take().ok_or("Запись уже остановлена")?;
        worker.join().map_err(|_| "Запись оборвалась".to_string())?
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if self.worker.is_some() {
            self.meter.cancel.store(true, Ordering::Relaxed);
        }
    }
}

fn record(meter: Arc<Meter>, ready: mpsc::SyncSender<Result<(), String>>) -> Result<VoiceNote, String> {
    let (tx, rx) = mpsc::channel::<Vec<f32>>();
    let opened = Encoding::new().and_then(|encoding| Ok((encoding, open_microphone(tx)?)));
    let (mut encoding, stream) = match opened {
        Ok(parts) => parts,
        Err(error) => {
            let _ = ready.send(Err(error.clone()));
            return Err(error);
        }
    };
    let _ = ready.send(Ok(()));

    let take = |pcm: Vec<f32>, encoding: &mut Encoding| {
        meter.level.store(rms(pcm.iter().copied()).min(1.0).to_bits(), Ordering::Relaxed);
        let result = encoding.push(&pcm);
        meter.samples.store(encoding.samples as u64, Ordering::Relaxed);
        result
    };
    while !meter.stop.load(Ordering::Relaxed) {
        if meter.cancel.load(Ordering::Relaxed) {
            return Err("Запись отменена".into());
        }
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(pcm) => take(pcm, &mut encoding)?,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    drop(stream);
    while let Ok(pcm) = rx.try_recv() {
        take(pcm, &mut encoding)?;
    }
    encoding.finish()
}

pub(crate) fn open_microphone(tx: mpsc::Sender<Vec<f32>>) -> Result<cpal::Stream, String> {
    let device = cpal::default_host().default_input_device().ok_or("Микрофон не найден")?;
    let supported = device.default_input_config().map_err(|e| format!("Нет доступа к микрофону: {e}"))?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let channels = config.channels.max(1) as usize;
    let mut resampler = (config.sample_rate.0 != RATE).then(|| Resampler::new(1, config.sample_rate.0, RATE));
    let mut mono: Vec<f32> = vec![];
    let on_pcm = move |data: &[f32]| {
        mono.clear();
        mono.extend(data.chunks(channels).map(|f| f.iter().sum::<f32>() / f.len() as f32));
        let pcm = match resampler.as_mut() {
            Some(r) => {
                let mut converted = vec![];
                r.push(&mono, &mut converted);
                converted
            }
            None => mono.clone(),
        };
        let _ = tx.send(pcm);
    };
    let stream = by_format!(format, build_input, &device, &config, on_pcm)
        .map_err(|e| format!("Микрофон не открылся: {e}. Проверьте, что программе разрешён доступ к микрофону."))?;
    stream.play().map_err(|e| format!("Микрофон не включился: {e}"))?;
    Ok(stream)
}

// ---------- распаковка ----------

/// Распакованное голосовое: 48 кГц, моно. Копируется дёшево.
#[derive(Clone)]
pub struct Clip {
    pcm: Arc<Vec<i16>>,
}

impl Clip {
    /// Принимает WebM/Opus и Ogg/Opus. Длинную запись лучше распаковывать не в потоке интерфейса.
    pub fn decode(bytes: &[u8]) -> Result<Clip, String> {
        let stream = if bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
            read_webm(bytes)?
        } else if bytes.starts_with(b"OggS") {
            read_ogg(bytes)?
        } else if bytes.get(4..8) == Some(&b"ftyp"[..]) {
            return Err("Записи в MP4/AAC программа пока не проигрывает".into());
        } else {
            return Err("Этот формат записи не поддерживается".into());
        };
        decode_opus(stream)
    }

    /// Та же запись с тишиной в начале: так звук кружка встаёт на своё место относительно картинки.
    /// Готовый звук 48 кГц моно (дорожка видео).
    pub(crate) fn from_pcm(pcm: Vec<i16>) -> Clip {
        Clip { pcm: Arc::new(pcm) }
    }

    pub(crate) fn delayed(self, samples: usize) -> Clip {
        if samples == 0 {
            return self;
        }
        let mut pcm = vec![0; samples.min(MAX_DECODED)];
        pcm.extend_from_slice(&self.pcm);
        Clip { pcm: Arc::new(pcm) }
    }

    pub fn seconds(&self) -> f32 {
        self.pcm.len() as f32 / RATE as f32
    }

    /// `BARS` значений 0..=255.
    pub fn waveform(&self) -> Vec<u8> {
        let levels: Vec<f32> = self.pcm.chunks(FRAME).map(|c| rms(c.iter().map(|s| *s as f32 / 32768.0))).collect();
        bars(&levels)
    }
}

pub(crate) struct OpusStream<'a> {
    pub(crate) packets: Vec<std::borrow::Cow<'a, [u8]>>,
    /// Отсчёты в начале, которые не нужно проигрывать.
    pub(crate) skip: usize,
    /// Отсчёты в конце, которые не нужно проигрывать (WebM).
    pub(crate) trim: usize,
    /// Позиция последнего отсчёта (Ogg).
    pub(crate) end: Option<u64>,
}

pub(crate) fn head_skip(head: &[u8]) -> Result<usize, String> {
    if head.len() < 19 || !head.starts_with(b"OpusHead") {
        return Err("В записи нет заголовка Opus".into());
    }
    if head[18] != 0 {
        return Err("Многоканальные записи не поддерживаются".into());
    }
    Ok(u16::from_le_bytes([head[10], head[11]]) as usize)
}

pub(crate) fn decode_opus(stream: OpusStream) -> Result<Clip, String> {
    let broken = |e: opus::Error| format!("Запись повреждена: {e}");
    let mut decoder = opus::Decoder::new(RATE, opus::Channels::Mono).map_err(broken)?;
    let mut frame = [0i16; 5760];
    let mut pcm: Vec<i16> = vec![];
    for packet in &stream.packets {
        // пустой пакет декодер принял бы за потерю
        if packet.is_empty() {
            continue;
        }
        let n = decoder.decode(packet, &mut frame, false).map_err(broken)?;
        pcm.extend_from_slice(&frame[..n]);
        if pcm.len() > MAX_DECODED {
            return Err("Запись слишком длинная".into());
        }
    }
    if let Some(end) = stream.end {
        pcm.truncate(end.min(pcm.len() as u64) as usize);
    }
    pcm.truncate(pcm.len().saturating_sub(stream.trim));
    pcm.drain(..stream.skip.min(pcm.len()));
    if pcm.is_empty() {
        return Err("В записи нет звука".into());
    }
    Ok(Clip { pcm: Arc::new(pcm) })
}

// ---------- WebM ----------

const EBML: u32 = 0x1A45_DFA3;
pub(crate) const SEGMENT: u32 = 0x1853_8067;
pub(crate) const INFO: u32 = 0x1549_A966;
pub(crate) const TRACKS: u32 = 0x1654_AE6B;
pub(crate) const TRACK_ENTRY: u32 = 0xAE;
pub(crate) const TRACK_NUMBER: u32 = 0xD7;
pub(crate) const CODEC_ID: u32 = 0x86;
pub(crate) const CODEC_PRIVATE: u32 = 0x63A2;
pub(crate) const CLUSTER: u32 = 0x1F43_B675;
pub(crate) const CUES: u32 = 0x1C53_BB6B;
const SIMPLE_BLOCK: u32 = 0xA3;
const BLOCK_GROUP: u32 = 0xA0;
const BLOCK: u32 = 0xA1;
const DISCARD_PADDING: u32 = 0x75A2;
const TIMESTAMP_SCALE: u32 = 0x2AD7B1;
pub(crate) const CLUSTER_TIME: u32 = 0xE7;
pub(crate) const VIDEO: u32 = 0xE0;
const COLOUR: u32 = 0x55B0;
const MATRIX: u32 = 0x55B1;
const RANGE: u32 = 0x55B9;
/// Пакетов в одном кластере: 5 секунд.
const PER_CLUSTER: usize = 250;

pub(crate) fn element(id: u32, body: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = id.to_be_bytes().into_iter().skip_while(|b| *b == 0).collect();
    let size = body.len() as u64;
    let width = (1..8).find(|w| size < (1u64 << (7 * w)) - 1).unwrap_or(8);
    out.extend_from_slice(&(size | 1u64 << (7 * width)).to_be_bytes()[8 - width..]);
    out.extend_from_slice(body);
    out
}

/// Число всегда занимает 8 байт: так размер оглавления известен до того, как посчитаны позиции в нём.
pub(crate) fn number(id: u32, value: u64) -> Vec<u8> {
    element(id, &value.to_be_bytes())
}

pub(crate) fn float(id: u32, value: f64) -> Vec<u8> {
    element(id, &value.to_be_bytes())
}

pub(crate) fn ns(samples: usize) -> u64 {
    samples as u64 * 1_000_000_000 / RATE as u64
}

pub(crate) fn header() -> Vec<u8> {
    element(
        EBML,
        &[
            number(0x4286, 1),
            number(0x42F7, 1),
            number(0x42F2, 4),
            number(0x42F3, 8),
            element(0x4282, b"webm"),
            number(0x4287, 4),
            number(0x4285, 2),
        ]
        .concat(),
    )
}

pub(crate) fn info(milliseconds: f64) -> Vec<u8> {
    element(
        INFO,
        &[
            number(TIMESTAMP_SCALE, 1_000_000), // метки времени в миллисекундах
            element(0x4D80, b"Loomagram"),
            element(0x5741, b"Loomagram"),
            float(0x4489, milliseconds),
        ]
        .concat(),
    )
}

/// Описание дорожки Opus (моно).
pub(crate) fn audio_track(track: u8, skip: usize) -> Vec<u8> {
    let mut head = b"OpusHead\x01\x01".to_vec();
    head.extend_from_slice(&(skip as u16).to_le_bytes());
    head.extend_from_slice(&RATE.to_le_bytes());
    head.extend_from_slice(&[0, 0, 0]);
    let body = [
        number(TRACK_NUMBER, track as u64),
        number(0x73C5, track as u64),
        number(0x83, 2), // звук
        number(0x9C, 0),
        element(CODEC_ID, b"A_OPUS"),
        element(CODEC_PRIVATE, &head),
        number(0x56AA, ns(skip)),
        number(0x56BB, 80_000_000),
        element(0xE1, &[float(0xB5, RATE as f64), number(0x9F, 1)].concat()),
    ]
    .concat();
    element(TRACK_ENTRY, &body)
}

/// Кадр внутри кластера; `padding` — сколько отсчётов звука в конце кадра лишние.
pub(crate) fn block(track: u8, relative: i16, key: bool, data: &[u8], padding: usize) -> Vec<u8> {
    let mut block = vec![0x80 | track];
    block.extend_from_slice(&relative.to_be_bytes());
    block.push(if key && padding == 0 { 0x80 } else { 0 });
    block.extend_from_slice(data);
    if padding > 0 {
        element(BLOCK_GROUP, &[element(BLOCK, &block), number(DISCARD_PADDING, ns(padding))].concat())
    } else {
        element(SIMPLE_BLOCK, &block)
    }
}

fn write_webm(packets: &[Vec<u8>], skip: usize, samples: usize, padding: usize) -> Vec<u8> {
    let info = info(samples as f64 * 1000.0 / RATE as f64);
    let tracks = element(TRACKS, &audio_track(1, skip));

    let clusters: Vec<Vec<u8>> = packets
        .chunks(PER_CLUSTER)
        .enumerate()
        .map(|(c, chunk)| {
            let mut body = number(CLUSTER_TIME, (c * PER_CLUSTER * 20) as u64);
            for (i, packet) in chunk.iter().enumerate() {
                let last = c * PER_CLUSTER + i + 1 == packets.len();
                body.extend(block(1, (i * 20) as i16, true, packet, if last { padding } else { 0 }));
            }
            element(CLUSTER, &body)
        })
        .collect();

    // оглавление для перемотки: позиции считаются от начала содержимого сегмента
    let cues = |mut position: u64| {
        let mut body = vec![];
        for (c, cluster) in clusters.iter().enumerate() {
            let place = element(0xB7, &[number(0xF7, 1), number(0xF1, position)].concat());
            body.extend(element(0xBB, &[number(0xB3, (c * PER_CLUSTER * 20) as u64), place].concat()));
            position += cluster.len() as u64;
        }
        element(CUES, &body)
    };
    let start = (info.len() + tracks.len() + cues(0).len()) as u64;
    let segment = [info, tracks, cues(start), clusters.concat()].concat();
    [header(), element(SEGMENT, &segment)].concat()
}

/// Число переменной длины EBML: (значение, длина). `marker` оставляет служебный бит (так пишутся ID).
fn vint(data: &[u8], marker: bool) -> Option<(u64, usize)> {
    let first = *data.first()?;
    let width = first.leading_zeros() as usize + 1;
    if width > 8 || data.len() < width {
        return None;
    }
    let mut value = if marker { first as u64 } else { first as u64 & (0xFF >> width) };
    for b in &data[1..width] {
        value = value << 8 | *b as u64;
    }
    Some((value, width))
}

#[derive(Default)]
pub(crate) struct Track<'a> {
    pub(crate) number: u64,
    pub(crate) codec: &'a [u8],
    pub(crate) head: &'a [u8],
    /// Цвет картинки, если он записан в файле: коэффициенты матрицы (1 — BT.709) и диапазон (2 — полный).
    pub(crate) matrix: u64,
    pub(crate) range: u64,
}

pub(crate) struct Block<'a> {
    pub(crate) track: u64,
    /// Миллисекунды от начала файла.
    pub(crate) ms: i64,
    pub(crate) flags: u8,
    pub(crate) data: &'a [u8],
}

pub(crate) struct Webm<'a> {
    pub(crate) tracks: Vec<Track<'a>>,
    pub(crate) blocks: Vec<Block<'a>>,
    /// Наносекунды, которые надо отрезать от конца звука.
    discard: u64,
}

impl<'a> Webm<'a> {
    /// Первая дорожка Opus, готовая для `decode_opus`; `None` — звука нет.
    pub(crate) fn opus(&self) -> Result<Option<OpusStream<'a>>, String> {
        let Some(track) = self.tracks.iter().find(|t| t.codec == b"A_OPUS") else { return Ok(None) };
        let mut packets = vec![];
        for block in self.blocks.iter().filter(|b| b.track == track.number) {
            if block.flags & 0x06 != 0 {
                return Err("Такая упаковка WebM не поддерживается".into());
            }
            packets.push(block.data.into());
        }
        // округляем: в наносекундах число отсчётов не выражается точно
        let trim = ((self.discard as u128 * RATE as u128 + 500_000_000) / 1_000_000_000).min(5760) as usize;
        Ok(Some(OpusStream { packets, skip: head_skip(track.head)?, trim, end: None }))
    }
}

/// Браузер пишет WebM на лету: размеры сегмента и кластеров неизвестны, поэтому нужные
/// контейнеры не разбираются по длине, а просто читаются насквозь.
pub(crate) fn demux(data: &[u8]) -> Result<Webm<'_>, String> {
    let mut webm = Webm { tracks: vec![], blocks: vec![], discard: 0 };
    let (mut scale, mut cluster) = (1_000_000u64, 0u64);
    let mut pos = 0;
    while pos < data.len() {
        let Some((id, a)) = vint(&data[pos..], true) else { break };
        let Some((size, b)) = vint(&data[pos + a..], false) else { break };
        pos += a + b;
        let id = id as u32;
        if matches!(id, SEGMENT | INFO | CLUSTER | TRACKS | BLOCK_GROUP | VIDEO | COLOUR) {
            continue;
        }
        if id == TRACK_ENTRY {
            webm.tracks.push(Track::default());
            continue;
        }
        if size == (1u64 << (7 * b)) - 1 {
            return Err("Запись повреждена".into());
        }
        // оборванный в конце файл проигрываем до места обрыва
        if size > (data.len() - pos) as u64 {
            break;
        }
        let body = &data[pos..pos + size as usize];
        pos += size as usize;
        let uint = || body.iter().take(8).fold(0u64, |v, b| v << 8 | *b as u64);
        match id {
            TIMESTAMP_SCALE => scale = uint().clamp(1, 1_000_000_000),
            CLUSTER_TIME => cluster = uint(),
            TRACK_NUMBER => {
                if let Some(t) = webm.tracks.last_mut() {
                    t.number = uint();
                }
            }
            MATRIX => {
                if let Some(t) = webm.tracks.last_mut() {
                    t.matrix = uint();
                }
            }
            RANGE => {
                if let Some(t) = webm.tracks.last_mut() {
                    t.range = uint();
                }
            }
            CODEC_ID => {
                if let Some(t) = webm.tracks.last_mut() {
                    t.codec = body;
                }
            }
            CODEC_PRIVATE => {
                if let Some(t) = webm.tracks.last_mut() {
                    t.head = body;
                }
            }
            SIMPLE_BLOCK | BLOCK => {
                let Some((track, n)) = vint(body, false) else { continue };
                if let [high, low, flags, packet @ ..] = &body[n..] {
                    let ticks = cluster as i128 + i16::from_be_bytes([*high, *low]) as i128;
                    let ms = (ticks * scale as i128 / 1_000_000).clamp(-60_000, 86_400_000) as i64;
                    webm.blocks.push(Block { track, ms, flags: *flags, data: packet });
                }
            }
            // отрицательное значение здесь не имеет смысла
            DISCARD_PADDING if body.first().is_some_and(|b| b & 0x80 == 0) => webm.discard = uint(),
            _ => {}
        }
    }
    Ok(webm)
}

fn read_webm(data: &[u8]) -> Result<OpusStream<'_>, String> {
    demux(data)?.opus()?.ok_or_else(|| "В записи нет звука Opus".into())
}

// ---------- Ogg ----------

fn read_ogg(data: &[u8]) -> Result<OpusStream<'_>, String> {
    let mut packets: Vec<std::borrow::Cow<[u8]>> = vec![];
    let mut current: Vec<u8> = vec![];
    let mut serial = None;
    let mut end = None;
    let mut pos = 0;
    while data.len() - pos >= 27 && &data[pos..pos + 4] == b"OggS" {
        let granule = u64::from_le_bytes(data[pos + 6..pos + 14].try_into().unwrap());
        let stream = u32::from_le_bytes(data[pos + 14..pos + 18].try_into().unwrap());
        let count = data[pos + 26] as usize;
        let Some(table) = data.get(pos + 27..pos + 27 + count) else { break };
        let mut at = pos + 27 + count;
        let next = at + table.iter().map(|b| *b as usize).sum::<usize>();
        if next > data.len() {
            break;
        }
        pos = next;
        if *serial.get_or_insert(stream) != stream {
            continue;
        }
        for &length in table {
            current.extend_from_slice(&data[at..at + length as usize]);
            at += length as usize;
            // 255 означает, что пакет продолжается в следующем куске
            if length < 255 {
                packets.push(std::mem::take(&mut current).into());
            }
        }
        if granule != u64::MAX && granule > 0 {
            end = Some(granule);
        }
    }
    if packets.len() < 2 {
        return Err("Запись повреждена".into());
    }
    let skip = head_skip(&packets[0])?;
    packets.drain(..2); // заголовок и подписи
    Ok(OpusStream { packets, skip, trim: 0, end })
}

// ---------- проигрывание ----------

#[derive(Default)]
struct Cursor {
    /// Позиция в отсчётах записи.
    pos: f64,
    playing: bool,
}

/// Заполняет буфер динамиков с позиции курсора; `step` — отсчётов записи на один отсчёт устройства.
fn render(cursor: &mut Cursor, pcm: &[i16], step: f64, out: &mut [f32], channels: usize) {
    for frame in out.chunks_mut(channels.max(1)) {
        let mut value = 0.0;
        if cursor.playing {
            let i = cursor.pos as usize;
            if i < pcm.len() {
                let f = (cursor.pos - i as f64) as f32;
                let a = pcm[i] as f32;
                let b = *pcm.get(i + 1).unwrap_or(&pcm[i]) as f32;
                value = (a + (b - a) * f) / 32768.0;
                cursor.pos += step;
            }
            if cursor.pos >= pcm.len() as f64 {
                cursor.pos = pcm.len() as f64;
                cursor.playing = false;
            }
        }
        frame.fill(value);
    }
}

struct Deck {
    clip: Clip,
    cursor: Mutex<Cursor>,
    closed: AtomicBool,
    error: Mutex<Option<String>>,
}

/// Проигрыватель одной записи. Динамики открыты только пока звук идёт.
pub struct Player {
    deck: Arc<Deck>,
}

impl Player {
    pub fn new(clip: Clip) -> Player {
        let deck = Arc::new(Deck { clip, cursor: Mutex::default(), closed: AtomicBool::new(false), error: Mutex::default() });
        let shared = deck.clone();
        thread::spawn(move || playback(shared));
        Player { deck }
    }

    /// Продолжает с текущего места; доигранная запись начинается сначала.
    pub fn play(&self) {
        let mut cursor = self.deck.cursor.lock().unwrap();
        if cursor.pos >= self.deck.clip.pcm.len() as f64 {
            cursor.pos = 0.0;
        }
        cursor.playing = true;
    }

    pub fn pause(&self) {
        self.deck.cursor.lock().unwrap().playing = false;
    }

    pub fn playing(&self) -> bool {
        self.deck.cursor.lock().unwrap().playing
    }

    /// Перемотка; играет или стоит на паузе — как было.
    pub fn seek(&self, seconds: f32) {
        let end = self.deck.clip.pcm.len() as f64;
        self.deck.cursor.lock().unwrap().pos = (seconds.max(0.0) as f64 * RATE as f64).min(end);
    }

    /// Текущая позиция в секундах.
    pub fn position(&self) -> f32 {
        (self.deck.cursor.lock().unwrap().pos / RATE as f64) as f32
    }

    pub fn duration(&self) -> f32 {
        self.deck.clip.seconds()
    }

    /// Динамики не открылись: текст для человека (отдаётся один раз).
    pub fn take_error(&self) -> Option<String> {
        self.deck.error.lock().unwrap().take()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.pause();
        self.deck.closed.store(true, Ordering::Relaxed);
    }
}

fn playback(deck: Arc<Deck>) {
    let mut stream: Option<cpal::Stream> = None;
    let mut idle = 0;
    while !deck.closed.load(Ordering::Relaxed) {
        let playing = deck.cursor.lock().unwrap().playing;
        if playing {
            idle = 0;
            if stream.is_none() {
                match open_speakers(deck.clone()) {
                    Ok(opened) => stream = Some(opened),
                    Err(error) => {
                        deck.cursor.lock().unwrap().playing = false;
                        *deck.error.lock().unwrap() = Some(error);
                    }
                }
            }
        } else if stream.is_some() {
            // небольшая задержка, чтобы хвост успел прозвучать
            idle += 1;
            if idle > 15 {
                stream = None;
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn open_speakers(deck: Arc<Deck>) -> Result<cpal::Stream, String> {
    let device = cpal::default_host().default_output_device().ok_or("Динамики не найдены")?;
    let supported = device.default_output_config().map_err(|e| format!("Динамики не открылись: {e}"))?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let step = RATE as f64 / config.sample_rate.0 as f64;
    let fill = move |out: &mut [f32], channels: usize| {
        render(&mut deck.cursor.lock().unwrap(), &deck.clip.pcm, step, out, channels);
    };
    let stream = by_format!(format, build_output, &device, &config, fill).map_err(|e| format!("Динамики не открылись: {e}"))?;
    stream.play().map_err(|e| format!("Динамики не включились: {e}"))?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(samples: usize) -> Vec<f32> {
        (0..samples).map(|i| (i as f32 * 2.0 * std::f32::consts::PI * 440.0 / RATE as f32).sin() * 0.4).collect()
    }

    /// Тихая первая половина, громкая вторая.
    fn two_levels(samples: usize) -> Vec<f32> {
        tone(samples).iter().enumerate().map(|(i, s)| if i < samples / 2 { s * 0.1 } else { *s }).collect()
    }

    #[test]
    fn recorded_reads_back_with_same_length() {
        // меньше пакета, ровно пакет, около границы, несколько кластеров
        for samples in [1, 100, FRAME, FRAME * 3 - 1, 48_000 + 123, 48_000 * 17 + 7] {
            let note = encode(&tone(samples)).unwrap();
            let clip = Clip::decode(&note.bytes).unwrap();
            assert_eq!(clip.pcm.len(), samples);
            assert_eq!(note.duration, (samples as f32 / 48_000.0).round() as u32);
        }
    }

    #[test]
    fn sound_and_waveform_survive() {
        let source = two_levels(48_000 * 4);
        let note = encode(&source).unwrap();
        let clip = Clip::decode(&note.bytes).unwrap();
        for wave in [note.waveform, clip.waveform()] {
            assert_eq!(wave.len(), BARS);
            assert!(wave[10] < 60 && wave[50] > 200, "{wave:?}");
        }
        let energy = rms(clip.pcm[120_000..168_000].iter().map(|s| *s as f32 / 32768.0));
        assert!((energy - 0.28).abs() < 0.05, "{energy}");
    }

    #[test]
    fn limits_and_bad_input() {
        assert!(encode(&[]).is_err());
        assert!(Clip::decode(b"").is_err());
        assert!(Clip::decode(b"\0\0\0\x18ftypmp42").err().unwrap().contains("MP4"));
        let note = encode(&tone(48_000 * 2)).unwrap();
        // оборванные и испорченные файлы не должны ронять программу
        for cut in 0..note.bytes.len().min(600) {
            let _ = Clip::decode(&note.bytes[..cut]);
        }
        for i in 0..600 {
            for value in [0x00, 0x01, 0xFF] {
                let mut bad = note.bytes.clone();
                bad[i] = value;
                let _ = Clip::decode(&bad);
            }
        }
        let half = Clip::decode(&note.bytes[..note.bytes.len() / 2]).unwrap();
        assert!(half.seconds() > 0.7 && half.seconds() < 1.3, "{}", half.seconds());
    }

    /// Так пишет MediaRecorder: размеры сегмента и кластера неизвестны, длительности нет.
    #[test]
    fn reads_live_webm() {
        let note = encode(&tone(48_000)).unwrap();
        let mut bytes = note.bytes.clone();
        let mut patched = 0;
        for id in [SEGMENT, CLUSTER] {
            let mark = id.to_be_bytes();
            // в оглавлении этих идентификаторов нет, поэтому первое вхождение и есть сам элемент
            let at = bytes.windows(4).position(|w| w == mark).unwrap() + 4;
            let width = bytes[at].leading_zeros() as usize + 1;
            let mut unknown = vec![0xFF; width];
            unknown[0] = 0xFF >> (width - 1);
            bytes[at..at + width].copy_from_slice(&unknown);
            patched += 1;
        }
        assert_eq!(patched, 2);
        assert_eq!(Clip::decode(&bytes).unwrap().pcm.len(), 48_000);
    }

    #[test]
    fn player_position_without_devices() {
        let pcm: Vec<i16> = vec![16_384; 48_000];
        let mut cursor = Cursor { pos: 0.0, playing: true };
        let mut out = vec![0.0f32; 960 * 2];
        // устройство на 24 кГц проходит запись вдвое большими шагами
        render(&mut cursor, &pcm, 2.0, &mut out, 2);
        assert_eq!(cursor.pos, 1920.0);
        assert_eq!(out[0], 0.5);
        cursor.pos = 47_999.0;
        render(&mut cursor, &pcm, 2.0, &mut out, 2);
        assert!(!cursor.playing && cursor.pos == 48_000.0 && out[2] == 0.0);

        let player = Player::new(Clip { pcm: Arc::new(pcm) });
        player.seek(0.5);
        assert!((player.position() - 0.5).abs() < 1e-3 && !player.playing());
        player.seek(99.0);
        assert_eq!(player.position(), player.duration());
        player.seek(-1.0);
        assert_eq!(player.position(), 0.0);
    }

    /// Проверка на настоящих устройствах: `cargo test voice_devices -- --ignored --nocapture`.
    /// Микрофон пишется только в память, в динамики идёт то же самое.
    #[test]
    #[ignore]
    fn voice_devices() {
        let recorder = Recorder::start().unwrap();
        thread::sleep(Duration::from_secs(2));
        let note = recorder.stop().unwrap();
        let player = Player::new(Clip::decode(&note.bytes).unwrap());
        player.play();
        thread::sleep(Duration::from_millis(1000));
        println!("{} с, позиция {}, ошибка {:?}", player.duration(), player.position(), player.take_error());
        assert!(player.position() > 0.5);
    }

    fn ffmpeg(args: &[&str]) -> Option<std::process::Output> {
        std::process::Command::new("ffmpeg").args(["-hide_banner", "-v", "error"]).args(args).output().ok()
    }

    /// Наш файл открывается ffmpeg, а его Ogg и WebM читаются нами. Без ffmpeg проверка пропускается.
    #[test]
    fn ffmpeg_interop() {
        if ffmpeg(&["-version"]).is_none() {
            println!("ffmpeg не найден, пропуск");
            return;
        }
        let dir = std::env::temp_dir().join(format!("lg-voice-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
        let samples = 48_000 * 6 + 500;
        std::fs::write(path("ours.webm"), encode(&tone(samples)).unwrap().bytes).unwrap();

        let out = ffmpeg(&["-i", &path("ours.webm"), "-f", "s16le", "-ac", "1", "-ar", "48000", "-"]).unwrap();
        assert!(out.status.success() && out.stderr.is_empty(), "{}", String::from_utf8_lossy(&out.stderr));
        let read = out.stdout.len() / 2;
        assert!(read.abs_diff(samples) <= FRAME, "ffmpeg прочитал {read} из {samples}");

        for (name, channels) in [("theirs.ogg", "1"), ("theirs.webm", "2")] {
            let source = "sine=frequency=440:duration=3:sample_rate=48000";
            let made = ffmpeg(&["-y", "-f", "lavfi", "-i", source, "-ac", channels, "-c:a", "libopus", &path(name)]).unwrap();
            assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
            let clip = Clip::decode(&std::fs::read(path(name)).unwrap()).unwrap();
            assert!(clip.pcm.len().abs_diff(48_000 * 3) <= FRAME, "{name}: {}", clip.pcm.len());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

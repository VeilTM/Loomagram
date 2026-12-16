//! Видеокружки: квадрат 384, VP8 + Opus в WebM, до минуты — как в веб-версии.
//!
//! С сообщением уходят `media: "circle"` и `duration` (целые секунды). Здесь запись с камеры и
//! микрофона, разбор файла и проигрывание; рисует кружок интерфейс.
// TODO: убрать, когда интерфейс начнёт вызывать модуль.
#![allow(dead_code)]

use crate::call::{i420_to_rgba, rgba_to_i420, Camera};
use crate::voice_note::{self, block, element, number, rms, Clip, Encoding, FRAME, RATE};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const SIZE: usize = 384;
pub const MAX_SECONDS: u32 = 60;
pub const MIME: &str = "video/webm";
pub const FILE_NAME: &str = "circle.webm";

const FPS: u32 = 24;
const BITRATE: u32 = 500_000;
const KEY_EVERY_MS: u32 = 2000;
const MAX_MS: u32 = MAX_SECONDS * 1000;
const MAX_SAMPLES: usize = (MAX_SECONDS * RATE) as usize;
/// Чужой кадр крупнее этого не распаковываем.
const MAX_PIXELS: u64 = 1920 * 1088;

/// Готовый кружок.
pub struct CircleNote {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    pub name: &'static str,
    /// Секунды, не больше `MAX_SECONDS`.
    pub duration: u32,
}

/// Квадратная картинка для отрисовки: `size * size * 4` байт RGBA.
pub struct Image {
    pub size: usize,
    pub rgba: Vec<u8>,
    /// Меняется с каждым новым кадром: по нему видно, пора ли обновить текстуру.
    pub version: u64,
}

/// Середина кадра квадратом.
fn square(rgba: &[u8], w: usize, h: usize) -> (usize, Vec<u8>) {
    let side = w.min(h);
    let (left, top) = ((w - side) / 2, (h - side) / 2);
    let mut out = Vec::with_capacity(side * side * 4);
    for y in top..top + side {
        out.extend_from_slice(&rgba[(y * w + left) * 4..][..side * 4]);
    }
    (side, out)
}

// ---------- кодирование ----------

struct VideoPacket {
    ms: u32,
    key: bool,
    data: Vec<u8>,
}

struct VideoEncoder {
    encoder: vp8_encoder::Encoder,
    i420: Vec<u8>,
    rgb: Vec<u8>,
    key_at: Option<u32>,
}

impl VideoEncoder {
    fn new() -> Result<Self, String> {
        let config = vp8_encoder::EncoderConfig::new(SIZE as u32, SIZE as u32, FPS, BITRATE);
        let encoder = vp8_encoder::Encoder::new(config).map_err(|e| format!("Кодек VP8 не запустился: {e}"))?;
        Ok(Self { encoder, i420: vec![], rgb: vec![], key_at: None })
    }

    /// Кадр камеры любого размера. `None` — кодер пропустил кадр ради битрейта.
    fn push(&mut self, ms: u32, w: usize, h: usize, rgba: &[u8]) -> Result<Option<VideoPacket>, String> {
        let (side, cut) = square(rgba, w, h);
        rgba_to_i420(&cut, side, side, SIZE, SIZE, &mut self.i420, &mut self.rgb);
        let picture = vp8_encoder::Picture::from_i420(&self.i420, SIZE as u32, SIZE as u32).ok_or("Кадр не собрался")?;
        let force = self.key_at.is_none_or(|at| ms - at >= KEY_EVERY_MS);
        let encoded = self.encoder.encode(&picture, force).map_err(|e| format!("Видео не закодировалось: {e}"))?;
        Ok(encoded.map(|frame| {
            if frame.keyframe {
                self.key_at = Some(ms);
            }
            VideoPacket { ms, key: frame.keyframe, data: frame.data }
        }))
    }

    /// Последний поданный кадр так, как его увидит получатель по размеру и обрезке.
    fn preview(&self, version: u64) -> Image {
        let mut rgba = vec![];
        i420_to_rgba(&self.i420, SIZE, SIZE, false, true, &mut rgba);
        Image { size: SIZE, rgba, version }
    }
}

struct Sound {
    packets: Vec<Vec<u8>>,
    skip: usize,
    samples: usize,
    padding: usize,
}

impl Sound {
    fn finish(mut encoding: Encoding) -> Result<Sound, String> {
        if encoding.samples == 0 {
            return Err("Запись пустая: микрофон не дал звука".into());
        }
        let padding = encoding.flush()?;
        Ok(Sound { skip: encoding.skip, samples: encoding.samples, packets: encoding.packets, padding })
    }
}

/// Укладывает обе дорожки в WebM. Каждый ключевой кадр начинает кластер и попадает в оглавление.
fn mux(video: &[VideoPacket], sound: &Sound) -> Result<CircleNote, String> {
    let last = video.last().ok_or("Камера не дала ни одного кадра")?;
    let milliseconds = (sound.samples as f64 * 1000.0 / RATE as f64).max((last.ms + 1000 / FPS) as f64);

    // (время, дорожка, номер пакета); при равном времени картинка идёт первой
    let mut order: Vec<(u32, u8, usize)> = video.iter().enumerate().map(|(i, p)| (p.ms, 1, i)).collect();
    order.extend((0..sound.packets.len()).map(|i| ((i * FRAME * 1000 / RATE as usize) as u32, 2, i)));
    order.sort_unstable();

    let mut clusters: Vec<(u32, bool, Vec<u8>)> = vec![]; // начало, начинается ли с ключевого кадра, содержимое
    for (ms, track, i) in order {
        let key = track == 1 && video[i].key;
        if clusters.last().is_none_or(|c| key || ms - c.0 >= 5000) {
            clusters.push((ms, key, number(voice_note::CLUSTER_TIME, ms as u64)));
        }
        let Some((start, _, body)) = clusters.last_mut() else { continue };
        let relative = (ms - *start) as i16;
        body.extend(match track {
            1 => block(1, relative, video[i].key, &video[i].data, 0),
            _ => block(2, relative, true, &sound.packets[i], if i + 1 == sound.packets.len() { sound.padding } else { 0 }),
        });
    }
    let clusters: Vec<(u32, bool, Vec<u8>)> = clusters.into_iter().map(|(ms, key, body)| (ms, key, element(voice_note::CLUSTER, &body))).collect();

    let picture = [
        number(voice_note::TRACK_NUMBER, 1),
        number(0x73C5, 1),
        number(0x83, 1), // картинка
        number(0x9C, 0),
        element(voice_note::CODEC_ID, b"V_VP8"),
        element(voice_note::VIDEO, &[number(0xB0, SIZE as u64), number(0xBA, SIZE as u64)].concat()),
    ]
    .concat();
    let tracks = element(voice_note::TRACKS, &[element(voice_note::TRACK_ENTRY, &picture), voice_note::audio_track(2, sound.skip)].concat());
    let info = voice_note::info(milliseconds);

    let cues = |mut position: u64| {
        let mut body = vec![];
        for (ms, key, cluster) in &clusters {
            if *key {
                let place = element(0xB7, &[number(0xF7, 1), number(0xF1, position)].concat());
                body.extend(element(0xBB, &[number(0xB3, *ms as u64), place].concat()));
            }
            position += cluster.len() as u64;
        }
        element(voice_note::CUES, &body)
    };
    let start = (info.len() + tracks.len() + cues(0).len()) as u64;
    let mut segment = [info, tracks, cues(start)].concat();
    clusters.iter().for_each(|c| segment.extend_from_slice(&c.2));
    Ok(CircleNote {
        bytes: [voice_note::header(), element(voice_note::SEGMENT, &segment)].concat(),
        mime: MIME,
        name: FILE_NAME,
        duration: ((milliseconds / 1000.0).round() as u32).min(MAX_SECONDS),
    })
}

// ---------- запись с камеры и микрофона ----------

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    /// Время первого кадра: с него начинаются и картинка, и звук.
    started: Mutex<Option<Instant>>,
    video: Mutex<Vec<VideoPacket>>,
    preview: Mutex<Option<Arc<Image>>>,
    samples: AtomicU64,
    level: AtomicU32,
    error: Mutex<Option<String>>,
}

impl Shared {
    fn fail(&self, text: impl Into<String>) {
        self.error.lock().unwrap().get_or_insert_with(|| text.into());
    }
}

/// Идущая запись кружка. Уничтожение без `stop` отменяет её.
pub struct Recorder {
    shared: Arc<Shared>,
    microphone: Option<thread::JoinHandle<Result<Sound, String>>>,
}

impl Recorder {
    /// Не ждёт устройств: камера открывается в стороне, запись начинается с первого кадра (`ready`).
    pub fn start() -> Recorder {
        #[cfg(target_os = "android")]
        crate::platform::android::ask_permissions(true);
        let shared = Arc::new(Shared::default());
        let for_camera = shared.clone();
        thread::spawn(move || film(&for_camera));
        let for_microphone = shared.clone();
        let microphone = thread::spawn(move || listen(&for_microphone));
        Recorder { shared, microphone: Some(microphone) }
    }

    /// Камера дала первый кадр, запись идёт.
    pub fn ready(&self) -> bool {
        self.shared.started.lock().unwrap().is_some()
    }

    pub fn seconds(&self) -> f32 {
        let started = *self.shared.started.lock().unwrap();
        started.map_or(0.0, |t| t.elapsed().as_secs_f32().min(MAX_SECONDS as f32))
    }

    /// Минута набрана: пора вызывать `stop`.
    pub fn full(&self) -> bool {
        self.seconds() >= MAX_SECONDS as f32
    }

    /// Громкость 0..=1.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.shared.level.load(Ordering::Relaxed))
    }

    /// Свежий кадр камеры для окошка записи (не отзеркален).
    pub fn preview(&self) -> Option<Arc<Image>> {
        self.shared.preview.lock().unwrap().clone()
    }

    /// Камера или микрофон отказали: текст для человека (отдаётся один раз).
    pub fn take_error(&self) -> Option<String> {
        self.shared.error.lock().unwrap().take()
    }

    pub fn cancel(self) {}

    /// То же, что в веб-версии, где файл готов не сразу.
    pub fn finish(self, done: impl FnOnce(Result<CircleNote, String>)) {
        done(self.stop())
    }

    pub fn stop(mut self) -> Result<CircleNote, String> {
        self.shared.stop.store(true, Ordering::Relaxed);
        let microphone = self.microphone.take().ok_or("Запись уже остановлена")?;
        let sound = microphone.join().map_err(|_| "Запись оборвалась".to_string())?;
        // камеру не ждём: зависшее устройство не должно подвешивать окно
        let video = std::mem::take(&mut *self.shared.video.lock().unwrap());
        mux(&video, &sound?)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

fn film(shared: &Shared) {
    let no_camera = "Камера не открылась. Проверьте, что она подключена, не занята и разрешена для программ.";
    let mut camera = match Camera::open() {
        Ok(camera) => camera,
        Err(error) => {
            eprintln!("камера: {error}");
            return shared.fail(no_camera);
        }
    };
    let mut encoder = match VideoEncoder::new() {
        Ok(encoder) => encoder,
        Err(error) => return shared.fail(error),
    };
    let interval = 1000 / FPS;
    let (mut next, mut failures, mut version) = (0, 0, 0);
    let mut started: Option<Instant> = None;
    while !shared.stop.load(Ordering::Relaxed) {
        let frame = match camera.frame() {
            Ok(frame) => frame,
            Err(error) => {
                failures += 1;
                if failures > 30 || cfg!(target_os = "android") {
                    eprintln!("камера: {error}");
                    return shared.fail("Камера перестала отдавать картинку");
                }
                thread::sleep(Duration::from_millis(interval as u64));
                continue;
            }
        };
        failures = 0;
        let Some((w, h, rgba)) = frame else { continue };
        if w < 2 || h < 2 || rgba.len() < w * h * 4 {
            continue;
        }
        let ms = started.map_or(0, |t| t.elapsed().as_millis().min(u32::MAX as u128) as u32);
        if ms >= MAX_MS {
            break;
        }
        // камера задаёт свой темп, лишние кадры выбрасываем
        if ms < next {
            continue;
        }
        next = (next + interval).max(ms);
        match encoder.push(ms, w, h, &rgba) {
            Ok(Some(packet)) => shared.video.lock().unwrap().push(packet),
            Ok(None) => {}
            Err(error) => return shared.fail(error),
        }
        if started.is_none() {
            started = Some(Instant::now());
            *shared.started.lock().unwrap() = started;
        }
        version += 1;
        *shared.preview.lock().unwrap() = Some(Arc::new(encoder.preview(version)));
    }
}

fn listen(shared: &Shared) -> Result<Sound, String> {
    let (tx, rx) = mpsc::channel::<Vec<f32>>();
    let opened = Encoding::new().and_then(|encoding| Ok((encoding, voice_note::open_microphone(tx)?)));
    let (mut encoding, stream) = match opened {
        Ok(parts) => parts,
        Err(error) => {
            shared.fail(error.clone());
            return Err(error);
        }
    };
    let take = |pcm: Vec<f32>, encoding: &mut Encoding| {
        shared.level.store(rms(pcm.iter().copied()).min(1.0).to_bits(), Ordering::Relaxed);
        // пока камера не дала кадр, звук не пишем
        if shared.started.lock().unwrap().is_none() {
            return Ok(());
        }
        let room = MAX_SAMPLES - encoding.samples;
        let result = encoding.push(&pcm[..pcm.len().min(room)]);
        shared.samples.store(encoding.samples as u64, Ordering::Relaxed);
        result
    };
    while !shared.stop.load(Ordering::Relaxed) {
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
    Sound::finish(encoding)
}

// ---------- разбор ----------

struct VideoFrame {
    time: f32,
    data: Vec<u8>,
}

/// Разобранный кружок. Кадры лежат сжатыми и распаковываются по ходу проигрывания.
/// Копируется дёшево.
#[derive(Clone)]
pub struct Movie {
    video: Arc<Vec<VideoFrame>>,
    audio: Option<Clip>,
    duration: f32,
    /// Как переводить цвет: браузер пишет то BT.601, то BT.709, своё мы пишем в BT.601.
    full_range: bool,
    bt601: bool,
}

impl Movie {
    /// Принимает WebM с VP8 и Opus. Звук распаковывается целиком: лучше не в потоке интерфейса.
    pub fn decode(bytes: &[u8]) -> Result<Movie, String> {
        if bytes.get(4..8) == Some(&b"ftyp"[..]) {
            return Err("Кружки в MP4 программа пока не проигрывает".into());
        }
        if !bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
            return Err("Этот формат кружка не поддерживается".into());
        }
        let webm = voice_note::demux(bytes)?;
        let track = webm.tracks.iter().find(|t| t.codec == b"V_VP8").ok_or("Видео в этом формате программа не проигрывает (нужен VP8)")?;
        let blocks: Vec<_> = webm.blocks.iter().filter(|b| b.track == track.number).collect();
        if blocks.iter().any(|b| b.flags & 0x06 != 0) {
            return Err("Такая упаковка WebM не поддерживается".into());
        }
        let first_picture = blocks.first().ok_or("В кружке нет кадров")?.ms;
        let sound = webm.opus()?.filter(|s| !s.packets.is_empty());
        let first_sound = sound.as_ref().and_then(|_| {
            let number = webm.tracks.iter().find(|t| t.codec == b"A_OPUS")?.number;
            webm.blocks.iter().find(|b| b.track == number).map(|b| b.ms)
        });
        // браузер начинает дорожки не строго одновременно
        let origin = first_sound.map_or(first_picture, |s| s.min(first_picture));
        let video: Vec<VideoFrame> = blocks.iter().map(|b| VideoFrame { time: (b.ms - origin).max(0) as f32 / 1000.0, data: b.data.to_vec() }).collect();
        let audio = match sound {
            Some(sound) => {
                let lead = (first_sound.unwrap_or(origin) - origin).clamp(0, MAX_MS as i64) as usize;
                Some(voice_note::decode_opus(sound)?.delayed(lead * RATE as usize / 1000))
            }
            None => None,
        };
        let pictures_end = video.last().map_or(0.0, |f| f.time) + 1.0 / FPS as f32;
        let duration = audio.as_ref().map_or(0.0, Clip::seconds).max(pictures_end);
        if duration > MAX_SECONDS as f32 * 2.0 {
            return Err("Кружок слишком длинный".into());
        }
        Ok(Movie { video: Arc::new(video), audio, duration, full_range: track.range == 2, bt601: track.matrix != 1 })
    }

    pub fn seconds(&self) -> f32 {
        self.duration
    }

    /// Первый кадр для неиграющего кружка: без звука и без открытия динамиков.
    pub fn first_frame(&self) -> Option<Arc<Image>> {
        let mut silent = self.clone();
        silent.audio = None;
        Player::new(silent).frame()
    }
}

// ---------- проигрывание ----------

/// Проигрыватель одного кружка. Интерфейс на каждой перерисовке берёт `frame()`.
pub struct Player {
    movie: Movie,
    sound: Option<voice_note::Player>,
    decoder: vp8_decoder::Decoder,
    /// Сколько кадров уже отдано распаковщику.
    decoded: usize,
    image: Option<Arc<Image>>,
    version: u64,
    base: f32,
    since: Option<Instant>,
    error: Option<String>,
}

fn new_decoder() -> vp8_decoder::Decoder {
    let mut decoder = vp8_decoder::Decoder::new();
    decoder.set_max_pixels(MAX_PIXELS);
    decoder
}

impl Player {
    pub fn new(movie: Movie) -> Player {
        let sound = movie.audio.clone().map(voice_note::Player::new);
        Player { movie, sound, decoder: new_decoder(), decoded: 0, image: None, version: 0, base: 0.0, since: None, error: None }
    }

    pub fn play(&mut self) {
        if self.since.is_some() {
            return;
        }
        self.since = Some(Instant::now());
        if let Some(sound) = self.sound.as_ref().filter(|s| self.base < s.duration()) {
            sound.seek(self.base);
            sound.play();
        }
    }

    pub fn pause(&mut self) {
        self.base = self.position();
        self.since = None;
        if let Some(sound) = &self.sound {
            sound.pause();
        }
    }

    /// Доигранный кружок останавливается и возвращается в начало, как в веб-версии.
    pub fn playing(&mut self) -> bool {
        self.position();
        self.since.is_some()
    }

    /// Текущая позиция в секундах. Пока идёт звук, время берётся у него, иначе по часам.
    pub fn position(&mut self) -> f32 {
        let Some(since) = self.since else { return self.base };
        let now = match &self.sound {
            Some(sound) if sound.playing() => {
                self.base = sound.position();
                self.since = Some(Instant::now());
                self.base
            }
            _ => self.base + since.elapsed().as_secs_f32(),
        };
        if now < self.movie.duration {
            return now;
        }
        self.base = 0.0;
        self.since = None;
        if let Some(sound) = &self.sound {
            sound.pause();
        }
        0.0
    }

    pub fn duration(&self) -> f32 {
        self.movie.duration
    }

    /// Кадр для текущей позиции; до запуска — первый. `None`, если распаковать нечего.
    pub fn frame(&mut self) -> Option<Arc<Image>> {
        let time = self.position();
        self.frame_at(time)
    }

    fn frame_at(&mut self, time: f32) -> Option<Arc<Image>> {
        let wanted = self.movie.video.partition_point(|f| f.time <= time).max(1).min(self.movie.video.len());
        // назад VP8 не умеет: начинаем сначала
        if wanted < self.decoded {
            self.decoder = new_decoder();
            self.decoded = 0;
        }
        while self.decoded < wanted {
            let index = self.decoded;
            let (full_range, bt601) = (self.movie.full_range, self.movie.bt601);
            self.decoded += 1;
            match self.decoder.decode(&self.movie.video[index].data) {
                // переводить в RGBA нужно только тот кадр, который покажем
                Ok(Some(picture)) if index + 1 == wanted => {
                    let (w, h) = (picture.width as usize, picture.height as usize);
                    let mut rgba = vec![];
                    i420_to_rgba(&picture.to_i420(), w, h, full_range, bt601, &mut rgba);
                    let (size, rgba) = square(&rgba, w, h);
                    self.version += 1;
                    self.image = Some(Arc::new(Image { size, rgba, version: self.version }));
                }
                Ok(_) => {}
                Err(error) => {
                    self.error.get_or_insert_with(|| format!("Видео повреждено: {error}"));
                }
            }
        }
        self.image.clone()
    }

    /// Ошибка видео или динамиков (отдаётся один раз). При отказе динамиков картинка идёт дальше.
    pub fn take_error(&mut self) -> Option<String> {
        self.error.take().or_else(|| self.sound.as_ref().and_then(voice_note::Player::take_error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Кадр 640x480: по краям (они обрезаются) зелёный, внутри квадрата слева красный, справа синий.
    fn camera_frame(n: usize) -> Vec<u8> {
        let mut rgba = Vec::with_capacity(640 * 480 * 4);
        for y in 0..480 {
            for x in 0..640usize {
                let color = match x {
                    0..80 | 560.. => [0, 255, 0],
                    _ if y > 440 && x.abs_diff(100 + n * 4) < 12 => [255, 255, 255],
                    80..320 => [200, 40, 40],
                    _ => [40, 60, 200],
                };
                rgba.extend_from_slice(&[color[0], color[1], color[2], 255]);
            }
        }
        rgba
    }

    fn note(seconds: u32) -> CircleNote {
        let mut encoder = VideoEncoder::new().unwrap();
        let video: Vec<VideoPacket> = (0..seconds * FPS)
            .filter_map(|n| encoder.push(n * 1000 / FPS, 640, 480, &camera_frame(n as usize % 100)).unwrap())
            .collect();
        let mut encoding = Encoding::new().unwrap();
        let tone: Vec<f32> = (0..seconds * RATE).map(|i| (i as f32 * 0.0576).sin() * 0.4).collect();
        encoding.push(&tone).unwrap();
        mux(&video, &Sound::finish(encoding).unwrap()).unwrap()
    }

    fn pixel(image: &Image, x: usize, y: usize) -> [u8; 3] {
        image.rgba[(y * image.size + x) * 4..][..3].try_into().unwrap()
    }

    fn close(a: [u8; 3], b: [u8; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 25)
    }

    fn assert_picture(image: &Image) {
        assert_eq!((image.size, image.rgba.len()), (SIZE, SIZE * SIZE * 4));
        for x in [5, 180] {
            assert!(close(pixel(image, x, 100), [200, 40, 40]), "{:?}", pixel(image, x, 100));
        }
        for x in [204, 378] {
            assert!(close(pixel(image, x, 100), [40, 60, 200]), "{:?}", pixel(image, x, 100));
        }
    }

    #[test]
    fn recorded_reads_back() {
        let note = note(6);
        assert_eq!((note.duration, note.mime, note.name), (6, "video/webm", "circle.webm"));
        let movie = Movie::decode(&note.bytes).unwrap();
        assert!((movie.seconds() - 6.0).abs() < 0.05, "{}", movie.seconds());
        assert!((movie.audio.as_ref().unwrap().seconds() - 6.0).abs() < 0.001);
        assert!(movie.video.len() > 100, "{}", movie.video.len());
        assert!(movie.video.windows(2).all(|w| w[0].time < w[1].time));

        let mut player = Player::new(movie);
        let first = player.frame().unwrap();
        assert_picture(&first);
        let later = player.frame_at(5.0).unwrap();
        assert_picture(&later);
        assert!(later.version > first.version);
        // та же позиция — тот же кадр
        assert_eq!(player.frame_at(5.0).unwrap().version, later.version);
        // назад: распаковка начинается заново
        let again = player.frame_at(0.0).unwrap();
        assert_eq!(again.rgba, first.rgba);
        assert!(player.take_error().is_none());
    }

    /// Ход времени без динамиков: звук из кружка убран.
    #[test]
    fn play_pause_and_end() {
        let mut movie = Movie::decode(&note(1).bytes).unwrap();
        movie.audio = None;
        let mut player = Player::new(movie);
        assert!(!player.playing() && player.position() == 0.0);
        player.play();
        thread::sleep(Duration::from_millis(200));
        player.pause();
        let stopped = player.position();
        assert!(stopped >= 0.19 && stopped < 0.9, "{stopped}");
        thread::sleep(Duration::from_millis(50));
        assert_eq!(player.position(), stopped);
        player.play();
        assert!(player.playing());
        thread::sleep(Duration::from_millis(1100));
        assert!(!player.playing());
        assert_eq!(player.position(), 0.0);
    }

    #[test]
    fn limits_and_bad_input() {
        let note = note(2);
        assert!(Movie::decode(b"").is_err());
        assert!(Movie::decode(b"\0\0\0\x18ftypmp42").is_err());
        // голосовое — не кружок
        let voice = voice_note::encode(&[0.1; 4800]).unwrap();
        assert!(Movie::decode(&voice.bytes).err().unwrap().contains("VP8"));
        for cut in (0..note.bytes.len()).step_by(997).chain(0..600) {
            if let Ok(movie) = Movie::decode(&note.bytes[..cut.min(note.bytes.len())]) {
                Player::new(movie).frame_at(10.0);
            }
        }
        for i in 0..700 {
            let mut bad = note.bytes.clone();
            bad[i] ^= 0x5A;
            if let Ok(movie) = Movie::decode(&bad) {
                Player::new(movie).frame_at(10.0);
            }
        }
        // камера не дала кадров
        let mut encoding = Encoding::new().unwrap();
        encoding.push(&[0.0; 960]).unwrap();
        assert!(mux(&[], &Sound::finish(encoding).unwrap()).is_err());
    }

    fn run(program: &str, args: &[&str]) -> Option<std::process::Output> {
        std::process::Command::new(program).args(["-v", "error"]).args(args).output().ok()
    }

    /// Наш кружок открывается ffmpeg, а его WebM (VP8 + Opus) читается нами. Без ffmpeg пропускается.
    #[test]
    fn ffmpeg_interop() {
        if run("ffmpeg", &["-version"]).is_none() {
            println!("ffmpeg не найден, пропуск");
            return;
        }
        let dir = std::env::temp_dir().join(format!("lg-circle-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
        std::fs::write(path("ours.webm"), note(3).bytes).unwrap();

        let out = run("ffmpeg", &["-i", &path("ours.webm"), "-map", "0:v", "-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", "yuv420p", "-"]).unwrap();
        assert!(out.status.success() && out.stderr.is_empty(), "{}", String::from_utf8_lossy(&out.stderr));
        let frames = out.stdout.len() / (SIZE * SIZE * 3 / 2);
        assert_eq!(frames, Movie::decode(&std::fs::read(path("ours.webm")).unwrap()).unwrap().video.len());
        let out = run("ffmpeg", &["-i", &path("ours.webm"), "-map", "0:a", "-f", "s16le", "-"]).unwrap();
        assert!(out.status.success() && (out.stdout.len() / 2).abs_diff(3 * 48_000) <= FRAME, "{}", out.stdout.len());

        let made = run(
            "ffmpeg",
            &["-y", "-f", "lavfi", "-i", "color=c=0xC82828:s=640x480:r=30:d=2", "-f", "lavfi", "-i", "sine=d=2:sample_rate=48000", "-c:v", "libvpx", "-c:a", "libopus", "-pix_fmt", "yuv420p", &path("theirs.webm")],
        )
        .unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        let movie = Movie::decode(&std::fs::read(path("theirs.webm")).unwrap()).unwrap();
        assert!((movie.seconds() - 2.0).abs() < 0.1, "{}", movie.seconds());
        assert_eq!(movie.video.len(), 60);
        let image = Player::new(movie).frame_at(1.0).unwrap();
        assert_eq!(image.size, 480);
        assert!(close(pixel(&image, 240, 240), [200, 40, 40]), "{:?}", pixel(&image, 240, 240));

        // так помечает цвет Chrome: BT.709, полный диапазон
        let made = run(
            "ffmpeg",
            &["-y", "-f", "lavfi", "-i", "color=c=0xC82828:s=384x384:d=1,format=rgb24", "-vf", "scale=out_color_matrix=bt709:out_range=pc,format=yuv420p", "-c:v", "libvpx", "-colorspace", "bt709", "-color_range", "pc", &path("bt709.webm")],
        )
        .unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        let movie = Movie::decode(&std::fs::read(path("bt709.webm")).unwrap()).unwrap();
        assert!(movie.full_range && !movie.bt601 && movie.audio.is_none());
        let image = Player::new(movie).frame_at(0.5).unwrap();
        assert!(close(pixel(&image, 200, 200), [200, 40, 40]), "{:?}", pixel(&image, 200, 200));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

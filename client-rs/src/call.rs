//! Звонки, камера и показ экрана. Микрофон и динамики — cpal, звук — Opus, камера — nokhwa, экран — xcap/X11, видео — VP8.
//! Кадры идут через сервер по тому же формату, что и в веб-версии (docs/contract.md), поэтому
//! собеседник может сидеть в приложении, в браузере или на телефоне.
use crate::net::Cmd;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use tokio::sync::mpsc::UnboundedSender;

pub const MIC: u8 = 1;
pub const SCREEN: u8 = 2;
pub const SCREEN_AUDIO: u8 = 3;
pub const CAMERA: u8 = 4;

const KEY: u8 = 1;
const STEREO: u8 = 2;
const FULL_RANGE: u8 = 4;
const BT601: u8 = 8;
const HEAD: usize = 14;
const RATE: u32 = 48_000;
const FRAME: usize = 960; // 20 мс
const QUEUE_MAX: usize = (RATE as usize / 2) * 2; // полсекунды стерео
const PREBUFFER: usize = FRAME * 2 * 3; // 60 мс
const MAX_BACKLOG: usize = 1024 * 1024;
const SCREEN_FPS: u32 = 15;
const SCREEN_KEY_EVERY: Duration = Duration::from_secs(2);
const SPEAKING_LEVEL: f32 = 0.012;

/// Последняя картинка чужого экрана или камеры.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    pub version: u64,
}

struct Voice {
    decoder: Option<(opus::Decoder, usize)>,
    queue: VecDeque<f32>,
    ready: bool,
}

pub struct Shared {
    me: u32,
    running: AtomicBool,
    muted: AtomicBool,
    deafened: AtomicBool,
    want_key: AtomicBool,
    backlog: Arc<AtomicUsize>,
    started: Instant,
    speaking: Mutex<HashMap<u32, Instant>>,
    /// Громкость участников: 1.0 — как пришло, 0 — не слышно.
    volumes: Mutex<HashMap<u32, f32>>,
    denoise: AtomicBool,
    voices: Mutex<HashMap<(u32, u8), Voice>>,
    videos: Mutex<HashMap<(u32, u8), Arc<Mutex<Picture>>>>,
    error: Mutex<Option<String>>,
    screen_seq: AtomicU32,
    audio_seq: AtomicU32,
    camera_seq: AtomicU32,
    sound_seq: AtomicU32,
    want_camera_key: AtomicBool,
}

/// Что можно показать: весь экран или окно.
#[derive(Clone)]
pub struct Source {
    pub label: String,
    kind: SourceKind,
}

#[derive(Clone)]
enum SourceKind {
    #[cfg(windows)]
    Monitor(u32),
    #[cfg(windows)]
    Window(u32),
    /// Часть общего экрана X11: x, y, ширина, высота.
    #[cfg(all(unix, not(target_os = "android")))]
    Region(i16, i16, u16, u16),
    #[cfg(all(unix, not(target_os = "android")))]
    Window(u32),
}

pub struct Call {
    pub channel_id: i64,
    shared: Arc<Shared>,
    tx: UnboundedSender<Cmd>,
    screen_stop: Mutex<Option<Arc<AtomicBool>>>,
    camera_stop: Mutex<Option<Arc<AtomicBool>>>,
}

impl Call {
    pub fn start(channel_id: i64, me: i64, tx: UnboundedSender<Cmd>) -> Call {
        let shared = Arc::new(Shared {
            me: me as u32,
            running: AtomicBool::new(true),
            muted: AtomicBool::new(false),
            deafened: AtomicBool::new(false),
            want_key: AtomicBool::new(true),
            backlog: Arc::new(AtomicUsize::new(0)),
            started: Instant::now(),
            speaking: Mutex::new(HashMap::new()),
            volumes: Mutex::new(HashMap::new()),
            denoise: AtomicBool::new(true),
            voices: Mutex::new(HashMap::new()),
            videos: Mutex::new(HashMap::new()),
            error: Mutex::new(None),
            screen_seq: AtomicU32::new(0),
            audio_seq: AtomicU32::new(0),
            camera_seq: AtomicU32::new(0),
            sound_seq: AtomicU32::new(0),
            want_camera_key: AtomicBool::new(true),
        });
        let (route_tx, route_rx) = mpsc::channel::<Vec<u8>>();
        let _ = tx.send(Cmd::Voice { channel_id: Some(channel_id), route: Some(route_tx) });
        let (pcm_tx, pcm_rx) = mpsc::sync_channel::<Vec<f32>>(50);
        {
            let shared = shared.clone();
            thread::spawn(move || audio_thread(shared, pcm_tx));
        }
        {
            let (shared, tx) = (shared.clone(), tx.clone());
            thread::spawn(move || encoder_thread(shared, pcm_rx, tx));
        }
        {
            let shared = shared.clone();
            thread::spawn(move || receiver_thread(shared, route_rx));
        }
        Call { channel_id, shared, tx, screen_stop: Mutex::new(None), camera_stop: Mutex::new(None) }
    }

    /// После переподключения сервер забыл, что мы в комнате, а новое соединение не знает, куда слать чужие кадры.
    pub fn reattach(&self) {
        let (route_tx, route_rx) = mpsc::channel::<Vec<u8>>();
        let _ = self.tx.send(Cmd::Voice { channel_id: Some(self.channel_id), route: Some(route_tx) });
        let shared = self.shared.clone();
        thread::spawn(move || receiver_thread(shared, route_rx));
        self.shared.want_key.store(true, Ordering::Relaxed);
    }

    pub fn set_volume(&self, user_id: i64, volume: f32) {
        self.shared.volumes.lock().unwrap().insert(user_id as u32, volume.clamp(0.0, 2.0));
    }

    pub fn volume(&self, user_id: i64) -> f32 {
        self.shared.volumes.lock().unwrap().get(&(user_id as u32)).copied().unwrap_or(1.0)
    }

    pub fn set_denoise(&self, on: bool) {
        self.shared.denoise.store(on, Ordering::Relaxed);
    }

    pub fn muted(&self) -> bool {
        self.shared.muted.load(Ordering::Relaxed)
    }

    pub fn deafened(&self) -> bool {
        self.shared.deafened.load(Ordering::Relaxed)
    }

    pub fn set_muted(&self, on: bool) {
        self.shared.muted.store(on, Ordering::Relaxed);
    }

    pub fn set_deafened(&self, on: bool) {
        self.shared.deafened.store(on, Ordering::Relaxed);
    }

    pub fn sharing(&self) -> bool {
        self.screen_stop.lock().unwrap().as_ref().map_or(false, |s| !s.load(Ordering::Relaxed))
    }

    /// Кто-то вошёл: следующий кадр экрана будет ключевым, чтобы вошедший сразу увидел картинку.
    pub fn request_key(&self) {
        self.shared.want_key.store(true, Ordering::Relaxed);
        self.shared.want_camera_key.store(true, Ordering::Relaxed);
    }

    pub fn camera(&self) -> bool {
        self.camera_stop.lock().unwrap().as_ref().map_or(false, |s| !s.load(Ordering::Relaxed))
    }

    pub fn start_camera(&self) {
        self.stop_camera();
        let stop = Arc::new(AtomicBool::new(false));
        *self.camera_stop.lock().unwrap() = Some(stop.clone());
        let (shared, tx) = (self.shared.clone(), self.tx.clone());
        thread::spawn(move || camera_thread(shared, tx, stop));
    }

    pub fn stop_camera(&self) {
        if let Some(stop) = self.camera_stop.lock().unwrap().take() {
            stop.store(true, Ordering::Relaxed);
        }
        self.shared.videos.lock().unwrap().remove(&(self.shared.me, CAMERA));
    }

    pub fn speaking(&self, user_id: i64) -> bool {
        self.shared.speaking.lock().unwrap().get(&(user_id as u32)).map_or(false, |at| at.elapsed() < Duration::from_millis(350))
    }

    /// Ошибка устройства (нет микрофона и т. п.), которую стоит показать один раз.
    pub fn take_error(&self) -> Option<String> {
        self.shared.error.lock().unwrap().take()
    }

    pub fn videos(&self) -> Vec<(u32, u8, Arc<Mutex<Picture>>)> {
        let mut list: Vec<_> = self.shared.videos.lock().unwrap().iter().map(|((u, k), p)| (*u, *k, p.clone())).collect();
        list.sort_by_key(|(u, k, _)| (*u, *k));
        list
    }

    /// Человек вышел: его картинка больше не нужна.
    pub fn forget(&self, user_ids: &[i64]) {
        self.shared.videos.lock().unwrap().retain(|(u, _), _| user_ids.contains(&(*u as i64)));
        self.shared.voices.lock().unwrap().retain(|(u, _), _| user_ids.contains(&(*u as i64)));
    }

    /// sound — передавать и звук компьютера (без голосов самого звонка); умеет только Windows.
    pub fn start_screen(&self, source: Source, sound: bool) {
        self.stop_screen();
        let stop = Arc::new(AtomicBool::new(false));
        *self.screen_stop.lock().unwrap() = Some(stop.clone());
        let (shared, tx) = (self.shared.clone(), self.tx.clone());
        if sound {
            let (shared, tx, stop) = (shared.clone(), tx.clone(), stop.clone());
            thread::spawn(move || system_audio_thread(shared, tx, stop));
        }
        thread::spawn(move || screen_thread(shared, tx, source, stop));
    }

    pub fn stop_screen(&self) {
        if let Some(stop) = self.screen_stop.lock().unwrap().take() {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        self.stop_screen();
        self.stop_camera();
        self.shared.running.store(false, Ordering::Relaxed);
        let _ = self.tx.send(Cmd::Voice { channel_id: None, route: None });
    }
}

/// Список того, что можно показать (вызывается при нажатии на кнопку, не каждый кадр).
#[cfg(windows)]
pub fn sources() -> Vec<Source> {
    let mut list = vec![];
    if let Ok(monitors) = xcap::Monitor::all() {
        for (i, m) in monitors.iter().enumerate() {
            let (w, h) = (m.width().unwrap_or(0), m.height().unwrap_or(0));
            if let Ok(id) = m.id() {
                list.push(Source { label: format!("Экран {} ({w}×{h})", i + 1), kind: SourceKind::Monitor(id) });
            }
        }
    }
    if let Ok(windows) = xcap::Window::all() {
        for w in windows {
            let title = w.title().unwrap_or_default();
            if title.trim().is_empty() || w.is_minimized().unwrap_or(true) || w.width().unwrap_or(0) < 120 || w.height().unwrap_or(0) < 80 {
                continue;
            }
            if let Ok(id) = w.id() {
                let app = w.app_name().unwrap_or_default();
                let label = if app.is_empty() || title.contains(&app) { title } else { format!("{app}: {title}") };
                list.push(Source { label: short(label), kind: SourceKind::Window(id) });
            }
        }
    }
    list
}

/// Что сказать человеку, если показывать нечего.
#[cfg(windows)]
pub const NO_SOURCES: &str = "Нечего показывать";
#[cfg(all(unix, not(target_os = "android")))]
pub const NO_SOURCES: &str = "Показ экрана работает в сеансе X11. В Wayland выберите при входе «Xorg» или «X11».";

#[cfg(all(unix, not(target_os = "android")))]
pub fn sources() -> Vec<Source> {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::randr::ConnectionExt as _;
    let Ok((conn, screen)) = x11rb::connect(None) else { return vec![] };
    let root = conn.setup().roots[screen].root;
    let mut list = vec![];
    if let Some(monitors) = conn.randr_get_monitors(root, true).ok().and_then(|c| c.reply().ok()) {
        for (i, m) in monitors.monitors.iter().enumerate() {
            list.push(Source { label: format!("Экран {} ({}×{})", i + 1, m.width, m.height), kind: SourceKind::Region(m.x, m.y, m.width, m.height) });
        }
    }
    if list.is_empty() {
        let s = &conn.setup().roots[screen];
        list.push(Source { label: format!("Экран ({}×{})", s.width_in_pixels, s.height_in_pixels), kind: SourceKind::Region(0, 0, s.width_in_pixels, s.height_in_pixels) });
    }
    list.extend(x11_windows(&conn, root));
    list
}

/// Открытые окна: список ведёт оконный менеджер (_NET_CLIENT_LIST). Без расширения Composite окна не снять.
#[cfg(all(unix, not(target_os = "android")))]
fn x11_windows(conn: &x11rb::rust_connection::RustConnection, root: u32) -> Vec<Source> {
    use x11rb::protocol::composite::ConnectionExt as _;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, MapState};
    let atom = |name: &str| conn.intern_atom(false, name.as_bytes()).ok().and_then(|c| c.reply().ok()).map(|r| r.atom);
    if conn.composite_query_version(0, 4).ok().and_then(|c| c.reply().ok()).is_none() {
        return vec![];
    }
    let (Some(clients), Some(net_name), Some(utf8)) = (atom("_NET_CLIENT_LIST"), atom("_NET_WM_NAME"), atom("UTF8_STRING")) else { return vec![] };
    let property = |window: u32, name: u32, kind: u32| conn.get_property(false, window, name, kind, 0, 1024).ok().and_then(|c| c.reply().ok());
    let Some(ids) = property(root, clients, AtomEnum::WINDOW.into()) else { return vec![] };
    let mut list = vec![];
    for id in ids.value32().into_iter().flatten() {
        let visible = conn.get_window_attributes(id).ok().and_then(|c| c.reply().ok()).map_or(false, |a| a.map_state == MapState::VIEWABLE);
        let big = conn.get_geometry(id).ok().and_then(|c| c.reply().ok()).map_or(false, |g| g.width >= 120 && g.height >= 80);
        if !visible || !big {
            continue;
        }
        let name = property(id, net_name, utf8)
            .filter(|p| !p.value.is_empty())
            .or_else(|| property(id, AtomEnum::WM_NAME.into(), AtomEnum::STRING.into()))
            .map(|p| String::from_utf8_lossy(&p.value).to_string())
            .unwrap_or_default();
        if !name.trim().is_empty() {
            list.push(Source { label: short(name), kind: SourceKind::Window(id) });
        }
    }
    list
}

fn short(label: String) -> String {
    if label.chars().count() > 46 {
        label.chars().take(45).collect::<String>() + "…"
    } else {
        label
    }
}

// ---------- кадры ----------

fn pack(shared: &Shared, kind: u8, flags: u8, seq: u32, data: &[u8]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(HEAD + data.len());
    packet.push(kind);
    packet.push(flags);
    packet.extend_from_slice(&seq.to_be_bytes());
    let micros = shared.started.elapsed().as_micros() as f64;
    packet.extend_from_slice(&micros.to_be_bytes());
    packet.extend_from_slice(data);
    packet
}

fn send(shared: &Shared, tx: &UnboundedSender<Cmd>, packet: Vec<u8>) {
    shared.backlog.fetch_add(packet.len(), Ordering::Relaxed);
    let _ = tx.send(Cmd::Media { packet, backlog: shared.backlog.clone() });
}

fn level(pcm: &[f32]) -> f32 {
    if pcm.is_empty() {
        return 0.0;
    }
    (pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len() as f32).sqrt()
}

// ---------- перевод частоты ----------

pub(crate) struct Resampler {
    channels: usize,
    step: f64,
    pos: f64,
    last: Vec<f32>,
}

impl Resampler {
    pub(crate) fn new(channels: usize, from: u32, to: u32) -> Self {
        Self { channels, step: from as f64 / to as f64, pos: 0.0, last: vec![0.0; channels] }
    }

    pub(crate) fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let ch = self.channels;
        let n = input.len() / ch;
        if n == 0 {
            return;
        }
        while self.pos < (n as f64 - 1.0) {
            let i = self.pos.floor() as isize;
            let f = (self.pos - i as f64) as f32;
            for c in 0..ch {
                let a = if i < 0 { self.last[c] } else { input[i as usize * ch + c] };
                let b = input[(i + 1) as usize * ch + c];
                out.push(a + (b - a) * f);
            }
            self.pos += self.step;
        }
        self.pos -= n as f64;
        self.last.copy_from_slice(&input[(n - 1) * ch..n * ch]);
    }
}

// ---------- устройства ----------

fn fail(shared: &Shared, text: impl Into<String>) {
    let mut slot = shared.error.lock().unwrap();
    if slot.is_none() {
        *slot = Some(text.into());
    }
}

pub(crate) fn build_input<T>(device: &cpal::Device, config: &cpal::StreamConfig, mut on_pcm: impl FnMut(&[f32]) + Send + 'static) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let mut buffer: Vec<f32> = vec![];
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            buffer.clear();
            buffer.extend(data.iter().map(|s| s.to_sample::<f32>()));
            on_pcm(&buffer);
        },
        |error| eprintln!("микрофон: {error}"),
        None,
    )
}

pub(crate) fn build_output<T>(device: &cpal::Device, config: &cpal::StreamConfig, mut fill: impl FnMut(&mut [f32], usize) + Send + 'static) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    let mut buffer: Vec<f32> = vec![];
    device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            buffer.clear();
            buffer.resize(data.len(), 0.0);
            fill(&mut buffer, channels);
            for (out, sample) in data.iter_mut().zip(&buffer) {
                *out = T::from_sample(*sample);
            }
        },
        |error| eprintln!("динамики: {error}"),
        None,
    )
}

macro_rules! by_format {
    ($format:expr, $builder:ident, $($arg:expr),*) => {
        match $format {
            cpal::SampleFormat::F32 => $builder::<f32>($($arg),*),
            cpal::SampleFormat::I16 => $builder::<i16>($($arg),*),
            cpal::SampleFormat::U16 => $builder::<u16>($($arg),*),
            cpal::SampleFormat::I32 => $builder::<i32>($($arg),*),
            _ => Err(cpal::BuildStreamError::StreamConfigNotSupported),
        }
    };
}
pub(crate) use by_format;

/// Держит открытыми микрофон и динамики, пока идёт звонок (потоки cpal нельзя передавать между потоками).
fn audio_thread(shared: Arc<Shared>, pcm_tx: mpsc::SyncSender<Vec<f32>>) {
    let host = cpal::default_host();
    let mut keep: Vec<cpal::Stream> = vec![];

    match host.default_input_device().and_then(|d| d.default_input_config().ok().map(|c| (d, c))) {
        Some((device, supported)) => {
            let format = supported.sample_format();
            let config: cpal::StreamConfig = supported.into();
            let channels = config.channels as usize;
            let mut resampler = (config.sample_rate.0 != RATE).then(|| Resampler::new(1, config.sample_rate.0, RATE));
            let mut pending: Vec<f32> = Vec::with_capacity(FRAME * 2);
            let mut mono: Vec<f32> = vec![];
            let mut converted: Vec<f32> = vec![];
            let on_pcm = move |data: &[f32]| {
                mono.clear();
                for frame in data.chunks(channels.max(1)) {
                    mono.push(frame.iter().sum::<f32>() / frame.len() as f32);
                }
                match resampler.as_mut() {
                    Some(r) => {
                        converted.clear();
                        r.push(&mono, &mut converted);
                        pending.extend_from_slice(&converted);
                    }
                    None => pending.extend_from_slice(&mono),
                }
                while pending.len() >= FRAME {
                    let frame: Vec<f32> = pending.drain(..FRAME).collect();
                    let _ = pcm_tx.try_send(frame);
                }
            };
            match by_format!(format, build_input, &device, &config, on_pcm) {
                Ok(stream) => match stream.play() {
                    Ok(()) => keep.push(stream),
                    Err(e) => fail(&shared, format!("Микрофон не включился: {e}")),
                },
                Err(e) => fail(&shared, format!("Микрофон не открылся: {e}. Проверьте, что программе разрешён доступ к микрофону.")),
            }
        }
        None => fail(&shared, "Микрофон не найден: вас не будет слышно, но вы будете слышать остальных"),
    }

    match host.default_output_device().and_then(|d| d.default_output_config().ok().map(|c| (d, c))) {
        Some((device, supported)) => {
            let format = supported.sample_format();
            let config: cpal::StreamConfig = supported.into();
            let mut resampler = (config.sample_rate.0 != RATE).then(|| Resampler::new(2, RATE, config.sample_rate.0));
            let mut queue: VecDeque<f32> = VecDeque::new();
            let state = shared.clone();
            let fill = move |out: &mut [f32], channels: usize| {
                let frames = out.len() / channels.max(1);
                while queue.len() < frames * 2 {
                    let mut mixed = vec![0.0f32; FRAME];
                    if !state.deafened.load(Ordering::Relaxed) {
                        let mut voices = state.voices.lock().unwrap();
                        let volumes = state.volumes.lock().unwrap();
                        for (key, voice) in voices.iter_mut() {
                            let volume = volumes.get(&key.0).copied().unwrap_or(1.0);
                            if !voice.ready && voice.queue.len() >= PREBUFFER {
                                voice.ready = true;
                            }
                            if !voice.ready {
                                continue;
                            }
                            for slot in mixed.iter_mut() {
                                match voice.queue.pop_front() {
                                    Some(s) => *slot += s * volume,
                                    None => {
                                        voice.ready = false;
                                        break;
                                    }
                                }
                            }
                        }
                    } else {
                        state.voices.lock().unwrap().values_mut().for_each(|v| v.queue.clear());
                    }
                    for s in mixed.iter_mut() {
                        *s = s.clamp(-1.0, 1.0);
                    }
                    match resampler.as_mut() {
                        Some(r) => {
                            let mut converted = Vec::with_capacity(FRAME * 2);
                            r.push(&mixed, &mut converted);
                            queue.extend(converted);
                        }
                        None => queue.extend(mixed),
                    }
                }
                for frame in out.chunks_mut(channels.max(1)) {
                    let l = queue.pop_front().unwrap_or(0.0);
                    let r = queue.pop_front().unwrap_or(0.0);
                    if frame.len() == 1 {
                        frame[0] = (l + r) / 2.0;
                    } else {
                        frame[0] = l;
                        frame[1] = r;
                    }
                }
            };
            match by_format!(format, build_output, &device, &config, fill) {
                Ok(stream) => match stream.play() {
                    Ok(()) => keep.push(stream),
                    Err(e) => fail(&shared, format!("Динамики не включились: {e}")),
                },
                Err(e) => fail(&shared, format!("Динамики не открылись: {e}")),
            }
        }
        None => fail(&shared, "Динамики не найдены: вы никого не услышите"),
    }

    while shared.running.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(150));
    }
    drop(keep);
}

// ---------- отправка звука ----------

/// Убирает шум (вентилятор, клавиатуру, улицу). Сеть обучена на кусках по 480 отсчётов в диапазоне 16-битного звука.
fn denoise(state: &mut nnnoiseless::DenoiseState, pcm: &mut [f32]) {
    let size = nnnoiseless::DenoiseState::FRAME_SIZE;
    let mut input = [0.0f32; nnnoiseless::DenoiseState::FRAME_SIZE];
    let mut output = [0.0f32; nnnoiseless::DenoiseState::FRAME_SIZE];
    for chunk in pcm.chunks_exact_mut(size) {
        for (to, from) in input.iter_mut().zip(chunk.iter()) {
            *to = from * 32767.0;
        }
        state.process_frame(&mut output, &input);
        for (to, from) in chunk.iter_mut().zip(output.iter()) {
            *to = from / 32767.0;
        }
    }
}

fn encoder_thread(shared: Arc<Shared>, pcm_rx: mpsc::Receiver<Vec<f32>>, tx: UnboundedSender<Cmd>) {
    let Ok(mut encoder) = opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip) else { return };
    let _ = encoder.set_bitrate(opus::Bitrate::Bits(40_000));
    let mut out = vec![0u8; 1500];
    let mut suppressor = nnnoiseless::DenoiseState::new();
    while shared.running.load(Ordering::Relaxed) {
        let Ok(mut pcm) = pcm_rx.recv_timeout(Duration::from_millis(200)) else { continue };
        if shared.muted.load(Ordering::Relaxed) || shared.deafened.load(Ordering::Relaxed) {
            continue;
        }
        if shared.denoise.load(Ordering::Relaxed) {
            denoise(&mut suppressor, &mut pcm);
        }
        if level(&pcm) > SPEAKING_LEVEL {
            shared.speaking.lock().unwrap().insert(shared.me, Instant::now());
        }
        if shared.backlog.load(Ordering::Relaxed) > 2 * MAX_BACKLOG {
            continue;
        }
        if let Ok(n) = encoder.encode_float(&pcm, &mut out) {
            let seq = shared.audio_seq.fetch_add(1, Ordering::Relaxed);
            let packet = pack(&shared, MIC, KEY, seq, &out[..n]);
            send(&shared, &tx, packet);
        }
    }
}

// ---------- приём ----------

struct Incoming {
    decoder: Option<vp8_decoder::Decoder>,
    last: u32,
    broken: bool,
    picture: Arc<Mutex<Picture>>,
}

fn receiver_thread(shared: Arc<Shared>, rx: mpsc::Receiver<Vec<u8>>) {
    let mut videos: HashMap<(u32, u8), Incoming> = HashMap::new();
    let mut pcm = vec![0.0f32; 5760 * 2];
    while shared.running.load(Ordering::Relaxed) {
        let packet = match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(p) => p,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => return, // маршрут заменён новым или звонок закончен
        };
        if packet.len() <= 4 + HEAD {
            continue;
        }
        let user = u32::from_be_bytes(packet[..4].try_into().unwrap());
        let (kind, flags) = (packet[4], packet[5]);
        let seq = u32::from_be_bytes(packet[6..10].try_into().unwrap());
        let data = &packet[4 + HEAD..];
        if user == shared.me {
            continue;
        }
        match kind {
            MIC | SCREEN_AUDIO => {
                if shared.deafened.load(Ordering::Relaxed) {
                    continue;
                }
                let channels = if flags & STEREO != 0 { 2 } else { 1 };
                let mut voices = shared.voices.lock().unwrap();
                let voice = voices.entry((user, kind)).or_insert_with(|| Voice { decoder: None, queue: VecDeque::new(), ready: false });
                if voice.decoder.as_ref().map_or(true, |(_, c)| *c != channels) {
                    let layout = if channels == 2 { opus::Channels::Stereo } else { opus::Channels::Mono };
                    voice.decoder = opus::Decoder::new(RATE, layout).ok().map(|d| (d, channels));
                }
                let Some((decoder, _)) = voice.decoder.as_mut() else { continue };
                let Ok(n) = decoder.decode_float(data, &mut pcm, false) else { continue };
                let samples = &pcm[..n * channels];
                if level(samples) > SPEAKING_LEVEL {
                    shared.speaking.lock().unwrap().insert(user, Instant::now());
                }
                if channels == 2 {
                    voice.queue.extend(samples.iter().copied());
                } else {
                    for s in samples {
                        voice.queue.push_back(*s);
                        voice.queue.push_back(*s);
                    }
                }
                while voice.queue.len() > QUEUE_MAX {
                    voice.queue.pop_front();
                }
            }
            SCREEN | CAMERA => {
                let key = flags & KEY != 0;
                let entry = videos.entry((user, kind)).or_insert_with(|| {
                    let picture = Arc::new(Mutex::new(Picture { width: 0, height: 0, rgba: vec![], version: 0 }));
                    shared.videos.lock().unwrap().insert((user, kind), picture.clone());
                    Incoming { decoder: None, last: 0, broken: false, picture }
                });
                // сервер мог выбросить кадры: без них картинка рассыплется, ждём ключевой
                if !key && (entry.decoder.is_none() || entry.broken || seq != entry.last.wrapping_add(1)) {
                    entry.broken = true;
                    continue;
                }
                if key && entry.decoder.is_none() {
                    entry.decoder = Some(vp8_decoder::Decoder::new());
                }
                let Some(decoder) = entry.decoder.as_mut() else { continue };
                entry.broken = false;
                entry.last = seq;
                match decoder.decode(data) {
                    Ok(Some(picture)) => {
                        let (w, h) = (picture.width as usize, picture.height as usize);
                        let i420 = picture.to_i420();
                        let mut slot = entry.picture.lock().unwrap();
                        i420_to_rgba(&i420, w, h, flags & FULL_RANGE != 0, flags & BT601 != 0, &mut slot.rgba);
                        slot.width = w;
                        slot.height = h;
                        slot.version += 1;
                    }
                    Ok(None) => {}
                    Err(_) => {
                        entry.broken = true;
                        entry.decoder = None;
                    }
                }
            }
            _ => {}
        }
    }
}

/// I420 -> RGBA. Диапазон цвета и матрица приходят во флагах кадра: VP8 их не хранит.
pub fn i420_to_rgba(i420: &[u8], w: usize, h: usize, full: bool, bt601: bool, out: &mut Vec<u8>) {
    let (cw, ch) = ((w + 1) / 2, (h + 1) / 2);
    if i420.len() < w * h + 2 * cw * ch {
        return;
    }
    // (масштаб яркости, сдвиг, R из V, G из U, G из V, B из U), всё умножено на 256
    let (ky, off, rv, gu, gv, bu): (i32, i32, i32, i32, i32, i32) = match (full, bt601) {
        (false, true) => (298, 16, 409, 100, 208, 516),
        (false, false) => (298, 16, 459, 55, 136, 541),
        (true, true) => (256, 0, 359, 88, 183, 454),
        (true, false) => (256, 0, 403, 48, 120, 475),
    };
    out.clear();
    out.resize(w * h * 4, 255);
    let (yp, rest) = i420.split_at(w * h);
    let (up, vp) = rest.split_at(cw * ch);
    for y in 0..h {
        for x in 0..w {
            let c = ky * (yp[y * w + x] as i32 - off);
            let u = up[(y / 2) * cw + x / 2] as i32 - 128;
            let v = vp[(y / 2) * cw + x / 2] as i32 - 128;
            let o = (y * w + x) * 4;
            out[o] = ((c + rv * v + 128) >> 8).clamp(0, 255) as u8;
            out[o + 1] = ((c - gu * u - gv * v + 128) >> 8).clamp(0, 255) as u8;
            out[o + 2] = ((c + bu * u + 128) >> 8).clamp(0, 255) as u8;
        }
    }
}

// ---------- показ экрана ----------

#[cfg(target_os = "android")]
pub const NO_SOURCES: &str = "Показ экрана с телефона пока не поддерживается";

#[cfg(target_os = "android")]
pub fn sources() -> Vec<Source> {
    vec![]
}

#[cfg(target_os = "android")]
struct Grab;

#[cfg(target_os = "android")]
impl Grab {
    fn find(_source: &Source) -> Option<Grab> {
        None
    }

    fn image(&mut self) -> Option<(usize, usize, Vec<u8>)> {
        None
    }
}

#[cfg(windows)]
enum Grab {
    Monitor(xcap::Monitor),
    Window(xcap::Window),
}

#[cfg(windows)]
impl Grab {
    fn find(source: &Source) -> Option<Grab> {
        match source.kind {
            SourceKind::Monitor(id) => xcap::Monitor::all().ok()?.into_iter().find(|m| m.id().ok() == Some(id)).map(Grab::Monitor),
            SourceKind::Window(id) => xcap::Window::all().ok()?.into_iter().find(|w| w.id().ok() == Some(id)).map(Grab::Window),
        }
    }

    fn image(&mut self) -> Option<(usize, usize, Vec<u8>)> {
        let image = match self {
            Grab::Monitor(m) => m.capture_image().ok()?,
            Grab::Window(w) => w.capture_image().ok()?,
        };
        Some((image.width() as usize, image.height() as usize, image.into_raw()))
    }
}

#[cfg(all(unix, not(target_os = "android")))]
struct Grab {
    conn: x11rb::rust_connection::RustConnection,
    root: u32,
    kind: SourceKind,
}

#[cfg(all(unix, not(target_os = "android")))]
impl Grab {
    fn find(source: &Source) -> Option<Grab> {
        use x11rb::connection::Connection as _;
        use x11rb::protocol::composite::{ConnectionExt as _, Redirect};
        let (conn, screen) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots[screen].root;
        if let SourceKind::Window(id) = source.kind {
            // содержимое окна хранится отдельно: перекрывающие его окна в кадр не попадут
            conn.composite_query_version(0, 4).ok()?.reply().ok()?;
            conn.composite_redirect_window(id, Redirect::AUTOMATIC).ok()?.check().ok()?;
        }
        Some(Grab { conn, root, kind: source.kind.clone() })
    }

    fn image(&mut self) -> Option<(usize, usize, Vec<u8>)> {
        use x11rb::connection::Connection as _;
        use x11rb::protocol::composite::ConnectionExt as _;
        use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat};
        let (drawable, x, y, w, h, pixmap) = match self.kind {
            SourceKind::Region(x, y, w, h) => (self.root, x, y, w, h, None),
            SourceKind::Window(id) => {
                let size = self.conn.get_geometry(id).ok()?.reply().ok()?;
                let pixmap = self.conn.generate_id().ok()?;
                self.conn.composite_name_window_pixmap(id, pixmap).ok()?.check().ok()?;
                (pixmap, 0, 0, size.width, size.height, Some(pixmap))
            }
        };
        let reply = self.conn.get_image(ImageFormat::Z_PIXMAP, drawable, x, y, w, h, !0).ok().and_then(|c| c.reply().ok());
        if let Some(pixmap) = pixmap {
            let _ = self.conn.free_pixmap(pixmap);
        }
        // X11 отдаёт пикселы как B, G, R, неиспользуемый байт
        let mut rgba = reply?.data;
        if rgba.len() < w as usize * h as usize * 4 {
            return None;
        }
        rgba.truncate(w as usize * h as usize * 4);
        for px in rgba.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255;
        }
        Some((w as usize, h as usize, rgba))
    }
}

/// Уменьшает картинку усреднением блоков и переводит в I420 (BT.601, ограниченный диапазон).
pub fn rgba_to_i420(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize, out: &mut Vec<u8>, rgb: &mut Vec<u8>) {
    rgb.clear();
    rgb.resize(dw * dh * 3, 0);
    for y in 0..dh {
        let (y0, y1) = (y * sh / dh, ((y + 1) * sh / dh).max(y * sh / dh + 1).min(sh));
        for x in 0..dw {
            let (x0, x1) = (x * sw / dw, ((x + 1) * sw / dw).max(x * sw / dw + 1).min(sw));
            let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
            for yy in y0..y1 {
                let row = &src[(yy * sw + x0) * 4..(yy * sw + x1) * 4];
                for px in row.chunks_exact(4) {
                    r += px[0] as u32;
                    g += px[1] as u32;
                    b += px[2] as u32;
                    n += 1;
                }
            }
            let o = (y * dw + x) * 3;
            rgb[o] = (r / n) as u8;
            rgb[o + 1] = (g / n) as u8;
            rgb[o + 2] = (b / n) as u8;
        }
    }
    let (cw, ch) = ((dw + 1) / 2, (dh + 1) / 2);
    out.clear();
    out.resize(dw * dh + 2 * cw * ch, 128);
    let (yp, rest) = out.split_at_mut(dw * dh);
    let (up, vp) = rest.split_at_mut(cw * ch);
    for y in 0..dh {
        for x in 0..dw {
            let o = (y * dw + x) * 3;
            let (r, g, b) = (rgb[o] as i32, rgb[o + 1] as i32, rgb[o + 2] as i32);
            yp[y * dw + x] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8;
        }
    }
    for y in 0..ch {
        for x in 0..cw {
            let (mut r, mut g, mut b, mut n) = (0i32, 0i32, 0i32, 0i32);
            for yy in (y * 2)..(y * 2 + 2).min(dh) {
                for xx in (x * 2)..(x * 2 + 2).min(dw) {
                    let o = (yy * dw + xx) * 3;
                    r += rgb[o] as i32;
                    g += rgb[o + 1] as i32;
                    b += rgb[o + 2] as i32;
                    n += 1;
                }
            }
            let (r, g, b) = (r / n, g / n, b / n);
            up[y * cw + x] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
            vp[y * cw + x] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
        }
    }
}

fn fit(sw: usize, sh: usize) -> (usize, usize) {
    let scale = (1600.0 / sw as f64).min(900.0 / sh as f64).min(1.0);
    let w = ((sw as f64 * scale) as usize).max(2) & !1;
    let h = ((sh as f64 * scale) as usize).max(2) & !1;
    (w, h)
}

fn screen_thread(shared: Arc<Shared>, tx: UnboundedSender<Cmd>, source: Source, stop: Arc<AtomicBool>) {
    let Some(mut grab) = Grab::find(&source) else {
        fail(&shared, "Не удалось найти выбранный экран или окно");
        stop.store(true, Ordering::Relaxed);
        return;
    };
    let interval = Duration::from_millis(1000 / SCREEN_FPS as u64);
    let mut encoder: Option<(vp8_encoder::Encoder, usize, usize)> = None;
    let (mut i420, mut rgb) = (vec![], vec![]);
    let mut key_at = Instant::now() - SCREEN_KEY_EVERY;
    let mut failures = 0;
    while shared.running.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
        let started = Instant::now();
        if shared.backlog.load(Ordering::Relaxed) > MAX_BACKLOG {
            thread::sleep(interval); // интернет не успевает: новое видео не кодируем
            continue;
        }
        match grab.image() {
            Some((sw, sh, rgba)) if sw >= 2 && sh >= 2 => {
                failures = 0;
                let (w, h) = fit(sw, sh);
                if encoder.as_ref().map_or(true, |(_, ew, eh)| (*ew, *eh) != (w, h)) {
                    encoder = vp8_encoder::Encoder::new(vp8_encoder::EncoderConfig::new(w as u32, h as u32, SCREEN_FPS, 2_000_000)).ok().map(|e| (e, w, h));
                }
                if let Some((enc, _, _)) = encoder.as_mut() {
                    rgba_to_i420(&rgba, sw, sh, w, h, &mut i420, &mut rgb);
                    let force = shared.want_key.swap(false, Ordering::Relaxed) || key_at.elapsed() >= SCREEN_KEY_EVERY;
                    if let Some(picture) = vp8_encoder::Picture::from_i420(&i420, w as u32, h as u32) {
                        if let Ok(Some(frame)) = enc.encode(&picture, force) {
                            if frame.keyframe {
                                key_at = Instant::now();
                            }
                            let seq = shared.screen_seq.fetch_add(1, Ordering::Relaxed);
                            // BT.601, ограниченный диапазон: так читает такие кадры и браузер
                            let flags = BT601 | if frame.keyframe { KEY } else { 0 };
                            let packet = pack(&shared, SCREEN, flags, seq, &frame.data);
                            send(&shared, &tx, packet);
                        }
                    }
                }
            }
            _ => {
                failures += 1;
                if failures > 90 {
                    fail(&shared, "Не получается снимать выбранный экран или окно");
                    break;
                }
            }
        }
        if let Some(left) = interval.checked_sub(started.elapsed()) {
            thread::sleep(left);
        }
    }
    stop.store(true, Ordering::Relaxed);
}

// ---------- камера ----------

const CAMERA_FPS: u32 = 15;

#[cfg(not(target_os = "android"))]
/// Кадр камеры любого распространённого формата -> RGBA.
fn camera_rgba(format: nokhwa::utils::FrameFormat, data: &[u8], w: usize, h: usize) -> Option<(usize, usize, Vec<u8>)> {
    use nokhwa::utils::FrameFormat;
    let yuv = |y: u8, u: u8, v: u8, out: &mut Vec<u8>| {
        let (c, u, v) = (298 * (y as i32 - 16), u as i32 - 128, v as i32 - 128);
        out.push(((c + 409 * v + 128) >> 8).clamp(0, 255) as u8);
        out.push(((c - 100 * u - 208 * v + 128) >> 8).clamp(0, 255) as u8);
        out.push(((c + 516 * u + 128) >> 8).clamp(0, 255) as u8);
        out.push(255);
    };
    let mut out = Vec::with_capacity(w * h * 4);
    match format {
        FrameFormat::MJPEG => {
            let picture = image::load_from_memory_with_format(data, image::ImageFormat::Jpeg).ok()?.to_rgba8();
            return Some((picture.width() as usize, picture.height() as usize, picture.into_raw()));
        }
        FrameFormat::YUYV => {
            for p in data.get(..w * h * 2)?.chunks_exact(4) {
                yuv(p[0], p[1], p[3], &mut out);
                yuv(p[2], p[1], p[3], &mut out);
            }
        }
        FrameFormat::NV12 => {
            if data.len() < w * h * 3 / 2 {
                return None;
            }
            for y in 0..h {
                for x in 0..w {
                    let c = w * h + (y / 2) * w + (x & !1);
                    yuv(data[y * w + x], data[c], data[c + 1], &mut out);
                }
            }
        }
        FrameFormat::GRAY => {
            for g in data.get(..w * h)? {
                out.extend_from_slice(&[*g, *g, *g, 255]);
            }
        }
        _ => {
            for p in data.get(..w * h * 3)?.chunks_exact(3) {
                out.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
        }
    }
    Some((w, h, out))
}

#[cfg(not(target_os = "android"))]
fn open_camera() -> Result<nokhwa::Camera, nokhwa::NokhwaError> {
    use nokhwa::pixel_format::RgbFormat;
    use nokhwa::utils::{CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType, Resolution};
    let mut last = None;
    for wanted in [Some(FrameFormat::MJPEG), Some(FrameFormat::YUYV), Some(FrameFormat::NV12), None] {
        let kind = match wanted {
            Some(f) => RequestedFormatType::Closest(CameraFormat::new(Resolution::new(640, 480), f, 30)),
            None => RequestedFormatType::AbsoluteHighestFrameRate,
        };
        match nokhwa::Camera::new(CameraIndex::Index(0), RequestedFormat::new::<RgbFormat>(kind)).and_then(|mut c| c.open_stream().map(|()| c)) {
            Ok(camera) => return Ok(camera),
            Err(e) => last = Some(e),
        }
    }
    Err(last.expect("хотя бы одна попытка"))
}

/// Кадр камеры, уже переведённый в RGBA: ширина, высота, точки.
pub(crate) type Frame = (usize, usize, Vec<u8>);

#[cfg(not(target_os = "android"))]
pub(crate) struct Camera(nokhwa::Camera);

#[cfg(not(target_os = "android"))]
impl Camera {
    pub(crate) fn open() -> Result<Camera, String> {
        open_camera().map(Camera).map_err(|e| e.to_string())
    }

    /// Ждёт следующий кадр; `None` — кадр не разобрался, берём следующий.
    pub(crate) fn frame(&mut self) -> Result<Option<Frame>, String> {
        let frame = self.0.frame().map_err(|e| e.to_string())?;
        let size = frame.resolution();
        Ok(camera_rgba(frame.source_frame_format(), frame.buffer(), size.width() as usize, size.height() as usize))
    }
}

#[cfg(target_os = "android")]
pub(crate) struct Camera {
    silent_since: Instant,
    /// Первые кадры тёмные: камера ещё не подобрала яркость.
    warmup: u8,
}

#[cfg(target_os = "android")]
impl Camera {
    pub(crate) fn open() -> Result<Camera, String> {
        crate::platform::android::start_camera();
        Ok(Camera { silent_since: Instant::now(), warmup: 8 })
    }

    pub(crate) fn frame(&mut self) -> Result<Option<Frame>, String> {
        thread::sleep(Duration::from_millis(15));
        let Some((i420, w, h, rotation)) = crate::platform::android::take_frame() else {
            // первые секунды человек может отвечать на вопрос о доступе к камере
            if self.silent_since.elapsed() > Duration::from_secs(30) {
                return Err("кадров нет".into());
            }
            return Ok(None);
        };
        self.silent_since = Instant::now();
        if i420.len() < w * h * 3 / 2 {
            return Ok(None);
        }
        let mut rgba = vec![];
        if self.warmup > 0 {
            self.warmup -= 1;
            return Ok(None);
        }
        // камера Android отдаёт YUV полного диапазона (JFIF): иначе лицо краснеет, а тени уходят в чёрное
        i420_to_rgba(&i420, w, h, true, true, &mut rgba);
        Ok(Some(rotate(rgba, w, h, rotation)))
    }
}

#[cfg(target_os = "android")]
impl Drop for Camera {
    fn drop(&mut self) {
        crate::platform::android::stop_camera();
    }
}

/// Поворот по часовой стрелке на 0, 90, 180 или 270 градусов.
#[cfg(any(test, target_os = "android"))]
fn rotate(rgba: Vec<u8>, w: usize, h: usize, degrees: i32) -> Frame {
    let degrees = degrees.rem_euclid(360);
    if degrees == 0 {
        return (w, h, rgba);
    }
    let (nw, nh) = if degrees == 180 { (w, h) } else { (h, w) };
    let mut out = vec![0; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let (nx, ny) = match degrees {
                90 => (h - 1 - y, x),
                180 => (w - 1 - x, h - 1 - y),
                _ => (y, w - 1 - x),
            };
            out[(ny * nw + nx) * 4..][..4].copy_from_slice(&rgba[(y * w + x) * 4..][..4]);
        }
    }
    (nw, nh, out)
}

fn camera_thread(shared: Arc<Shared>, tx: UnboundedSender<Cmd>, stop: Arc<AtomicBool>) {
    let mut camera = match Camera::open() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("камера: {e}");
            fail(&shared, "Камера не открылась. Проверьте, что она подключена, не занята и разрешена для программ.");
            stop.store(true, Ordering::Relaxed);
            return;
        }
    };
    let preview = Arc::new(Mutex::new(Picture { width: 0, height: 0, rgba: vec![], version: 0 }));
    shared.videos.lock().unwrap().insert((shared.me, CAMERA), preview.clone());
    shared.want_camera_key.store(true, Ordering::Relaxed);
    let interval = Duration::from_millis(1000 / CAMERA_FPS as u64);
    let mut encoder: Option<(vp8_encoder::Encoder, usize, usize)> = None;
    let (mut i420, mut rgb) = (vec![], vec![]);
    let mut key_at = Instant::now() - SCREEN_KEY_EVERY;
    let mut sent_at = Instant::now() - interval;
    let mut failures = 0;
    while shared.running.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
        // камера сама задаёт темп; лишние кадры читаем и выбрасываем, чтобы не копить задержку
        let frame = match camera.frame() {
            Ok(f) => f,
            Err(e) => {
                failures += 1;
                if failures > 30 || cfg!(target_os = "android") {
                    eprintln!("камера: {e}");
                    fail(&shared, "Камера перестала отдавать картинку");
                    break;
                }
                thread::sleep(interval);
                continue;
            }
        };
        failures = 0;
        let Some((sw, sh, rgba)) = frame else { continue };
        if sent_at.elapsed() + Duration::from_millis(5) < interval || shared.backlog.load(Ordering::Relaxed) > MAX_BACKLOG {
            continue;
        }
        sent_at = Instant::now();
        if sw < 2 || sh < 2 || rgba.len() < sw * sh * 4 {
            continue;
        }
        let scale = (640.0 / sw as f64).min(480.0 / sh as f64).min(1.0);
        let (w, h) = (((sw as f64 * scale) as usize).max(2) & !1, ((sh as f64 * scale) as usize).max(2) & !1);
        rgba_to_i420(&rgba, sw, sh, w, h, &mut i420, &mut rgb);
        {
            let mut slot = preview.lock().unwrap();
            i420_to_rgba(&i420, w, h, false, true, &mut slot.rgba);
            slot.width = w;
            slot.height = h;
            slot.version += 1;
        }
        if encoder.as_ref().map_or(true, |(_, ew, eh)| (*ew, *eh) != (w, h)) {
            encoder = vp8_encoder::Encoder::new(vp8_encoder::EncoderConfig::new(w as u32, h as u32, CAMERA_FPS, 700_000)).ok().map(|e| (e, w, h));
        }
        let Some((enc, _, _)) = encoder.as_mut() else { continue };
        let force = shared.want_camera_key.swap(false, Ordering::Relaxed) || key_at.elapsed() >= SCREEN_KEY_EVERY;
        let Some(picture) = vp8_encoder::Picture::from_i420(&i420, w as u32, h as u32) else { continue };
        if let Ok(Some(encoded)) = enc.encode(&picture, force) {
            if encoded.keyframe {
                key_at = Instant::now();
            }
            let seq = shared.camera_seq.fetch_add(1, Ordering::Relaxed);
            let flags = BT601 | if encoded.keyframe { KEY } else { 0 };
            send(&shared, &tx, pack(&shared, CAMERA, flags, seq, &encoded.data));
        }
    }
    stop.store(true, Ordering::Relaxed);
    shared.videos.lock().unwrap().remove(&(shared.me, CAMERA));
}

// ---------- звук компьютера ----------

/// Можно ли передавать звук компьютера вместе с экраном.
pub const SYSTEM_AUDIO: bool = cfg!(windows);

/// Всё, что играет на компьютере, кроме самой программы: иначе собеседники услышат сами себя.
#[cfg(windows)]
fn loopback(shared: &Shared, stop: &AtomicBool, mut on_pcm: impl FnMut(&[f32])) -> Result<(), Box<dyn std::error::Error>> {
    use wasapi::{AudioClient, Direction, SampleType, StreamMode, WaveFormat};
    wasapi::initialize_mta().ok()?;
    let mut client = AudioClient::new_application_loopback_client(std::process::id(), false)?;
    let format = WaveFormat::new(32, 32, &SampleType::Float, RATE as usize, 2, None);
    client.initialize_client(&format, &Direction::Capture, &StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 0 })?;
    let event = client.set_get_eventhandle()?;
    let capture = client.get_audiocaptureclient()?;
    client.start_stream()?;
    let mut bytes: VecDeque<u8> = VecDeque::new();
    let mut pcm: Vec<f32> = vec![];
    while shared.running.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
        // пока ничего не играет, событий нет
        if event.wait_for_event(100).is_err() {
            continue;
        }
        capture.read_from_device_to_deque(&mut bytes)?;
        while bytes.len() >= FRAME * 2 * 4 {
            pcm.clear();
            for _ in 0..FRAME * 2 {
                let sample: [u8; 4] = std::array::from_fn(|_| bytes.pop_front().unwrap_or(0));
                pcm.push(f32::from_le_bytes(sample));
            }
            on_pcm(&pcm);
        }
    }
    let _ = client.stop_stream();
    Ok(())
}

#[cfg(not(windows))]
fn loopback(_shared: &Shared, _stop: &AtomicBool, _on_pcm: impl FnMut(&[f32])) -> Result<(), Box<dyn std::error::Error>> {
    Ok(())
}

fn system_audio_thread(shared: Arc<Shared>, tx: UnboundedSender<Cmd>, stop: Arc<AtomicBool>) {
    let Ok(mut encoder) = opus::Encoder::new(RATE, opus::Channels::Stereo, opus::Application::Audio) else { return };
    let _ = encoder.set_bitrate(opus::Bitrate::Bits(96_000));
    let mut out = vec![0u8; 4000];
    let result = loopback(&shared, &stop, |pcm| {
        if level(pcm) < 0.0001 || shared.backlog.load(Ordering::Relaxed) > 2 * MAX_BACKLOG {
            return; // тишину не передаём
        }
        if let Ok(n) = encoder.encode_float(pcm, &mut out) {
            let seq = shared.sound_seq.fetch_add(1, Ordering::Relaxed);
            send(&shared, &tx, pack(&shared, SCREEN_AUDIO, KEY | STEREO, seq, &out[..n]));
        }
    });
    if let Err(e) = result {
        eprintln!("звук компьютера: {e}");
        fail(&shared, "Звук компьютера передать не получилось: экран показывается без звука");
    }
}

// ---------- звонок телефона ----------

/// Двойной гудок раз в две секунды, пока не выставят флаг остановки.
pub fn ring() -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    thread::spawn(move || {
        let host = cpal::default_host();
        let Some(device) = host.default_output_device() else { return };
        let Ok(supported) = device.default_output_config() else { return };
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let rate = config.sample_rate.0 as f32;
        let mut t = 0u64;
        let fill = move |out: &mut [f32], channels: usize| {
            for frame in out.chunks_mut(channels.max(1)) {
                let seconds = (t as f32 / rate) % 2.0;
                let on = seconds < 0.18 || (0.30..0.48).contains(&seconds);
                let value = if on { (t as f32 * 2.0 * std::f32::consts::PI * 880.0 / rate).sin() * 0.12 } else { 0.0 };
                frame.iter_mut().for_each(|s| *s = value);
                t += 1;
            }
        };
        let Ok(stream) = by_format!(format, build_output, &device, &config, fill) else { return };
        if stream.play().is_err() {
            return;
        }
        while !flag.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(100));
        }
    });
    stop
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Картинка экрана: сжатие VP8 туда и обратно должно сохранять вид (PSNR выше 30 дБ), цвета не уходить.
    #[test]
    fn rotation_moves_corners() {
        // 2×1: красная точка слева, синяя справа
        let picture = vec![255, 0, 0, 255, 0, 0, 255, 255];
        assert_eq!(rotate(picture.clone(), 2, 1, 90), (1, 2, picture.clone()));
        assert_eq!(rotate(picture.clone(), 2, 1, 270), (1, 2, vec![0, 0, 255, 255, 255, 0, 0, 255]));
        assert_eq!(rotate(picture, 2, 1, 180).2, vec![0, 0, 255, 255, 255, 0, 0, 255]);
    }

    #[test]
    fn screen_roundtrip() {
        let (w, h) = (640usize, 360usize);
        let mut rgba = vec![255u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let o = (y * w + x) * 4;
                rgba[o] = (x * 255 / w) as u8;
                rgba[o + 1] = (y * 255 / h) as u8;
                rgba[o + 2] = if (x / 40 + y / 40) % 2 == 0 { 200 } else { 60 };
            }
        }
        let (mut i420, mut rgb) = (vec![], vec![]);
        rgba_to_i420(&rgba, w, h, w, h, &mut i420, &mut rgb);
        let mut enc = vp8_encoder::Encoder::new(vp8_encoder::EncoderConfig::new(w as u32, h as u32, 15, 2_000_000)).unwrap();
        let mut dec = vp8_decoder::Decoder::new();
        let mut out = vec![];
        for i in 0..4 {
            let pic = vp8_encoder::Picture::from_i420(&i420, w as u32, h as u32).unwrap();
            let frame = enc.encode(&pic, i == 0).unwrap().expect("кадр");
            let decoded = dec.decode(&frame.data).unwrap().expect("картинка");
            assert_eq!((decoded.width as usize, decoded.height as usize), (w, h));
            i420_to_rgba(&decoded.to_i420(), w, h, false, true, &mut out);
        }
        let mut sq = 0f64;
        for (a, b) in rgba.chunks(4).zip(out.chunks(4)) {
            for c in 0..3 {
                sq += (a[c] as f64 - b[c] as f64).powi(2);
            }
        }
        let psnr = 10.0 * (255.0f64 * 255.0 / (sq / (w * h * 3) as f64)).log10();
        assert!(psnr > 30.0, "картинка искажена: {psnr:.1} дБ");
    }

    /// Уменьшение 2560x1440 -> 1600x900 сохраняет цвет: серая и красная половины остаются серой и красной.
    #[test]
    fn downscale_keeps_colors() {
        let (sw, sh) = (2560usize, 1440usize);
        let mut src = vec![255u8; sw * sh * 4];
        for y in 0..sh {
            for x in 0..sw {
                let o = (y * sw + x) * 4;
                let left = x < sw / 2;
                src[o] = if left { 128 } else { 220 };
                src[o + 1] = if left { 128 } else { 30 };
                src[o + 2] = if left { 128 } else { 30 };
            }
        }
        let (w, h) = fit(sw, sh);
        assert_eq!((w, h), (1600, 900));
        let (mut i420, mut rgb) = (vec![], vec![]);
        rgba_to_i420(&src, sw, sh, w, h, &mut i420, &mut rgb);
        let mut out = vec![];
        i420_to_rgba(&i420, w, h, false, true, &mut out);
        let px = |x: usize, y: usize| &out[(y * w + x) * 4..(y * w + x) * 4 + 3];
        let (g, r) = (px(300, 450), px(1300, 450));
        assert!(g.iter().all(|c| (*c as i32 - 128).abs() < 4), "серый уплыл: {g:?}");
        assert!((r[0] as i32 - 220).abs() < 6 && (r[1] as i32 - 30).abs() < 6 && (r[2] as i32 - 30).abs() < 6, "красный уплыл: {r:?}");
    }

    #[test]
    fn opus_roundtrip_and_resampler() {
        let mut enc = opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip).unwrap();
        let mut dec = opus::Decoder::new(RATE, opus::Channels::Mono).unwrap();
        let tone = |i: usize| (i as f32 * 2.0 * std::f32::consts::PI * 440.0 / RATE as f32).sin() * 0.4;
        let (mut out, mut got) = (vec![0u8; 1500], vec![0f32; 960]);
        let mut energy = 0.0;
        for n in 0..10 {
            let pcm: Vec<f32> = (0..FRAME).map(|i| tone(n * FRAME + i)).collect();
            let len = enc.encode_float(&pcm, &mut out).unwrap();
            let samples = dec.decode_float(&out[..len], &mut got, false).unwrap();
            assert_eq!(samples, FRAME);
            if n >= 5 {
                energy += level(&got);
            }
        }
        assert!(energy / 5.0 > 0.2, "после сжатия звук пропал");
        // 44,1 кГц -> 48 кГц: число отсчётов соответствует отношению частот
        let mut r = Resampler::new(1, 44_100, 48_000);
        let (mut total, input): (Vec<f32>, Vec<f32>) = (vec![], (0..44_100).map(|i| (i as f32 * 0.01).sin()).collect());
        for block in input.chunks(441) {
            r.push(block, &mut total);
        }
        assert!((total.len() as i32 - 48_000).abs() <= 2, "{}", total.len());
    }

    /// Проверка на настоящих устройствах, поэтому выключена по умолчанию: `cargo test devices -- --ignored --nocapture`.
    /// Микрофон и экран читаются только в память: считаются кадры, ничего не сохраняется и не уходит в сеть.
    #[test]
    #[ignore]
    fn devices() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Cmd>();
        let call = Call::start(7, 1, tx);
        let mut route = None;
        let (mut mic, mut screen, mut key_frames, mut camera, mut computer) = (0, 0, 0, 0, 0);
        let sources = sources();
        eprintln!("источники: {:?}", sources.iter().map(|s| s.label.clone()).collect::<Vec<_>>());
        let monitor = sources.iter().find(|s| s.label.starts_with("Экран")).cloned().expect("нет экрана");
        call.start_screen(monitor, true);
        call.start_camera();
        let tone = ring(); // чужой для захвата звук того же процесса: в звук компьютера попасть не должен
        let end = Instant::now() + Duration::from_secs(6);
        while Instant::now() < end {
            while let Ok(cmd) = rx.try_recv() {
                match cmd {
                    Cmd::Voice { route: Some(r), .. } => route = Some(r),
                    Cmd::Media { packet, backlog } => {
                        backlog.fetch_sub(packet.len().min(backlog.load(Ordering::Relaxed)), Ordering::Relaxed);
                        match packet[0] {
                            MIC => mic += 1,
                            CAMERA => camera += 1,
                            SCREEN_AUDIO => computer += 1,
                            SCREEN => {
                                screen += 1;
                                key_frames += (packet[1] & KEY) as i32;
                            }
                            _ => {}
                        }
                        // как будто кадр пришёл от человека с номером 2
                        let mut incoming = 2u32.to_be_bytes().to_vec();
                        incoming.extend(&packet);
                        if let Some(route) = &route {
                            let _ = route.send(incoming);
                        }
                    }
                    _ => {}
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        tone.store(true, Ordering::Relaxed);
        eprintln!("кадров камеры: {camera}, кадров звука компьютера: {computer}, камера идёт: {}", call.camera());
        if let Some((_, _, own)) = call.videos().iter().find(|(u, k, _)| *u == 1 && *k == CAMERA) {
            let own = own.lock().unwrap();
            eprintln!("своя камера: {}x{}, версия {}", own.width, own.height, own.version);
        }
        // очень тихий тон: проверяем, что приём и проигрывание живы
        if let Some(route) = &route {
            let mut enc = opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip).unwrap();
            let mut out = vec![0u8; 1500];
            for n in 0..25usize {
                let pcm: Vec<f32> = (0..FRAME).map(|i| ((n * FRAME + i) as f32 * 0.058).sin() * 0.02).collect();
                let len = enc.encode_float(&pcm, &mut out).unwrap();
                let mut packet = 3u32.to_be_bytes().to_vec();
                packet.extend([MIC, KEY]);
                packet.extend((n as u32).to_be_bytes());
                packet.extend(0f64.to_be_bytes());
                packet.extend(&out[..len]);
                route.send(packet).unwrap();
            }
        }
        thread::sleep(Duration::from_millis(120));
        let speaking = call.speaking(3);
        thread::sleep(Duration::from_millis(600));
        let error = call.take_error();
        let videos = call.videos();
        eprintln!("кадров микрофона: {mic}, кадров экрана: {screen} (ключевых {key_frames}), ошибка: {error:?}");
        let (_, kind, picture) = videos.iter().find(|(u, _, _)| *u == 2).expect("картинка экрана не появилась");
        let p = picture.lock().unwrap();
        let bright = p.rgba.chunks(4).map(|px| px[0] as u64 + px[1] as u64 + px[2] as u64).sum::<u64>() / (p.width * p.height).max(1) as u64 / 3;
        eprintln!("принят {} {}x{}, версия {}, средняя яркость {bright}", if *kind == SCREEN { "экран" } else { "?" }, p.width, p.height, p.version);
        assert!(mic > 100, "микрофон должен давать около 50 кадров в секунду, получено {mic}");
        assert!(screen >= 20 && key_frames >= 1, "экран: кадров {screen}, ключевых {key_frames}");
        assert!(p.version > 5 && p.width >= 640);
        assert!(speaking, "тихий тон должен засчитаться как речь");
        assert!(error.is_none() || (camera == 0 && error.as_deref().map_or(false, |e| e.contains("Камера"))), "{error:?}");
        if camera == 0 {
            eprintln!("камеры на этом компьютере нет: отправка камеры не проверена");
        }
        if std::env::var("LOOMAGRAM_TEST_SOUND").is_ok() {
            assert!(computer > 20, "звук другой программы должен захватываться, кадров: {computer}");
        }
    }

    /// Кадры камеры разных форматов переводятся в RGBA без перестановки цветов.
    #[test]
    fn camera_formats() {
        use nokhwa::utils::FrameFormat;
        let red = |out: Option<(usize, usize, Vec<u8>)>| {
            let (w, h, px) = out.expect("кадр");
            assert_eq!((w, h, px.len()), (4, 2, 32));
            assert!(px.chunks(4).all(|p| p[0] > 230 && p[1] < 25 && p[2] < 25 && p[3] == 255), "{:?}", &px[..4]);
        };
        // красный в BT.601: Y=81, U=90, V=240
        red(camera_rgba(FrameFormat::YUYV, &[81, 90, 81, 240].repeat(4), 4, 2));
        let mut nv12 = vec![81u8; 8];
        nv12.extend([90, 240, 90, 240]);
        red(camera_rgba(FrameFormat::NV12, &nv12, 4, 2));
        red(camera_rgba(FrameFormat::RAWRGB, &[255, 0, 0].repeat(8), 4, 2));
        assert!(camera_rgba(FrameFormat::YUYV, &[0; 4], 4, 2).is_none(), "обрезанный кадр не должен ронять программу");
    }

    /// Захват экрана в X11 (запускается в Linux под Xvfb; с LOOMAGRAM_TEST_RED проверяет и порядок цветов).
    #[cfg(all(unix, not(target_os = "android")))]
    #[test]
    fn x11_capture() {
        let list = sources();
        assert!(!list.is_empty(), "в X11 нет ни одного экрана");
        eprintln!("экраны: {:?}", list.iter().map(|s| s.label.clone()).collect::<Vec<_>>());
        // Xvfb сбрасывается, когда уходит последний клиент: соединение держим до конца проверки
        let mut painter = None;
        if std::env::var("LOOMAGRAM_TEST_RED").is_ok() {
            // закрашиваем корневое окно красным средствами самого X11
            use x11rb::connection::Connection as _;
            use x11rb::protocol::xproto::{ConnectionExt as _, CreateGCAux, Rectangle};
            let (conn, screen) = x11rb::connect(None).unwrap();
            let root = conn.setup().roots[screen].root;
            let gc = conn.generate_id().unwrap();
            conn.create_gc(gc, root, &CreateGCAux::new().foreground(0x00ff0000)).unwrap();
            conn.poly_fill_rectangle(root, gc, &[Rectangle { x: 0, y: 0, width: 1280, height: 720 }]).unwrap();
            conn.get_input_focus().unwrap().reply().unwrap(); // ждём, пока сервер выполнит команды
            painter = Some(conn);
        }
        let mut grab = Grab::find(&list[0]).expect("не удалось подключиться к X11");
        let (w, h, rgba) = grab.image().expect("кадр не получен");
        assert_eq!(rgba.len(), w * h * 4);
        assert!(rgba.chunks(4).all(|p| p[3] == 255));
        let lit = rgba.chunks(4).filter(|p| p[0] != 0 || p[1] != 0 || p[2] != 0).count();
        eprintln!("кадр {w}x{h}, непустых пикселей: {lit}, первые байты: {:?}", &rgba[..8]);
        if std::env::var("LOOMAGRAM_TEST_RED").is_ok() {
            assert_eq!(&rgba[..3], &[255, 0, 0], "красный фон должен остаться красным, а не стать синим");
        }
        drop(painter);
    }

    /// Захват отдельного окна: зелёное окно снимается зелёным, даже когда его перекрывает красное.
    #[cfg(all(unix, not(target_os = "android")))]
    #[test]
    fn x11_window_capture() {
        use x11rb::connection::Connection as _;
        use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, CreateWindowAux, PropMode, WindowClass};
        use x11rb::wrapper::ConnectionExt as _;
        if std::env::var("LOOMAGRAM_TEST_RED").is_err() {
            return; // только на чистом тестовом экране: проверка открывает окна и меняет свойства корневого
        }
        let (conn, screen) = x11rb::connect(None).unwrap();
        let root = conn.setup().roots[screen].root;
        let window = |color: u32| {
            let id = conn.generate_id().unwrap();
            conn.create_window(x11rb::COPY_DEPTH_FROM_PARENT, id, root, 40, 40, 300, 200, 0, WindowClass::INPUT_OUTPUT, x11rb::COPY_FROM_PARENT, &CreateWindowAux::new().background_pixel(color)).unwrap();
            conn.change_property8(PropMode::REPLACE, id, AtomEnum::WM_NAME, AtomEnum::STRING, b"test window").unwrap();
            conn.map_window(id).unwrap();
            id
        };
        let green = window(0x0000ff00);
        let clients = conn.intern_atom(false, b"_NET_CLIENT_LIST").unwrap().reply().unwrap().atom;
        conn.change_property32(PropMode::REPLACE, root, clients, AtomEnum::WINDOW, &[green]).unwrap();
        conn.get_input_focus().unwrap().reply().unwrap();
        let source = sources().into_iter().find(|s| s.label == "test window").expect("окна нет в списке");
        let mut grab = Grab::find(&source).expect("окно не открылось для захвата");
        window(0x00ff0000); // перекрывает зелёное
        conn.get_input_focus().unwrap().reply().unwrap();
        let (w, h, rgba) = grab.image().expect("кадр окна не получен");
        assert_eq!((w, h), (300, 200));
        assert_eq!(&rgba[(100 * w + 150) * 4..(100 * w + 150) * 4 + 3], &[0, 255, 0]);
    }
}

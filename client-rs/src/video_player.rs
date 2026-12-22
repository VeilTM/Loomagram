//! Проигрыватель роликов прямо в переписке (Windows): кадры и звук декодирует сама система (Media Foundation),
//! звук идёт тем же проигрывателем, что и голосовые, картинка подгоняется под него.
use crate::voice_note;
use eframe::egui;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::{GUID, HSTRING};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
/// Шире этого кадр уменьшаем: больше экрана всё равно не показать.
const MAX_WIDTH: usize = 1920;
/// Звук длиннее двадцати минут не раскладываем в память.
const MAX_SAMPLES: usize = 48_000 * 60 * 20;

#[derive(Default, Clone)]
pub struct State {
    pub playing: bool,
    pub position: f32,
    pub duration: f32,
    pub error: bool,
    seek: Option<f32>,
}

#[derive(Default)]
struct Shared {
    frame: Mutex<Option<egui::ColorImage>>,
    state: Mutex<State>,
    closed: AtomicBool,
    quiet: AtomicBool,
}

pub struct Player {
    shared: Arc<Shared>,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Relaxed);
    }
}

impl Player {
    pub fn open(path: PathBuf, ctx: egui::Context) -> Player {
        let shared = Arc::new(Shared::default());
        let worker = shared.clone();
        thread::spawn(move || {
            if unsafe { run(&path, &worker, &ctx) }.is_err() {
                worker.state.lock().unwrap().error = true;
                ctx.request_repaint();
            }
        });
        Player { shared }
    }

    pub fn state(&self) -> State {
        self.shared.state.lock().unwrap().clone()
    }

    pub fn toggle(&self) {
        let mut s = self.shared.state.lock().unwrap();
        if !s.playing && s.duration > 0.0 && s.position >= s.duration - 0.2 {
            s.seek = Some(0.0);
        }
        s.playing = !s.playing;
    }

    /// С начала, сразу играя.
    pub fn restart(&self) {
        let mut s = self.shared.state.lock().unwrap();
        (s.seek, s.position, s.playing) = (Some(0.0), 0.0, true);
    }

    pub fn pause(&self) {
        self.shared.state.lock().unwrap().playing = false;
    }

    pub fn set_quiet(&self, quiet: bool) {
        self.shared.quiet.store(quiet, Ordering::Relaxed);
    }

    /// Перемотка: доля от длины, 0..1.
    pub fn seek(&self, part: f32) {
        let mut s = self.shared.state.lock().unwrap();
        s.seek = Some(part.clamp(0.0, 1.0) * s.duration);
    }

    /// Новый кадр, если появился с прошлого раза.
    pub fn take_frame(&self) -> Option<egui::ColorImage> {
        self.shared.frame.lock().unwrap().take()
    }
}

unsafe fn reader(path: &std::path::Path) -> windows::core::Result<IMFSourceReader> {
    let mut attributes: Option<IMFAttributes> = None;
    MFCreateAttributes(&mut attributes, 1)?;
    if let Some(a) = &attributes {
        a.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
    }
    MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), attributes.as_ref())
}

/// Весь звук ролика одной дорожкой 48 кГц моно. Ролик без звука — `None`.
unsafe fn sound(path: &std::path::Path) -> Option<Vec<i16>> {
    let source = reader(path).ok()?;
    let kind = MFCreateMediaType().ok()?;
    kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).ok()?;
    kind.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM).ok()?;
    kind.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).ok()?;
    kind.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 1).ok()?;
    kind.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48_000).ok()?;
    kind.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 2).ok()?;
    kind.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 96_000).ok()?;
    source.SetCurrentMediaType(AUDIO, None, &kind).ok()?;
    let mut pcm = Vec::new();
    loop {
        let (mut flags, mut sample) = (0u32, None);
        source.ReadSample(AUDIO, 0, None, Some(&mut flags), None, Some(&mut sample)).ok()?;
        if let Some(sample) = sample {
            let buffer = sample.ConvertToContiguousBuffer().ok()?;
            let (mut data, mut length) = (std::ptr::null_mut(), 0u32);
            buffer.Lock(&mut data, None, Some(&mut length)).ok()?;
            pcm.extend(std::slice::from_raw_parts(data, length as usize).chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])));
            buffer.Unlock().ok()?;
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 || pcm.len() >= MAX_SAMPLES {
            break;
        }
    }
    (!pcm.is_empty()).then_some(pcm)
}

struct Shape {
    /// Строк в памяти: декодер выравнивает кадр, и он бывает больше видимого.
    lines: usize,
    /// Видимая часть.
    width: usize,
    height: usize,
    stride: i32,
    rotation: u32,
}

/// Кадр BGRX в картинку egui: переворот строк, поворот телефонных роликов и уменьшение.
fn picture(data: &[u8], shape: &Shape) -> Option<egui::ColorImage> {
    let Shape { lines, width, height, stride, rotation } = *shape;
    let pitch = stride.unsigned_abs() as usize;
    if width == 0 || height == 0 || height > lines || pitch < width * 4 || data.len() < pitch * lines {
        return None;
    }
    let step = width.max(height).div_ceil(MAX_WIDTH).max(1);
    let (w, h) = (width / step, height / step);
    let turned = rotation == 90 || rotation == 270;
    let size = if turned { [h, w] } else { [w, h] };
    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..size[1] {
        for x in 0..size[0] {
            let (sx, sy) = match rotation {
                90 => (y, h - 1 - x),
                270 => (w - 1 - y, x),
                180 => (w - 1 - x, h - 1 - y),
                _ => (x, y),
            };
            let row = if stride < 0 { lines - 1 - sy * step } else { sy * step };
            let at = row * pitch + sx * step * 4;
            pixels.push(egui::Color32::from_rgb(data[at + 2], data[at + 1], data[at]));
        }
    }
    Some(egui::ColorImage { size, pixels })
}

/// Размеры кадра, которые декодер выдаёт сейчас.
unsafe fn shape(source: &IMFSourceReader) -> windows::core::Result<Shape> {
    let current = source.GetCurrentMediaType(VIDEO)?;
    let size = current.GetUINT64(&MF_MT_FRAME_SIZE)?;
    let (full, lines) = ((size >> 32) as usize, (size & 0xffff_ffff) as usize);
    // видимая область: MFVideoArea, где два последних числа — ширина и высота
    let mut area = [0u8; 16];
    let (mut width, mut height) = (full, lines);
    if current.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area, None).is_ok() {
        let side = |at: usize| i32::from_le_bytes([area[at], area[at + 1], area[at + 2], area[at + 3]]).max(0) as usize;
        if (1..=full).contains(&side(8)) && (1..=lines).contains(&side(12)) {
            (width, height) = (side(8), side(12));
        }
    }
    Ok(Shape {
        lines,
        width,
        height,
        stride: current.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|v| v as i32).unwrap_or(full as i32 * 4),
        rotation: current.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0),
    })
}

/// Следующий кадр: (картинка, время в секундах). `None` — ролик кончился.
unsafe fn next(source: &IMFSourceReader, now: &mut Shape) -> windows::core::Result<Option<(egui::ColorImage, f32)>> {
    loop {
        let (mut flags, mut time, mut sample) = (0u32, 0i64, None);
        source.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))?;
        // настоящий размер декодер узнаёт только на первом кадре
        if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
            *now = shape(source)?;
        }
        if let Some(sample) = sample {
            let buffer = sample.ConvertToContiguousBuffer()?;
            let (mut data, mut length) = (std::ptr::null_mut(), 0u32);
            buffer.Lock(&mut data, None, Some(&mut length))?;
            let image = picture(std::slice::from_raw_parts(data, length as usize), now);
            buffer.Unlock()?;
            if let Some(image) = image {
                return Ok(Some((image, time as f32 / 10_000_000.0)));
            }
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            return Ok(None);
        }
    }
}

unsafe fn run(path: &std::path::Path, shared: &Shared, ctx: &egui::Context) -> windows::core::Result<()> {
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
    let source = reader(path)?;
    let kind = MFCreateMediaType()?;
    kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    kind.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
    source.SetCurrentMediaType(VIDEO, None, &kind)?;
    let mut shape = shape(&source)?;
    if let Ok(value) = source.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION) {
        shared.state.lock().unwrap().duration = u64::try_from(&value).unwrap_or(0) as f32 / 10_000_000.0;
    }
    let show = |image: egui::ColorImage| {
        *shared.frame.lock().unwrap() = Some(image);
        ctx.request_repaint();
    };
    // первый кадр — превью
    let mut pending = None;
    if let Some((image, _)) = next(&source, &mut shape)? {
        show(image);
    }
    let mut audio: Option<voice_note::Player> = None;
    let mut heard = false;
    let mut clock: Option<(Instant, f32)> = None;
    while !shared.closed.load(Ordering::Relaxed) {
        let state = shared.state.lock().unwrap().clone();
        if let Some(to) = state.seek {
            source.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from((to as f64 * 10_000_000.0) as i64))?;
            if let Some(a) = &audio {
                a.seek(to);
            }
            clock = None;
            pending = next(&source, &mut shape)?;
            let mut s = shared.state.lock().unwrap();
            s.seek = None;
            s.position = to;
            drop(s);
            if !state.playing {
                if let Some((image, _)) = pending.take() {
                    show(image);
                }
            }
            continue;
        }
        if !state.playing {
            if let Some(a) = &audio {
                a.pause();
            }
            clock = None;
            thread::sleep(Duration::from_millis(30));
            continue;
        }
        // звук готовим при первом запуске, а не ради превью
        let quiet = shared.quiet.load(Ordering::Relaxed);
        if !heard && !quiet {
            heard = true;
            audio = sound(path).map(|pcm| voice_note::Player::new(voice_note::Clip::from_pcm(pcm)));
            if let Some(a) = &audio {
                a.seek(state.position);
            }
        }
        if let Some(a) = &audio {
            if quiet {
                if a.playing() {
                    a.pause();
                    clock = None;
                }
            } else if !a.playing() && state.position < a.duration() - 0.1 {
                // пока звук был выключен, картинка ушла вперёд
                if (a.position() - state.position).abs() > 0.3 {
                    a.seek(state.position);
                }
                a.play();
            }
        }
        let (since, from) = *clock.get_or_insert_with(|| (Instant::now(), state.position));
        let now = match &audio {
            Some(a) if a.playing() => a.position(),
            _ => from + since.elapsed().as_secs_f32(),
        };
        if pending.is_none() {
            pending = next(&source, &mut shape)?;
        }
        match &pending {
            None => {
                let mut s = shared.state.lock().unwrap();
                s.playing = false;
                s.position = s.duration;
                ctx.request_repaint();
            }
            Some((_, at)) if *at <= now => {
                if let Some((image, at)) = pending.take() {
                    // отставшие кадры не рисуем: догоняем звук
                    if now - at < 0.25 {
                        show(image);
                    }
                    shared.state.lock().unwrap().position = at;
                }
            }
            Some(_) => thread::sleep(Duration::from_millis(4)),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait<T>(mut what: impl FnMut() -> Option<T>) -> Option<T> {
        for _ in 0..400 {
            if let Some(v) = what() {
                return Some(v);
            }
            thread::sleep(Duration::from_millis(20));
        }
        None
    }

    /// Настоящий MP4 (H.264 + AAC): превью, длина, воспроизведение и перемотка. `VIDEO_CLIP=путь.mp4`.
    #[test]
    #[ignore]
    fn plays_a_real_clip() {
        let path = PathBuf::from(std::env::var("VIDEO_CLIP").expect("VIDEO_CLIP"));
        let player = Player::open(path, egui::Context::default());
        let first = wait(|| player.take_frame()).expect("превью");
        println!("кадр {:?}, длина {:.1} с", first.size, player.state().duration);
        assert!(player.state().duration > 1.0);
        assert!(first.pixels.iter().any(|p| p.r() > 100), "кадр не пустой");
        player.toggle();
        assert!(wait(|| (player.state().position > 1.0).then_some(())).is_some(), "не играет: {}", player.state().position);
        player.seek(0.75);
        let target = player.state().duration * 0.75;
        assert!(wait(|| (player.state().position > target - 0.2).then_some(())).is_some(), "перемотка: {}", player.state().position);
        assert!(!player.state().error);
    }

    /// Ширина не кратна 16: декодер отдаёт кадр шире, и без учёта этого картинка шла полосами.
    #[test]
    fn odd_sizes_are_not_skewed() {
        for (w, h) in [(540, 960), (640, 360), (406, 720), (854, 480)] {
            let path = std::env::temp_dir().join(format!("lg-odd-{w}-{}.mp4", std::process::id()));
            let graph = format!("color=red:s={}x{h}:d=1:r=10[a];color=blue:s={}x{h}:d=1:r=10[b];[a][b]hstack", w / 2, w / 2);
            let made = std::process::Command::new("ffmpeg").args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", &graph, "-pix_fmt", "yuv420p", "-c:v", "libx264"]).arg(&path).status();
            if !made.map_or(false, |s| s.success()) {
                return; // без ffmpeg проверять не на чем
            }
            let player = Player::open(path.clone(), egui::Context::default());
            let frame = wait(|| player.take_frame()).expect("кадр");
            drop(player);
            thread::sleep(Duration::from_millis(80));
            let _ = std::fs::remove_file(path);
            let [fw, fh] = frame.size;
            println!("{w}x{h} -> {fw}x{fh}");
            assert!((fw as f32 / fh as f32 - w as f32 / h as f32).abs() < 0.01, "{w}x{h}: пропорции {fw}x{fh}");
            for y in [2, fh / 2, fh - 3] {
                let (l, r) = (frame.pixels[y * fw + fw / 4], frame.pixels[y * fw + fw - 2]);
                assert!(l.r() > 150 && l.b() < 90 && r.b() > 150 && r.r() < 90, "{w}x{h}, строка {y}: {l:?} {r:?}");
            }
        }
    }
}

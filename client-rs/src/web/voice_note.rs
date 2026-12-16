//! Голосовые в браузере: запись через MediaRecorder (WebM/Opus, как в программе), проигрывание — силами браузера.
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{closure::Closure, JsCast, JsValue};
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{Blob, BlobEvent, BlobPropertyBag, HtmlAudioElement, MediaRecorder, MediaRecorderOptions, MediaStream, MediaStreamConstraints, MediaStreamTrack, Url};

pub const BARS: usize = 64;
const MIME: &str = "audio/webm";
const FORMAT: &str = "audio/webm;codecs=opus";
const VIDEO_FORMAT: &str = "video/webm;codecs=vp8,opus";
const MAX_SECONDS: f32 = 15.0 * 60.0;

pub struct VoiceNote {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    pub name: &'static str,
    pub duration: u32,
}

#[derive(Default)]
struct Take {
    video: bool,
    recorder: Option<MediaRecorder>,
    stream: Option<MediaStream>,
    chunks: js_sys::Array,
    started: f64,
    error: Option<String>,
    dropped: bool,
}

impl Take {
    fn release(&mut self) {
        if let Some(stream) = self.stream.take() {
            for track in stream.get_tracks().iter() {
                track.unchecked_into::<MediaStreamTrack>().stop();
            }
        }
    }
}

pub struct Recorder {
    take: Rc<RefCell<Take>>,
}

async fn open(take: Rc<RefCell<Take>>) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or(JsValue::NULL)?;
    let constraints = MediaStreamConstraints::new();
    constraints.set_audio(&JsValue::TRUE);
    let video = take.borrow().video;
    if video {
        constraints.set_video(&JsValue::TRUE);
    }
    let stream: MediaStream = JsFuture::from(window.navigator().media_devices()?.get_user_media_with_constraints(&constraints)?).await?.unchecked_into();
    let options = MediaRecorderOptions::new();
    options.set_mime_type(if video { VIDEO_FORMAT } else { FORMAT });
    let recorder = MediaRecorder::new_with_media_stream_and_media_recorder_options(&stream, &options)?;
    let chunks = take.borrow().chunks.clone();
    let on_data = Closure::<dyn FnMut(BlobEvent)>::new(move |event: BlobEvent| {
        if let Some(blob) = event.data() {
            chunks.push(&blob);
        }
    });
    recorder.set_ondataavailable(Some(on_data.into_js_value().unchecked_ref()));
    let mut state = take.borrow_mut();
    state.stream = Some(stream);
    if state.dropped {
        state.release(); // пока спрашивали разрешение, запись уже отменили
        return Ok(());
    }
    recorder.start()?;
    state.started = js_sys::Date::now();
    state.recorder = Some(recorder);
    Ok(())
}

impl Recorder {
    /// Разрешение на микрофон браузер спрашивает не сразу: ошибка придёт при остановке.
    pub fn start() -> Result<Recorder, String> {
        if !MediaRecorder::is_type_supported(FORMAT) {
            return Err("Этот браузер не умеет записывать голосовые. Обновите его".into());
        }
        Ok(Recorder::capture(false))
    }
    /// Открывает микрофон (и камеру) в стороне: об отказе скажет `take_error` или `finish`.
    pub(crate) fn capture(video: bool) -> Recorder {
        let take = Rc::new(RefCell::new(Take { video, ..Default::default() }));
        let shared = take.clone();
        spawn_local(async move {
            if open(shared.clone()).await.is_err() {
                let mut state = shared.borrow_mut();
                state.release();
                state.error = Some(if video { "Нет доступа к камере или микрофону. Разрешите их в настройках браузера" } else { "Нет доступа к микрофону. Разрешите его в настройках браузера" }.into());
            }
        });
        Recorder { take }
    }
    pub(crate) fn stream(&self) -> Option<MediaStream> {
        self.take.borrow().stream.clone()
    }
    pub fn take_error(&self) -> Option<String> {
        self.take.borrow_mut().error.take()
    }
    pub fn seconds(&self) -> f32 {
        let take = self.take.borrow();
        if take.recorder.is_none() {
            return 0.0;
        }
        ((js_sys::Date::now() - take.started) / 1000.0) as f32
    }
    pub fn level(&self) -> f32 {
        0.3
    }
    pub fn full(&self) -> bool {
        self.seconds() >= MAX_SECONDS
    }
    /// Останавливает запись; файл приходит в `done`, когда браузер отдаст последний кусок.
    pub fn finish(self, done: impl FnOnce(Result<VoiceNote, String>) + 'static) {
        let seconds = self.seconds();
        let take = self.take.clone();
        let mut state = take.borrow_mut();
        let Some(recorder) = state.recorder.take() else {
            done(Err(state.error.clone().unwrap_or_else(|| "Запись ещё не началась".into())));
            return;
        };
        let chunks = state.chunks.clone();
        let (mime, name) = if state.video { ("video/webm", "circle.webm") } else { (MIME, "voice.webm") };
        let stopped = Closure::once_into_js(move || {
            spawn_local(async move {
                let bag = BlobPropertyBag::new();
                bag.set_type(mime);
                let bytes = match Blob::new_with_blob_sequence_and_options(&chunks, &bag) {
                    Ok(blob) => JsFuture::from(blob.array_buffer()).await.ok().map(|b| js_sys::Uint8Array::new(&b).to_vec()),
                    Err(_) => None,
                };
                done(match bytes {
                    Some(bytes) if !bytes.is_empty() => Ok(VoiceNote { bytes, mime, name, duration: seconds.round().max(1.0) as u32 }),
                    _ => Err("Запись получилась пустой".into()),
                });
            });
        });
        recorder.set_onstop(Some(stopped.unchecked_ref()));
        let _ = recorder.stop();
        state.release();
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let mut state = self.take.borrow_mut();
        state.dropped = true;
        if let Some(recorder) = state.recorder.take() {
            let _ = recorder.stop();
        }
        state.release();
    }
}

struct Source(String);

impl Drop for Source {
    fn drop(&mut self) {
        let _ = Url::revoke_object_url(&self.0);
    }
}

#[derive(Clone)]
pub struct Clip(Rc<Source>);

impl Clip {
    pub(crate) fn blob(bytes: &[u8], mime: &str) -> Result<Clip, String> {
        let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
        let bag = BlobPropertyBag::new();
        bag.set_type(mime);
        Blob::new_with_u8_array_sequence_and_options(&parts, &bag)
            .and_then(|blob| Url::create_object_url_with_blob(&blob))
            .map(|url| Clip(Rc::new(Source(url))))
            .map_err(|_| "Не удалось открыть запись".into())
    }
    pub(crate) fn url(&self) -> &str {
        &self.0 .0
    }
    pub fn decode(bytes: &[u8]) -> Result<Clip, String> {
        Clip::blob(bytes, MIME)
    }
    /// Браузер не знает длину записи без разбора: берём ту, что пришла с сообщением.
    pub fn seconds(&self) -> f32 {
        0.0
    }
    pub fn waveform(&self) -> Vec<u8> {
        vec![20; BARS]
    }
}

pub struct Player {
    audio: Option<HtmlAudioElement>,
    error: Option<String>,
    _clip: Clip,
}

impl Player {
    pub fn new(clip: Clip) -> Player {
        let audio = HtmlAudioElement::new_with_src(&clip.0 .0).ok();
        let error = audio.is_none().then(|| "Браузер не смог проиграть запись".to_string());
        Player { audio, error, _clip: clip }
    }
    pub fn play(&self) {
        if let Some(audio) = &self.audio {
            let _ = audio.play();
        }
    }
    pub fn pause(&self) {
        if let Some(audio) = &self.audio {
            let _ = audio.pause();
        }
    }
    pub fn playing(&self) -> bool {
        self.audio.as_ref().map_or(false, |a| !a.paused() && !a.ended())
    }
    pub fn seek(&self, seconds: f32) {
        if let Some(audio) = &self.audio {
            audio.set_current_time(seconds.max(0.0) as f64);
        }
    }
    pub fn position(&self) -> f32 {
        self.audio.as_ref().filter(|a| !a.ended()).map_or(0.0, |a| a.current_time() as f32)
    }
    pub fn take_error(&mut self) -> Option<String> {
        self.error.take()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.pause();
    }
}

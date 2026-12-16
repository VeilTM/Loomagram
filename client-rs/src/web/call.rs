//! Звонки в браузере: те же кадры, что у программы (Opus и VP8 с заголовком), кодеки — WebCodecs.
use crate::{net::Cmd, rt};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::{atomic::{AtomicBool, AtomicUsize, Ordering}, Arc, Mutex},
    time::Duration,
};
use tokio::sync::mpsc::UnboundedSender;
use wasm_bindgen::{closure::Closure, JsCast, JsValue};
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{
    AudioContext, AudioData, AudioDecoder, AudioEncoder, AudioProcessingEvent, CanvasRenderingContext2d, CodecState, EncodedAudioChunk, EncodedVideoChunk, GainNode, HtmlCanvasElement, HtmlVideoElement, MediaStream, MediaStreamTrack, ScriptProcessorNode,
    VideoDecoder, VideoEncoder, VideoFrame,
};

const MIC: u8 = 1;
pub const SCREEN: u8 = 2;
const SCREEN_AUDIO: u8 = 3;
pub const CAMERA: u8 = 4;
const KEY: u8 = 1;
const STEREO: u8 = 2;
const FULL_RANGE: u8 = 4;
const BT601: u8 = 8;
const HEAD: usize = 14;
const RATE: f32 = 48_000.0;
const FRAME: usize = 960;
pub const SYSTEM_AUDIO: bool = false;
pub const NO_SOURCES: &str = "Браузер не даёт показывать экран";

pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    pub version: u64,
}

#[derive(Clone)]
pub struct Source {
    pub label: String,
}

/// Объект JavaScript из пар «имя — значение»: так описываются настройки кодеков.
fn object<T: JsCast>(fields: &[(&str, JsValue)]) -> T {
    let object = js_sys::Object::new();
    for (name, value) in fields {
        let _ = js_sys::Reflect::set(&object, &JsValue::from_str(name), value);
    }
    JsValue::from(object).unchecked_into()
}

fn get(value: &JsValue, name: &str) -> JsValue {
    js_sys::Reflect::get(value, &JsValue::from_str(name)).unwrap_or(JsValue::UNDEFINED)
}

/// Обработчики кодека; живут, пока жив сам кодек.
struct Hooks {
    _output: Closure<dyn FnMut(JsValue, JsValue)>,
    _error: Closure<dyn FnMut(JsValue)>,
}

fn hooks<T: JsCast>(output: impl FnMut(JsValue, JsValue) + 'static) -> (T, Hooks) {
    let output = Closure::<dyn FnMut(JsValue, JsValue)>::new(output);
    let error = Closure::<dyn FnMut(JsValue)>::new(|error: JsValue| web_sys::console::warn_1(&error));
    let init = object(&[("output", output.as_ref().clone()), ("error", error.as_ref().clone())]);
    (init, Hooks { _output: output, _error: error })
}

struct Canvas {
    canvas: HtmlCanvasElement,
    context: CanvasRenderingContext2d,
}

impl Canvas {
    fn new() -> Option<Canvas> {
        let canvas: HtmlCanvasElement = web_sys::window()?.document()?.create_element("canvas").ok()?.unchecked_into();
        let context = canvas.get_context("2d").ok()??.unchecked_into();
        Some(Canvas { canvas, context })
    }
    fn fit(&self, width: u32, height: u32) {
        if self.canvas.width() != width || self.canvas.height() != height {
            self.canvas.set_width(width);
            self.canvas.set_height(height);
        }
    }
    /// Нарисованное на холсте — в картинку участника.
    fn publish(&self, picture: &Mutex<Picture>) {
        let (w, h) = (self.canvas.width(), self.canvas.height());
        let Ok(data) = self.context.get_image_data(0, 0, w as i32, h as i32) else { return };
        let mut picture = picture.lock().unwrap();
        picture.width = w as usize;
        picture.height = h as usize;
        picture.rgba = data.data().0;
        picture.version += 1;
    }
}

struct Shared {
    me: u32,
    tx: UnboundedSender<Cmd>,
    running: Cell<bool>,
    muted: Cell<bool>,
    deafened: Cell<bool>,
    want_key: Cell<bool>,
    backlog: Arc<AtomicUsize>,
    speaking: RefCell<HashMap<u32, f64>>,
    volumes: RefCell<HashMap<u32, f32>>,
    videos: RefCell<HashMap<(u32, u8), Arc<Mutex<Picture>>>>,
    error: RefCell<Option<String>>,
}

impl Shared {
    fn send(&self, kind: u8, flags: u8, seq: u32, chunk: &JsValue) {
        let size = get(chunk, "byteLength").as_f64().unwrap_or(0.0) as u32;
        let data = js_sys::Uint8Array::new_with_length(size);
        let Ok(copy) = get(chunk, "copyTo").dyn_into::<js_sys::Function>() else { return };
        if copy.call1(chunk, &data).is_err() {
            return;
        }
        let mut packet = Vec::with_capacity(HEAD + size as usize);
        packet.push(kind);
        packet.push(flags);
        packet.extend_from_slice(&seq.to_be_bytes());
        packet.extend_from_slice(&get(chunk, "timestamp").as_f64().unwrap_or(0.0).to_be_bytes());
        packet.extend(data.to_vec());
        self.backlog.fetch_add(packet.len(), Ordering::Relaxed);
        let _ = self.tx.send(Cmd::Media { packet, backlog: self.backlog.clone() });
    }

    fn picture(&self, key: (u32, u8)) -> Arc<Mutex<Picture>> {
        self.videos.borrow_mut().entry(key).or_insert_with(|| Arc::new(Mutex::new(Picture { width: 0, height: 0, rgba: vec![], version: 0 }))).clone()
    }

    fn fail(&self, text: &str) {
        *self.error.borrow_mut() = Some(text.into());
    }
}

fn now() -> f64 {
    js_sys::Date::now()
}

fn stop_tracks(stream: &MediaStream) {
    for track in stream.get_tracks().iter() {
        track.unchecked_into::<MediaStreamTrack>().stop();
    }
}

// ---------- микрофон ----------

struct Microphone {
    stream: MediaStream,
    processor: ScriptProcessorNode,
    encoder: AudioEncoder,
    _process: Closure<dyn FnMut(AudioProcessingEvent)>,
    _hooks: Hooks,
}

impl Drop for Microphone {
    fn drop(&mut self) {
        self.processor.set_onaudioprocess(None);
        let _ = self.processor.disconnect();
        stop_tracks(&self.stream);
        if self.encoder.state() != CodecState::Closed {
            let _ = self.encoder.close();
        }
    }
}

async fn microphone(shared: Rc<Shared>, context: AudioContext) -> Result<Microphone, JsValue> {
    let devices = web_sys::window().ok_or(JsValue::NULL)?.navigator().media_devices()?;
    let audio: js_sys::Object = object(&[("echoCancellation", JsValue::TRUE), ("noiseSuppression", JsValue::TRUE), ("autoGainControl", JsValue::TRUE)]);
    let constraints = object(&[("audio", audio.into())]);
    let stream: MediaStream = JsFuture::from(devices.get_user_media_with_constraints(&constraints)?).await?.unchecked_into();

    let sender = shared.clone();
    let mut seq = 0u32;
    let (init, hooks) = hooks(move |chunk, _| {
        sender.send(MIC, KEY, seq, &chunk);
        seq = seq.wrapping_add(1);
    });
    let encoder = AudioEncoder::new(&init)?;
    let rate = context.sample_rate();
    encoder.configure(&object(&[("codec", "opus".into()), ("sampleRate", rate.into()), ("numberOfChannels", 1.into()), ("bitrate", 40000.into())]))?;

    let source = context.create_media_stream_source(&stream)?;
    let processor = context.create_script_processor_with_buffer_size_and_number_of_input_channels_and_number_of_output_channels(2048, 1, 1)?;
    let (codec, mut queue, mut sent) = (encoder.clone(), Vec::<f32>::new(), 0u64);
    let process = Closure::<dyn FnMut(AudioProcessingEvent)>::new(move |event: AudioProcessingEvent| {
        let Ok(input) = event.input_buffer().and_then(|b| b.get_channel_data(0)) else { return };
        queue.extend(input);
        while queue.len() >= FRAME {
            let frame: Vec<f32> = queue.drain(..FRAME).collect();
            let timestamp = sent as f64 * 1_000_000.0 / rate as f64;
            sent += FRAME as u64;
            if shared.muted.get() {
                continue;
            }
            let level = (frame.iter().map(|s| s * s).sum::<f32>() / FRAME as f32).sqrt();
            if level > 0.012 {
                shared.speaking.borrow_mut().insert(shared.me, now());
            }
            let samples = js_sys::Float32Array::from(&frame[..]);
            let data = AudioData::new(&object(&[
                ("format", "f32-planar".into()),
                ("sampleRate", rate.into()),
                ("numberOfFrames", (FRAME as u32).into()),
                ("numberOfChannels", 1.into()),
                ("timestamp", timestamp.into()),
                ("data", samples.into()),
            ]));
            if let Ok(data) = data {
                let _ = codec.encode(&data);
                data.close();
            }
        }
    });
    processor.set_onaudioprocess(Some(process.as_ref().unchecked_ref()));
    source.connect_with_audio_node(&processor)?;
    // без выхода обработчик не вызывается; сам он ничего не проигрывает
    processor.connect_with_audio_node(&context.destination())?;
    Ok(Microphone { stream, processor, encoder, _process: process, _hooks: hooks })
}

// ---------- камера и экран ----------

struct Capture {
    stop: Rc<Cell<bool>>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.set(true);
    }
}

async fn open_video(kind: u8) -> Result<MediaStream, JsValue> {
    let devices = web_sys::window().ok_or(JsValue::NULL)?.navigator().media_devices()?;
    let promise = if kind == SCREEN {
        devices.get_display_media()?
    } else {
        let video: js_sys::Object = object(&[("width", 640.into()), ("height", 480.into()), ("facingMode", "user".into())]);
        devices.get_user_media_with_constraints(&object(&[("video", video.into())]))?
    };
    Ok(JsFuture::from(promise).await?.unchecked_into())
}

/// Кадры снимаются с <video> по таймеру: так работает в любом браузере с WebCodecs.
async fn film(shared: Rc<Shared>, kind: u8, stop: Rc<Cell<bool>>) -> Result<(), JsValue> {
    let stream = open_video(kind).await?;
    let document = web_sys::window().and_then(|w| w.document()).ok_or(JsValue::NULL)?;
    let video: HtmlVideoElement = document.create_element("video")?.unchecked_into();
    video.set_muted(true);
    let _ = video.set_attribute("playsinline", "");
    video.set_src_object(Some(&stream));
    let _ = video.play();

    let sender = shared.clone();
    let (mut seq, mut color) = (0u32, 0u8);
    let (init, _hooks) = hooks(move |chunk, meta| {
        let space = get(&get(&meta, "decoderConfig"), "colorSpace");
        if space.is_object() {
            color = if get(&space, "fullRange").as_bool() == Some(true) { FULL_RANGE } else { 0 };
            if get(&space, "matrix").as_string().as_deref() == Some("smpte170m") {
                color |= BT601;
            }
        }
        let key = if get(&chunk, "type").as_string().as_deref() == Some("key") { KEY } else { 0 };
        sender.send(kind, key | color, seq, &chunk);
        seq = seq.wrapping_add(1);
    });
    let encoder = VideoEncoder::new(&init)?;
    let own = (kind == CAMERA).then(|| Canvas::new()).flatten();
    let (mut size, mut key_at) = ((0, 0), 0.0);
    let ended = || stream.get_tracks().iter().any(|t| get(&t, "readyState").as_string().as_deref() == Some("ended"));
    while !stop.get() && shared.running.get() && !ended() {
        rt::sleep(Duration::from_millis(66)).await;
        let (width, height) = (video.video_width() & !1, video.video_height() & !1);
        if width == 0 || height == 0 {
            continue;
        }
        if let Some(canvas) = &own {
            canvas.fit(width, height);
            if canvas.context.draw_image_with_html_video_element(&video, 0.0, 0.0).is_ok() {
                canvas.publish(&shared.picture((shared.me, CAMERA)));
            }
        }
        if encoder.encode_queue_size() > 2 || shared.backlog.load(Ordering::Relaxed) > 1024 * 1024 {
            continue;
        }
        if size != (width, height) {
            size = (width, height);
            key_at = 0.0;
            let bitrate = if kind == SCREEN { 2_000_000 } else { 700_000 };
            encoder.configure(&object(&[("codec", "vp8".into()), ("width", width.into()), ("height", height.into()), ("bitrate", bitrate.into()), ("framerate", 15.into()), ("latencyMode", "realtime".into())]))?;
        }
        let key = shared.want_key.replace(false) || now() - key_at > 2000.0;
        if key {
            key_at = now();
        }
        let frame = VideoFrame::new_with_html_video_element_and_video_frame_init(&video, &object(&[("timestamp", (now() * 1000.0).into())]))?;
        let _ = encoder.encode_with_options(&frame, &object(&[("keyFrame", key.into())]));
        frame.close();
    }
    let _ = encoder.close();
    stop_tracks(&stream);
    video.set_src_object(None);
    if kind == CAMERA {
        shared.videos.borrow_mut().remove(&(shared.me, CAMERA));
    }
    Ok(())
}

// ---------- приём ----------

struct Speaker {
    decoder: AudioDecoder,
    gain: GainNode,
    channels: u8,
    _hooks: Hooks,
}

impl Drop for Speaker {
    fn drop(&mut self) {
        if self.decoder.state() != CodecState::Closed {
            let _ = self.decoder.close();
        }
        let _ = self.gain.disconnect();
    }
}

fn speaker(shared: &Rc<Shared>, context: &AudioContext, user: u32, channels: u8) -> Option<Speaker> {
    let gain = context.create_gain().ok()?;
    gain.connect_with_audio_node(&context.destination()).ok()?;
    let (shared, context, out) = (shared.clone(), context.clone(), gain.clone());
    let mut play_at = 0.0;
    let (init, hooks) = hooks(move |data, _| {
        let data: AudioData = data.unchecked_into();
        let at = context.current_time();
        if play_at < at {
            play_at = at + 0.1; // запас перед проигрыванием
        }
        let (count, frames, rate) = (data.number_of_channels(), data.number_of_frames(), data.sample_rate());
        // накопилось больше 0,6 с — пропускаем, чтобы задержка не росла
        if play_at - at <= 0.6 && !shared.deafened.get() {
            if let Ok(buffer) = context.create_buffer(count, frames, rate) {
                for channel in 0..count {
                    let samples = js_sys::Float32Array::new_with_length(frames);
                    let options: JsValue = object(&[("planeIndex", channel.into()), ("format", "f32-planar".into())]);
                    let Ok(copy) = get(&data, "copyTo").dyn_into::<js_sys::Function>() else { break };
                    if copy.call2(&data, &samples, &options).is_err() {
                        break;
                    }
                    let samples = samples.to_vec();
                    if channel == 0 && (samples.iter().map(|s| s * s).sum::<f32>() / frames.max(1) as f32).sqrt() > 0.012 {
                        shared.speaking.borrow_mut().insert(user, now());
                    }
                    let _ = buffer.copy_to_channel(&samples, channel as i32);
                }
                if let Ok(source) = context.create_buffer_source() {
                    source.set_buffer(Some(&buffer));
                    if source.connect_with_audio_node(&out).is_ok() && source.start_with_when(play_at).is_ok() {
                        play_at += buffer.duration();
                    }
                }
            }
        }
        data.close();
    });
    let decoder = AudioDecoder::new(&init).ok()?;
    decoder.configure(&object(&[("codec", "opus".into()), ("sampleRate", 48000.into()), ("numberOfChannels", channels.into())])).ok()?;
    Some(Speaker { decoder, gain, channels, _hooks: hooks })
}

struct Screen {
    decoder: VideoDecoder,
    color: u8,
    last: u32,
    broken: bool,
    _hooks: Hooks,
}

impl Drop for Screen {
    fn drop(&mut self) {
        if self.decoder.state() != CodecState::Closed {
            let _ = self.decoder.close();
        }
    }
}

fn screen(shared: &Rc<Shared>, key: (u32, u8), color: u8) -> Option<Screen> {
    let picture = shared.picture(key);
    let canvas = Canvas::new()?;
    let (init, hooks) = hooks(move |frame, _| {
        let frame: VideoFrame = frame.unchecked_into();
        canvas.fit(frame.display_width(), frame.display_height());
        if canvas.context.draw_image_with_video_frame(&frame, 0.0, 0.0).is_ok() {
            canvas.publish(&picture);
        }
        frame.close();
    });
    let decoder = VideoDecoder::new(&init).ok()?;
    let space: js_sys::Object = object(&[
        ("primaries", "bt709".into()),
        ("transfer", "iec61966-2-1".into()),
        ("matrix", if color & BT601 != 0 { "smpte170m" } else { "bt709" }.into()),
        ("fullRange", (color & FULL_RANGE != 0).into()),
    ]);
    decoder.configure(&object(&[("codec", "vp8".into()), ("optimizeForLatency", JsValue::TRUE), ("colorSpace", space.into())])).ok()?;
    Some(Screen { decoder, color, last: 0, broken: false, _hooks: hooks })
}

#[derive(Default)]
struct Players {
    speakers: HashMap<(u32, u8), Speaker>,
    screens: HashMap<(u32, u8), Screen>,
}

impl Players {
    /// Кадр от сервера: номер отправителя, вид, флаги, номер кадра, время и данные.
    fn push(&mut self, shared: &Rc<Shared>, context: &AudioContext, bytes: &[u8]) {
        if bytes.len() <= 4 + HEAD {
            return;
        }
        let user = u32::from_be_bytes(bytes[0..4].try_into().unwrap());
        let (kind, flags) = (bytes[4], bytes[5]);
        let seq = u32::from_be_bytes(bytes[6..10].try_into().unwrap());
        let timestamp = f64::from_be_bytes(bytes[10..18].try_into().unwrap());
        let data = js_sys::Uint8Array::from(&bytes[4 + HEAD..]);
        let key = (user, kind);
        match kind {
            MIC | SCREEN_AUDIO => {
                let channels = if flags & STEREO != 0 { 2 } else { 1 };
                if self.speakers.get(&key).map_or(true, |s| s.channels != channels || s.decoder.state() == CodecState::Closed) {
                    let Some(speaker) = speaker(shared, context, user, channels) else { return };
                    self.speakers.insert(key, speaker);
                }
                let speaker = &self.speakers[&key];
                speaker.gain.gain().set_value(shared.volumes.borrow().get(&user).copied().unwrap_or(1.0));
                if let Ok(chunk) = EncodedAudioChunk::new(&object(&[("type", "key".into()), ("timestamp", timestamp.into()), ("data", data.into())])) {
                    let _ = speaker.decoder.decode(&chunk);
                }
            }
            SCREEN | CAMERA => {
                let is_key = flags & KEY != 0;
                let color = flags & (FULL_RANGE | BT601);
                // сервер мог выбросить кадры: без них картинка рассыплется, ждём ключевой
                if !is_key {
                    match self.screens.get_mut(&key) {
                        Some(s) if !s.broken && seq == s.last.wrapping_add(1) => {}
                        Some(s) => {
                            s.broken = true;
                            return;
                        }
                        None => return,
                    }
                } else if self.screens.get(&key).map_or(true, |s| s.color != color || s.decoder.state() == CodecState::Closed) {
                    let Some(screen) = screen(shared, key, color) else { return };
                    self.screens.insert(key, screen);
                }
                let Some(screen) = self.screens.get_mut(&key) else { return };
                screen.broken = false;
                screen.last = seq;
                let kind = if is_key { "key" } else { "delta" };
                if let Ok(chunk) = EncodedVideoChunk::new(&object(&[("type", kind.into()), ("timestamp", timestamp.into()), ("data", data.into())])) {
                    let _ = screen.decoder.decode(&chunk);
                }
            }
            _ => {}
        }
    }
}

// ---------- звонок ----------

pub struct Call {
    pub channel_id: i64,
    shared: Rc<Shared>,
    context: Option<AudioContext>,
    microphone: Rc<RefCell<Option<Microphone>>>,
    players: Rc<RefCell<Players>>,
    listening: Cell<u32>,
    listener: Rc<Cell<u32>>,
    screen: RefCell<Option<Capture>>,
    camera: RefCell<Option<Capture>>,
}

impl Call {
    pub fn start(channel_id: i64, me: i64, tx: UnboundedSender<Cmd>) -> Call {
        let shared = Rc::new(Shared {
            me: me as u32,
            tx,
            running: Cell::new(true),
            muted: Cell::new(false),
            deafened: Cell::new(false),
            want_key: Cell::new(true),
            backlog: Arc::new(AtomicUsize::new(0)),
            speaking: Default::default(),
            volumes: Default::default(),
            videos: Default::default(),
            error: Default::default(),
        });
        let options = web_sys::AudioContextOptions::new();
        options.set_sample_rate(RATE);
        let context = AudioContext::new_with_context_options(&options).ok();
        let call = Call {
            channel_id,
            shared,
            context,
            microphone: Default::default(),
            players: Default::default(),
            listening: Cell::new(0),
            listener: Default::default(),
            screen: Default::default(),
            camera: Default::default(),
        };
        if get(&js_sys::global(), "AudioEncoder").is_undefined() {
            call.shared.fail("Этот браузер не умеет звонить. Обновите его или откройте программу");
        } else if let Some(context) = call.context.clone() {
            let _ = context.resume();
            let (shared, slot) = (call.shared.clone(), call.microphone.clone());
            spawn_local(async move {
                match microphone(shared.clone(), context).await {
                    Ok(microphone) if shared.running.get() => *slot.borrow_mut() = Some(microphone),
                    Ok(_) => {}
                    Err(_) => shared.fail("Нет доступа к микрофону: вас не слышно. Разрешите его в настройках браузера"),
                }
            });
        }
        call.listen();
        call
    }

    /// Просит чужие кадры и разбирает их, пока звонок жив или не заменён новым приёмником.
    fn listen(&self) {
        let (route, frames) = std::sync::mpsc::channel::<Vec<u8>>();
        let _ = self.shared.tx.send(Cmd::Voice { channel_id: Some(self.channel_id), route: Some(route) });
        let Some(context) = self.context.clone() else { return };
        self.listening.set(self.listening.get() + 1);
        let generation = self.listening.get();
        self.listener.set(generation);
        let (shared, players, listener) = (self.shared.clone(), self.players.clone(), self.listener.clone());
        spawn_local(async move {
            while shared.running.get() && listener.get() == generation {
                while let Ok(bytes) = frames.try_recv() {
                    players.borrow_mut().push(&shared, &context, &bytes);
                }
                rt::sleep(Duration::from_millis(15)).await;
            }
        });
    }

    pub fn reattach(&self) {
        self.listen();
        self.shared.want_key.set(true);
    }
    pub fn set_volume(&self, user_id: i64, volume: f32) {
        self.shared.volumes.borrow_mut().insert(user_id as u32, volume.clamp(0.0, 2.0));
    }
    pub fn volume(&self, user_id: i64) -> f32 {
        self.shared.volumes.borrow().get(&(user_id as u32)).copied().unwrap_or(1.0)
    }
    /// Шум убирает сам браузер.
    pub fn set_denoise(&self, _on: bool) {}
    pub fn muted(&self) -> bool {
        self.shared.muted.get()
    }
    pub fn deafened(&self) -> bool {
        self.shared.deafened.get()
    }
    pub fn set_muted(&self, on: bool) {
        self.shared.muted.set(on);
    }
    pub fn set_deafened(&self, on: bool) {
        self.shared.deafened.set(on);
    }
    pub fn sharing(&self) -> bool {
        self.screen.borrow().as_ref().map_or(false, |c| !c.stop.get())
    }
    pub fn request_key(&self) {
        self.shared.want_key.set(true);
    }
    pub fn camera(&self) -> bool {
        self.camera.borrow().as_ref().map_or(false, |c| !c.stop.get())
    }

    fn capture(&self, kind: u8, failed: &'static str) -> Capture {
        let stop = Rc::new(Cell::new(false));
        let (shared, flag) = (self.shared.clone(), stop.clone());
        shared.want_key.set(true);
        spawn_local(async move {
            if film(shared.clone(), kind, flag.clone()).await.is_err() {
                shared.fail(failed);
            }
            flag.set(true); // остановили из самого браузера или не открылось
        });
        Capture { stop }
    }

    pub fn start_camera(&self) {
        *self.camera.borrow_mut() = Some(self.capture(CAMERA, "Камера не открылась. Разрешите её в настройках браузера"));
    }
    pub fn stop_camera(&self) {
        *self.camera.borrow_mut() = None;
    }
    pub fn speaking(&self, user_id: i64) -> bool {
        self.shared.speaking.borrow().get(&(user_id as u32)).map_or(false, |at| now() - at < 350.0)
    }
    pub fn take_error(&self) -> Option<String> {
        self.shared.error.borrow_mut().take()
    }
    pub fn videos(&self) -> Vec<(u32, u8, Arc<Mutex<Picture>>)> {
        let mut list: Vec<_> = self.shared.videos.borrow().iter().map(|((u, k), p)| (*u, *k, p.clone())).collect();
        list.sort_by_key(|(u, k, _)| (*u, *k));
        list
    }
    pub fn forget(&self, user_ids: &[i64]) {
        self.shared.videos.borrow_mut().retain(|(u, _), _| user_ids.contains(&(*u as i64)));
        let mut players = self.players.borrow_mut();
        players.speakers.retain(|(u, _), _| user_ids.contains(&(*u as i64)));
        players.screens.retain(|(u, _), _| user_ids.contains(&(*u as i64)));
    }
    pub fn start_screen(&self, _source: Source, _sound: bool) {
        *self.screen.borrow_mut() = Some(self.capture(SCREEN, "Показ экрана не начался"));
    }
    pub fn stop_screen(&self) {
        *self.screen.borrow_mut() = None;
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        self.shared.running.set(false);
        self.microphone.borrow_mut().take();
        self.screen.borrow_mut().take();
        self.camera.borrow_mut().take();
        self.players.borrow_mut().speakers.clear();
        self.players.borrow_mut().screens.clear();
        if let Some(context) = &self.context {
            let _ = context.close();
        }
        let _ = self.shared.tx.send(Cmd::Voice { channel_id: None, route: None });
    }
}

pub fn sources() -> Vec<Source> {
    if get(&js_sys::global(), "VideoEncoder").is_undefined() {
        return vec![];
    }
    vec![Source { label: "Выбрать экран или окно".into() }]
}

/// Двойной гудок раз в две секунды, пока не выставят флаг остановки.
pub fn ring() -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    spawn_local(async move {
        let Ok(context) = AudioContext::new() else { return };
        let _ = context.resume();
        while !flag.load(Ordering::Relaxed) {
            for (from, to) in [(0.0, 0.18), (0.30, 0.48)] {
                let (Ok(tone), Ok(gain)) = (context.create_oscillator(), context.create_gain()) else { break };
                gain.gain().set_value(0.12);
                tone.frequency().set_value(880.0);
                let _ = tone.connect_with_audio_node(&gain);
                let _ = gain.connect_with_audio_node(&context.destination());
                let at = context.current_time();
                let _ = tone.start_with_when(at + from);
                let _ = tone.stop_with_when(at + to);
            }
            for _ in 0..20 {
                if flag.load(Ordering::Relaxed) {
                    break;
                }
                rt::sleep(Duration::from_millis(100)).await;
            }
        }
        let _ = context.close();
    });
    stop
}

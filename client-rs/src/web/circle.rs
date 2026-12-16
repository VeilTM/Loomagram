//! Кружки в браузере: запись — тем же MediaRecorder, что и голосовые, картинка — через <video> и холст.
use crate::voice_note::{self, Clip};
use std::{cell::{Cell, RefCell}, rc::Rc, sync::Arc};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, HtmlVideoElement};

const SIZE: u32 = 384;
const MAX_SECONDS: f32 = 60.0;

pub struct CircleNote {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    pub name: &'static str,
    pub duration: u32,
}

pub struct Image {
    pub size: usize,
    pub rgba: Vec<u8>,
    pub version: u64,
}

/// <video> и холст, на котором из кадра вырезается середина квадратом.
struct Screen {
    video: HtmlVideoElement,
    context: CanvasRenderingContext2d,
    version: Cell<u64>,
}

impl Screen {
    fn new(muted: bool) -> Option<Screen> {
        let document = web_sys::window()?.document()?;
        let video: HtmlVideoElement = document.create_element("video").ok()?.unchecked_into();
        video.set_muted(muted);
        let _ = video.set_attribute("playsinline", "");
        video.set_preload("auto");
        let canvas: HtmlCanvasElement = document.create_element("canvas").ok()?.unchecked_into();
        canvas.set_width(SIZE);
        canvas.set_height(SIZE);
        let context = canvas.get_context("2d").ok()??.unchecked_into();
        Some(Screen { video, context, version: Cell::new(0) })
    }

    fn grab(&self) -> Option<Arc<Image>> {
        let (w, h) = (self.video.video_width() as f64, self.video.video_height() as f64);
        if self.video.ready_state() < 2 || w == 0.0 {
            return None;
        }
        let side = w.min(h);
        let out = SIZE as f64;
        self.context
            .draw_image_with_html_video_element_and_sw_and_sh_and_dx_and_dy_and_dw_and_dh(&self.video, (w - side) / 2.0, (h - side) / 2.0, side, side, 0.0, 0.0, out, out)
            .ok()?;
        let data = self.context.get_image_data(0, 0, SIZE as i32, SIZE as i32).ok()?;
        self.version.set(self.version.get() + 1);
        Some(Arc::new(Image { size: SIZE as usize, rgba: data.data().0, version: self.version.get() }))
    }
}

pub struct Recorder {
    inner: voice_note::Recorder,
    screen: Option<Screen>,
    shown: RefCell<bool>,
}

impl Recorder {
    pub fn start() -> Recorder {
        Recorder { inner: voice_note::Recorder::capture(true), screen: Screen::new(true), shown: RefCell::new(false) }
    }
    pub fn seconds(&self) -> f32 {
        self.inner.seconds()
    }
    pub fn full(&self) -> bool {
        self.seconds() >= MAX_SECONDS
    }
    pub fn preview(&self) -> Option<Arc<Image>> {
        let screen = self.screen.as_ref()?;
        if !*self.shown.borrow() {
            let stream = self.inner.stream()?;
            screen.video.set_src_object(Some(&stream));
            let _ = screen.video.play();
            *self.shown.borrow_mut() = true;
        }
        screen.grab()
    }
    pub fn take_error(&self) -> Option<String> {
        self.inner.take_error()
    }
    pub fn finish(self, done: impl FnOnce(Result<CircleNote, String>) + 'static) {
        if let Some(screen) = &self.screen {
            screen.video.set_src_object(None);
        }
        self.inner.finish(move |note| done(note.map(|n| CircleNote { bytes: n.bytes, mime: n.mime, name: n.name, duration: n.duration.min(MAX_SECONDS as u32) })));
    }
}

#[derive(Clone)]
pub struct Movie(Rc<Clip>);

impl Movie {
    pub fn decode(bytes: &[u8]) -> Result<Movie, String> {
        Clip::blob(bytes, "video/webm").map(|clip| Movie(Rc::new(clip)))
    }
    pub fn seconds(&self) -> f32 {
        0.0
    }
    /// Браузер отдаёт кадры только после загрузки: пока не играет, показываем заглушку.
    pub fn first_frame(&self) -> Option<Arc<Image>> {
        None
    }
}

pub struct Player {
    screen: Option<Screen>,
    error: Option<String>,
    _movie: Movie,
}

impl Player {
    pub fn new(movie: Movie) -> Player {
        let screen = Screen::new(false);
        let error = screen.is_none().then(|| JsValue::NULL).map(|_| "Браузер не смог проиграть кружок".to_string());
        if let Some(screen) = &screen {
            screen.video.set_src(movie.0.url());
        }
        Player { screen, error, _movie: movie }
    }
    pub fn play(&mut self) {
        if let Some(screen) = &self.screen {
            let _ = screen.video.play();
        }
    }
    pub fn pause(&mut self) {
        if let Some(screen) = &self.screen {
            let _ = screen.video.pause();
        }
    }
    pub fn playing(&mut self) -> bool {
        self.screen.as_ref().map_or(false, |s| !s.video.paused() && !s.video.ended())
    }
    pub fn position(&mut self) -> f32 {
        self.screen.as_ref().filter(|s| !s.video.ended()).map_or(0.0, |s| s.video.current_time() as f32)
    }
    pub fn frame(&mut self) -> Option<Arc<Image>> {
        self.screen.as_ref()?.grab()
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

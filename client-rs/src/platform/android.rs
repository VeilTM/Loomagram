//! Android: всё, чего нет в Rust, делает MainActivity.java; здесь вызовы к ней и ответы от неё.
use eframe::egui;
use jni::{
    objects::{GlobalRef, JByteArray, JClass, JObject, JString, JValue},
    sys::jint,
    JNIEnv, JavaVM,
};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        Mutex, OnceLock,
    },
};
use winit::platform::android::activity::AndroidApp;

struct Java {
    vm: JavaVM,
    activity: GlobalRef,
}

static JAVA: OnceLock<Java> = OnceLock::new();
static CTX: OnceLock<egui::Context> = OnceLock::new();
static INPUT: Mutex<Vec<egui::Event>> = Mutex::new(Vec::new());
static PICKED: Mutex<Option<PathBuf>> = Mutex::new(None);
static OPEN: Mutex<Option<String>> = Mutex::new(None);
static PUSH: Mutex<Option<Option<(String, String)>>> = Mutex::new(None);
static BACK: AtomicBool = AtomicBool::new(false);
static KEYBOARD: AtomicBool = AtomicBool::new(false);
/// Последний кадр камеры: I420, ширина, высота, на сколько градусов повернуть по часовой стрелке.
static FRAME: Mutex<Option<(Vec<u8>, usize, usize, i32)>> = Mutex::new(None);

pub fn init(app: &AndroidApp) {
    // при пересоздании окна android_main может вызваться снова в том же процессе
    let Ok(vm) = (unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }) else { return };
    let activity = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
    let global = vm.attach_current_thread_permanently().ok().and_then(|env| env.new_global_ref(&activity).ok());
    if let Some(activity) = global {
        let _ = JAVA.set(Java { vm, activity });
    }
}

pub fn attach(ctx: &egui::Context) {
    let _ = CTX.set(ctx.clone());
}

fn repaint() {
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

fn with<T>(f: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<T>) -> Option<T> {
    let java = JAVA.get()?;
    let mut env = java.vm.attach_current_thread_permanently().ok()?;
    let result = env.with_local_frame(16, |env| f(env, java.activity.as_obj()));
    if result.is_err() {
        let _ = env.exception_clear();
    }
    result.ok()
}

fn call(method: &str) {
    with(|env, activity| env.call_method(activity, method, "()V", &[]).map(|_| ()));
}

fn call_strings(method: &str, args: &[&str]) {
    with(|env, activity| {
        let strings: Vec<JString> = args.iter().map(|a| env.new_string(a)).collect::<Result<_, _>>()?;
        let signature = format!("({})V", "Ljava/lang/String;".repeat(args.len()));
        let values: Vec<JValue> = strings.iter().map(|s| JValue::Object(s)).collect();
        env.call_method(activity, method, signature, &values).map(|_| ())
    });
}

pub fn copy(text: &str) -> bool {
    call_strings("copy", &[text]);
    true
}

pub fn notify(title: &str, body: &str) {
    // включена служба: то же самое покажет она
    if PUSH.lock().unwrap().as_ref().map_or(false, |p| p.is_some()) {
        return;
    }
    call_strings("notifyUser", &[title, body]);
}

pub fn open_url(url: &str) {
    call_strings("openUrl", &[url]);
}

/// Включает службу уведомлений с этим адресом и ключом входа или выключает её. Зовётся каждый кадр.
pub fn push_service(session: Option<(String, String)>) {
    let mut now = PUSH.lock().unwrap();
    if now.as_ref() != Some(&session) {
        let (url, token) = session.clone().unwrap_or_default();
        call_strings("pushService", &[&url, &token]);
        *now = Some(session);
    }
}

/// Адрес из уведомления, на которое нажали.
pub fn take_open() -> Option<String> {
    OPEN.lock().unwrap().take()
}

pub fn share(text: &str) {
    call_strings("share", &[text]);
}

/// Ролики (адрес, подпись) во весь экран, начиная с `index`.
pub fn play(clips: &[(String, String)], index: usize) {
    let join = |pick: fn(&(String, String)) -> &String| clips.iter().map(|c| pick(c).replace('\n', " ")).collect::<Vec<_>>().join("\n");
    call_strings("play", &[&join(|c| &c.0), &join(|c| &c.1), &index.to_string()]);
}

pub fn pick_file() {
    call("pickFile");
}

pub fn take_picked() -> Option<PathBuf> {
    PICKED.lock().unwrap().take()
}

/// Файл кладётся в «Загрузки».
pub fn save_file(name: &str, bytes: &[u8]) -> Option<bool> {
    Some(
        with(|env, activity| {
            let name = env.new_string(name)?;
            let data = env.byte_array_from_slice(bytes)?;
            env.call_method(activity, "saveFile", "(Ljava/lang/String;[B)Z", &[JValue::Object(&name), JValue::Object(&data)])?.z()
        })
        .unwrap_or(false),
    )
}

/// Спрашивает про микрофон и уведомления один раз за запуск, уже после входа в аккаунт.
pub fn ask_permissions_once() {
    static ASKED: AtomicBool = AtomicBool::new(false);
    if !ASKED.swap(true, Ordering::Relaxed) {
        ask_permissions(false);
    }
}

/// Спрашивает у человека доступ к микрофону и уведомлениям; `camera` — ещё и к камере.
pub fn ask_permissions(camera: bool) {
    with(|env, activity| env.call_method(activity, "askPermissions", "(Z)V", &[JValue::Bool(camera as u8)]).map(|_| ()));
}

pub fn start_camera() {
    FRAME.lock().unwrap().take();
    call("startCamera");
}

pub fn stop_camera() {
    call("stopCamera");
}

pub fn take_frame() -> Option<(Vec<u8>, usize, usize, i32)> {
    FRAME.lock().unwrap().take()
}

/// Пока идёт звонок, держит службу: без неё Android отрезает сеть и микрофон у свёрнутого приложения.
pub fn keep_alive(call: bool, camera: bool) {
    static STATE: AtomicU8 = AtomicU8::new(0);
    let state = if call { 1 + camera as u8 } else { 0 };
    if STATE.swap(state, Ordering::Relaxed) != state {
        with(|env, activity| env.call_method(activity, "callService", "(ZZ)V", &[JValue::Bool(call as u8), JValue::Bool(camera as u8)]).map(|_| ()));
    }
}

/// Приложение уходит в фон (кнопка «Назад», когда закрывать нечего).
pub fn background() {
    call("background");
}

pub fn take_back() -> bool {
    BACK.swap(false, Ordering::Relaxed)
}

/// Отдаёт egui всё, что набрали на экранной клавиатуре с прошлого кадра.
pub fn feed_input(raw: &mut egui::RawInput) {
    // winit на Android тему телефона не сообщает
    raw.system_theme = with(|env, activity| {
        let resources = env.call_method(activity, "getResources", "()Landroid/content/res/Resources;", &[])?.l()?;
        let config = env.call_method(&resources, "getConfiguration", "()Landroid/content/res/Configuration;", &[])?.l()?;
        let night = env.get_field(&config, "uiMode", "I")?.i()? & 0x30 == 0x20;
        Ok(if night { egui::Theme::Dark } else { egui::Theme::Light })
    });
    raw.events.append(&mut INPUT.lock().unwrap());
}

/// Показывает клавиатуру, когда в поле стоит курсор, и убирает, когда его нет.
pub fn sync_keyboard(ctx: &egui::Context) {
    // winit сам открывает клавиатуру для слоя отрисовки, а набирать в него нельзя: не даём ему это делать
    ctx.output_mut(|o| o.ime = None);
    let wanted = ctx.wants_keyboard_input();
    let tapped = wanted && ctx.input(|i| i.pointer.any_click());
    if KEYBOARD.swap(wanted, Ordering::Relaxed) != wanted || tapped {
        with(|env, activity| env.call_method(activity, "keyboard", "(Z)V", &[JValue::Bool(wanted as u8)]).map(|_| ()));
    }
}

pub fn press_escape() {
    INPUT.lock().unwrap().extend(key(egui::Key::Escape));
    repaint();
}

fn key(key: egui::Key) -> [egui::Event; 2] {
    let event = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    [event(true), event(false)]
}

#[no_mangle]
pub extern "system" fn Java_app_vibegram_mobile_MainActivity_nativeEdit(mut env: JNIEnv, _class: JClass, deleted: jint, inserted: JString) {
    let inserted: String = env.get_string(&inserted).map(Into::into).unwrap_or_default();
    let mut input = INPUT.lock().unwrap();
    for _ in 0..deleted {
        input.extend(key(egui::Key::Backspace));
    }
    for (i, line) in inserted.split('\n').enumerate() {
        if i > 0 {
            input.extend(key(egui::Key::Enter));
        }
        if !line.is_empty() {
            input.push(egui::Event::Text(line.to_string()));
        }
    }
    drop(input);
    repaint();
}

#[no_mangle]
pub extern "system" fn Java_app_vibegram_mobile_MainActivity_nativeBack(_env: JNIEnv, _class: JClass) {
    BACK.store(true, Ordering::Relaxed);
    repaint();
}

#[no_mangle]
pub extern "system" fn Java_app_vibegram_mobile_MainActivity_nativeOpen(mut env: JNIEnv, _class: JClass, url: JString) {
    if let Ok(url) = env.get_string(&url) {
        *OPEN.lock().unwrap() = Some(url.into());
        repaint();
    }
}

#[no_mangle]
pub extern "system" fn Java_app_vibegram_mobile_MainActivity_nativeFile(mut env: JNIEnv, _class: JClass, path: JString) {
    if let Ok(path) = env.get_string(&path) {
        *PICKED.lock().unwrap() = Some(PathBuf::from(String::from(path)));
        repaint();
    }
}

#[no_mangle]
pub extern "system" fn Java_app_vibegram_mobile_MainActivity_nativeFrame(env: JNIEnv, _class: JClass, data: JByteArray, width: jint, height: jint, rotation: jint) {
    if let Ok(bytes) = env.convert_byte_array(&data) {
        *FRAME.lock().unwrap() = Some((bytes, width as usize, height as usize, rotation));
    }
}

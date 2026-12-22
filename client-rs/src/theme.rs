//! Палитра Loomagram, тёмная и светлая: плоские поверхности, граница 1 px и одна акцентная краска.
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, Rounding, Stroke, Style, Visuals};

/// Цвета темы. Значения те же, что в веб-версии (src/renderer/css/base.css).
pub struct Palette {
    pub canvas: Color32,
    pub deep: Color32,
    pub main: Color32,
    pub side: Color32,
    pub raised: Color32,
    pub hover: Color32,
    pub line: Color32,
    pub line_strong: Color32,
    pub text: Color32,
    pub soft: Color32,
    pub muted: Color32,
    /// Заливка главной кнопки и счётчика; для ссылок и активной вкладки — accent_text.
    pub accent: Color32,
    pub accent_ink: Color32,
    pub accent_text: Color32,
    /// Своё облачко: фон, граница, время.
    pub own: Color32,
    pub own_line: Color32,
    pub own_meta: Color32,
    pub online: Color32,
    pub danger: Color32,
}

const DARK: Palette = Palette {
    canvas: Color32::from_rgb(0x0c, 0x0d, 0x0f),
    deep: Color32::from_rgb(0x0c, 0x0d, 0x0f),
    main: Color32::from_rgb(0x0f, 0x10, 0x12),
    side: Color32::from_rgb(0x12, 0x13, 0x16),
    raised: Color32::from_rgb(0x19, 0x1b, 0x1f),
    hover: Color32::from_rgb(0x1f, 0x21, 0x26),
    line: Color32::from_rgb(0x26, 0x28, 0x2d),
    line_strong: Color32::from_rgb(0x38, 0x3b, 0x42),
    text: Color32::from_rgb(0xec, 0xec, 0xee),
    soft: Color32::from_rgb(0xb8, 0xbb, 0xc2),
    muted: Color32::from_rgb(0x86, 0x8a, 0x93),
    accent: Color32::from_rgb(0x4a, 0x76, 0x9f),
    accent_ink: Color32::from_rgb(0xff, 0xff, 0xff),
    accent_text: Color32::from_rgb(0x8d, 0xb1, 0xd6),
    own: Color32::from_rgb(0x1c, 0x28, 0x33),
    own_line: Color32::from_rgb(0x2a, 0x3a, 0x49),
    own_meta: Color32::from_rgb(0x8d, 0xa3, 0xb8),
    online: Color32::from_rgb(0x5f, 0xa3, 0x7c),
    danger: Color32::from_rgb(0xd4, 0x65, 0x5f),
};

const LIGHT: Palette = Palette {
    canvas: Color32::from_rgb(0xf4, 0xf4, 0xf6),
    deep: Color32::from_rgb(0xf4, 0xf4, 0xf6),
    main: Color32::from_rgb(0xfa, 0xfa, 0xfb),
    side: Color32::from_rgb(0xff, 0xff, 0xff),
    raised: Color32::from_rgb(0xf1, 0xf1, 0xf3),
    hover: Color32::from_rgb(0xe9, 0xe9, 0xec),
    line: Color32::from_rgb(0xe2, 0xe3, 0xe6),
    line_strong: Color32::from_rgb(0xcd, 0xd0, 0xd5),
    text: Color32::from_rgb(0x17, 0x18, 0x1a),
    soft: Color32::from_rgb(0x45, 0x48, 0x4e),
    muted: Color32::from_rgb(0x67, 0x6b, 0x73),
    accent: Color32::from_rgb(0x3f, 0x6c, 0x96),
    accent_ink: Color32::from_rgb(0xff, 0xff, 0xff),
    accent_text: Color32::from_rgb(0x33, 0x60, 0x89),
    own: Color32::from_rgb(0xe6, 0xee, 0xf6),
    own_line: Color32::from_rgb(0xcf, 0xde, 0xed),
    own_meta: Color32::from_rgb(0x56, 0x72, 0x8c),
    online: Color32::from_rgb(0x2f, 0x7d, 0x52),
    danger: Color32::from_rgb(0xb9, 0x3a, 0x34),
};

static LIGHT_ON: AtomicBool = AtomicBool::new(false);

/// Цвета выбранной сейчас темы.
pub fn c() -> &'static Palette {
    if light() { &LIGHT } else { &DARK }
}

pub fn light() -> bool {
    LIGHT_ON.load(Ordering::Relaxed)
}

/// Тема из настроек: 0 — тёмная, 1 — светлая, 2 — как в системе. Зовётся каждый кадр.
pub fn follow(ctx: &egui::Context, choice: u8) {
    let system = || ctx.input(|i| i.raw.system_theme) == Some(egui::Theme::Light);
    let want = choice == 1 || (choice == 2 && system());
    if LIGHT_ON.swap(want, Ordering::Relaxed) != want {
        restyle(ctx);
    }
}

/// Скругления: кнопки и поля, строки списка и медиа, облачка, окна.
pub const ROUND: f32 = 6.0;
pub const ROUND_ROW: f32 = 8.0;
pub const ROUND_BUBBLE: f32 = 10.0;
pub const ROUND_WINDOW: f32 = 12.0;
/// Наведение и появление, секунды.
pub const FAST: f32 = 0.13;
/// Кнопка-значок и основной текст: на телефоне крупнее, под палец.
pub const TAP: f32 = if cfg!(target_os = "android") { 44.0 } else { 36.0 };
pub const BODY: f32 = if cfg!(target_os = "android") { 16.0 } else { 14.0 };
pub const SECONDARY: f32 = 13.0;

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

fn load(paths: &[&str]) -> Option<Vec<u8>> {
    paths.iter().find_map(|p| std::fs::read(p).ok())
}

pub fn apply(ctx: &egui::Context) {
    // темой управляем сами (follow): без этого egui при светлой теме системы берёт свой светлый стиль
    ctx.set_theme(egui::Theme::Dark);
    let mut fonts = FontDefinitions::default();
    // Системные шрифты читаются лучше встроенных. На Linux ищем приличные.
    let regular = load(&[
        r"C:\Windows\Fonts\segoeui.ttf",
        "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
        "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
        "/usr/share/fonts/truetype/roboto/unhinted/RobotoTTF/Roboto-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
    ]);
    let semibold = load(&[
        r"C:\Windows\Fonts\seguisb.ttf",
        "/usr/share/fonts/truetype/inter/Inter-SemiBold.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-SemiBold.ttf",
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-M.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    ]);
    // На Android системный шрифт у каждого производителя свой, часто переменный, и буквы рисуются с артефактами:
    // берём вшитый Roboto, тогда на всех телефонах текст одинаковый.
    #[cfg(target_os = "android")]
    let (regular, semibold) = {
        let _ = (regular, semibold);
        (Some(include_bytes!("../fonts/Roboto-Regular.ttf").to_vec()), Some(include_bytes!("../fonts/Roboto-SemiBold.ttf").to_vec()))
    };
    let base = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    if let Some(bytes) = regular {
        fonts.font_data.insert("system".into(), FontData::from_owned(bytes));
        fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "system".into());
    }
    let mut bold_family = base.clone();
    if let Some(bytes) = semibold {
        fonts.font_data.insert("system-bold".into(), FontData::from_owned(bytes));
        bold_family.insert(0, "system-bold".into());
    } else if fonts.font_data.contains_key("system") {
        bold_family.insert(0, "system".into());
    }
    fonts.families.insert(FontFamily::Name("bold".into()), bold_family);
    ctx.set_fonts(fonts);
    restyle(ctx);
}

/// Вид элементов цветами нынешней темы.
fn restyle(ctx: &egui::Context) {
    let mut visuals = if light() { Visuals::light() } else { Visuals::dark() };
    visuals.override_text_color = Some(c().text);
    visuals.panel_fill = c().main;
    visuals.window_fill = c().side;
    visuals.window_stroke = Stroke::new(1.0_f32, c().line);
    visuals.window_shadow = shadow();
    visuals.popup_shadow = shadow();
    visuals.extreme_bg_color = c().deep;
    visuals.faint_bg_color = c().side;
    visuals.hyperlink_color = c().accent_text;
    visuals.selection.bg_fill = c().accent.gamma_multiply(0.6);
    visuals.selection.stroke = Stroke::new(1.0_f32, c().accent_text);
    visuals.window_rounding = Rounding::same(ROUND_WINDOW);
    visuals.menu_rounding = Rounding::same(ROUND_ROW);
    let w = &mut visuals.widgets;
    w.noninteractive.bg_fill = c().side;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, c().line);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, c().soft);
    // у выбранного с клавиатуры egui берёт вид `hovered`: ярче граница видна и там
    for (state, fill, line) in [(&mut w.inactive, c().raised, c().line), (&mut w.hovered, c().hover, c().line_strong), (&mut w.active, c().line, c().line_strong), (&mut w.open, c().hover, c().line_strong)] {
        state.rounding = Rounding::same(ROUND);
        state.expansion = 0.0;
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::new(1.0_f32, line);
        state.fg_stroke = Stroke::new(1.0_f32, c().text);
    }
    let mut style: Style = (*ctx.style()).clone();
    style.animation_time = FAST;
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 8.0);
    style.spacing.interact_size.y = TAP;
    style.spacing.menu_width = 256.0;
    style.spacing.menu_margin = egui::Margin::same(4.0);
    style.spacing.window_margin = egui::Margin::same(20.0);
    style.spacing.scroll = egui::style::ScrollStyle::floating();
    style.spacing.scroll.bar_width = 6.0;
    style.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(BODY));
    style.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(BODY));
    style.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
    style.text_styles.insert(egui::TextStyle::Heading, egui::FontId::new(20.0, bold()));
    style.visuals = visuals;
    ctx.set_style(style);
}

/// Тень есть только у всплывающего.
pub fn shadow() -> egui::epaint::Shadow {
    egui::epaint::Shadow { offset: egui::vec2(0.0, 8.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(if light() { 45 } else { 110 }) }
}

/// Заливка под курсором светлее, под нажатием темнее.
pub fn lively(fill: Color32, response: &egui::Response) -> Color32 {
    let toward = |to: u8, part: f32| {
        let mix = |c: u8| egui::lerp(c as f32..=to as f32, part) as u8;
        Color32::from_rgb(mix(fill.r()), mix(fill.g()), mix(fill.b()))
    };
    if response.is_pointer_button_down_on() {
        toward(0, 0.12)
    } else if response.hovered() {
        toward(255, 0.08)
    } else {
        fill
    }
}

/// Цвет из строки вида #rrggbb; без неё берётся серый.
pub fn color(text: Option<&str>) -> Color32 {
    let text = text.unwrap_or("").trim_start_matches('#');
    if text.len() == 6 {
        if let Ok(v) = u32::from_str_radix(text, 16) {
            return Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
        }
    }
    c().line_strong
}

/// Читаемый цвет текста на фоне цвета аватарки.
pub fn ink_on(bg: Color32) -> Color32 {
    let l = 0.299 * bg.r() as f32 + 0.587 * bg.g() as f32 + 0.114 * bg.b() as f32;
    if l > 150.0 { Color32::from_rgb(0x0b, 0x0b, 0x0c) } else { Color32::WHITE }
}

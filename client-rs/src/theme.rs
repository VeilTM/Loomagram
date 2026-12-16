//! Чёрно-белая палитра Loomagram (как в mono.css) и вид элементов.
use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, Rounding, Stroke, Style, Visuals};

pub const CANVAS: Color32 = Color32::from_rgb(0x0b, 0x0b, 0x0c);
pub const DEEP: Color32 = Color32::from_rgb(0x11, 0x11, 0x12);
pub const SIDE: Color32 = Color32::from_rgb(0x18, 0x18, 0x1a);
pub const MAIN: Color32 = Color32::from_rgb(0x0e, 0x0e, 0x10);
pub const RAISED: Color32 = Color32::from_rgb(0x23, 0x23, 0x26);
pub const HOVER: Color32 = Color32::from_rgb(0x2e, 0x2e, 0x32);
pub const LINE: Color32 = Color32::from_rgb(0x2b, 0x2b, 0x2e);
pub const TEXT: Color32 = Color32::from_rgb(0xf1, 0xf1, 0xf2);
pub const SOFT: Color32 = Color32::from_rgb(0xc9, 0xc9, 0xcc);
pub const MUTED: Color32 = Color32::from_rgb(0x9a, 0x9a, 0xa1);
pub const ACCENT: Color32 = Color32::from_rgb(0xed, 0xed, 0xee);
pub const ACCENT_INK: Color32 = Color32::from_rgb(0x0b, 0x0b, 0x0c);
pub const OWN: Color32 = Color32::from_rgb(0xe9, 0xe9, 0xec);
/// Приглушённый текст на своём (светлом) облачке.
pub const PAPER_MUTED: Color32 = Color32::from_rgb(0x66, 0x66, 0x6d);
/// Размеры, общие для всех экранов: кнопка-значок, основной и второстепенный текст.
pub const TAP: f32 = 40.0;
pub const BODY: f32 = 15.5;
pub const SECONDARY: f32 = 13.5;
pub const DANGER: Color32 = Color32::from_rgb(0xe2, 0x70, 0x6a);

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn display() -> FontFamily {
    FontFamily::Name("display".into())
}

fn load(paths: &[&str]) -> Option<Vec<u8>> {
    paths.iter().find_map(|p| std::fs::read(p).ok())
}

pub fn apply(ctx: &egui::Context) {
    // палитра у программы одна, тёмная: без этого при светлой теме системы egui берёт свой светлый стиль
    ctx.set_theme(egui::Theme::Dark);
    let mut fonts = FontDefinitions::default();
    // Системные шрифты читаются лучше встроенных. В 1.7 были Segoe UI и Bahnschrift, берём их же; на Linux ищем приличные.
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
    let display = load(&[r"C:\Windows\Fonts\bahnschrift.ttf"]);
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
    let mut display_family = bold_family.clone();
    if let Some(bytes) = display {
        fonts.font_data.insert("display".into(), FontData::from_owned(bytes));
        display_family.insert(0, "display".into());
    }
    fonts.families.insert(FontFamily::Name("bold".into()), bold_family);
    fonts.families.insert(FontFamily::Name("display".into()), display_family);
    ctx.set_fonts(fonts);

    let mut visuals = Visuals::dark();
    visuals.override_text_color = Some(TEXT);
    visuals.panel_fill = MAIN;
    visuals.window_fill = SIDE;
    visuals.window_stroke = Stroke::new(1.0, LINE);
    visuals.window_shadow = egui::epaint::Shadow { offset: egui::vec2(0.0, 12.0), blur: 40.0, spread: 0.0, color: Color32::from_black_alpha(140) };
    visuals.popup_shadow = egui::epaint::Shadow { offset: egui::vec2(0.0, 8.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(120) };
    visuals.extreme_bg_color = DEEP;
    visuals.faint_bg_color = SIDE;
    visuals.hyperlink_color = Color32::from_rgb(0x9d, 0xc7, 0xff);
    visuals.selection.bg_fill = Color32::from_rgb(0x4a, 0x4a, 0x52);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);
    visuals.window_rounding = Rounding::same(18.0);
    visuals.menu_rounding = Rounding::same(14.0);
    let w = &mut visuals.widgets;
    w.noninteractive.bg_fill = SIDE;
    w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    w.noninteractive.fg_stroke = Stroke::new(1.0, SOFT);
    for state in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        state.rounding = Rounding::same(10.0);
        state.expansion = 0.0;
    }
    w.inactive.bg_fill = RAISED;
    w.inactive.weak_bg_fill = RAISED;
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.hovered.bg_fill = HOVER;
    w.hovered.weak_bg_fill = HOVER;
    w.hovered.bg_stroke = Stroke::NONE;
    w.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    w.active.bg_fill = Color32::from_rgb(0x33, 0x33, 0x37);
    w.active.weak_bg_fill = Color32::from_rgb(0x33, 0x33, 0x37);
    w.active.bg_stroke = Stroke::NONE;
    w.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    w.open.bg_fill = HOVER;
    w.open.weak_bg_fill = HOVER;
    let mut style: Style = (*ctx.style()).clone();
    style.animation_time = 0.18;
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(14.0, 8.0);
    style.spacing.interact_size.y = 36.0;
    style.spacing.menu_margin = egui::Margin::same(8.0);
    style.spacing.window_margin = egui::Margin::same(20.0);
    style.spacing.scroll = egui::style::ScrollStyle::floating();
    style.spacing.scroll.bar_width = 6.0;
    style.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(BODY));
    style.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(15.0));
    style.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
    style.text_styles.insert(egui::TextStyle::Heading, egui::FontId::new(22.0, bold()));
    style.visuals = visuals;
    ctx.set_style(style);
}

/// Цвет из строки вида #rrggbb; без неё берётся серый.
pub fn color(text: Option<&str>) -> Color32 {
    let text = text.unwrap_or("").trim_start_matches('#');
    if text.len() == 6 {
        if let Ok(v) = u32::from_str_radix(text, 16) {
            return Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
        }
    }
    Color32::from_rgb(0x65, 0x65, 0x6b)
}

/// Читаемый цвет текста на фоне цвета аватарки.
pub fn ink_on(bg: Color32) -> Color32 {
    let l = 0.299 * bg.r() as f32 + 0.587 * bg.g() as f32 + 0.114 * bg.b() as f32;
    if l > 150.0 { ACCENT_INK } else { Color32::WHITE }
}

/// Внутри своего облачка всё рисуется тёмным по светлому.
pub fn paper(ui: &mut egui::Ui) {
    let v = ui.visuals_mut();
    v.override_text_color = Some(ACCENT_INK);
    v.hyperlink_color = Color32::from_rgb(0x1f, 0x4f, 0x9c);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
        w.bg_fill = Color32::from_black_alpha(20);
        w.weak_bg_fill = Color32::from_black_alpha(20);
        w.fg_stroke = Stroke::new(1.0_f32, ACCENT_INK);
    }
    v.widgets.hovered.weak_bg_fill = Color32::from_black_alpha(36);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, ACCENT_INK);
}

//! Палитра Loomagram в духе ночной темы Telegram и вид элементов.
use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, Rounding, Stroke, Style, Visuals};

pub const CANVAS: Color32 = Color32::from_rgb(0x0e,0x16,0x21);
pub const DEEP: Color32 = Color32::from_rgb(0x0f,0x19,0x23);
pub const SIDE: Color32 = Color32::from_rgb(0x17,0x21,0x2b);
pub const MAIN: Color32 = Color32::from_rgb(0x0e,0x16,0x21);
pub const RAISED: Color32 = Color32::from_rgb(0x18,0x25,0x33);
pub const HOVER: Color32 = Color32::from_rgb(0x20,0x2b,0x36);
pub const LINE: Color32 = Color32::from_rgb(0x10,0x19,0x21);
pub const TEXT: Color32 = Color32::from_rgb(0xf5,0xf5,0xf5);
pub const SOFT: Color32 = Color32::from_rgb(0xc5,0xcc,0xd3);
pub const MUTED: Color32 = Color32::from_rgb(0x70,0x84,0x99);
pub const ACCENT: Color32 = Color32::from_rgb(0x52,0x88,0xc1);
pub const ACCENT_INK: Color32 = Color32::from_rgb(0xff,0xff,0xff);
pub const OWN: Color32 = Color32::from_rgb(0x2b,0x52,0x78);
/// Приглушённый текст на своём (светлом) облачке.
pub const PAPER_MUTED: Color32 = Color32::from_rgb(0x7d,0xa8,0xd3);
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
    visuals.hyperlink_color = Color32::from_rgb(0x6a, 0xb3, 0xf3);
    visuals.selection.bg_fill = OWN;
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
    w.active.bg_fill = Color32::from_rgb(0x26, 0x33, 0x40);
    w.active.weak_bg_fill = Color32::from_rgb(0x26, 0x33, 0x40);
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
    Color32::from_rgb(0x52, 0x88, 0xc1)
}

/// Читаемый цвет текста на фоне цвета аватарки.
pub fn ink_on(bg: Color32) -> Color32 {
    let l = 0.299 * bg.r() as f32 + 0.587 * bg.g() as f32 + 0.114 * bg.b() as f32;
    if l > 150.0 { Color32::from_rgb(0x0b, 0x0b, 0x0c) } else { Color32::WHITE }
}

/// Своё облачко синее: текст и кнопки внутри светлые.
pub fn paper(ui: &mut egui::Ui) {
    let v = ui.visuals_mut();
    v.override_text_color = Some(ACCENT_INK);
    v.hyperlink_color = Color32::from_rgb(0xa8, 0xd4, 0xff);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
        w.bg_fill = Color32::from_black_alpha(20);
        w.weak_bg_fill = Color32::from_black_alpha(20);
        w.fg_stroke = Stroke::new(1.0_f32, ACCENT_INK);
    }
    v.widgets.hovered.weak_bg_fill = Color32::from_black_alpha(36);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, ACCENT_INK);
}

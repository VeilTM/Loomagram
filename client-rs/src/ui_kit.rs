//! Собственные элементы интерфейса: значки (рисуются линиями, шрифт не нужен), кнопки, поля, вкладки.
use crate::theme;
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Pos2, Rect, Response, RichText, Rounding, Sense, Shape, Stroke, TextEdit, Ui};

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Plus,
    Search,
    Send,
    More,
    Close,
    Back,
    Check,
    Lock,
    Mic,
    MicOff,
    Headphones,
    HeadphonesOff,
    Screen,
    Camera,
    Smile,
    Phone,
    PhoneDown,
    Menu,
    Clip,
    Pencil,
    Users,
    Megaphone,
    UserPlus,
    Bookmark,
    Help,
    Shield,
    Logout,
    Reply,
    Copy,
    Pin,
    Trash,
    Flag,
    Download,
    File,
    Bell,
    BellOff,
    Key,
    Power,
}

/// Значок рисуется на сетке 24x24, масштабируется до `size`.
pub fn paint(ui: &Ui, center: Pos2, size: f32, icon: Icon, color: Color32) {
    paint_on(ui.painter(), center, size, icon, color);
}

pub fn paint_on(painter: &egui::Painter, center: Pos2, size: f32, icon: Icon, color: Color32) {
    let u = size / 24.0;
    let p = |x: f32, y: f32| center + vec2(x - 12.0, y - 12.0) * u;
    let stroke = Stroke::new(2.0 * u.max(0.75), color);
    let line = |points: Vec<Pos2>, width: f32| {
        painter.add(Shape::line(points, Stroke::new(width * u.max(0.75), color)));
    };
    match icon {
        Icon::Plus => {
            line(vec![p(12.0, 5.0), p(12.0, 19.0)], 2.2);
            line(vec![p(5.0, 12.0), p(19.0, 12.0)], 2.2);
        }
        Icon::Search => {
            painter.circle_stroke(p(10.5, 10.5), 6.0 * u, stroke);
            line(vec![p(15.0, 15.0), p(19.5, 19.5)], 2.0);
        }
        Icon::Send => {
            line(vec![p(12.0, 19.0), p(12.0, 6.5)], 2.4);
            line(vec![p(6.5, 11.5), p(12.0, 6.0), p(17.5, 11.5)], 2.4);
        }
        Icon::More => {
            for x in [5.5, 12.0, 18.5] {
                painter.circle_filled(p(x, 12.0), 1.8 * u, color);
            }
        }
        Icon::Close => {
            line(vec![p(6.5, 6.5), p(17.5, 17.5)], 2.0);
            line(vec![p(17.5, 6.5), p(6.5, 17.5)], 2.0);
        }
        Icon::Back => line(vec![p(14.5, 6.0), p(8.5, 12.0), p(14.5, 18.0)], 2.2),
        Icon::Check => line(vec![p(5.0, 12.5), p(10.0, 17.0), p(19.0, 7.5)], 2.2),
        Icon::Mic | Icon::MicOff => {
            painter.rect_filled(Rect::from_min_max(p(9.0, 3.5), p(15.0, 14.0)), Rounding::same(3.0 * u), color);
            let arc: Vec<Pos2> = (0..=12).map(|i| {
                let a = std::f32::consts::PI * i as f32 / 12.0;
                p(12.0 + 6.2 * a.cos(), 11.0 + 6.2 * a.sin())
            }).collect();
            line(arc, 2.0);
            line(vec![p(12.0, 17.5), p(12.0, 20.5)], 2.0);
            line(vec![p(8.5, 20.5), p(15.5, 20.5)], 2.0);
            if icon == Icon::MicOff {
                line(vec![p(4.5, 4.5), p(19.5, 19.5)], 2.4);
            }
        }
        Icon::Headphones | Icon::HeadphonesOff => {
            let arc: Vec<Pos2> = (0..=16).map(|i| {
                let a = std::f32::consts::PI * (1.0 + i as f32 / 16.0);
                p(12.0 + 7.5 * a.cos(), 13.0 + 7.5 * a.sin())
            }).collect();
            line(arc, 2.0);
            painter.rect_filled(Rect::from_min_max(p(4.0, 12.5), p(8.0, 19.5)), Rounding::same(2.0 * u), color);
            painter.rect_filled(Rect::from_min_max(p(16.0, 12.5), p(20.0, 19.5)), Rounding::same(2.0 * u), color);
            if icon == Icon::HeadphonesOff {
                line(vec![p(4.5, 4.5), p(19.5, 19.5)], 2.4);
            }
        }
        Icon::Screen => {
            painter.rect_stroke(Rect::from_min_max(p(3.5, 5.0), p(20.5, 16.0)), Rounding::same(2.5 * u), stroke);
            line(vec![p(12.0, 16.0), p(12.0, 19.5)], 2.0);
            line(vec![p(8.0, 19.5), p(16.0, 19.5)], 2.0);
        }
        Icon::Camera => {
            painter.rect_stroke(Rect::from_min_max(p(3.0, 7.0), p(15.5, 17.0)), Rounding::same(2.5 * u), stroke);
            line(vec![p(15.5, 10.5), p(21.0, 7.5), p(21.0, 16.5), p(15.5, 13.5)], 2.0);
        }
        Icon::Phone | Icon::PhoneDown => {
            // трубка: дуга с наушником и микрофоном на концах; у «принять» она повёрнута на 135°
            let turn: f32 = if icon == Icon::Phone { -2.356 } else { 0.0 };
            let at = |x: f32, y: f32| {
                let (s, c) = turn.sin_cos();
                p(12.0 + x * c - y * s, 12.0 + x * s + y * c)
            };
            let arc: Vec<Pos2> = (0..=14).map(|i| {
                let a = std::f32::consts::PI * (1.22 + 0.56 * i as f32 / 14.0);
                at(12.0 * a.cos(), 9.0 + 12.0 * a.sin())
            }).collect();
            line(arc, 3.2);
            for side in [-1.0f32, 1.0] {
                line(vec![at(side * 8.2, -0.8), at(side * 7.4, 3.0)], 4.6);
            }
        }
        Icon::Menu => {
            for y in [6.5, 12.0, 17.5] {
                line(vec![p(4.0, y), p(20.0, y)], 2.0);
            }
        }
        Icon::Clip => line(vec![p(18.5, 11.0), p(11.0, 18.5), p(7.0, 18.5), p(4.5, 15.0), p(5.5, 12.0), p(14.0, 3.8), p(17.0, 3.8), p(19.0, 6.5), p(18.0, 9.0), p(10.5, 16.0), p(8.5, 16.0), p(8.0, 14.0), p(14.5, 7.5)], 1.9),
        Icon::Pencil => {
            line(vec![p(4.5, 19.5), p(5.5, 14.5), p(15.5, 4.5), p(19.5, 8.5), p(9.5, 18.5), p(4.5, 19.5)], 2.0);
            line(vec![p(13.0, 7.0), p(17.0, 11.0)], 2.0);
        }
        Icon::Users => {
            painter.circle_stroke(p(9.0, 8.5), 3.5 * u, stroke);
            painter.circle_stroke(p(17.0, 9.5), 2.5 * u, stroke);
            line(vec![p(3.0, 19.5), p(3.8, 16.0), p(6.0, 14.5), p(12.0, 14.5), p(14.2, 16.0), p(15.0, 19.5)], 2.0);
            line(vec![p(17.0, 14.5), p(19.5, 15.5), p(21.0, 19.0)], 2.0);
        }
        Icon::Megaphone => {
            line(vec![p(4.0, 9.5), p(9.0, 9.5), p(18.0, 4.5), p(18.0, 18.5), p(9.0, 14.0), p(4.0, 14.0), p(4.0, 9.5)], 2.0);
            line(vec![p(7.0, 14.5), p(8.5, 20.0), p(11.0, 20.0)], 2.0);
        }
        Icon::UserPlus => {
            painter.circle_stroke(p(10.0, 8.0), 4.0 * u, stroke);
            line(vec![p(3.0, 20.0), p(4.0, 16.0), p(7.0, 14.5), p(13.0, 14.5), p(16.0, 16.0)], 2.0);
            line(vec![p(18.5, 8.0), p(18.5, 14.0)], 2.0);
            line(vec![p(15.5, 11.0), p(21.5, 11.0)], 2.0);
        }
        Icon::Bookmark => line(vec![p(6.0, 4.0), p(18.0, 4.0), p(18.0, 20.0), p(12.0, 15.5), p(6.0, 20.0), p(6.0, 4.0)], 2.0),
        Icon::Help => {
            painter.circle_stroke(p(12.0, 12.0), 8.5 * u, stroke);
            line(vec![p(9.5, 9.5), p(10.5, 7.8), p(12.0, 7.3), p(13.8, 8.0), p(14.5, 9.7), p(12.0, 12.2), p(12.0, 13.5)], 1.9);
            painter.circle_filled(p(12.0, 16.5), 1.2 * u, color);
        }
        Icon::Shield => {
            line(vec![p(12.0, 3.0), p(19.5, 6.0), p(19.0, 13.0), p(16.0, 18.0), p(12.0, 21.0), p(8.0, 18.0), p(5.0, 13.0), p(4.5, 6.0), p(12.0, 3.0)], 2.0);
            line(vec![p(8.8, 12.0), p(11.0, 14.2), p(15.3, 9.8)], 2.0);
        }
        Icon::Logout => {
            line(vec![p(10.0, 4.0), p(5.0, 4.0), p(5.0, 20.0), p(10.0, 20.0)], 2.0);
            line(vec![p(9.5, 12.0), p(19.5, 12.0)], 2.0);
            line(vec![p(15.5, 8.0), p(19.5, 12.0), p(15.5, 16.0)], 2.0);
        }
        Icon::Reply => {
            line(vec![p(9.0, 6.0), p(4.0, 11.0), p(9.0, 16.0)], 2.0);
            line(vec![p(4.5, 11.0), p(14.0, 11.0), p(18.0, 13.0), p(19.5, 18.0)], 2.0);
        }
        Icon::Copy => {
            painter.rect_stroke(Rect::from_min_max(p(8.5, 8.5), p(19.5, 20.0)), Rounding::same(2.5 * u), stroke);
            line(vec![p(15.0, 5.0), p(14.0, 4.0), p(5.5, 4.0), p(4.5, 5.0), p(4.5, 14.5), p(5.8, 15.5)], 2.0);
        }
        Icon::Pin => {
            line(vec![p(9.0, 4.0), p(15.0, 4.0), p(14.3, 10.0), p(17.5, 14.0), p(6.5, 14.0), p(9.7, 10.0), p(9.0, 4.0)], 2.0);
            line(vec![p(12.0, 14.0), p(12.0, 21.0)], 2.0);
        }
        Icon::Trash => {
            line(vec![p(4.0, 7.0), p(20.0, 7.0)], 2.0);
            line(vec![p(9.0, 7.0), p(9.5, 4.0), p(14.5, 4.0), p(15.0, 7.0)], 2.0);
            line(vec![p(6.0, 7.0), p(7.0, 20.0), p(17.0, 20.0), p(18.0, 7.0)], 2.0);
            line(vec![p(10.0, 11.0), p(10.2, 16.0)], 1.8);
            line(vec![p(14.0, 11.0), p(13.8, 16.0)], 1.8);
        }
        Icon::Flag => {
            line(vec![p(5.5, 21.0), p(5.5, 4.0)], 2.0);
            line(vec![p(5.5, 4.5), p(18.5, 4.5), p(15.5, 9.0), p(18.5, 13.5), p(5.5, 13.5)], 2.0);
        }
        Icon::Download => {
            line(vec![p(12.0, 4.0), p(12.0, 15.0)], 2.2);
            line(vec![p(7.0, 10.5), p(12.0, 15.5), p(17.0, 10.5)], 2.2);
            line(vec![p(5.0, 20.0), p(19.0, 20.0)], 2.2);
        }
        Icon::File => {
            line(vec![p(13.5, 3.5), p(6.0, 3.5), p(6.0, 20.5), p(18.0, 20.5), p(18.0, 8.0), p(13.5, 3.5), p(13.5, 8.0), p(18.0, 8.0)], 2.0);
        }
        Icon::Bell | Icon::BellOff => {
            line(vec![p(4.5, 17.0), p(6.5, 14.5), p(6.5, 10.0), p(8.0, 6.5), p(12.0, 5.0), p(16.0, 6.5), p(17.5, 10.0), p(17.5, 14.5), p(19.5, 17.0), p(4.5, 17.0)], 2.0);
            line(vec![p(10.0, 20.0), p(14.0, 20.0)], 2.0);
            if icon == Icon::BellOff {
                line(vec![p(4.0, 4.0), p(20.0, 20.0)], 2.4);
            }
        }
        Icon::Key => {
            painter.circle_stroke(p(8.0, 12.0), 4.5 * u, stroke);
            line(vec![p(12.5, 12.0), p(21.0, 12.0), p(21.0, 16.0)], 2.0);
            line(vec![p(17.0, 12.0), p(17.0, 15.0)], 2.0);
        }
        Icon::Power => {
            line(vec![p(12.0, 3.5), p(12.0, 11.0)], 2.2);
            line(vec![p(8.0, 6.5), p(5.3, 10.0), p(5.0, 13.5), p(6.5, 17.0), p(9.5, 19.5), p(12.0, 20.0), p(14.5, 19.5), p(17.5, 17.0), p(19.0, 13.5), p(18.7, 10.0), p(16.0, 6.5)], 2.0);
        }
        Icon::Smile => {
            painter.circle_stroke(p(12.0, 12.0), 8.5 * u, stroke);
            painter.circle_filled(p(9.0, 10.0), 1.2 * u, color);
            painter.circle_filled(p(15.0, 10.0), 1.2 * u, color);
            line(vec![p(8.0, 14.0), p(10.0, 16.0), p(12.0, 16.5), p(14.0, 16.0), p(16.0, 14.0)], 1.8);
        }
        Icon::Lock => {
            painter.rect_filled(Rect::from_min_max(p(6.0, 11.0), p(18.0, 20.0)), Rounding::same(2.5 * u), color);
            let mut arc = vec![];
            for i in 0..=12 {
                let a = std::f32::consts::PI * (1.0 + i as f32 / 12.0);
                arc.push(p(12.0 + 3.6 * a.cos(), 9.5 + 3.6 * a.sin() * 1.15));
            }
            line(arc, 2.0);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    /// прозрачная, при наведении подсвечивается
    Ghost,
    /// светлый круг с тёмным значком
    Solid,
    /// красный круг: выключено или опасно
    Danger,
}

pub fn icon_button(ui: &mut Ui, icon: Icon, size: f32, look: Look) -> Response {
    let enabled = ui.is_enabled();
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let hovered = response.hovered() && enabled;
    let (fill, ink) = match (look, enabled) {
        (Look::Solid, true) => (if hovered { Color32::from_rgb(0x64, 0x9a, 0xd3) } else { theme::ACCENT }, theme::ACCENT_INK),
        (Look::Solid, false) => (theme::LINE, theme::MUTED),
        (Look::Danger, _) => (if hovered { Color32::from_rgb(0xec, 0x86, 0x80) } else { theme::DANGER }, theme::ACCENT_INK),
        (Look::Ghost, _) => (if hovered { theme::HOVER } else { Color32::TRANSPARENT }, if hovered { theme::TEXT } else { theme::SOFT }),
    };
    ui.painter().circle_filled(rect.center(), size / 2.0, fill);
    paint(ui, rect.center(), size * if look == Look::Ghost { 0.62 } else { 0.56 }, icon, ink);
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Главная кнопка: светлая, на всю ширину.
pub fn primary(ui: &mut Ui, label: &str, enabled: bool) -> bool {
    let width = ui.available_width();
    primary_sized(ui, label, enabled, vec2(width, 44.0))
}

pub fn primary_sized(ui: &mut Ui, label: &str, enabled: bool, size: egui::Vec2) -> bool {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let hovered = response.hovered() && enabled;
    let fill = if !enabled { theme::RAISED } else if response.is_pointer_button_down_on() { Color32::from_rgb(0xc4, 0xc4, 0xc8) } else if hovered { Color32::WHITE } else { theme::ACCENT };
    ui.painter().rect_filled(rect, Rounding::same(12.0), fill);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, FontId::new(15.0, theme::bold()), if enabled { theme::ACCENT_INK } else { theme::MUTED });
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    enabled && response.clicked()
}

/// Спокойная кнопка: тёмная плашка без рамки.
pub fn soft(ui: &mut Ui, label: &str) -> Response {
    ui.add(egui::Button::new(RichText::new(label).size(14.0)).min_size(vec2(0.0, 34.0)))
}

/// Появление: 0 → 1 с мягким торможением. Начинается заново, если в прошлом кадре этого не рисовали.
pub fn appear(ctx: &egui::Context, id: impl std::hash::Hash, seconds: f64) -> f32 {
    let id = egui::Id::new(("appear", id));
    let (pass, now) = (ctx.cumulative_pass_nr(), ctx.input(|i| i.time));
    let start = ctx.data_mut(|d| {
        let (last, start) = d.get_temp::<(u64, f64)>(id).unwrap_or((0, now));
        let start = if pass > last + 1 { now } else { start };
        d.insert_temp(id, (pass, start));
        start
    });
    let t = ((now - start) / seconds).clamp(0.0, 1.0) as f32;
    if t < 1.0 {
        ctx.request_repaint();
    }
    ease(t)
}

pub fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

/// Подпись над полем.
pub fn caption(ui: &mut Ui, text: &str) {
    ui.add_space(2.0);
    ui.label(RichText::new(text).size(12.5).color(theme::MUTED));
    ui.add_space(2.0);
}

fn field_frame(ui: &mut Ui, left_pad: f32, body: impl FnOnce(&mut Ui) -> Response) -> Response {
    let frame = egui::Frame::none().fill(theme::DEEP).rounding(Rounding::same(12.0)).inner_margin(egui::Margin { left: 14.0 + left_pad, right: 14.0, top: 10.0, bottom: 10.0 });
    let mut prepared = frame.begin(ui);
    let response = body(&mut prepared.content_ui);
    prepared.frame.stroke = Stroke::new(1.0, if response.has_focus() { theme::MUTED } else { theme::LINE });
    prepared.end(ui);
    response
}

/// Однострочное поле с рамкой, которая подсвечивается в фокусе.
pub fn field(ui: &mut Ui, text: &mut String, hint: &str) -> Response {
    field_frame(ui, 0.0, |ui| {
        ui.add(TextEdit::singleline(text).hint_text(RichText::new(hint).color(theme::MUTED)).frame(false).desired_width(f32::INFINITY).font(FontId::proportional(15.5)).margin(vec2(0.0, 0.0)))
    })
}

pub fn search_field(ui: &mut Ui, text: &mut String, hint: &str) -> Response {
    let top = ui.cursor().min;
    let response = field_frame(ui, 24.0, |ui| {
        ui.add(TextEdit::singleline(text).hint_text(RichText::new(hint).color(theme::MUTED)).frame(false).desired_width(f32::INFINITY).font(FontId::proportional(14.5)).margin(vec2(0.0, 0.0)))
    });
    paint(ui, pos2(top.x + 24.0, response.rect.center().y), 17.0, Icon::Search, theme::MUTED);
    response
}

/// Поле на несколько строк с такой же рамкой, как у однострочного.
pub fn text_area(ui: &mut Ui, text: &mut String, hint: &str, rows: usize, limit: usize) -> Response {
    field_frame(ui, 0.0, |ui| {
        ui.add(TextEdit::multiline(text).hint_text(RichText::new(hint).color(theme::MUTED)).frame(false).desired_rows(rows).desired_width(f32::INFINITY).char_limit(limit).font(FontId::proportional(15.0)).margin(vec2(0.0, 0.0)))
    })
}

/// Выбор из нескольких вариантов в одну строку равными долями; подложка переезжает к выбранному.
pub fn segmented(ui: &mut Ui, id: &str, labels: &[&str], selected: usize) -> Option<usize> {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    ui.painter().rect_filled(rect, Rounding::same(12.0), theme::DEEP);
    let part = (rect.width() - 6.0) / labels.len() as f32;
    let at = ui.ctx().animate_value_with_time(egui::Id::new(("segment", id)), selected as f32, 0.18);
    let thumb = Rect::from_min_size(pos2(rect.left() + 3.0 + part * at, rect.top() + 3.0), vec2(part, 30.0));
    ui.painter().rect_filled(thumb, Rounding::same(9.0), theme::ACCENT);
    let mut picked = None;
    for (i, label) in labels.iter().enumerate() {
        let cell = Rect::from_min_size(pos2(rect.left() + 3.0 + part * i as f32, rect.top() + 3.0), vec2(part, 30.0));
        let response = ui.interact(cell, egui::Id::new(("segment", id, i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let ink = if i == selected { theme::ACCENT_INK } else if response.hovered() { theme::TEXT } else { theme::MUTED };
        ui.painter().text(cell.center(), Align2::CENTER_CENTER, *label, FontId::proportional(13.0), ink);
        if response.clicked() {
            picked = Some(i);
        }
    }
    picked
}

/// Вкладка-«пилюля». Возвращает true, если нажали.
pub fn pill(ui: &mut Ui, label: &str, selected: bool) -> bool {
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.5), theme::TEXT);
    let size = vec2(galley.size().x + 26.0, 30.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let (fill, ink) = if selected { (theme::ACCENT, theme::ACCENT_INK) } else if response.hovered() { (theme::RAISED, theme::TEXT) } else { (Color32::TRANSPARENT, theme::MUTED) };
    let on = ui.ctx().animate_bool_with_time(response.id, selected || response.hovered(), 0.14);
    ui.painter().rect_filled(rect, Rounding::same(15.0), fill.gamma_multiply(on));
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, FontId::new(13.5, if selected { theme::bold() } else { egui::FontFamily::Proportional }), ink);
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.clicked()
}

/// Всплывающее меню под значком.
pub fn menu(ui: &mut Ui, id: &str, anchor: &Response, content: impl FnOnce(&mut Ui)) {
    let id = egui::Id::new(id);
    if anchor.clicked() {
        ui.memory_mut(|m| m.toggle_popup(id));
    }
    egui::popup::popup_below_widget(ui, id, anchor, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        ui.set_min_width(210.0);
        ui.spacing_mut().button_padding = vec2(12.0, 8.0);
        content(ui);
    });
}

/// Всплывающее меню над значком (для кнопок у нижнего края).
pub fn menu_above(ui: &mut Ui, id: &str, anchor: &Response, content: impl FnOnce(&mut Ui)) {
    let id = egui::Id::new(id);
    if anchor.clicked() {
        ui.memory_mut(|m| m.toggle_popup(id));
    }
    egui::popup::popup_above_or_below_widget(ui, id, anchor, egui::AboveOrBelow::Above, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        ui.set_min_width(220.0);
        content(ui);
    });
}

/// Узор на фоне переписки: редкие бледные значки, как обои в Telegram.
pub fn wallpaper(ui: &Ui, area: Rect, style: u8) {
    const ICONS: [Icon; 8] = [Icon::Send, Icon::Smile, Icon::Lock, Icon::Phone, Icon::Camera, Icon::Bell, Icon::Bookmark, Icon::Key];
    const STEP: f32 = 92.0;
    let ink = Color32::from_rgb(0x1c, 0x1c, 0x20);
    let painter = ui.painter().with_clip_rect(area);
    if style == 0 {
        return;
    }
    if style >= 2 {
        let step = if style == 2 { 22.0 } else { 36.0 };
        let mut y = area.top();
        while y < area.bottom() {
            if style == 3 {
                painter.hline(area.x_range(), y, Stroke::new(1.0_f32, ink));
            } else {
                let mut x = area.left() + step / 2.0;
                while x < area.right() {
                    painter.circle_filled(pos2(x, y), 1.4, ink);
                    x += step;
                }
            }
            y += step;
        }
        let mut x = area.left();
        while style == 3 && x < area.right() {
            painter.vline(x, area.y_range(), Stroke::new(1.0_f32, ink));
            x += step;
        }
        return;
    }
    let mut row = 0;
    let mut y = area.top() + 30.0;
    while y < area.bottom() + STEP / 2.0 {
        let mut column = 0;
        let mut x = area.left() + if row % 2 == 0 { 30.0 } else { 30.0 + STEP / 2.0 };
        while x < area.right() + STEP / 2.0 {
            paint_on(&painter, pos2(x, y), 30.0, ICONS[(row * 3 + column) % ICONS.len()], ink);
            x += STEP;
            column += 1;
        }
        y += STEP * 0.8;
        row += 1;
    }
}

/// Пункт меню: плоский, на всю ширину.
pub fn item(ui: &mut Ui, label: &str) -> bool {
    item_colored(ui, label, theme::TEXT)
}

pub fn item_colored(ui: &mut Ui, label: &str, color: Color32) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    let hover = ui.ctx().animate_bool_with_time(response.id, response.hovered(), 0.12);
    ui.painter().rect_filled(rect, Rounding::same(8.0), theme::HOVER.gamma_multiply(hover));
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    ui.painter().text(rect.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(14.5), color);
    response.clicked()
}

/// Пункт меню со значком слева: так устроены боковое меню и меню сообщения.
pub fn row(ui: &mut Ui, icon: Icon, label: &str, color: Color32) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
    let hover = ui.ctx().animate_bool_with_time(response.id, response.hovered(), 0.12);
    ui.painter().rect_filled(rect, Rounding::same(10.0), theme::HOVER.gamma_multiply(hover));
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let ink = if color == theme::TEXT { theme::SOFT } else { color };
    paint(ui, rect.left_center() + vec2(22.0, 0.0), 21.0, icon, ink);
    ui.painter().text(rect.left_center() + vec2(46.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(15.0), color);
    response.clicked()
}

/// Дата между сообщениями: маленькая плашка по центру.
pub fn day_pill(ui: &mut Ui, label: &str) {
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(12.5), theme::SOFT);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let pill = Rect::from_center_size(row.center(), vec2(galley.size().x + 24.0, 22.0));
    ui.painter().rect_filled(pill, Rounding::same(11.0), theme::RAISED);
    ui.painter().galley(pill.center() - galley.size() / 2.0, galley, theme::SOFT);
}

/// Переключатель с подписью.
pub fn toggle(ui: &mut Ui, on: &mut bool, label: &str) {
    let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    if response.clicked() {
        *on = !*on;
    }
    let track = Rect::from_min_size(row.right_center() - vec2(40.0, 11.0), vec2(40.0, 22.0));
    let t = ui.ctx().animate_bool_with_time(response.id, *on, 0.16);
    ui.painter().rect_filled(track, Rounding::same(11.0), theme::HOVER);
    ui.painter().rect_filled(track, Rounding::same(11.0), theme::ACCENT.gamma_multiply(t));
    let knob = pos2(egui::lerp(track.left() + 11.0..=track.right() - 11.0, ease(t)), track.center().y);
    ui.painter().circle_filled(knob, 8.0, if *on { theme::ACCENT_INK } else { theme::SOFT });
    ui.painter().text(row.left_center(), Align2::LEFT_CENTER, label, FontId::proportional(14.5), theme::TEXT);
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
}

/// Ссылка-текст: приглушённая, при наведении светлеет.
pub fn text_link(ui: &mut Ui, label: &str) -> bool {
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.5), theme::MUTED);
    let (rect, response) = ui.allocate_exact_size(galley.size() + vec2(0.0, 8.0), Sense::click());
    let color = if response.hovered() { theme::TEXT } else { theme::MUTED };
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, FontId::proportional(13.5), color);
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.clicked()
}

/// Сообщение об ошибке: красноватая плашка.
pub fn error_box(ui: &mut Ui, text: &str) {
    egui::Frame::none().fill(Color32::from_rgba_unmultiplied(0xe2, 0x70, 0x6a, 28)).rounding(Rounding::same(10.0)).inner_margin(egui::Margin::symmetric(12.0, 9.0)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(egui::Label::new(RichText::new(text).size(13.5).color(theme::DANGER)).wrap());
    });
}

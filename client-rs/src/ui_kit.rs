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
    Feed,
    Heart,
    HeartFull,
    Comment,
    Sound,
    SoundOff,
    Gift,
    Up,
    Down,
    Eye,
    Repost,
    Clips,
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
        // вертикальный ролик с треугольником «играть»
        Icon::Clips => {
            painter.rect_stroke(Rect::from_min_max(p(5.5, 3.0), p(18.5, 21.0)), Rounding::same(3.0 * u), stroke);
            painter.add(Shape::convex_polygon(vec![p(10.0, 8.8), p(15.0, 12.0), p(10.0, 15.2)], color, Stroke::NONE));
        }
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
        Icon::Feed => {
            painter.rect_stroke(Rect::from_min_max(p(4.0, 4.5), p(20.0, 19.5)), Rounding::same(2.5 * u), stroke);
            line(vec![p(8.0, 9.5), p(16.0, 9.5)], 2.0);
            line(vec![p(8.0, 14.0), p(13.0, 14.0)], 2.0);
        }
        Icon::Heart | Icon::HeartFull => {
            let edge: Vec<Pos2> = (0..=40).map(|i| {
                let a = i as f32 / 40.0 * std::f32::consts::TAU;
                let x = 16.0 * a.sin().powi(3);
                let y = 13.0 * a.cos() - 5.0 * (2.0 * a).cos() - 2.0 * (3.0 * a).cos() - (4.0 * a).cos();
                p(12.0 + x * 0.54, 11.4 - y * 0.54)
            }).collect();
            if icon == Icon::HeartFull {
                let mut fill = egui::Mesh::default();
                fill.colored_vertex(p(12.0, 11.0), color);
                for (i, at) in edge.iter().enumerate() {
                    fill.colored_vertex(*at, color);
                    if i > 0 {
                        fill.add_triangle(0, i as u32, i as u32 + 1);
                    }
                }
                painter.add(fill);
            }
            line(edge, 2.0);
        }
        Icon::Comment => line(vec![p(6.0, 4.5), p(18.0, 4.5), p(20.0, 6.5), p(20.0, 14.5), p(18.0, 16.5), p(11.5, 16.5), p(7.0, 20.5), p(7.0, 16.5), p(6.0, 16.5), p(4.0, 14.5), p(4.0, 6.5), p(6.0, 4.5)], 2.0),
        Icon::Sound | Icon::SoundOff => {
            line(vec![p(3.5, 9.5), p(7.0, 9.5), p(11.5, 5.5), p(11.5, 18.5), p(7.0, 14.5), p(3.5, 14.5), p(3.5, 9.5)], 2.0);
            if icon == Icon::Sound {
                for r in [4.0f32, 7.5] {
                    line((-5..=5).map(|i| (i as f32 * 0.17).sin_cos()).map(|(s, c)| p(12.0 + r * c, 12.0 + r * s)).collect(), 2.0);
                }
            } else {
                line(vec![p(15.0, 9.0), p(21.0, 15.0)], 2.0);
                line(vec![p(21.0, 9.0), p(15.0, 15.0)], 2.0);
            }
        }
        Icon::Gift => {
            painter.rect_stroke(Rect::from_min_max(p(4.0, 8.5), p(20.0, 20.0)), Rounding::same(2.0 * u), stroke);
            line(vec![p(4.0, 12.5), p(20.0, 12.5)], 2.0);
            line(vec![p(12.0, 8.5), p(12.0, 20.0)], 2.0);
            line(vec![p(12.0, 8.5), p(8.0, 7.5), p(7.5, 4.5), p(10.0, 4.0), p(12.0, 8.5), p(14.0, 4.0), p(16.5, 4.5), p(16.0, 7.5), p(12.0, 8.5)], 1.8);
        }
        Icon::Eye => {
            line(vec![p(2.5, 12.0), p(5.0, 8.5), p(8.5, 6.2), p(12.0, 5.5), p(15.5, 6.2), p(19.0, 8.5), p(21.5, 12.0), p(19.0, 15.5), p(15.5, 17.8), p(12.0, 18.5), p(8.5, 17.8), p(5.0, 15.5), p(2.5, 12.0)], 1.8);
            painter.circle_stroke(p(12.0, 12.0), 3.0 * u, stroke);
        }
        Icon::Repost => {
            line(vec![p(4.0, 12.0), p(4.0, 9.0), p(6.0, 7.0), p(19.0, 7.0)], 2.0);
            line(vec![p(15.5, 3.5), p(19.0, 7.0), p(15.5, 10.5)], 2.0);
            line(vec![p(20.0, 12.0), p(20.0, 15.0), p(18.0, 17.0), p(5.0, 17.0)], 2.0);
            line(vec![p(8.5, 13.5), p(5.0, 17.0), p(8.5, 20.5)], 2.0);
        }
        Icon::Up => line(vec![p(6.0, 14.5), p(12.0, 8.5), p(18.0, 14.5)], 2.2),
        Icon::Down => line(vec![p(6.0, 9.5), p(12.0, 15.5), p(18.0, 9.5)], 2.2),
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
    /// главное действие
    Solid,
}

/// Отдельная область внутри готового прямоугольника.
pub fn inside(ui: &mut Ui, rect: Rect, layout: egui::Layout) -> Ui {
    ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout))
}

/// Рамка вокруг того, что выбрано с клавиатуры.
fn focus_ring(ui: &Ui, rect: Rect, response: &Response) {
    if response.has_focus() {
        ui.painter().rect_stroke(rect.expand(1.0), Rounding::same(theme::ROUND + 1.0), Stroke::new(1.5_f32, theme::c().accent_text));
    }
}

pub fn icon_button(ui: &mut Ui, icon: Icon, size: f32, look: Look) -> Response {
    let enabled = ui.is_enabled();
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let hovered = response.hovered() && enabled;
    let on = ui.ctx().animate_bool_with_time(response.id, hovered, theme::FAST);
    let (fill, ink) = match (look, enabled) {
        (Look::Solid, true) => (theme::lively(theme::c().accent, &response), theme::c().accent_ink),
        (Look::Solid, false) => (theme::c().raised, theme::c().muted),
        (Look::Ghost, true) => (theme::c().hover.gamma_multiply(on), if hovered { theme::c().text } else { theme::c().soft }),
        (Look::Ghost, false) => (Color32::TRANSPARENT, theme::c().line_strong),
    };
    ui.painter().rect_filled(rect, Rounding::same(theme::ROUND), fill);
    paint(ui, rect.center(), (size * 0.56).min(20.0), icon, ink);
    focus_ring(ui, rect, &response);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Главная кнопка: в узкой форме во всю ширину, в широком окне по подписи.
pub fn primary(ui: &mut Ui, label: &str, enabled: bool) -> bool {
    let width = ui.available_width();
    if width > 400.0 {
        return primary_short(ui, label, enabled);
    }
    primary_sized(ui, label, enabled, vec2(width, theme::TAP.max(40.0)))
}

/// Главная кнопка по ширине подписи.
pub fn primary_short(ui: &mut Ui, label: &str, enabled: bool) -> bool {
    let width = ui.painter().layout_no_wrap(label.to_string(), FontId::new(theme::BODY, theme::bold()), theme::c().text).size().x + 28.0;
    primary_sized(ui, label, enabled, vec2(width.ceil(), theme::TAP))
}

fn primary_sized(ui: &mut Ui, label: &str, enabled: bool, size: egui::Vec2) -> bool {
    let (rect, response) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let (fill, line, ink) = if enabled { (theme::lively(theme::c().accent, &response), Color32::TRANSPARENT, theme::c().accent_ink) } else { (theme::c().raised, theme::c().line, theme::c().muted) };
    ui.painter().rect(rect, Rounding::same(theme::ROUND), fill, Stroke::new(1.0_f32, line));
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, FontId::new(theme::BODY, theme::bold()), ink);
    focus_ring(ui, rect, &response);
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    } else {
        false
    }
}

/// Спокойная кнопка: приподнятая плашка с тонкой границей.
pub fn soft(ui: &mut Ui, label: &str) -> Response {
    ui.add(egui::Button::new(label).min_size(vec2(0.0, theme::TAP))).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Кнопка необратимого действия.
pub fn danger(ui: &mut Ui, label: &str) -> bool {
    ui.add(egui::Button::new(RichText::new(label).color(theme::c().danger)).min_size(vec2(0.0, theme::TAP))).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Пустой раздел: заголовок и пояснение по центру.
pub fn empty(ui: &mut Ui, title: &str, note: &str) {
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(title).family(theme::bold()));
        if !note.is_empty() {
            ui.set_max_width(360.0);
            ui.add(egui::Label::new(RichText::new(note).size(theme::SECONDARY).color(theme::c().muted)).wrap());
        }
    });
}

/// Вкладка с чертой под выбранной. -> нажали ли.
pub fn tab(ui: &mut Ui, label: &str, count: usize, selected: bool) -> bool {
    let font = FontId::new(theme::BODY, theme::bold());
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, Color32::PLACEHOLDER);
    let number = (count > 0).then(|| ui.painter().layout_no_wrap(count.min(99).to_string(), FontId::proportional(12.0), theme::c().muted));
    let extra = number.as_ref().map_or(0.0, |n| n.size().x + 4.0);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + extra, 40.0), Sense::click());
    let ink = if selected { theme::c().accent_text } else if response.hovered() { theme::c().text } else { theme::c().muted };
    let width = galley.size().x;
    ui.painter().galley(pos2(rect.left(), rect.center().y - galley.size().y / 2.0), galley, ink);
    if let Some(n) = number {
        ui.painter().galley(pos2(rect.left() + width + 4.0, rect.center().y - n.size().y / 2.0), n, theme::c().muted);
    }
    if selected {
        ui.painter().rect_filled(Rect::from_min_max(pos2(rect.left(), rect.bottom() - 2.0), rect.max), 0.0, theme::c().accent_text);
    }
    focus_ring(ui, rect, &response);
    response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Появление: прозрачность 0 → 1. Начинается заново, если в прошлом кадре этого не рисовали.
pub fn appear(ctx: &egui::Context, id: impl std::hash::Hash) -> f32 {
    let id = egui::Id::new(("appear", id));
    let (pass, now) = (ctx.cumulative_pass_nr(), ctx.input(|i| i.time));
    let start = ctx.data_mut(|d| {
        let (last, start) = d.get_temp::<(u64, f64)>(id).unwrap_or((0, now));
        let start = if pass > last + 1 { now } else { start };
        d.insert_temp(id, (pass, start));
        start
    });
    let t = ((now - start) / theme::FAST as f64).clamp(0.0, 1.0) as f32;
    if t < 1.0 {
        ctx.request_repaint();
    }
    t
}

/// Подпись над полем.
pub fn caption(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).size(theme::SECONDARY).color(theme::c().muted));
}

fn field_frame(ui: &mut Ui, left_pad: f32, body: impl FnOnce(&mut Ui) -> Response) -> Response {
    let frame = egui::Frame::none().fill(theme::c().deep).rounding(Rounding::same(theme::ROUND)).inner_margin(egui::Margin { left: 12.0 + left_pad, right: 12.0, top: 8.0, bottom: 8.0 });
    let mut prepared = frame.begin(ui);
    let response = body(&mut prepared.content_ui);
    prepared.frame.stroke = Stroke::new(1.0_f32, if response.has_focus() { theme::c().accent_text } else if response.hovered() { theme::c().line_strong } else { theme::c().line });
    prepared.end(ui);
    response
}

/// Однострочное поле с рамкой, которая подсвечивается в фокусе.
pub fn field(ui: &mut Ui, text: &mut String, hint: &str) -> Response {
    field_frame(ui, 0.0, |ui| {
        ui.add(TextEdit::singleline(text).hint_text(RichText::new(hint).color(theme::c().muted)).frame(false).desired_width(f32::INFINITY).font(FontId::proportional(theme::BODY)).margin(vec2(0.0, 0.0)))
    })
}

pub fn search_field(ui: &mut Ui, text: &mut String, hint: &str) -> Response {
    let top = ui.cursor().min;
    let response = field_frame(ui, 24.0, |ui| {
        ui.add(TextEdit::singleline(text).hint_text(RichText::new(hint).color(theme::c().muted)).frame(false).desired_width(f32::INFINITY).font(FontId::proportional(theme::BODY)).margin(vec2(0.0, 0.0)))
    });
    paint(ui, pos2(top.x + 20.0, response.rect.center().y), 16.0, Icon::Search, theme::c().muted);
    response
}

/// Поле на несколько строк с такой же рамкой, как у однострочного.
pub fn text_area(ui: &mut Ui, text: &mut String, hint: &str, rows: usize, limit: usize) -> Response {
    field_frame(ui, 0.0, |ui| {
        ui.add(TextEdit::multiline(text).hint_text(RichText::new(hint).color(theme::c().muted)).frame(false).desired_rows(rows).desired_width(f32::INFINITY).char_limit(limit).font(FontId::proportional(theme::BODY)).margin(vec2(0.0, 0.0)))
    })
}

/// Выбор из нескольких вариантов в одну строку равными долями.
pub fn segmented(ui: &mut Ui, id: &str, labels: &[&str], selected: usize) -> Option<usize> {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), theme::TAP), Sense::hover());
    ui.painter().rect(rect, Rounding::same(theme::ROUND), theme::c().deep, Stroke::new(1.0_f32, theme::c().line));
    let part = rect.width() / labels.len() as f32;
    let mut picked = None;
    for (i, label) in labels.iter().enumerate() {
        let cell = Rect::from_min_size(pos2(rect.left() + part * i as f32, rect.top()), vec2(part, rect.height()));
        let response = ui.interact(cell, egui::Id::new(("segment", id, i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if i == selected {
            ui.painter().rect(cell, Rounding::same(theme::ROUND), theme::c().hover, Stroke::new(1.0_f32, theme::c().line_strong));
        }
        let ink = if i == selected || response.hovered() { theme::c().text } else { theme::c().muted };
        ui.painter().text(cell.center(), Align2::CENTER_CENTER, *label, FontId::proportional(13.0), ink);
        if response.clicked() {
            picked = Some(i);
        }
    }
    picked
}

/// Вариант из набора. Возвращает true, если нажали.
pub fn pill(ui: &mut Ui, label: &str, selected: bool) -> bool {
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.0), Color32::PLACEHOLDER);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 24.0, 32.0), Sense::click());
    let (fill, line, ink) = if selected { (theme::c().hover, theme::c().line_strong, theme::c().text) } else if response.hovered() { (theme::c().raised, theme::c().line, theme::c().text) } else { (Color32::TRANSPARENT, theme::c().line, theme::c().muted) };
    ui.painter().rect(rect, Rounding::same(theme::ROUND), fill, Stroke::new(1.0_f32, line));
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, ink);
    focus_ring(ui, rect, &response);
    response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Всплывающее меню под значком.
pub fn menu(ui: &mut Ui, id: &str, anchor: &Response, content: impl FnOnce(&mut Ui)) {
    let id = egui::Id::new(id);
    if anchor.clicked() {
        ui.memory_mut(|m| m.toggle_popup(id));
    }
    egui::popup::popup_below_widget(ui, id, anchor, egui::PopupCloseBehavior::CloseOnClick, |ui| {
        ui.set_min_width(264.0);
        ui.spacing_mut().item_spacing.y = 0.0;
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
        ui.set_min_width(240.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        content(ui);
    });
}

/// Узор на фоне переписки, если человек его включил.
pub fn wallpaper(ui: &Ui, area: Rect, style: u8) {
    const ICONS: [Icon; 8] = [Icon::Send, Icon::Smile, Icon::Lock, Icon::Phone, Icon::Camera, Icon::Bell, Icon::Bookmark, Icon::Key];
    const STEP: f32 = 92.0;
    let ink = theme::c().raised;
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
    let (rect, response) = menu_line(ui);
    ui.painter().text(rect.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(theme::BODY), theme::c().text);
    response.clicked()
}

fn menu_line(ui: &mut Ui) -> (Rect, Response) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), theme::TAP), Sense::click());
    let hover = ui.ctx().animate_bool_with_time(response.id, response.hovered() || response.has_focus(), theme::FAST);
    ui.painter().rect_filled(rect, Rounding::same(theme::ROUND), theme::c().hover.gamma_multiply(hover));
    (rect, response.on_hover_cursor(egui::CursorIcon::PointingHand))
}

/// Один вариант из списка: выбранный отмечен галочкой.
pub fn choice(ui: &mut Ui, label: &str, on: bool) -> bool {
    let (rect, response) = menu_line(ui);
    if on {
        paint(ui, rect.left_center() + vec2(16.0, 0.0), 16.0, Icon::Check, theme::c().accent_text);
    }
    ui.painter().text(rect.left_center() + vec2(36.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(theme::BODY), if on { theme::c().text } else { theme::c().soft });
    response.clicked()
}

/// Пункт меню со значком слева: так устроены боковое меню и меню сообщения.
pub fn row(ui: &mut Ui, icon: Icon, label: &str, color: Color32) -> bool {
    let (rect, response) = menu_line(ui);
    let ink = if color == theme::c().text { theme::c().muted } else { color };
    paint(ui, rect.left_center() + vec2(20.0, 0.0), 18.0, icon, ink);
    ui.painter().text(rect.left_center() + vec2(40.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(theme::BODY), color);
    response.clicked()
}

/// Дата между сообщениями.
pub fn day_pill(ui: &mut Ui, label: &str) {
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(12.0), theme::c().muted);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    ui.painter().rect_filled(Rect::from_center_size(row.center(), galley.size() + vec2(16.0, 6.0)), Rounding::same(theme::ROUND), theme::c().main);
    ui.painter().galley(row.center() - galley.size() / 2.0, galley, theme::c().muted);
}

/// Переключатель с подписью.
pub fn toggle(ui: &mut Ui, on: &mut bool, label: &str) {
    let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), theme::TAP), Sense::click());
    if response.clicked() {
        *on = !*on;
    }
    let track = Rect::from_min_size(row.right_center() - vec2(36.0, 10.0), vec2(36.0, 20.0));
    let t = ui.ctx().animate_bool_with_time(response.id, *on, theme::FAST);
    let line = if response.hovered() { theme::c().line_strong } else { theme::c().line };
    ui.painter().rect(track, Rounding::same(theme::ROUND), theme::c().deep, Stroke::new(1.0_f32, line));
    ui.painter().rect_filled(track, Rounding::same(theme::ROUND), theme::c().accent.gamma_multiply(t));
    let knob = pos2(if *on { track.right() - 10.0 } else { track.left() + 10.0 }, track.center().y);
    ui.painter().rect_filled(Rect::from_center_size(knob, vec2(14.0, 14.0)), Rounding::same(4.0), if *on { theme::c().accent_ink } else { theme::c().muted });
    ui.painter().text(row.left_center(), Align2::LEFT_CENTER, label, FontId::proportional(theme::BODY), theme::c().text);
    focus_ring(ui, track, &response);
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
}

/// Ссылка-текст.
pub fn text_link(ui: &mut Ui, label: &str) -> bool {
    let galley = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.0), Color32::PLACEHOLDER);
    let (rect, response) = ui.allocate_exact_size(galley.size() + vec2(0.0, 8.0), Sense::click());
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, if response.hovered() { theme::c().text } else { theme::c().accent_text });
    focus_ring(ui, rect, &response);
    response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Сообщение об ошибке.
pub fn error_box(ui: &mut Ui, text: &str) {
    egui::Frame::none().fill(theme::c().danger.gamma_multiply(0.1)).stroke(Stroke::new(1.0_f32, theme::c().danger.gamma_multiply(0.4))).rounding(Rounding::same(theme::ROUND)).inner_margin(egui::Margin::symmetric(12.0, 8.0)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(egui::Label::new(RichText::new(text).size(13.0).color(theme::c().danger)).wrap());
    });
}

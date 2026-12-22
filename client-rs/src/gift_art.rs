//! Картинки подарков: каждая рисуется кистью по номеру экземпляра, поэтому у всех подарков одной серии разный узор,
//! как у генеративных NFT. Тот же узор рисует веб-версия (dialogs.js, giftArt): алгоритм там повторён один в один.
use eframe::egui::{self, vec2, Color32, Pos2, Rect, Rounding, Shape, Stroke};
use std::f32::consts::TAU;

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// Полупрозрачный цвет, предумноженный в обычном (гамма) пространстве, как смешивает браузер.
/// `from_rgba_unmultiplied` в egui умножает иначе, и слои складываются ярче: центр иконок выгорал в белый.
fn alpha(c: Color32, a: f32) -> Color32 {
    let a = a.clamp(0.0, 1.0);
    let m = |v: u8| (v as f32 * a).round() as u8;
    Color32::from_rgba_premultiplied(m(c.r()), m(c.g()), m(c.b()), (a * 255.0).round() as u8)
}

/// mulberry32: тот же генератор в JS, чтобы узор не зависел от программы.
struct Rng(u32);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x6D2B79F5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        ((t ^ (t >> 14)) as f64 / 4294967296.0) as f32
    }
}

fn seed_of(id: &str, serial: i64) -> u32 {
    let mut h: u32 = 2166136261;
    for b in id.bytes() {
        h = (h ^ b as u32).wrapping_mul(16777619);
    }
    h ^ (serial as u32).wrapping_mul(2654435761)
}

pub fn paint(painter: &egui::Painter, rect: Rect, id: &str, color: Color32, serial: i64) {
    let s = rect.width();
    let c = rect.center();
    let mut r = Rng(seed_of(id, serial));
    // оттенок сдвигается от номера к номеру
    let tint = mix(color, Color32::from_rgb(color.g(), color.b(), color.r()), r.next() * 0.25);
    let base = mix(Color32::from_rgb(0x0c, 0x0c, 0x12), tint, 0.16);
    let round = Rounding::same(s * 0.16);
    painter.rect_filled(rect, round, base);
    let p = painter.with_clip_rect(rect);
    for k in 0..9 {
        let t = k as f32 / 9.0;
        p.circle_filled(c, s * (0.52 - t * 0.42), alpha(tint, 0.07 + t * 0.08));
    }
    for _ in 0..10 {
        let at = Pos2::new(rect.left() + s * r.next(), rect.top() + s * r.next());
        p.circle_filled(at, s * (0.005 + 0.01 * r.next()), alpha(Color32::WHITE, 0.25 + 0.4 * r.next()));
    }
    let bright = mix(tint, Color32::WHITE, 0.45);
    match id {
        "iskra" => {
            let n = 8 + (r.next() * 7.0) as usize;
            for i in 0..n {
                let a = i as f32 * TAU / n as f32 + (r.next() - 0.5) * 0.2;
                let (dx, dy) = (a.cos(), a.sin());
                let len = s * (0.2 + 0.22 * r.next());
                p.line_segment([c + vec2(dx, dy) * s * 0.08, c + vec2(dx, dy) * len], Stroke::new(s * 0.028, alpha(bright, 0.9)));
            }
            p.circle_filled(c, s * 0.12, alpha(tint, 0.55));
            p.circle_filled(c, s * 0.075, bright);
            p.circle_filled(c, s * 0.035, Color32::WHITE);
        }
        "pulsar" => {
            let n = 3 + (r.next() * 3.0) as usize;
            for i in 0..n {
                let rad = s * (0.1 + i as f32 * (0.06 + 0.02 * r.next()));
                p.circle_stroke(c, rad, Stroke::new(s * (0.018 + 0.02 * r.next()), alpha(bright, 0.95 - i as f32 * 0.14)));
            }
            let tilt = (r.next() - 0.5) * 0.6;
            for sign in [-1.0f32, 1.0] {
                let end = c + vec2(tilt.sin(), -tilt.cos()) * s * 0.5 * sign;
                p.line_segment([c, end], Stroke::new(s * 0.025, alpha(bright, 0.6)));
            }
            p.circle_filled(c, s * 0.055, Color32::WHITE);
        }
        "prizma" => {
            let (a, b, d) = (c + vec2(0.0, -s * 0.22), c + vec2(-s * 0.2, s * 0.15), c + vec2(s * 0.2, s * 0.15));
            p.add(Shape::convex_polygon(vec![a, b, d], alpha(Color32::WHITE, 0.14), Stroke::new(s * 0.016, alpha(Color32::WHITE, 0.8))));
            p.line_segment([Pos2::new(rect.left(), c.y - s * 0.02), c + vec2(-s * 0.06, -s * 0.02)], Stroke::new(s * 0.022, Color32::WHITE));
            let n = 5 + (r.next() * 3.0) as usize;
            for i in 0..n {
                let t = i as f32 / (n - 1) as f32;
                let hue = Color32::from_rgb((255.0 * (1.0 - t)) as u8, (180.0 * (1.0 - (t - 0.5).abs() * 2.0) + 60.0) as u8, (255.0 * t) as u8);
                p.line_segment([c + vec2(s * 0.08, -s * 0.02), Pos2::new(rect.right(), rect.top() + s * (0.22 + 0.56 * t))], Stroke::new(s * 0.022, alpha(mix(hue, tint, 0.25), 0.9)));
            }
        }
        "kometa" => {
            let head = c + vec2(s * 0.18, -s * 0.18);
            let dir = vec2(-1.0, 1.0).normalized();
            for i in 0..34 {
                let t = i as f32 / 34.0;
                let at = head + dir * s * (0.05 + 0.5 * t) + vec2(r.next() - 0.5, r.next() - 0.5) * s * (0.03 + 0.1 * t);
                p.circle_filled(at, s * (0.032 * (1.0 - t) + 0.006), alpha(mix(Color32::WHITE, tint, t), 0.85 - t * 0.7));
            }
            p.circle_filled(head, s * 0.15, alpha(tint, 0.35));
            p.circle_filled(head, s * 0.095, bright);
            p.circle_filled(head, s * 0.05, Color32::WHITE);
        }
        "avrora" => {
            for band in 0..3 {
                let amp = s * (0.06 + 0.07 * r.next());
                let phase = r.next() * TAU;
                let freq = 1.2 + r.next() * 1.5;
                let y0 = c.y + s * (band as f32 - 1.0) * 0.17;
                let col = match band {
                    0 => bright,
                    1 => tint,
                    _ => mix(tint, Color32::from_rgb(120, 255, 200), 0.5),
                };
                let pts: Vec<Pos2> = (0..=28).map(|i| {
                    let t = i as f32 / 28.0;
                    Pos2::new(rect.left() + s * (0.06 + 0.88 * t), y0 + (t * TAU * freq + phase).sin() * amp)
                }).collect();
                p.add(Shape::line(pts.clone(), Stroke::new(s * 0.09, alpha(col, 0.22))));
                p.add(Shape::line(pts, Stroke::new(s * 0.035, alpha(col, 0.95))));
            }
        }
        _ => {
            // «Сингулярность»: чёрная дыра с диском
            let tilt = (r.next() - 0.5) * 0.7;
            let (st, ct) = tilt.sin_cos();
            for i in 0..4 {
                let (rx, ry) = (s * (0.34 - i as f32 * 0.05), s * (0.1 - i as f32 * 0.012));
                let pts: Vec<Pos2> = (0..=40).map(|k| {
                    let a = k as f32 / 40.0 * TAU;
                    let (x, y) = (rx * a.cos(), ry * a.sin());
                    c + vec2(x * ct - y * st, x * st + y * ct)
                }).collect();
                p.add(Shape::line(pts, Stroke::new(s * (0.028 - i as f32 * 0.004), alpha(mix(bright, tint, i as f32 / 4.0), 0.95))));
            }
            p.circle_filled(c, s * 0.13, Color32::BLACK);
            p.circle_stroke(c, s * 0.13, Stroke::new(s * 0.014, alpha(Color32::WHITE, 0.85)));
        }
    }
    painter.rect_stroke(rect, round, Stroke::new(1.5_f32, alpha(mix(tint, Color32::WHITE, 0.4), 0.8)));
}

/// Плитка подарка нужного размера; с подписью «№N» внизу, если показываем номер.
pub fn tile(ui: &mut egui::Ui, size: f32, id: &str, color: Color32, serial: i64, show_number: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    paint(ui.painter(), rect, id, color, serial);
    if show_number {
        let font = egui::FontId::proportional((size * 0.16).max(10.0));
        ui.painter().text(rect.right_bottom() - vec2(size * 0.07, size * 0.05), egui::Align2::RIGHT_BOTTOM, format!("№{serial}"), font, Color32::WHITE);
    }
    response
}

#[cfg(test)]
mod preview {
    use super::*;

    /// Рисует иконки в PPM через сетку треугольников egui: так видно, что реально получится на экране.
    #[test]
    #[ignore]
    fn dump_icons() {
        let out = std::env::var("GIFT_PREVIEW").expect("GIFT_PREVIEW=путь.ppm");
        let ids = [("iskra", "#ffb454"), ("pulsar", "#4fd1d9"), ("prizma", "#b57cff"), ("kometa", "#5ba6ff"), ("avrora", "#46e3a0"), ("singularnost", "#ff5c8a")];
        let size = 200.0_f32;
        let (w, h) = (ids.len() as u32 * 220, 220u32);
        let ctx = egui::Context::default();
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32))), ..Default::default() };
        let full = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().frame(egui::Frame::none().fill(Color32::from_rgb(0x18, 0x18, 0x1a))).show(ctx, |ui| {
                for (i, (id, hex)) in ids.iter().enumerate() {
                    let c = Color32::from_rgb(u8::from_str_radix(&hex[1..3], 16).unwrap(), u8::from_str_radix(&hex[3..5], 16).unwrap(), u8::from_str_radix(&hex[5..7], 16).unwrap());
                    let rect = Rect::from_min_size(Pos2::new(10.0 + i as f32 * 220.0, 10.0), vec2(size, size));
                    paint(ui.painter(), rect, id, c, 1);
                }
            });
        });
        let prims = ctx.tessellate(full.shapes, 1.0);
        let mut buf = vec![[0x18 as f32, 0x18 as f32, 0x1a as f32]; (w * h) as usize];
        for p in prims {
            let egui::epaint::Primitive::Mesh(m) = p.primitive else { continue };
            let clip = p.clip_rect;
            for t in m.indices.chunks(3) {
                let v = [m.vertices[t[0] as usize], m.vertices[t[1] as usize], m.vertices[t[2] as usize]];
                let (minx, maxx) = (v.iter().map(|q| q.pos.x).fold(f32::MAX, f32::min).floor().max(clip.min.x).max(0.0), v.iter().map(|q| q.pos.x).fold(f32::MIN, f32::max).ceil().min(clip.max.x).min(w as f32));
                let (miny, maxy) = (v.iter().map(|q| q.pos.y).fold(f32::MAX, f32::min).floor().max(clip.min.y).max(0.0), v.iter().map(|q| q.pos.y).fold(f32::MIN, f32::max).ceil().min(clip.max.y).min(h as f32));
                let area = (v[1].pos.x - v[0].pos.x) * (v[2].pos.y - v[0].pos.y) - (v[2].pos.x - v[0].pos.x) * (v[1].pos.y - v[0].pos.y);
                if area.abs() < 1e-6 {
                    continue;
                }
                for y in miny as u32..maxy as u32 {
                    for x in minx as u32..maxx as u32 {
                        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                        let w0 = ((v[1].pos.x - px) * (v[2].pos.y - py) - (v[2].pos.x - px) * (v[1].pos.y - py)) / area;
                        let w1 = ((v[2].pos.x - px) * (v[0].pos.y - py) - (v[0].pos.x - px) * (v[2].pos.y - py)) / area;
                        let w2 = 1.0 - w0 - w1;
                        if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                            continue;
                        }
                        let ch = |f: fn(Color32) -> u8| w0 * f(v[0].color) as f32 + w1 * f(v[1].color) as f32 + w2 * f(v[2].color) as f32;
                        let (r, g, b, a) = (ch(|c| c.r()), ch(|c| c.g()), ch(|c| c.b()), ch(|c| c.a()) / 255.0);
                        let d = &mut buf[(y * w + x) as usize];
                        *d = [r + d[0] * (1.0 - a), g + d[1] * (1.0 - a), b + d[2] * (1.0 - a)];
                    }
                }
            }
        }
        let mut file = format!("P6\n{w} {h}\n255\n").into_bytes();
        for p in buf {
            file.extend(p.iter().map(|v| v.clamp(0.0, 255.0) as u8));
        }
        std::fs::write(out, file).unwrap();
    }
}

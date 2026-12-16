//! Стикеры: капля «Виби» в разных настроениях. Те же рисунки, что в веб-версии (src/renderer/js/extras.js).
use eframe::egui::{self, vec2};

const EYES: &str = "M36 46v4M64 46v4";
const SMILE: &str = "M34 64q16 14 32 0";

/// (имя в сообщении, подпись, линии лица)
fn all() -> [(&'static str, &'static str, String); 10] {
    [
        ("hello", "Привет", format!("{EYES}{SMILE}M82 40l8-14M86 46l12-6M78 32l2-14")),
        ("ok", "Отлично", format!("M31 48l5-6 5 6M59 48l5-6 5 6{SMILE}M76 74l7 8 13-16")),
        ("love", "Люблю", format!("M36 52l-7-7a4.5 4.5 0 017-5 4.5 4.5 0 017 5zM64 52l-7-7a4.5 4.5 0 017-5 4.5 4.5 0 017 5z{SMILE}")),
        ("laugh", "Смешно", "M30 44l10 5-10 5M70 44l-10 5 10 5M32 62h36q-4 20-18 20t-18-20z".into()),
        ("sad", "Грустно", format!("{EYES}M36 74q14-14 28 0M30 56q-6 10 0 14t0-14z")),
        ("angry", "Злюсь", format!("M28 36l16 8M72 36l-16 8{EYES}M36 72h28")),
        ("wow", "Ого", "M36 40a5 7 0 1010 0 5 7 0 10-10 0M54 40a5 7 0 1010 0 5 7 0 10-10 0M42 72a8 10 0 1016 0 8 10 0 10-16 0".into()),
        ("party", "Ура", "M31 48l5-6 5 6M59 48l5-6 5 6M32 62q18 24 36 0zM14 30l8 6M86 30l-8 6M20 12l4 9M80 12l-4 9".into()),
        ("sleep", "Сплю", "M30 48q6 5 12 0M58 48q6 5 12 0M44 70h12M74 24h12l-12 12h12M88 8h8l-8 8h8".into()),
        ("think", "Думаю", format!("{EYES}M38 68l24-5M62 82q10-2 12-12M74 26q10-12 16-2t-8 14v4M82 50v1")),
    ]
}

fn svg(name: &str, face: &str) -> String {
    let fill = match name {
        "love" | "angry" => "#f27a70",
        "sad" | "sleep" => "#7fb6e8",
        "party" | "ok" => "#5fd3a6",
        _ => "#f2b84b",
    };
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100' width='256' height='256'>\
<path d='M50 6C78 6 92 30 92 56c0 26-18 38-42 38S8 82 8 56C8 30 22 6 50 6z' fill='{fill}' stroke='#000' stroke-opacity='0.25' stroke-width='2'/>\
<path d='{face}' fill='none' stroke='#2b1d05' stroke-width='3.6' stroke-linecap='round' stroke-linejoin='round'/></svg>"
    )
}

fn image(name: &str, face: &str, size: f32) -> egui::Image<'static> {
    egui::Image::from_bytes(format!("bytes://sticker-{name}.svg"), svg(name, face).into_bytes()).fit_to_exact_size(vec2(size, size))
}

/// Стикер в переписке.
pub fn show(ui: &mut egui::Ui, name: &str) {
    match all().iter().find(|(n, _, _)| *n == name) {
        Some((n, label, face)) => {
            ui.add(image(n, face, 128.0)).on_hover_text(*label);
        }
        None => {
            ui.label(egui::RichText::new("Стикер из новой версии").color(crate::theme::MUTED).italics());
        }
    }
}

/// Сетка выбора. -> имя выбранного стикера.
pub fn picker(ui: &mut egui::Ui) -> Option<&'static str> {
    let mut chosen = None;
    egui::Grid::new("stickers").spacing(vec2(4.0, 4.0)).show(ui, |ui| {
        for (i, (name, label, face)) in all().iter().enumerate() {
            let button = egui::ImageButton::new(image(name, face, 56.0)).frame(false);
            if ui.add(button).on_hover_text(*label).clicked() {
                chosen = Some(*name);
            }
            if i % 5 == 4 {
                ui.end_row();
            }
        }
    });
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Каждый стикер — корректный SVG, и имена проходят проверку сервера (2–20 латинских букв).
    #[test]
    fn stickers_render() {
        for (name, _, face) in all() {
            assert!((2..=20).contains(&name.len()) && name.chars().all(|c| c.is_ascii_lowercase()));
            let picture = egui_extras::image::load_svg_bytes(svg(name, &face).as_bytes()).expect(name);
            let painted = picture.pixels.iter().filter(|p| p.a() == 255).count();
            assert!(painted > picture.pixels.len() / 3, "{name} нарисовался пустым");
        }
    }
}

//! Оформление меню в терминале: цвета, очистка экрана, название, рамка с состоянием и колонки пунктов.
//! Если вывод идёт не в терминал или задан NO_COLOR, всё печатается обычным текстом.
use std::io::{IsTerminal, Write};
use std::process::{Command, Stdio};

pub const VIOLET: &str = "38;5;141";
pub const BLUE: &str = "38;5;75";
pub const GREEN: &str = "38;5;78";
pub const RED: &str = "38;5;203";
pub const AMBER: &str = "38;5;215";
pub const DIM: &str = "38;5;245";
pub const BOLD: &str = "1";

pub fn fancy() -> bool {
    std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

pub fn paint(code: &str, text: &str) -> String {
    if fancy() {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

/// Очищает экран вместе с прокруткой.
pub fn clear() {
    if fancy() {
        print!("\x1b[H\x1b[2J\x1b[3J");
        let _ = std::io::stdout().flush();
    }
}

/// Ширина окна терминала.
pub fn width() -> usize {
    let from_stty = Command::new("stty")
        .arg("size")
        .stdin(Stdio::inherit())
        .stderr(Stdio::null())
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().nth(1).and_then(|w| w.parse().ok()));
    from_stty.or_else(|| std::env::var("COLUMNS").ok().and_then(|v| v.parse().ok())).filter(|w| *w >= 20).unwrap_or(80)
}

const LOGO: [&str; 4] = [
    r" _    ___   ___  __  __   _    ___ ___    _   __  __ ",
    r"| |  / _ \ / _ \|  \/  | /_\  / __| _ \  /_\ |  \/  |",
    r"| |_| (_) | (_) | |\/| |/ _ \| (_ |   / / _ \| |\/| |",
    r"|____\___/ \___/|_|  |_/_/ \_\___|_|_\/_/ \_\_|  |_|",
];
const FADE: [&str; 4] = ["38;5;177", "38;5;141", "38;5;105", "38;5;75"];

pub fn logo(width: usize) {
    if width < 60 {
        println!("\n {}", paint("1;38;5;141", "∞ LOOMAGRAM"));
        return;
    }
    println!();
    for (line, color) in LOGO.iter().zip(FADE) {
        println!("  {}", paint(color, line));
    }
}

/// Кусок строки: цвет и текст.
pub type Part = (&'static str, String);

fn length(parts: &[Part]) -> usize {
    parts.iter().map(|(_, t)| t.chars().count()).sum()
}

/// Рамка вокруг строк; слишком длинные строки переносятся по кускам.
pub fn panel(lines: &[Vec<Part>], width: usize) {
    let inner = width.saturating_sub(6).clamp(24, 74);
    let mut rows: Vec<Vec<Part>> = Vec::new();
    for line in lines {
        let mut row: Vec<Part> = Vec::new();
        for part in line {
            if length(&row) + part.1.chars().count() > inner && !row.is_empty() {
                rows.push(std::mem::take(&mut row));
            }
            // один кусок длиннее рамки обрезаем: иначе правая граница уезжает
            let text = if part.1.chars().count() > inner { format!("{}…", part.1.chars().take(inner - 1).collect::<String>()) } else { part.1.clone() };
            row.push((part.0, text));
        }
        rows.push(row);
    }
    println!("  {}", paint(VIOLET, &format!("╭{}╮", "─".repeat(inner + 2))));
    for row in &rows {
        let pad = " ".repeat(inner.saturating_sub(length(row)));
        let text: String = row.iter().map(|(c, t)| paint(c, t)).collect();
        println!("  {} {text}{pad} {}", paint(VIOLET, "│"), paint(VIOLET, "│"));
    }
    println!("  {}", paint(VIOLET, &format!("╰{}╯", "─".repeat(inner + 2))));
}

/// Раздел меню: название, цвет и пункты (номер, подпись).
pub struct Section {
    pub title: &'static str,
    pub color: &'static str,
    pub items: &'static [(&'static str, &'static str)],
}

const COLUMN: usize = 28;

fn cell(section: &Section, row: usize) -> String {
    if row == 0 {
        return format!("{}{}", paint(&format!("1;{}", section.color), section.title), " ".repeat(COLUMN.saturating_sub(section.title.chars().count())));
    }
    match section.items.get(row - 1) {
        Some((key, label)) => {
            let used = 4 + label.chars().count();
            format!("{} {label}{}", paint(section.color, &format!("{key:>3}")), " ".repeat(COLUMN.saturating_sub(used)))
        }
        None => " ".repeat(COLUMN),
    }
}

/// Широкое окно — разделы колонками, узкое (телефон) — друг под другом.
pub fn menu(sections: &[Section], width: usize) {
    println!();
    if width >= COLUMN * sections.len() + 2 {
        let rows = sections.iter().map(|s| s.items.len()).max().unwrap_or(0) + 1;
        for row in 0..rows {
            let line: String = sections.iter().map(|s| cell(s, row)).collect();
            println!("  {}", line.trim_end());
        }
    } else {
        for section in sections {
            for row in 0..=section.items.len() {
                println!("  {}", cell(section, row).trim_end());
            }
            println!();
        }
    }
}

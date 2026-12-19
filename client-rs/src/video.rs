//! Видео из переписки: своего проигрывателя MP4 (H.264) у программы нет, поэтому файл расшифровывается,
//! кладётся во временную папку и открывается в системном проигрывателе.
use std::path::PathBuf;

/// Расширения, которые открываем. Расширение файла на диске берётся только отсюда: под видом ролика
/// нельзя подсунуть программу или скрипт.
const KINDS: [&str; 6] = ["mp4", "webm", "mov", "mkv", "avi", "m4v"];

/// Расширение ролика, если это видео: по имени, а тип не должен противоречить.
pub fn kind(name: &str, mime: &str) -> Option<&'static str> {
    if !(mime.starts_with("video/") || mime == "application/octet-stream" || mime.is_empty()) {
        return None;
    }
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    KINDS.iter().find(|k| **k == ext).copied()
}

fn folder() -> PathBuf {
    std::env::temp_dir().join("loomagram-video")
}

/// Расшифрованные ролики не копятся на диске: чистим при запуске программы.
pub fn clear() {
    let _ = std::fs::remove_dir_all(folder());
}

/// Записывает ролик во временную папку. Имя на диске своё: из id остаются только буквы и цифры.
pub fn store(id: &str, ext: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let id: String = id.chars().filter(char::is_ascii_alphanumeric).take(64).collect();
    let dir = folder();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.{ext}", if id.is_empty() { "video" } else { &id }));
    std::fs::write(&path, bytes)?;
    Ok(path)
}

/// Открывает записанный ролик в системном проигрывателе.
pub fn open_external(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(windows)]
    let mut command = std::process::Command::new("explorer");
    #[cfg(not(windows))]
    let mut command = std::process::Command::new("xdg-open");
    command.arg(path).spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_video_files_are_opened() {
        assert_eq!(kind("Desktop 2026.12.19 - 17.41.11.01.mp4", "video/mp4"), Some("mp4"));
        assert_eq!(kind("a.MOV", "application/octet-stream"), Some("mov"));
        assert_eq!(kind("virus.exe", "video/mp4"), None);
        assert_eq!(kind("virus.mp4.bat", "video/mp4"), None);
        assert_eq!(kind("page.mp4", "text/html"), None);
        assert_eq!(kind("noext", "video/mp4"), None);
    }
}

//! Жизнь программы на компьютере: значок в трее, запуск вместе с системой, один экземпляр.
use std::sync::atomic::{AtomicBool, Ordering};

/// Окно убрано в трей: считаем, что человек его не видит.
pub static HIDDEN: AtomicBool = AtomicBool::new(false);
/// Выбрали «Выйти»: крестик больше не прячет окно.
pub static QUIT: AtomicBool = AtomicBool::new(false);

pub fn hidden() -> bool {
    HIDDEN.load(Ordering::Relaxed)
}

pub const AUTOSTART_LABEL: &str = if cfg!(windows) { "Запускать вместе с Windows" } else { "Запускать при входе в систему" };

#[cfg(windows)]
mod imp {
    use super::*;
    use std::sync::atomic::AtomicIsize;
    use tray_icon::{
        menu::{Menu, MenuEvent, MenuItem},
        Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    };
    use windows_sys::Win32::{
        Foundation::{GetLastError, ERROR_ALREADY_EXISTS, ERROR_SUCCESS},
        System::{
            Registry::{RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ},
            Threading::{CreateEventW, SetEvent, WaitForSingleObject, INFINITE},
        },
        UI::WindowsAndMessaging::*,
    };

    static WINDOW: AtomicIsize = AtomicIsize::new(0);
    const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const NAME: &str = "Loomagram";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// false — программа уже запущена: ей отправлен сигнал показать окно, этой копии надо выйти.
    pub fn single_instance() -> bool {
        // отладочные копии с отдельной папкой данных живут рядом с настоящей
        if std::env::var_os("LOOMAGRAM_CLIENT_DATA").is_some() {
            return true;
        }
        unsafe {
            let event = CreateEventW(std::ptr::null(), 0, 0, wide("Local\\Loomagram-show").as_ptr());
            if event.is_null() {
                return true;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                SetEvent(event);
                return false;
            }
            let event = event as isize;
            std::thread::spawn(move || loop {
                if WaitForSingleObject(event as _, INFINITE) != 0 {
                    break;
                }
                show();
            });
        }
        true
    }

    // Скрытое окно Windows не перерисовывает, и программа перестала бы разбирать сообщения и звонки.
    // Поэтому окно остаётся «видимым», но полностью прозрачным, без кнопки на панели задач и мимо мыши.
    fn set_shown(shown: bool) {
        let window = WINDOW.load(Ordering::Relaxed) as windows_sys::Win32::Foundation::HWND;
        if window.is_null() {
            return;
        }
        HIDDEN.store(!shown, Ordering::Relaxed);
        unsafe {
            let ghost = (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW) as isize;
            let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
            ShowWindow(window, SW_HIDE);
            if shown {
                SetWindowLongPtrW(window, GWL_EXSTYLE, style & !ghost);
                ShowWindow(window, if IsIconic(window) != 0 { SW_RESTORE } else { SW_SHOW });
                SetForegroundWindow(window);
            } else {
                SetWindowLongPtrW(window, GWL_EXSTYLE, style | ghost);
                SetLayeredWindowAttributes(window, 0, 0, LWA_ALPHA);
                ShowWindow(window, SW_SHOWNA);
            }
        }
    }

    pub fn show() {
        set_shown(true);
    }

    pub fn hide() {
        set_shown(false);
    }

    pub struct Tray {
        _icon: TrayIcon,
    }

    pub fn tray(cc: &eframe::CreationContext<'_>) -> Option<Tray> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let RawWindowHandle::Win32(handle) = cc.window_handle().ok()?.as_raw() else { return None };
        WINDOW.store(handle.hwnd.get(), Ordering::Relaxed);
        let picture = image::load_from_memory(include_bytes!("../../src/main/icon.png")).ok()?.resize(32, 32, image::imageops::FilterType::Lanczos3).to_rgba8();
        let (w, h) = picture.dimensions();
        let menu = Menu::new();
        let open = MenuItem::with_id("open", "Открыть Loomagram", true, None);
        let quit = MenuItem::with_id("quit", "Выйти", true, None);
        menu.append_items(&[&open, &quit]).ok()?;
        let icon = TrayIconBuilder::new()
            .with_tooltip("Loomagram")
            .with_icon(Icon::from_rgba(picture.into_raw(), w, h).ok()?)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()
            .ok()?;
        let ctx = cc.egui_ctx.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if event.id.0 == "quit" {
                QUIT.store(true, Ordering::Relaxed);
                show();
                ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Close);
                ctx.request_repaint();
            } else {
                show();
            }
        }));
        TrayIconEvent::set_event_handler(Some(|event: TrayIconEvent| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show();
            }
        }));
        Some(Tray { _icon: icon })
    }

    pub fn autostart() -> bool {
        unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), wide(NAME).as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) == ERROR_SUCCESS }
    }

    pub fn set_autostart(on: bool) -> bool {
        unsafe {
            if !on {
                return RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), wide(NAME).as_ptr()) == ERROR_SUCCESS;
            }
            let Ok(exe) = std::env::current_exe() else { return false };
            let command = wide(&format!("\"{}\" --hidden", exe.display()));
            RegSetKeyValueW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), wide(NAME).as_ptr(), REG_SZ, command.as_ptr().cast(), (command.len() * 2) as u32) == ERROR_SUCCESS
        }
    }
}

#[cfg(all(unix, not(target_os = "android")))]
mod imp {
    use std::path::PathBuf;

    // Трея в Linux нет: крестик закрывает программу.
    pub struct Tray;

    pub fn single_instance() -> bool {
        true
    }

    pub fn tray(_cc: &eframe::CreationContext<'_>) -> Option<Tray> {
        None
    }

    pub fn hide() {}

    fn entry() -> Option<PathBuf> {
        Some(dirs::config_dir()?.join("autostart").join("loomagram.desktop"))
    }

    pub fn autostart() -> bool {
        entry().map_or(false, |p| p.exists())
    }

    pub fn set_autostart(on: bool) -> bool {
        let Some(path) = entry() else { return false };
        if !on {
            return std::fs::remove_file(path).is_ok();
        }
        let Ok(exe) = std::env::current_exe() else { return false };
        let text = format!("[Desktop Entry]\nType=Application\nName=Loomagram\nExec=\"{}\"\nIcon=loomagram\nX-GNOME-Autostart-enabled=true\n", exe.display());
        path.parent().map_or(false, |dir| std::fs::create_dir_all(dir).is_ok()) && std::fs::write(&path, text).is_ok()
    }
}

#[cfg(any(target_os = "android", target_arch = "wasm32"))]
mod imp {
    pub struct Tray;

    pub fn tray(_cc: &eframe::CreationContext<'_>) -> Option<Tray> {
        None
    }

    pub fn hide() {}

    pub fn autostart() -> bool {
        false
    }

    pub fn set_autostart(_on: bool) -> bool {
        false
    }
}

pub use imp::*;

#[cfg(test)]
mod tests {
    /// Автозапуск включается и выключается. Настройку человека в конце возвращаем как была.
    #[test]
    #[ignore]
    fn autostart_toggles() {
        let before = super::autostart();
        assert!(super::set_autostart(true) && super::autostart());
        assert!(super::set_autostart(false) && !super::autostart());
        if before {
            super::set_autostart(true);
        }
    }
}

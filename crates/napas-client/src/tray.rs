//! Windows tray: closing the window hides Napas there (workers keep running, new messages come
//! up on the desktop island); the icon's menu opens, locks or quits it. Autostart is a value in
//! `HKCU\…\Run` that starts Napas hidden in the tray.

use makepad_widgets::*;
use windows_sys::Win32::{
    Foundation::ERROR_FILE_NOT_FOUND,
    System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW},
};

use crate::App;

const TRAY: LiveId = live_id!(napas_tray);
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "Napas";
/// Autostart passes it: the window starts hidden in the tray.
const HIDDEN_ARG: &str = "--tray";

#[cfg(feature = "telegram")]
pub(crate) const APP_ID: &str = "Napas.Client";

#[cfg(feature = "telegram")]
pub(crate) fn register_notifications() {
    use ::windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    let key = wide(&format!(r"Software\Classes\AppUserModelId\{APP_ID}"));
    let display = wide("Napas");
    // The unpackaged app needs a stable identity before Makepad creates its windows.
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(::windows::core::PCWSTR(wide(APP_ID).as_ptr()));
        RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), wide("DisplayName").as_ptr(),
            REG_SZ, display.as_ptr().cast(), (display.len() * 2) as u32);
    }
}

#[cfg(feature = "telegram")]
fn anonymous_setting(write: Option<bool>) -> bool {
    use windows_sys::Win32::System::Registry::{REG_DWORD, RRF_RT_REG_DWORD};
    let key = wide(r"Software\Napas");
    let name = wide("AnonymousNotifications");
    let mut value = 1u32;
    // Default to private previews on first run or when the setting cannot be read.
    unsafe {
        if let Some(on) = write {
            RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_DWORD,
                (&u32::from(on) as *const u32).cast(), 4);
        }
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD,
            std::ptr::null_mut(), (&mut value as *mut u32).cast(), &mut 4) != 0 || value != 0
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A speech bubble, 32x32 alpha; Windows draws it white or black to match the taskbar.
fn glyph() -> TrayImage {
    let n = 32u32;
    let alpha = (0..n * n)
        .map(|i| {
            let (x, y) = ((i % n) as f32 + 0.5, (i / n) as f32 + 0.5);
            // Rounded body 3..29 x 4..23, radius 6, and a tail down to the left.
            let (dx, dy) = ((x - 16.0).abs() - 7.0, (y - 13.5).abs() - 3.5);
            let body = (dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0)) - 6.0;
            let tail = (x >= 7.0 && (20.0..=28.0).contains(&y) && x <= 7.0 + (28.0 - y) * 0.9) as u8 as f32;
            let inside = (0.5 - body).clamp(0.0, 1.0).max(tail);
            (inside * 255.0) as u8
        })
        .collect();
    TrayImage { width: n, height: n, alpha }
}

fn autostart() -> bool {
    let (key, value) = (wide(RUN_KEY), wide(RUN_VALUE));
    let mut size = 0u32;
    // SAFETY: valid NUL-terminated strings; a null buffer only asks whether the value exists.
    unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) == 0 }
}

fn set_autostart(on: bool) -> bool {
    let (key, value) = (wide(RUN_KEY), wide(RUN_VALUE));
    if !on {
        // SAFETY: valid NUL-terminated strings.
        let result = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) };
        return result == 0 || result == ERROR_FILE_NOT_FOUND;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let command = wide(&format!("\"{}\" {HIDDEN_ARG}", exe.display()));
    // SAFETY: `command` is a NUL-terminated UTF-16 string of exactly `len * 2` bytes.
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), REG_SZ, command.as_ptr().cast(), (command.len() * 2) as u32) == 0 }
}

impl App {
    fn show_autostart(&mut self, cx: &mut Cx, on: bool) {
        let toggle = self.ui.check_box(cx, ids!(autostart_enabled));
        if toggle.active(cx) != on {
            toggle.set_active(cx, on, Animate::No);
        }
        toggle.set_text(if on { "Вкл" } else { "Выкл" });
    }

    fn show_main(&mut self, cx: &mut Cx, visible: bool) {
        self.ui.window(cx, ids!(main_window)).set_visible(cx, visible);
        if !visible {
            self.main_focused = false;
            self.show_weather(cx);
            // A hidden window never loses focus when it started hidden: the island moves out now.
            #[cfg(feature = "telegram")]
            self.island_to_desktop(cx);
        }
    }

    /// True when the event was the tray's alone.
    pub(crate) fn tray_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        let main = self.ui.window(cx, ids!(main_window)).window_id();
        match event {
            Event::Startup => {
                cx.set_tray(TrayIcon {
                    id: TRAY,
                    image: glyph(),
                    tooltip: "Napas".into(),
                    menu: vec![
                        TrayMenuItem::item(live_id!(open), "Открыть"),
                        TrayMenuItem::item(live_id!(lock), "Заблокировать"),
                        TrayMenuItem::Line,
                        TrayMenuItem::item(live_id!(quit), "Выход"),
                    ],
                    dropdown: false,
                });
                self.show_autostart(cx, autostart());
                #[cfg(feature = "telegram")]
                self.set_anonymous(cx, anonymous_setting(None));
                if std::env::args().any(|arg| arg == HIDDEN_ARG) {
                    self.show_main(cx, false);
                }
                false
            }
            Event::WindowCloseRequested(close) if Some(close.window_id) == main => {
                close.accept_close.set(false);
                self.show_main(cx, false);
                true
            }
            Event::TrayClick(click) if click.tray == TRAY => {
                self.show_main(cx, true);
                true
            }
            Event::TrayMenu(menu) if menu.tray == TRAY => {
                match menu.item {
                    item if item == live_id!(open) => self.show_main(cx, true),
                    item if item == live_id!(lock) => self.lock_vault(cx),
                    item if item == live_id!(quit) => {
                        // Stores the open draft and the Persona list before the process ends.
                        self.end_session(cx);
                        crate::chat_worker::wait_stopped(std::time::Duration::from_secs(3));
                        cx.quit()
                    }
                    _ => {}
                }
                true
            }
            Event::Actions(actions) => {
                #[cfg(feature = "telegram")]
                if let Some(on) = self.ui.check_box(cx, ids!(anonymous_enabled)).changed(actions) {
                    let saved = anonymous_setting(Some(on));
                    self.set_anonymous(cx, saved || on);
                    if saved != on {
                        self.status(cx, "Не удалось сохранить настройку уведомлений Windows");
                    }
                }
                if let Some(on) = self.ui.check_box(cx, ids!(autostart_enabled)).changed(actions) {
                    // A failed write shows the real state again.
                    let on = if set_autostart(on) { on } else { autostart() };
                    self.show_autostart(cx, on);
                }
                false
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn glyph_is_a_filled_bubble() {
        let glyph = super::glyph();
        let at = |x: u32, y: u32| glyph.alpha[(y * glyph.width + x) as usize];
        assert_eq!(glyph.alpha.len(), 32 * 32);
        assert_eq!(at(16, 13), 255, "centre of the bubble");
        assert_eq!(at(0, 0), 0, "corner");
        assert_eq!(at(8, 24), 255, "tail");
        assert_eq!(at(28, 28), 0, "right of the tail");
    }
}

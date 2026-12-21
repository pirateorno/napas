//! The desktop Floating Island on Windows: Makepad 2 has no notice windows on
//! Win32, so the second Makepad window is turned into a topmost tool window
//! (no taskbar button, never takes the focus, rounded by a window region).

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT},
    Graphics::Gdi::{CreateRoundRectRgn, DeleteObject, SetWindowRgn},
    System::Threading::GetCurrentProcessId,
    UI::{
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::{
            EnumWindows, GWL_EXSTYLE, GetCursorPos, GetWindowRect, GWL_STYLE, GetWindowLongPtrW, GetWindowTextW,
            GetWindowThreadProcessId, HWND_TOPMOST, IsIconic, IsWindowVisible, SPI_GETWORKAREA,
            SW_HIDE, SW_RESTORE, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOSIZE, SWP_SHOWWINDOW,
            SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
            SystemParametersInfoW, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_THICKFRAME,
        },
    },
};

const ISLAND_TITLE: &str = "Napas Island";
const MAIN_TITLE: &str = "Napas Client";
/// Gap between the island and the top of the work area, in logical pixels.
const MARGIN: f64 = 10.0;

/// The island window, found once Makepad has made it.
#[derive(Default)]
pub(crate) struct IslandWindow {
    hwnd: Option<HWND>,
    /// Lookups stop after this many events: no window means no desktop island.
    tries: u32,
}

impl IslandWindow {
    /// Finds and restyles the window; false while Makepad has not made it yet.
    pub(crate) fn ready(&mut self) -> bool {
        if self.hwnd.is_none() && self.tries < 10_000 {
            self.tries += 1;
            self.hwnd = own_window(ISLAND_TITLE);
            if let Some(hwnd) = self.hwnd {
                restyle(hwnd);
            }
        }
        self.hwnd.is_some()
    }

    /// Shows the island at the top centre of the work area at this logical
    /// size and corner radius, above every window, without taking the focus.
    /// Also puts it back on top: Win+D («Show desktop») hides even topmost windows.
    pub(crate) fn show(&mut self, size: (f64, f64), radius: f64) -> bool {
        if !self.ready() {
            return false;
        }
        let Some(hwnd) = self.hwnd else { return false };
        let mut work = RECT::default();
        // SPI_GETWORKAREA writes one RECT in physical screen coordinates.
        if unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) }
            == 0
        {
            return false;
        }
        let scale = f64::from(unsafe { GetDpiForWindow(hwnd) }.max(96)) / 96.0;
        let px = |value: f64| (value * scale).round() as i32;
        let (w, h) = (px(size.0), px(size.1));
        let corner = px(radius * 2.0);
        let x = work.left + (work.right - work.left - w) / 2;
        let y = work.top + px(MARGIN);
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                // Win+D hides the window itself; show it again without the focus.
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            let region = CreateRoundRectRgn(0, 0, w + 1, h + 1, corner, corner);
            // The window owns the region only if the call succeeds.
            if !region.is_null() && SetWindowRgn(hwnd, region, 1) == 0 {
                DeleteObject(region);
            }
            SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        true
    }

    /// The mouse is over the island: it grows like on hover in the window.
    pub(crate) fn cursor_inside(&self) -> bool {
        let Some(hwnd) = self.hwnd else { return false };
        let mut cursor = POINT::default();
        let mut rect = RECT::default();
        unsafe {
            IsWindowVisible(hwnd) != 0
                && GetCursorPos(&mut cursor) != 0
                && GetWindowRect(hwnd, &mut rect) != 0
                && (rect.left..rect.right).contains(&cursor.x)
                && (rect.top..rect.bottom).contains(&cursor.y)
        }
    }

    pub(crate) fn hide(&self) {
        if let Some(hwnd) = self.hwnd {
            unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
    }
}

/// Brings Napas's main window back from the tray or from behind others.
pub(crate) fn raise_main() {
    if let Some(hwnd) = main_window() {
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd);
        }
    }
}

pub(crate) fn main_window() -> Option<HWND> {
    own_window(MAIN_TITLE)
}

fn restyle(hwnd: HWND) {
    unsafe {
        ShowWindow(hwnd, SW_HIDE);
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let style = (style & !(WS_CAPTION | WS_THICKFRAME)) | WS_POPUP;
        SetWindowLongPtrW(hwnd, GWL_STYLE, style as isize);
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let ex = (ex & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE);
    }
}

/// A top-level window of this process with exactly this title.
fn own_window(title: &str) -> Option<HWND> {
    struct Search {
        title: Vec<u16>,
        found: Option<HWND>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> i32 {
        let search = unsafe { &mut *(data as *mut Search) };
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid != unsafe { GetCurrentProcessId() } {
            return 1;
        }
        let mut text = [0u16; 64];
        let len = unsafe { GetWindowTextW(hwnd, text.as_mut_ptr(), text.len() as i32) };
        let len = usize::try_from(len).unwrap_or(0);
        // The main window is the visible one; the island may be hidden.
        if text[..len] == search.title[..] {
            let main = search.title != ISLAND_TITLE.encode_utf16().collect::<Vec<_>>();
            if !main || unsafe { IsWindowVisible(hwnd) } != 0 {
                search.found = Some(hwnd);
                return 0;
            }
        }
        1
    }
    let mut search = Search {
        title: title.encode_utf16().collect(),
        found: None,
    };
    unsafe { EnumWindows(Some(visit), &mut search as *mut Search as LPARAM) };
    search.found
}

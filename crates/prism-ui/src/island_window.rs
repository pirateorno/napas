//! The desktop Floating Island on Windows: Makepad 2 has no notice windows on
//! Win32, so the second Makepad window is turned into a topmost tool window
//! (no taskbar button, never takes the focus, rounded by a window region).

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT},
    Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn},
    System::Threading::GetCurrentProcessId,
    UI::{
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::{
            EnumWindows, GWL_EXSTYLE, GetCursorPos, GetWindowRect, GWL_STYLE, GetWindowLongPtrW, GetWindowTextW,
            GetWindowThreadProcessId, HWND_TOPMOST, IsIconic, IsWindowVisible, SPI_GETWORKAREA,
            SW_HIDE, SW_RESTORE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
            SWP_SHOWWINDOW,
            SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
            SystemParametersInfoW, WS_CAPTION, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_THICKFRAME,
        },
    },
};

const ISLAND_TITLE: &str = "Prism Island";
const MAIN_TITLE: &str = "Prism";
/// Logical size of the capsule and its gap to the work area's edge.
const WIDTH: f64 = 400.0;
const HEIGHT: f64 = 72.0;
const MARGIN: f64 = 16.0;
/// Diameter of the region's corner: the capsule's 13 pt radius (`corner: 27` in lib.rs).
const CORNER: f64 = 26.0;

/// The island window, found once Makepad has made it.
#[derive(Default)]
pub(crate) struct IslandWindow {
    hwnd: Option<HWND>,
    /// Lookups stop after this many events: no window means no desktop island.
    tries: u32,
    /// Top-left corner the island was dragged to, in screen pixels.
    position: Option<(i32, i32)>,
    /// A press on the island: the cursor and the window's corner then.
    press: Option<(POINT, (i32, i32))>,
    moved: bool,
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

    /// Shows the island in the bottom-right corner of the work area, above
    /// every window, without taking the focus.
    pub(crate) fn show(&mut self) -> bool {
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
        let (w, h, gap) = (
            (WIDTH * scale).round() as i32,
            (HEIGHT * scale).round() as i32,
            (MARGIN * scale).round() as i32,
        );
        let corner = (CORNER * scale).round() as i32;
        // A dragged island keeps its place, pulled back inside a work area that shrank.
        let (x, y) = self.position.map_or((work.right - w - gap, work.bottom - h - gap), |(x, y)| {
            (x.clamp(work.left, (work.right - w).max(work.left)), y.clamp(work.top, (work.bottom - h).max(work.top)))
        });
        unsafe {
            SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, w + 1, h + 1, corner, corner), 1);
            SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        true
    }

    pub(crate) fn begin_drag(&mut self) {
        let Some(hwnd) = self.hwnd else { return };
        let mut cursor = POINT::default();
        let mut rect = RECT::default();
        if unsafe { GetCursorPos(&mut cursor) } != 0 && unsafe { GetWindowRect(hwnd, &mut rect) } != 0 {
            self.press = Some((cursor, (rect.left, rect.top)));
            self.moved = false;
        }
    }

    /// Follows the cursor once it has moved `slop` logical pixels; true while it does.
    pub(crate) fn drag(&mut self, slop: f64) -> bool {
        let (Some(hwnd), Some((start, (left, top)))) = (self.hwnd, self.press) else { return false };
        let mut cursor = POINT::default();
        if unsafe { GetCursorPos(&mut cursor) } == 0 {
            return false;
        }
        let (dx, dy) = (cursor.x - start.x, cursor.y - start.y);
        let scale = f64::from(unsafe { GetDpiForWindow(hwnd) }.max(96)) / 96.0;
        if !self.moved && f64::from(dx).hypot(f64::from(dy)) < slop * scale {
            return false;
        }
        self.moved = true;
        let (x, y) = (left + dx, top + dy);
        self.position = Some((x, y));
        unsafe { SetWindowPos(hwnd, HWND_TOPMOST, x, y, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE) };
        true
    }

    pub(crate) fn end_drag(&mut self) {
        self.press = None;
    }

    pub(crate) fn hide(&self) {
        if let Some(hwnd) = self.hwnd {
            unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
    }
}

/// Brings Prism's main window back from the tray or from behind others.
pub(crate) fn raise_main() {
    if let Some(hwnd) = own_window(MAIN_TITLE) {
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd);
        }
    }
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

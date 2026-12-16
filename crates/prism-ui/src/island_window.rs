//! The desktop Floating Island on Windows: Makepad 2 has no notice windows on
//! Win32, so the second Makepad window is turned into a topmost tool window
//! (no taskbar button, never takes the focus, rounded by a window region).

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, RECT},
    Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn},
    System::{
        LibraryLoader::{GetModuleHandleW, GetProcAddress},
        Threading::GetCurrentProcessId,
    },
    UI::{
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::{
            EnumWindows, GWL_EXSTYLE, GWL_STYLE, GetWindowLongPtrW, GetWindowTextW,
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
const HEIGHT: f64 = 56.0;
const MARGIN: f64 = 16.0;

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
        unsafe {
            SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, w + 1, h + 1, h, h), 1);
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                work.right - w - gap,
                work.bottom - h - gap,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        true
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
    acrylic(hwnd);
}

/// Frosted desktop behind the island. Windows 10 1803+ has no public API for
/// it, only user32's `SetWindowCompositionAttribute` (the system backdrop
/// attribute needs Windows 11 22H2); where it is missing the call fails
/// and the island stays see-through.
fn acrylic(hwnd: HWND) {
    #[repr(C)]
    struct AccentPolicy {
        state: u32,
        flags: u32,
        /// AABBGGRR.
        color: u32,
        animation: u32,
    }
    #[repr(C)]
    struct CompositionData {
        attribute: u32,
        data: *mut core::ffi::c_void,
        size: usize,
    }
    type SetAttribute = unsafe extern "system" fn(HWND, *mut CompositionData) -> i32;
    // Not in user32.lib: looked up at run time.
    let user32 = unsafe { GetModuleHandleW(windows_sys::w!("user32.dll")) };
    let Some(set) = (unsafe { GetProcAddress(user32, windows_sys::s!("SetWindowCompositionAttribute")) }) else {
        return;
    };
    let set: SetAttribute = unsafe { std::mem::transmute(set) };
    const WCA_ACCENT_POLICY: u32 = 19;
    const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;
    // C_SURFACE (#1f2c3c) at 60%.
    let mut policy = AccentPolicy { state: ACCENT_ENABLE_ACRYLICBLURBEHIND, flags: 0, color: 0x993c_2c1f, animation: 0 };
    let mut data = CompositionData {
        attribute: WCA_ACCENT_POLICY,
        data: (&mut policy as *mut AccentPolicy).cast(),
        size: size_of::<AccentPolicy>(),
    };
    unsafe { set(hwnd, &mut data) };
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

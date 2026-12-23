//! Taskbar overlay for the current account. Explorer copies the icon.
use super::ChatUi;
use ::windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UI::{
            Shell::{ITaskbarList3, TaskbarList},
            WindowsAndMessaging::{CreateIcon, DestroyIcon, HICON},
        },
    },
    core::{HSTRING, Result},
};

#[derive(Default)]
pub(super) struct Badge(u32);

impl ChatUi {
    pub(super) fn update_badge(&mut self, force: bool) {
        // Forum read states already include their topics.
        let count = self
            .snapshot
            .read_states
            .iter()
            .filter(|r| napas_telegram::split_topic(&r.channel).is_none())
            .filter_map(|r| r.unread_count)
            .fold(0u32, u32::saturating_add);
        if (force || count != self.badge.0) && overlay(count).is_ok() {
            self.badge.0 = count;
        }
    }
}

impl Drop for Badge {
    fn drop(&mut self) {
        if self.0 != 0 {
            let _ = overlay(0);
        }
    }
}

fn overlay(count: u32) -> Result<()> {
    let Some(hwnd) = crate::island_window::main_window() else {
        return Err(::windows::core::Error::empty());
    };
    // SAFETY: Makepad initializes COM on this thread. The 1-bit mask and BGRA
    // bitmap both cover 32x32 pixels and outlive CreateIcon.
    unsafe {
        let bar: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)?;
        bar.HrInit()?;
        if count == 0 {
            return bar.SetOverlayIcon(
                HWND(hwnd),
                HICON::default(),
                ::windows::core::PCWSTR::null(),
            );
        }
        let pixels = badge_pixels(count);
        let icon = CreateIcon(
            None,
            32,
            32,
            1,
            32,
            [0u8; 128].as_ptr(),
            pixels.as_ptr().cast(),
        )?;
        let label = HSTRING::from(format!("Непрочитанных сообщений: {count}"));
        let result = bar.SetOverlayIcon(HWND(hwnd), icon, &label);
        let _ = DestroyIcon(icon);
        result
    }
}

/// A blue disc with the number in the system font, as BGRA.
fn badge_pixels(count: u32) -> [u32; 1024] {
    // Drawn four times larger and averaged down, which smooths the disc and the digits.
    const SCALE: i32 = 4;
    const SIDE: i32 = 32 * SCALE;
    let label = if count > 99 { "99+".to_owned() } else { count.to_string() };
    let height = SCALE * [24, 21, 16][label.len() - 1];
    let ink = digits(&label, SIDE, height);
    let mut pixels = [0; 1024];
    for y in 0..32 {
        for x in 0..32 {
            let (mut disc, mut text) = (0, 0);
            for (dy, dx) in (0..SCALE).flat_map(|dy| (0..SCALE).map(move |dx| (dy, dx))) {
                let (px, py) = (x * SCALE + dx, y * SCALE + dy);
                if (2 * px + 1 - SIDE).pow(2) + (2 * py + 1 - SIDE).pow(2) <= SIDE * SIDE {
                    disc += 1;
                    text += (ink.get((py * SIDE + px) as usize).copied().unwrap_or(0) & 0xff) as i32;
                }
            }
            if disc > 0 {
                let mix = |back: i32| ((back * 255 * disc + (255 - back) * text) / (255 * disc)) as u32;
                let alpha = (255 * disc / (SCALE * SCALE)) as u32;
                pixels[(y * 32 + x) as usize] = alpha << 24 | mix(0x2f) << 16 | mix(0x7d) << 8 | mix(0xd1);
            }
        }
    }
    pixels
}

/// White text on black in the middle of a `side` square; empty when GDI refuses.
fn digits(label: &str, side: i32, height: i32) -> Vec<u32> {
    use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};
    let face: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
    let text: Vec<u16> = label.encode_utf16().collect();
    // SAFETY: every handle is checked and released here; the bits are copied before the bitmap goes.
    unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        if dc.is_null() {
            return Vec::new();
        }
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        (info.bmiHeader.biWidth, info.bmiHeader.biHeight) = (side, -side);
        (info.bmiHeader.biPlanes, info.bmiHeader.biBitCount) = (1, 32);
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        let mut pixels = Vec::new();
        if !bitmap.is_null() && !bits.is_null() {
            let font = CreateFontW(
                -height, 0, 0, 0, 700, 0, 0, 0,
                DEFAULT_CHARSET.into(), OUT_DEFAULT_PRECIS.into(), CLIP_DEFAULT_PRECIS.into(), ANTIALIASED_QUALITY.into(), 0, face.as_ptr(),
            );
            let old_bitmap = SelectObject(dc, bitmap);
            let old_font = SelectObject(dc, font);
            SetTextColor(dc, 0x00ff_ffff);
            SetBkMode(dc, TRANSPARENT as _);
            let mut area = RECT { left: 0, top: 0, right: side, bottom: side };
            DrawTextW(dc, text.as_ptr(), text.len() as i32, &mut area, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOCLIP);
            GdiFlush();
            pixels = std::slice::from_raw_parts(bits.cast::<u32>(), (side * side) as usize).to_vec();
            SelectObject(dc, old_font);
            SelectObject(dc, old_bitmap);
            DeleteObject(font);
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        DeleteDC(dc);
        pixels
    }
}

#[test]
fn badge_caps_large_counts() {
    assert_ne!(badge_pixels(1), badge_pixels(10));
    assert_ne!(badge_pixels(99), badge_pixels(100));
    assert_eq!(badge_pixels(100), badge_pixels(u32::MAX));
    assert_eq!(badge_pixels(1)[0], 0);
    let white = |count| badge_pixels(count).iter().filter(|p| *p & 0xff_ffff == 0xff_ffff).count();
    assert!(white(8) > 20 && white(100) > 20, "digits are drawn: {} {}", white(8), white(100));
    if let Ok(path) = std::env::var("NAPAS_BADGE_PNG") {
        let mut sheet = image::RgbaImage::new(96, 32);
        for (i, count) in [7, 42, 500].into_iter().enumerate() {
            for (at, p) in badge_pixels(count).iter().enumerate() {
                let [b, g, r, a] = p.to_le_bytes();
                sheet.put_pixel((i * 32 + at % 32) as u32, (at / 32) as u32, image::Rgba([r, g, b, a]));
            }
        }
        sheet.save(path).unwrap();
    }
}

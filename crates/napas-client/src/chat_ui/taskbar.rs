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

fn badge_pixels(count: u32) -> [u32; 1024] {
    // Five rows of three bits, last glyph is a plus.
    const GLYPHS: [u16; 11] = [
        0b111_101_101_101_111,
        0b010_110_010_010_111,
        0b111_001_111_100_111,
        0b111_001_111_001_111,
        0b101_101_111_001_001,
        0b111_100_111_001_111,
        0b111_100_111_101_111,
        0b111_001_010_010_010,
        0b111_101_111_101_111,
        0b111_101_111_001_111,
        0b000_010_111_010_000,
    ];
    let mut pixels = [0; 1024];
    for y in 0..32i32 {
        for x in 0..32i32 {
            if (2 * x - 31).pow(2) + (2 * y - 31).pow(2) <= 32 * 32 {
                pixels[(y * 32 + x) as usize] = 0xffc32945;
            }
        }
    }
    let label = if count > 99 {
        "99+".into()
    } else {
        count.to_string()
    };
    let scale = if label.len() == 3 { 2 } else { 3 };
    let left = (32 - (4 * label.len() - 1) * scale) / 2;
    for (i, ch) in label.bytes().enumerate() {
        let glyph = GLYPHS[if ch == b'+' { 10 } else { (ch - b'0') as usize }];
        for y in 0..15 {
            for x in 0..3 * scale {
                if glyph & (1 << (14 - y / 3 * 3 - x / scale)) != 0 {
                    pixels[(8 + y) * 32 + left + i * 4 * scale + x] = 0xffffffff;
                }
            }
        }
    }
    pixels
}

#[test]
fn badge_caps_large_counts() {
    assert_ne!(badge_pixels(1), badge_pixels(10));
    assert_ne!(badge_pixels(99), badge_pixels(100));
    assert_eq!(badge_pixels(100), badge_pixels(u32::MAX));
    assert_eq!(badge_pixels(1)[0], 0);
}

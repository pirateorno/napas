//! Skins: the whole look (colors, shapes, shaders, chrome) the UI script is built with.
//!
//! `script_mod` reads the active skin through `#(skin::…)`; switching re-runs it with
//! `request_style_reload`, so the tree is restyled in place. The choice lives in a plain
//! `skin` file in the profile root: it is read before the vault opens and holds no secret.

use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

use makepad_widgets::{BaseTheme, Cx, Vec4, set_base_theme};

static RETRO: AtomicBool = AtomicBool::new(false);
static LOADED: AtomicBool = AtomicBool::new(false);

fn file() -> Option<PathBuf> {
    crate::chat_worker::profile().parent().map(|root| root.join("skin"))
}

/// Reads the saved skin before the UI script first runs; later runs keep the switched one.
pub(crate) fn load(cx: &mut Cx) {
    if LOADED.swap(true, Ordering::Relaxed) {
        return;
    }
    let saved = file().and_then(|path| std::fs::read_to_string(path).ok());
    apply(cx, saved.as_deref().map(str::trim) == Some("retro"));
}

/// Switches the skin, saves it and restyles the running UI.
pub(crate) fn switch(cx: &mut Cx, retro: bool) {
    if retro == is_retro() {
        return;
    }
    if let Some(path) = file() {
        let _ = std::fs::write(path, if retro { "retro" } else { "glass" });
    }
    apply(cx, retro);
    cx.request_style_reload();
}

fn apply(cx: &mut Cx, retro: bool) {
    RETRO.store(retro, Ordering::Relaxed);
    set_base_theme(cx, if retro { BaseTheme::Light } else { BaseTheme::Dark });
}

pub(crate) fn is_retro() -> bool {
    RETRO.load(Ordering::Relaxed)
}

/// 1.0 in the 90s skin: shaders branch on it through a `retro` uniform.
pub(crate) fn flag() -> f64 {
    if is_retro() { 1.0 } else { 0.0 }
}

/// A color per skin, as 0xRRGGBB.
pub(crate) fn color(glass: u32, retro: u32) -> Vec4 {
    Vec4::from_u32((if is_retro() { retro } else { glass }) << 8 | 0xff)
}

/// A number per skin (sizes, corners, visibility as 0/1).
pub(crate) fn pick(glass: f64, retro: f64) -> f64 {
    if is_retro() { retro } else { glass }
}

#[cfg(test)]
mod tests {
    #[test]
    fn colors_are_opaque_rgb() {
        let c = super::color(0x10131f, 0xc0c0c0);
        assert_eq!((c.x * 255.0).round() as u32, 0x10);
        assert_eq!(c.w, 1.0);
    }
}

//! Skins: the whole look (colors, shapes, shaders, chrome, font) the UI script is built with.
//!
//! `script_mod` reads the active skin through `#(skin::…)`; switching re-runs it with
//! `request_style_reload`, so the tree is restyled in place. The choice lives in a plain
//! `skin` file in the profile root: it is read before the vault opens and holds no secret.

use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, AtomicU8, Ordering},
};

use makepad_widgets::{BaseTheme, Cx, LiveId, NoTrap, ScriptValue, ScriptVm, Vec4, id, set_base_theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Skin {
    /// Dark glass, the default.
    Glass,
    /// Windows 95.
    Retro,
    /// Windows 7 Aero.
    Aero,
}

impl Skin {
    const ALL: [Skin; 3] = [Skin::Glass, Skin::Retro, Skin::Aero];

    fn name(self) -> &'static str {
        match self {
            Skin::Glass => "glass",
            Skin::Retro => "retro",
            Skin::Aero => "aero",
        }
    }

    fn parse(text: &str) -> Skin {
        Skin::ALL.into_iter().find(|skin| skin.name() == text.trim()).unwrap_or(Skin::Glass)
    }
}

static SKIN: AtomicU8 = AtomicU8::new(0);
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
    apply(cx, Skin::parse(saved.as_deref().unwrap_or_default()));
}

/// Switches the skin, saves it and restyles the running UI.
pub(crate) fn switch(cx: &mut Cx, skin: Skin) {
    if skin == current() {
        return;
    }
    if let Some(path) = file() {
        let _ = std::fs::write(path, skin.name());
    }
    apply(cx, skin);
    cx.request_style_reload();
}

fn apply(cx: &mut Cx, skin: Skin) {
    SKIN.store(skin as u8, Ordering::Relaxed);
    set_base_theme(cx, if skin == Skin::Glass { BaseTheme::Dark } else { BaseTheme::Light });
}

pub(crate) fn current() -> Skin {
    Skin::ALL[SKIN.load(Ordering::Relaxed) as usize]
}

/// 1.0 in the 90s skin: shaders branch on it through a `retro` uniform.
pub(crate) fn retro() -> f64 {
    if current() == Skin::Retro { 1.0 } else { 0.0 }
}

/// 1.0 in the Windows 7 skin: shaders branch on it through an `aero` uniform.
pub(crate) fn aero() -> f64 {
    if current() == Skin::Aero { 1.0 } else { 0.0 }
}

/// A color per skin, as 0xRRGGBB.
pub(crate) fn color(glass: u32, retro: u32, aero: u32) -> Vec4 {
    opaque(pick_of(glass, retro, aero))
}

fn opaque(rgb: u32) -> Vec4 {
    Vec4::from_u32(rgb << 8 | 0xff)
}

/// A number per skin (sizes, corners, weights).
pub(crate) fn pick(glass: f64, retro: f64, aero: f64) -> f64 {
    pick_of(glass, retro, aero)
}

fn pick_of<T>(glass: T, retro: T, aero: T) -> T {
    match current() {
        Skin::Glass => glass,
        Skin::Retro => retro,
        Skin::Aero => aero,
    }
}

/// The installed Windows face the skin draws with instead of the bundled Inter: Tahoma
/// for the 90s, Segoe UI for Windows 7, none for glass or when this PC lacks it.
pub(crate) fn font() -> String {
    let (name, file) = pick_of(("", ""), ("Tahoma", "tahoma.ttf"), ("Segoe UI", "segoeui.ttf"));
    let windows = std::env::var_os("WINDIR").map(PathBuf::from);
    let installed = windows.is_some_and(|dir| dir.join("Fonts").join(file).is_file());
    if installed && !file.is_empty() { name.to_owned() } else { String::new() }
}

/// Puts the skin's Windows face in front of every theme text style. Makepad builds the
/// theme fonts before our script and lets labels inherit them, so the first member of
/// each family is changed in place; the next script run (glass) builds fresh ones.
pub(crate) fn install_font(vm: &mut ScriptVm) {
    let name = font();
    if name.is_empty() {
        return;
    }
    let theme = vm.module(id!(theme));
    let bold = pick(600.0, 700.0, 600.0);
    for (role, weight) in [(id!(font_regular), 400.0), (id!(font_label), 400.0), (id!(font_bold), bold)] {
        let Some(style) = vm.value(theme, role).as_object() else { continue };
        let Some(family) = vm.value(style, id!(font_family)).as_object() else { continue };
        if vm.heap().vec_len(family) == 0 {
            continue;
        }
        let Some(first) = vm.heap().vec_key_value(family, 0, NoTrap).value.as_object() else { continue };
        let system = vm.new_string(&name);
        vm.set_value(first, id!(res), ScriptValue::NIL);
        vm.set_value(first, id!(system), system);
        vm.set_value(first, id!(weight), weight);
        vm.set_value(first, id!(asc), 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::Skin;

    #[test]
    fn colors_are_opaque_rgb() {
        // Not through `color`: other tests' apps load the skin, a process-wide setting.
        let c = super::opaque(0x10131f);
        assert_eq!((c.x * 255.0).round() as u32, 0x10);
        assert_eq!(c.w, 1.0);
    }

    #[test]
    fn saved_names_round_trip_and_junk_is_glass() {
        for skin in Skin::ALL {
            assert_eq!(Skin::parse(skin.name()), skin);
        }
        assert_eq!(Skin::parse("aero\n"), Skin::Aero);
        assert_eq!(Skin::parse("vista"), Skin::Glass);
    }
}

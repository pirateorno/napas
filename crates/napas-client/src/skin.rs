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
    /// Glass, the default.
    Glass,
    /// Windows 95.
    Retro,
    /// Windows 7 Aero.
    Aero,
    /// Plain flat panels: the glass palette without glass, wallpaper or gloss.
    Plain,
}

impl Skin {
    const ALL: [Skin; 4] = [Skin::Glass, Skin::Retro, Skin::Aero, Skin::Plain];

    fn name(self) -> &'static str {
        match self {
            Skin::Glass => "glass",
            Skin::Retro => "retro",
            Skin::Aero => "aero",
            Skin::Plain => "plain",
        }
    }

    /// The canonical look when no mode was ever chosen: dark glass and plain, light Windows.
    fn dark_by_default(self) -> bool {
        matches!(self, Skin::Glass | Skin::Plain)
    }
}

/// `"aero light"`, `"glass dark"`; a bare old `"retro"` keeps its canonical mode, junk is dark glass.
fn parse(text: &str) -> (Skin, bool) {
    let mut words = text.split_whitespace();
    let skin = words.next().and_then(|word| Skin::ALL.into_iter().find(|skin| skin.name() == word));
    let Some(skin) = skin else { return (Skin::Glass, true) };
    let dark = match words.next() {
        Some("dark") => true,
        Some("light") => false,
        _ => skin.dark_by_default(),
    };
    (skin, dark)
}

static SKIN: AtomicU8 = AtomicU8::new(0);
static DARK: AtomicBool = AtomicBool::new(true);
static LOADED: AtomicBool = AtomicBool::new(false);
/// Falling weather over the UI: 0 none, 1 snow, 2 rain.
static WEATHER: AtomicU8 = AtomicU8::new(0);

/// The weather word after the skin and mode in the `skin` file; anything else is none.
fn parse_weather(text: &str) -> u8 {
    match text.split_whitespace().nth(2) {
        Some("snow") => 1,
        Some("rain") => 2,
        _ => 0,
    }
}

fn file() -> Option<PathBuf> {
    crate::chat_worker::profile().parent().map(|root| root.join("skin"))
}

/// Reads the saved skin before the UI script first runs; later runs keep the switched one.
pub(crate) fn load(cx: &mut Cx) {
    if LOADED.swap(true, Ordering::Relaxed) {
        return;
    }
    let saved = file().and_then(|path| std::fs::read_to_string(path).ok());
    let (skin, dark) = parse(saved.as_deref().unwrap_or_default());
    WEATHER.store(parse_weather(saved.as_deref().unwrap_or_default()), Ordering::Relaxed);
    apply(cx, skin, dark);
}

/// Switches the skin and/or its mode, saves them and restyles the running UI.
pub(crate) fn switch(cx: &mut Cx, skin: Skin, dark: bool) {
    if (skin, dark) == (current(), is_dark()) {
        return;
    }
    apply(cx, skin, dark);
    save();
    cx.request_style_reload();
}

/// Switches the falling weather (0 none, 1 snow, 2 rain), saves it and restyles the UI.
pub(crate) fn switch_weather(cx: &mut Cx, kind: u8) {
    if WEATHER.swap(kind, Ordering::Relaxed) == kind {
        return;
    }
    save();
    cx.request_style_reload();
}

fn save() {
    let Some(path) = file() else { return };
    let weather = ["none", "snow", "rain"][WEATHER.load(Ordering::Relaxed) as usize];
    let mode = if is_dark() { "dark" } else { "light" };
    let _ = std::fs::write(path, format!("{} {mode} {weather}", current().name()));
}

/// The weather for the `weather` shader uniform: 0 none, 1 snow, 2 rain.
pub(crate) fn weather() -> f64 {
    f64::from(WEATHER.load(Ordering::Relaxed))
}

/// Whether the weather layer draws at all: its shader animates, so hidden means no repaints.
pub(crate) fn weather_on() -> bool {
    WEATHER.load(Ordering::Relaxed) != 0
}

fn apply(cx: &mut Cx, skin: Skin, dark: bool) {
    SKIN.store(skin as u8, Ordering::Relaxed);
    DARK.store(dark, Ordering::Relaxed);
    set_base_theme(cx, if dark { BaseTheme::Dark } else { BaseTheme::Light });
}

pub(crate) fn current() -> Skin {
    Skin::ALL[SKIN.load(Ordering::Relaxed) as usize]
}

pub(crate) fn is_dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

/// 1.0 in dark mode: shaders mix their light and dark colours by a `dark` uniform.
pub(crate) fn dark() -> f64 {
    if is_dark() { 1.0 } else { 0.0 }
}

/// 1.0 in the 90s skin: shaders branch on it through a `retro` uniform.
pub(crate) fn retro() -> f64 {
    if current() == Skin::Retro { 1.0 } else { 0.0 }
}

/// 1.0 in the plain skin: glass shaders draw flat fills through a `plain` uniform.
pub(crate) fn plain() -> f64 {
    if current() == Skin::Plain { 1.0 } else { 0.0 }
}

/// 1.0 in the Windows 7 skin: shaders branch on it through an `aero` uniform.
pub(crate) fn aero() -> f64 {
    if current() == Skin::Aero { 1.0 } else { 0.0 }
}

/// A color per skin and mode, as 0xRRGGBB: glass dark/light, 90s dark/light, Windows 7 dark/light.
pub(crate) fn color(gd: u32, gl: u32, rd: u32, rl: u32, ad: u32, al: u32) -> Vec4 {
    opaque(of_mode(pick_of((gd, gl), (rd, rl), (ad, al))))
}

/// Like [`color`] with alpha, as 0xRRGGBBAA.
pub(crate) fn rgba(gd: u32, gl: u32, rd: u32, rl: u32, ad: u32, al: u32) -> Vec4 {
    Vec4::from_u32(of_mode(pick_of((gd, gl), (rd, rl), (ad, al))))
}

fn opaque(rgb: u32) -> Vec4 {
    Vec4::from_u32(rgb << 8 | 0xff)
}

fn of_mode<T>((dark, light): (T, T)) -> T {
    if is_dark() { dark } else { light }
}

/// A number per skin (sizes, corners, weights); the plain skin takes the glass one.
pub(crate) fn pick(glass: f64, retro: f64, aero: f64) -> f64 {
    pick_of(glass, retro, aero)
}

/// Like [`pick`] where the plain skin differs from glass (blur, gaps, panel corners).
pub(crate) fn pick4(glass: f64, retro: f64, aero: f64, plain: f64) -> f64 {
    if current() == Skin::Plain { plain } else { pick_of(glass, retro, aero) }
}

fn pick_of<T>(glass: T, retro: T, aero: T) -> T {
    match current() {
        Skin::Glass | Skin::Plain => glass,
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
    fn saved_names_round_trip_and_junk_is_dark_glass() {
        for skin in Skin::ALL {
            for dark in [true, false] {
                let saved = format!("{} {}", skin.name(), if dark { "dark" } else { "light" });
                assert_eq!(super::parse(&saved), (skin, dark));
            }
        }
        // Files from before modes keep the look they had.
        assert_eq!(super::parse("retro"), (Skin::Retro, false));
        assert_eq!(super::parse("aero\n"), (Skin::Aero, false));
        assert_eq!(super::parse("glass"), (Skin::Glass, true));
        assert_eq!(super::parse("vista dark"), (Skin::Glass, true));
    }

    #[test]
    fn weather_is_the_third_word() {
        assert_eq!(super::parse_weather("glass dark snow"), 1);
        assert_eq!(super::parse_weather("aero light rain"), 2);
        // Old files and junk mean no weather; the skin still parses.
        assert_eq!(super::parse_weather("glass dark"), 0);
        assert_eq!(super::parse_weather("glass dark hail"), 0);
        assert_eq!(super::parse("glass light snow"), (Skin::Glass, false));
    }
}

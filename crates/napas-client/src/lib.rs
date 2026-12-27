mod chat_ui;
#[cfg_attr(not(feature = "telegram"), allow(dead_code))] // only Telegram has the events it shows
mod board_timeline;
mod board_view;
#[cfg_attr(not(feature = "telegram"), allow(dead_code))] // only Telegram has an online history
mod online_chart;
#[cfg_attr(not(all(windows, feature = "link-inspector")), allow(dead_code))] // else nothing loads its tiles
mod map_view;
mod chat_worker;
#[cfg(all(windows, feature = "telegram"))]
mod island_window;
#[cfg(all(windows, feature = "spotify"))]
mod spotify_worker;
#[cfg(all(windows, feature = "link-inspector"))]
mod link_worker;
#[cfg(all(windows, feature = "link-inspector"))]
mod map_worker;
mod skin;
mod login_ui;
mod login_worker;
mod menu_prefs;
#[cfg(feature = "telegram")]
mod round;
#[cfg(feature = "telegram")]
mod telegram_media;
#[cfg(feature = "telegram")]
mod telegram_ui;
#[cfg(feature = "telegram")]
mod voice;
mod vault_ui;
mod changelog;
#[cfg(windows)]
mod guard;
#[cfg(windows)]
mod tray;

use chat_ui::ChatUi;
use login_ui::LoginUi;
pub use makepad_widgets;
use makepad_widgets::*;
use napas_core::model::MessageReaction;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*
    use mod.widgets.ImageFit.*
    // Inter (variable, full Cyrillic) at 450/600 replaces IBM Plex, whose Text
    // cut reads thin on dark glass. Fallback members (emoji, CJK) stay.
    // The 90s and Windows 7 skins swap in Tahoma / Segoe UI first: `skin::install_font`.
    mod.theme.font_regular = theme.font_regular{
        font_family +: {latin := FontMember{res: crate_resource("makepad_widgets:resources/Inter.ttf") weight: 450.0 asc: -0.05 desc: 0.0}}
    }
    mod.theme.font_bold = theme.font_bold{
        font_family +: {latin := FontMember{res: crate_resource("makepad_widgets:resources/Inter.ttf") weight: 600.0 asc: -0.05 desc: 0.0}}
    }
    // Type scale: 9.5 caption (time, badges), 10.5 secondary, 11.5 body and
    // list titles, 13 chat and card titles, 17 screen headings, 26 hero.
    // Emoji keep their own sizes. Corner radii: 6 small (chips, quotes),
    // 10 controls (buttons, rows, tabs), 16 surfaces (bubbles, menus, cards),
    // full for pills and avatars. Several shaders double their radius input:
    // see DESIGN.md for how each parameter maps to the drawn radius.
    // Palette. Every colour of a control or label comes from here; only the
    // shader art (background glow, glass, drawn glyphs) keeps its own values.
    let RETRO = #(skin::retro())
    let AERO = #(skin::aero())
    let PLAIN = #(skin::plain())
    // 1 in dark mode. Shaders take per-mode colours through this uniform, never as constants
    // inside a fn: Makepad caches a shader by its code, so a constant would keep the first mode.
    let DARK = #(skin::dark())
    let C_BG = #(skin::color(0x10131f, 0xf2f3f8, 0x303030, 0xc0c0c0, 0x0e1a2c, 0xdce7f3))
    let C_PANEL = #(skin::color(0x0e1722, 0xe9ecf4, 0x404040, 0xc0c0c0, 0x16243a, 0xf1f5fb))
    // Strips inside a glass island: clear in the glass skin so the island shows through.
    let C_PANEL_BG = #(skin::rgba(0x0, 0x0, 0x404040ff, 0xc0c0c0ff, 0x16243aff, 0xf1f5fbff))
    let C_SURFACE = #(skin::color(0x1f2c3c, 0xffffff, 0x1e1e1e, 0xffffff, 0x1b2433, 0xffffff))
    let C_SURFACE_RAISED = #(skin::color(0x263c51, 0xffffff, 0x1e1e1e, 0xffffff, 0x223047, 0xffffff))
    let C_SURFACE_HIGH = #(skin::color(0x33475c, 0xdfe4ee, 0x404040, 0xc0c0c0, 0x26354a, 0xe3ecf7))
    let C_LINE = #(skin::color(0x263444, 0xd5dbe7, 0x707070, 0x808080, 0x2f4566, 0xb9d1ea))
    let C_CONTROL = #(skin::color(0x24364a, 0xe6eaf2, 0x404040, 0xc0c0c0, 0x26354a, 0xececec))
    let C_CONTROL_HOVER = #(skin::color(0x2d4258, 0xdde3ee, 0x4a4a4a, 0xd4d4d4, 0x35577d, 0xe5f1fb))
    let C_CONTROL_DOWN = #(skin::color(0x1b2938, 0xd0d8e6, 0x404040, 0xc0c0c0, 0x284669, 0xcce4f7))
    let C_SELECTED_TOP = #(skin::color(0x2f4e70, 0xd6e4fb, 0x505050, 0xd4d4d4, 0x2a4d7d, 0xdcebfc))
    let C_SELECTED_BOTTOM = #(skin::color(0x263f5c, 0xc9dbf8, 0x505050, 0xd4d4d4, 0x244576, 0xc1dbfc))
    let C_TEXT = #(skin::color(0xe8eff8, 0x1b2230, 0xe0e0e0, 0x000000, 0xe6eef8, 0x1e1e1e))
    let C_TEXT_BRIGHT = #(skin::color(0xffffff, 0x0b0f18, 0xffffff, 0x000000, 0xffffff, 0x000000))
    let C_TEXT_2 = #(skin::color(0x9caac2, 0x5b6577, 0xb0b0b0, 0x404040, 0xa6b6cc, 0x5a6779))
    let C_TEXT_3 = #(skin::color(0x6f7f94, 0x8a93a3, 0x808080, 0x808080, 0x72839b, 0x8a96a6))
    let C_ICON = #(skin::color(0xb8c6d8, 0x4a5568, 0xe0e0e0, 0x000000, 0xb9d2f0, 0x2b4f7f))
    let C_ACCENT = #(skin::color(0x85c7ff, 0x3b7de0, 0x00a0a0, 0x000080, 0x6fb0ea, 0x3399ff))
    let C_ACCENT_TEXT = #(skin::color(0xa6d6ff, 0x2563c9, 0x40e0ff, 0x0000ff, 0x8cc4ff, 0x0066cc))
    let C_PRIMARY = #(skin::color(0x2b75b8, 0x2f6fd0, 0x008080, 0x000080, 0x3777a7, 0x3777a7))
    let C_PRIMARY_HOVER = #(skin::color(0x489aec, 0x4a90ec, 0x00a0a0, 0x1084d0, 0x4d9ad6, 0x4d9ad6))
    let C_PRIMARY_DOWN = #(skin::color(0x235f96, 0x2a60b0, 0x006060, 0x000060, 0x2c628b, 0x2c628b))
    let C_DANGER = #(skin::color(0xffb0aa, 0xc62828, 0xff6060, 0xc00000, 0xff8a80, 0xc42b1c))
    let C_DANGER_HOVER = #(skin::color(0xffd5d1, 0xe53935, 0xff8080, 0xff0000, 0xffb4ab, 0xe81123))
    // Text on the primary color (badges) and the chat area: white in both skins / dark glass vs white field.
    let C_ON_PRIMARY = #(skin::color(0xe8eff8, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0xffffff))
    let C_CHAT = #(skin::color(0x0e1722, 0xf5f6fa, 0x1e1e1e, 0xffffff, 0x1b2433, 0xffffff))
    let C_FIELD = #(skin::color(0x10131f, 0xffffff, 0x1e1e1e, 0xffffff, 0x1b2433, 0xffffff))
    let C_FIELD_HOVER = #(skin::color(0x0e1722, 0xfafbfd, 0x1e1e1e, 0xffffff, 0x1f2a3b, 0xffffff))
    // Shader colours per skin and mode (same order as the palette above).
    // Glass backdrop: base gradient and the four lights.
    let G_DEEP_TOP = #(skin::color(0x101421, 0xf4f5fa, 0x0, 0x0, 0x0, 0x0))
    let G_DEEP_LOW = #(skin::color(0x090c14, 0xe6e9f2, 0x0, 0x0, 0x0, 0x0))
    let G_SAPPHIRE = #(skin::color(0x293d76, 0xc9d8f6, 0x0, 0x0, 0x0, 0x0))
    let G_INDIGO = #(skin::color(0x474184, 0xd9d3f3, 0x0, 0x0, 0x0, 0x0))
    let G_VIOLET = #(skin::color(0x41336f, 0xe4d6f2, 0x0, 0x0, 0x0, 0x0))
    let G_TEAL = #(skin::color(0x155267, 0xcdebf0, 0x0, 0x0, 0x0, 0x0))
    let G_REFLECT = #(skin::color(0xc8e5ff, 0xffffff, 0x0, 0x0, 0x0, 0x0))
    let G_BUBBLE_TOP = #(skin::color(0x2b3d4f, 0xffffff, 0x0, 0x0, 0x0, 0x0))
    let G_BUBBLE_LOW = #(skin::color(0x203344, 0xf4f6fa, 0x0, 0x0, 0x0, 0x0))
    let G_OWN_TOP = #(skin::color(0x2f6cc0, 0xcfe2ff, 0x0, 0x0, 0x0, 0x0))
    let G_OWN_LOW = #(skin::color(0x2457a3, 0xb8d3fb, 0x0, 0x0, 0x0, 0x0))
    let G_AVATAR_TOP = #(skin::color(0x344467, 0xc7d3ea, 0x0, 0x0, 0x0, 0x0))
    let G_AVATAR_LOW = #(skin::color(0x233252, 0xaab9d8, 0x0, 0x0, 0x0, 0x0))
    let G_HOVER = #(skin::rgba(0xb4c7df1c, 0x33476a12, 0x0, 0x0, 0x0, 0x0))
    let G_HOVER_2 = #(skin::rgba(0xb4c7df3a, 0x33476a24, 0x0, 0x0, 0x0, 0x0))
    let G_RIM = #(skin::rgba(0xb4c7df30, 0x33476a30, 0x0, 0x0, 0x0, 0x0))
    let G_LIFT = #(skin::color(0xffffff, 0x33476a, 0x0, 0x0, 0x0, 0x0))
    let G_FOCUS = #(skin::color(0x85c7ff, 0x3b7de0, 0x0, 0x0, 0x0, 0x0))
    let G_LINE = #(skin::rgba(0xffffff0c, 0x1b22301a, 0x0, 0x0, 0x0, 0x0))
    let G_RECEIPT = #(skin::color(0x96dcff, 0x2f7fd6, 0x40e0ff, 0x000080, 0x8cc4ff, 0x3c7fb1))
    // 90s: face, raised face, field, tooltip, avatar, and the bevel rings.
    let R_FACE = #(skin::color(0x0, 0x0, 0x404040, 0xc0c0c0, 0x0, 0x0))
    let R_FACE_HI = #(skin::color(0x0, 0x0, 0x4c4c4c, 0xd4d4d4, 0x0, 0x0))
    let R_FIELD = #(skin::color(0x0, 0x0, 0x1e1e1e, 0xffffff, 0x0, 0x0))
    let R_TIP = #(skin::color(0x0, 0x0, 0x3a3a28, 0xffffe1, 0x0, 0x0))
    let R_AVATAR = #(skin::color(0x0, 0x0, 0x006060, 0x008080, 0x0, 0x0))
    let R_FRAME = #(skin::color(0x0, 0x0, 0x909090, 0x000000, 0x0, 0x0))
    let R_HI = #(skin::color(0x0, 0x0, 0x6a6a6a, 0xffffff, 0x0, 0x0))
    let R_HI_IN = #(skin::color(0x0, 0x0, 0x505050, 0xdfdfdf, 0x0, 0x0))
    let R_SH = #(skin::color(0x0, 0x0, 0x000000, 0x000000, 0x0, 0x0))
    let R_SH_IN = #(skin::color(0x0, 0x0, 0x252525, 0x808080, 0x0, 0x0))
    // Windows 7: wallpaper, glass, buttons (rest, hover, down), selection, bubbles, fields.
    let A_SKY_TOP = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x1f3d66, 0x5d9ad6))
    let A_SKY_LOW = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x060f22, 0x1a4f8f))
    let A_BEAM = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x5b8ac2, 0xd8ecff))
    let A_SHEEN = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x2a3f5c, 0xffffff))
    let A_RIM = #(skin::rgba(0x0, 0x0, 0x0, 0x0, 0x7fa6d466, 0xffffffcc))
    let A_SUNK_RIM = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x3b4a5e, 0x8e8f8f))
    let A_F1 = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x3a4a60, 0xf2f2f2))
    let A_F2 = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x33435a, 0xebebeb))
    let A_F3 = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x26354a, 0xdddddd))
    let A_F4 = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x1f2d40, 0xcfcfcf))
    let A_H1 = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x3d5f86, 0xeaf6fd))
    let A_H2 = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x35577d, 0xd9f0fc))
    let A_H3 = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x264a74, 0xbee6fd))
    let A_H4 = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x1f4169, 0xa7d9f5))
    let A_D1 = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x2c4d73, 0xe5f4fc))
    let A_D2 = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x284669, 0xc4e5f6))
    let A_D3 = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x1d3a5e, 0x98d1ef))
    let A_D4 = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x163152, 0x68b3db))
    let A_EDGE = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x101a28, 0x707070))
    let A_EDGE_HOT = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x6fb0ea, 0x3c7fb1))
    let A_S1 = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x23406a, 0xe5f3fb))
    let A_S2 = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x2a4d7d, 0xdcebfc))
    let A_S3 = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x1e3960, 0xd7ebf9))
    let A_S4 = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x244576, 0xc1dbfc))
    let A_S_RIM = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x35598a, 0xb8d6fb))
    let A_S_RIM_ON = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x6fa3e0, 0x7da2ce))
    let A_OWN_TOP = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x2f5684, 0xeef7ff))
    let A_OWN_LOW = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x22456f, 0xc6e2ff))
    let A_OTHER_TOP = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x26303f, 0xffffff))
    let A_OTHER_LOW = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x1f2835, 0xf4f7fb))
    let A_OTHER_RIM = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x3a4a5f, 0xc5d3e3))
    let A_OWN_RIM = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x5b8cc6, 0x7da2ce))
    let A_AV_TOP = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x3d6fa8, 0x9cc3ea))
    let A_AV_LOW = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x1d3a63, 0x3d6fa8))
    let A_AV_RIM = #(skin::color(0x0, 0x0, 0x0, 0x0, 0xa9c4e6, 0xffffff))
    let A_FIELD = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x1b2433, 0xffffff))
    let A_FIELD_RIM = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x3d4b60, 0xabadb3))
    let A_TIP_TOP = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x2a3446, 0xffffff))
    let A_TIP_LOW = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x1e2636, 0xe4e5f0))
    let A_TIP_RIM = #(skin::color(0x0, 0x0, 0x0, 0x0, 0x4a5a72, 0x767676))
    let SmallLabel = Label{
        padding: 0
        draw_text +: { color: (C_TEXT_2), text_style +: { font_size: 10.5 } }
    }

    let StrongLabel = Label{
        padding: 0
        draw_text +: { color: (C_TEXT), text_style: theme.font_bold { font_size: 13 } }
    }

    let NapasMaterial = {
        grain: fn(p) {
            let noise = (Math.random_2d(floor(p * 1.35)) - 0.5) * 0.008;
            return vec3(noise, noise, noise);
        }

        // An iOS-style wallpaper: a sky gradient crossed by two wide curved ribbons with a
        // lit crest. Built from sines, so any window size is covered. Frost (seen through
        // glass) softens the ribbon edges and dims the crest.
        backdrop: fn(p, frost, dark) {
            let soft = 0.18 + frost * 0.002;
            let sky = mix(mix(#eaf1fb, #x101c30, dark), mix(#c3d8f2, #x0a1322, dark), smoothstep(0.0, 1100.0, p.y + p.x * 0.3));
            let r1 = 0.5 + 0.5 * sin(p.x * 0.0026 + p.y * 0.0041 + 1.3 * sin(p.x * 0.0019 - 0.6));
            let ribbon = smoothstep(0.5 - soft, 0.72 + soft, r1);
            let r2 = 0.5 + 0.5 * sin(p.x * 0.0044 - p.y * 0.0021 + 2.1 + 1.1 * cos(p.y * 0.0025));
            let ribbon_2 = smoothstep(0.55 - soft, 0.85 + soft, r2);
            let crest = exp(-pow((r1 - 0.66) / (0.06 + frost * 0.002), 2.0)) / (1.0 + frost * 0.04);
            let blue = mix(sky, mix(#x7fb2f2, #x1f4a80, dark), ribbon * 0.75);
            let teal = mix(blue, mix(#a6e3dc, #x17525c, dark), ribbon_2 * 0.6);
            return mix(teal, mix(#ffffff, #x6f9fd8, dark), crest * mix(0.45, 0.22, dark));
        }
    }

    // Falling snow or rain, drawn over the UI. Each layer is a grid of cells with one
    // hashed drop in some of them; the grid scrolls down with time, so no state is kept.
    let Weather = {
        snow: fn(p, t, cell, speed, size) {
            let q = vec2(p.x + sin(t * 0.7 + p.y * 0.012) * cell * 0.18, p.y - t * speed) / cell;
            let id = floor(q);
            let r = Math.random_2d(id);
            let centre = vec2(r, Math.random_2d(id + vec2(7.0, 3.0))) * 0.7 + 0.15;
            let d = length((fract(q) - centre) * cell);
            return step(0.6, r) * (1.0 - smoothstep(size * 0.35, size, d));
        }
        rain: fn(p, t, cell, speed, length_px) {
            let slant = vec2(p.x + p.y * 0.12, p.y - t * speed);
            let q = slant / vec2(cell, length_px * 3.0);
            let id = floor(q);
            let r = Math.random_2d(id);
            let f = fract(q);
            let across = abs(f.x - (0.2 + 0.6 * Math.random_2d(id + vec2(5.0, 1.0)))) * cell;
            // Each drop starts at its own height, so the cells don't line up into rows.
            let y = fract(f.y - Math.random_2d(id + vec2(2.0, 9.0)));
            let along = smoothstep(0.0, 0.3, y) * (1.0 - smoothstep(0.3, 0.36, y));
            return step(0.55, r) * (1.0 - smoothstep(0.25, 0.9, across)) * along;
        }
    }

    // The 90s skin: Windows 95 three-dimensional edges, square corners, no glass.
    let Retro = {
        // Two pixel rings: light top-left and dark bottom-right; `sunk` flips them (fields, pressed).
        bevel: fn(p, size, face, sunk, dark) {
            let br_out = max(step(size.x - 1.0, p.x), step(size.y - 1.0, p.y));
            let tl_out = max(step(p.x, 1.0), step(p.y, 1.0));
            let br_in = max(step(size.x - 2.0, p.x), step(size.y - 2.0, p.y));
            let tl_in = max(step(p.x, 2.0), step(p.y, 2.0));
            let light = mix(mix(#ffffff, #6a6a6a, dark), mix(#808080, #252525, dark), sunk);
            let light_in = mix(mix(#dfdfdf, #505050, dark), mix(#000000, #000000, dark), sunk);
            let dark = mix(mix(#000000, #000000, dark), mix(#ffffff, #6a6a6a, dark), sunk);
            let dark_in = mix(mix(#808080, #252525, dark), mix(#dfdfdf, #505050, dark), sunk);
            if br_out > 0.5 { return dark; }
            if tl_out > 0.5 { return light; }
            if br_in > 0.5 { return dark_in; }
            if tl_in > 0.5 { return light_in; }
            return face;
        }
        // A one-pixel black frame, like a tooltip.
        frame: fn(p, size, face, dark) {
            let edge = max(max(step(size.x - 1.0, p.x), step(size.y - 1.0, p.y)), max(step(p.x, 1.0), step(p.y, 1.0)));
            return mix(face, mix(#000000, #909090, dark), edge);
        }
    }

    // Windows 7 Aero: glossy split-face buttons, light-blue selection, sky wallpaper behind glass.
    let Aero = {
        // A button face: the upper half lighter, a hard seam in the middle; hover blue, down deeper.
        face: fn(y, hover, down, dark) {
            let top = mix(mix(mix(#f2f2f2, #3a4a60, dark), mix(#eaf6fd, #3d5f86, dark), hover), mix(#e5f4fc, #2c4d73, dark), down);
            let top_2 = mix(mix(mix(#ebebeb, #33435a, dark), mix(#d9f0fc, #35577d, dark), hover), mix(#c4e5f6, #284669, dark), down);
            let low = mix(mix(mix(#dddddd, #26354a, dark), mix(#bee6fd, #264a74, dark), hover), mix(#98d1ef, #1d3a5e, dark), down);
            let low_2 = mix(mix(mix(#cfcfcf, #1f2d40, dark), mix(#a7d9f5, #1f4169, dark), hover), mix(#68b3db, #163152, dark), down);
            if y < 0.5 { return mix(top, top_2, y * 2.0); }
            return mix(low, low_2, (y - 0.5) * 2.0);
        }
        edge: fn(hover, down, dark) {
            return mix(mix(#707070, #101a28, dark), mix(#3c7fb1, #6fb0ea, dark), max(hover, down));
        }
        // Explorer selection: pale blue gradient, a darker blue rim.
        selection: fn(y, strong, dark) {
            return mix(mix(mix(#e5f3fb, #23406a, dark), mix(#dcebfc, #2a4d7d, dark), strong), mix(mix(#d7ebf9, #1e3960, dark), mix(#c1dbfc, #244576, dark), strong), y);
        }
        // The desktop behind the glass: Windows 7's deep blue with soft light from the top left.
        wallpaper: fn(p, dark) {
            let t = clamp((p.x * 0.35 + p.y) / 1100.0, 0.0, 1.0);
            let base = mix(mix(#5d9ad6, #1f3d66, dark), mix(#1a4f8f, #060f22, dark), t);
            let beam = exp(-pow((p.x - p.y * 0.8 - 260.0) / 240.0, 2.0)) * 0.22;
            let beam_2 = exp(-pow((p.x - p.y * 0.8 - 700.0) / 140.0, 2.0)) * 0.14;
            return mix(base, mix(#d8ecff, #5b8ac2, dark), beam + beam_2);
        }
    }

    let Surface = View{
        show_bg: true
        draw_bg +: {
            retro: uniform(RETRO)
            aero: uniform(AERO)
            dark: uniform(DARK)
            pixel: fn() {
                if self.retro > 0.5 { return mix(#c0c0c0, #404040, self.dark); }
                if self.aero > 0.5 { return Aero.wallpaper(self.rect_pos + self.pos * self.rect_size, self.dark); }
                // Glass: clear, so the wallpaper and weather under the whole UI show through.
                return #00000000;
            }
        }
    }

    let GlassIsland = View{
        show_bg: true
        draw_bg +: {
            retro: uniform(RETRO)
            // 90s skin: 1 draws the island as a sunken field instead of a raised panel.
            sunk: uniform(0.0)
            corner: uniform(33.0)
            transmission: uniform(0.72)
            surface_alpha: uniform(0.94)
            tint: uniform(#(skin::color(0x1c2532, 0xf6f7fb, 0x404040, 0xc0c0c0, 0x16243a, 0xf1f5fb)))
            edge_light: uniform(0.8)
            lens_strength: uniform(8.0)
            frost: uniform(50.0)
            aero: uniform(AERO)
            plain: uniform(PLAIN)
            dark: uniform(DARK)
            pixel: fn() {
                let p = self.pos * self.rect_size;
                if self.retro > 0.5 { return Retro.bevel(p, self.rect_size, vec4(self.tint.rgb, 1.0), self.sunk, self.dark); }
                if self.plain > 0.5 {
                    // A flat panel with a hairline, no light or lens.
                    let flat = Sdf2d.viewport(p);
                    let r = max(0.0, (min(self.corner, min(self.rect_size.x, self.rect_size.y)) - 1.0) * 0.25);
                    flat.box(0.5, 0.5, self.rect_size.x - 1.0, self.rect_size.y - 1.0, r);
                    flat.fill_keep(vec4(self.tint.rgb, 1.0));
                    flat.stroke(mix(#x0000000f, #xffffff0d, self.dark), 1.0);
                    return flat.result;
                }
                if self.aero > 0.5 {
                    let sdf = Sdf2d.viewport(p);
                    sdf.box(0.5, 0.5, self.rect_size.x - 1.0, self.rect_size.y - 1.0, mix(6.0, 1.0, self.sunk));
                    // Panels are frosted glass over the wallpaper, fields and lists are plain white.
                    let sky = Aero.wallpaper(self.rect_pos + p, self.dark);
                    let tint = vec4(self.tint.rgb, 1.0);
                    let frosted = mix(mix(sky, mix(#ffffff, #2a3f5c, self.dark), 0.55), tint, 0.5);
                    let sheen = mix(mix(#ffffff, #2a3f5c, self.dark), frosted, 0.55 + 0.45 * smoothstep(0.0, 0.45, self.pos.y));
                    sdf.fill_keep(mix(sheen, tint, self.sunk));
                    sdf.stroke(mix(mix(#ffffffcc, #7fa6d466, self.dark), mix(#8e8f8f, #3b4a5e, self.dark), self.sunk), 1.0);
                    return sdf.result;
                }
                let half_size = max(vec2(0.5, 0.5), (self.rect_size - vec2(1.0, 1.0)) * 0.5);
                let curve = max(0.0, (min(self.corner, min(self.rect_size.x, self.rect_size.y)) - 1.0) * 0.5);
                let sdf = Sdf2d.viewport(p);
                sdf.box(0.5, 0.5, half_size.x * 2.0, half_size.y * 2.0, curve * 0.5);

                // Match the SDF's rounded box to get the outward face or corner normal.
                let local = p - self.rect_size * 0.5;
                let q = abs(local) - (half_size - vec2(curve, curve));
                let corner_normal = max(q, vec2(0.0, 0.0));
                let corner_length = length(corner_normal);
                let face = step(q.y, q.x);
                let direction = mix(vec2(face, 1.0 - face), corner_normal / max(0.001, corner_length), step(0.001, corner_length));
                let normal = sign(local) * direction;
                // Liquid glass: a thick rounded edge bends the wallpaper outward (lens),
                // light from the top left lights that edge, a weaker bounce lights the
                // bottom right, and a thin bright rim closes the shape.
                let depth = -sdf.shape;
                let band = clamp(curve * 0.7, 4.0, 16.0);
                let lens = 1.0 - smoothstep(0.0, band, depth);
                let sample_pos = p - normal * (lens * lens * self.lens_strength * 2.5);
                let sample = NapasMaterial.backdrop(self.rect_pos + sample_pos, self.frost, self.dark);
                let glass = mix(self.tint.rgb, sample.rgb, self.transmission);

                let facing = dot(normal, vec2(-0.6, -0.8));
                let rim_light = pow(max(0.0, facing), 2.0) + 0.6 * pow(max(0.0, -facing), 2.0);
                let inner = pow(lens, 2.5) * (0.3 + 0.7 * rim_light);
                let specular = (1.0 - smoothstep(0.0, 0.45, self.pos.y)) * 0.05;
                let white = mix(#ffffff, #d8e8ff, self.dark);
                let sheen = clamp(self.edge_light * (inner * 0.5 + specular), 0.0, 0.6);
                let lit = mix(glass, white.rgb, sheen) + NapasMaterial.grain(self.rect_pos + p);
                // Sdf2d takes straight color here, then premultiplies it with the coverage.
                sdf.fill_keep(vec4(clamp(lit, vec3(0.0), vec3(1.0)), self.surface_alpha));
                sdf.stroke(vec4(white.rgb, 0.12 + 0.75 * self.edge_light * rim_light), 1.0);
                return sdf.result;
            }
        }
    }

    let GlassCapsule = GlassIsland{
        draw_bg +: {
            corner: 99.0, transmission: 0.66, surface_alpha: 0.94, tint: (C_SURFACE), edge_light: 0.85
            lens_strength: 9.0, frost: 26.0
        }
    }


    let Receipt = View{
        width: Fit, height: Fit, visible: false
        receipt_icon := Icon{ icon_walk: Walk{ width: 16, height: 16 }, draw_icon +: { color: (G_RECEIPT), svg: crate_resource("self:resources/icons/check.svg") } }
    }
    let ReadReceipt = Receipt{
        receipt_icon := Icon{ icon_walk: Walk{ width: 16, height: 16 }, draw_icon +: { color: (G_RECEIPT), svg: crate_resource("self:resources/icons/check-check.svg") } }
    }

    let IncomingBubble = View{
        width: Fill, height: Fit, flow: Down, spacing: 8
        padding: Inset{ left: 12, right: 12, top: 8, bottom: 8 }
        show_bg: true
        draw_bg +: {
            top_color: uniform(G_BUBBLE_TOP)
            bottom_color: uniform(G_BUBBLE_LOW)
            transmission: uniform(0.5)
            surface_alpha: uniform(0.9)
            frost: uniform(80.0)
            left_corner: uniform(3.0)
            right_corner: uniform(7.0)
            retro: uniform(RETRO)
            // 90s skin: own messages are raised grey buttons, others yellow tooltips.
            own: uniform(0.0)
            aero: uniform(AERO)
            plain: uniform(PLAIN)
            dark: uniform(DARK)
            pixel: fn() {
                let p = self.pos * self.rect_size;
                if self.plain > 0.5 {
                    let flat = Sdf2d.viewport(p);
                    flat.box_all(0.0, 0.0, self.rect_size.x, self.rect_size.y, 10.0, 10.0, self.right_corner + 3.0, self.left_corner + 3.0);
                    flat.fill(vec4(self.top_color.rgb, 1.0));
                    return flat.result;
                }
                if self.retro > 0.5 {
                    if self.own > 0.5 { return Retro.bevel(p, self.rect_size, mix(#c0c0c0, #404040, self.dark), 0.0, self.dark); }
                    return Retro.frame(p, self.rect_size, mix(#ffffe1, #3a3a28, self.dark), self.dark);
                }
                if self.aero > 0.5 {
                    // Messenger 2009: own lines glossy blue, others white cards.
                    let sdf = Sdf2d.viewport(p);
                    sdf.box(0.5, 0.5, self.rect_size.x - 1.0, self.rect_size.y - 1.0, 4.0);
                    let own = mix(mix(#eef7ff, #2f5684, self.dark), mix(#c6e2ff, #22456f, self.dark), self.pos.y);
                    let other = mix(mix(#ffffff, #26303f, self.dark), mix(#f4f7fb, #1f2835, self.dark), self.pos.y);
                    sdf.fill_keep(mix(other, own, self.own));
                    sdf.stroke(mix(mix(#c5d3e3, #3a4a5f, self.dark), mix(#7da2ce, #5b8cc6, self.dark), self.own), 1.0);
                    return sdf.result;
                }
                let sdf = Sdf2d.viewport(p);
                sdf.box_all(
                    0.5,
                    0.5,
                    max(1.0, self.rect_size.x - 1.0),
                    max(1.0, self.rect_size.y - 1.0),
                    7.0, 7.0, self.right_corner, self.left_corner
                );
                let edge = 1.0 - smoothstep(0.0, 10.0, -sdf.shape);
                let sample_pos = self.rect_pos + p + vec2(12.0, -8.0) * edge;
                let sample = NapasMaterial.backdrop(sample_pos, self.frost, self.dark);
                let tint = mix(self.top_color.rgb, self.bottom_color.rgb, self.pos.y);
                let glass = mix(tint, sample.rgb, self.transmission);
                let highlight = exp(-p.y * 0.19) * (0.44 + 0.56 * (1.0 - self.pos.x));
                let bounce = exp(-(self.rect_size.y - p.y) * 0.35) * self.pos.x;
                let reflection = mix(#ffffff, #c8e5ff, self.dark);
                let lit = mix(glass, reflection.rgb, highlight * 0.09 + edge * 0.08) + NapasMaterial.grain(self.rect_pos + p);
                sdf.fill_keep(vec4(clamp(lit, vec3(0.0), vec3(1.0)), self.surface_alpha));
                sdf.stroke(vec4(reflection.rgb, 0.14 + highlight * 0.45 + bounce * 0.35), 1.0);
                return sdf.result;
            }
        }
    }

    let LocalBubble = IncomingBubble{
        draw_bg +: {
            top_color: (G_OWN_TOP), bottom_color: (G_OWN_LOW)
            transmission: 0.22, surface_alpha: 0.97, frost: 34.0
            left_corner: 7.0, right_corner: 3.0, own: 1.0
        }
    }

    let Line = SolidView{
        width: Fill, height: 1
        draw_bg +: { color: (G_LINE) }
    }

    let NapasMark = View{
        width: 40, height: 40
        show_bg: true
        draw_bg +: {
            pixel: fn() {
                let p = self.pos * 42.0;
                let sdf = Sdf2d.viewport(p);
                sdf.box(1.0, 1.0, 40.0, 40.0, 6.5);
                sdf.fill_keep(mix(#293e63, #172944, self.pos.y));
                sdf.stroke(mix(#ffffff24, #ffffff06, self.pos.y), 0.5);
                sdf.move_to(21.0, 9.0);
                sdf.line_to(32.0, 30.0);
                sdf.line_to(10.0, 30.0);
                sdf.close_path();
                sdf.fill(#85c7ff);
                sdf.move_to(21.0, 9.0);
                sdf.line_to(24.0, 24.0);
                sdf.line_to(10.0, 30.0);
                sdf.close_path();
                sdf.fill(#cae7ff);
                sdf.move_to(24.0, 24.0);
                sdf.line_to(32.0, 30.0);
                sdf.line_to(10.0, 30.0);
                sdf.close_path();
                sdf.fill(#539fe2);
                return sdf.result;
            }
        }
    }

    let Avatar = View{
        width: 44, height: 44
        flow: Overlay
        show_bg: true
        draw_bg +: {
            retro: uniform(RETRO)
            aero: uniform(AERO)
            dark: uniform(DARK)
            pixel: fn() {
                if self.retro > 0.5 { return Retro.frame(self.pos * self.rect_size, self.rect_size, mix(#008080, #006060, self.dark), self.dark); }
                if self.aero > 0.5 {
                    // A Messenger picture frame: a glossy rounded square.
                    let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                    sdf.box(0.5, 0.5, self.rect_size.x - 1.0, self.rect_size.y - 1.0, 4.0);
                    sdf.fill_keep(mix(mix(#9cc3ea, #3d6fa8, self.dark), mix(#3d6fa8, #1d3a63, self.dark), self.pos.y));
                    sdf.stroke(mix(#ffffff, #a9c4e6, self.dark), 1.5);
                    return sdf.result;
                }
                let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                let center = self.rect_size * 0.5;
                sdf.circle(center.x, center.y, min(center.x, center.y) - 0.5);
                sdf.fill(mix(mix(#c7d3ea, #344467, self.dark), mix(#aab9d8, #233252, self.dark), self.pos.y));
                return sdf.result;
            }
        }
        avatar_fallback := View{
            width: Fill, height: Fill, align: Align{ x: 0.5, y: 0.5 }
            avatar := StrongLabel{ draw_text +: { color: (C_TEXT), text_style: theme.font_bold { font_size: 11.5 } } }
        }
        avatar_photo := Image{
            width: Fill, height: Fill, fit: Stretch, visible: false
            draw_bg +: {
                retro: uniform(RETRO)
                aero: uniform(AERO)
                pixel: fn() {
                    if self.retro > 0.5 { return self.get_color(); }
                    if self.aero > 0.5 {
                        let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                        sdf.box(1.5, 1.5, self.rect_size.x - 3.0, self.rect_size.y - 3.0, 3.0);
                        sdf.fill(self.get_color());
                        return sdf.result;
                    }
                    let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                    let center = self.rect_size * 0.5;
                    sdf.circle(center.x, center.y, min(center.x, center.y) - 0.5);
                    sdf.fill(self.get_color());
                    return sdf.result;
                }
            }
        }
    }

    // A face with the ring of its stories, grey once they are seen.
    let StoryFace = View{
        width: 52, height: 52, flow: Overlay, align: Align{ x: 0.5, y: 0.5 }, show_bg: true
        draw_bg +: {
            seen: uniform(0.0)
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                let center = self.rect_size * 0.5;
                sdf.circle(center.x, center.y, min(center.x, center.y) - 1.5);
                sdf.stroke(mix(mix(#x3ddc84, #x3b9ff0, self.pos.y), #x7488a0, self.seen), 1.8);
                return sdf.result;
            }
        }
        face := Avatar{ width: 44, height: 44 }
    }
    let SmallStoryFace = StoryFace{ width: 28, height: 28, visible: false, margin: Inset{ left: -9 }, face := Avatar{ width: 23, height: 23 } }

    let CustomEmoji = #(chat_ui::custom_emoji::CustomEmoji::register_widget(vm)){
        width: Fit, height: Fit
        image: Image{ width: 18, height: 18, fit: Stretch }
        fallback: Label{ draw_text +: { color: (C_TEXT), text_style +: { font_size: 11.5 } } }
    }

    let MessageText = Html{
        selectable: true
        padding: 0
        width: Fill, height: Fit
        font_size: 11.5
        font_color: (C_TEXT)
        a +: { color: (C_ACCENT_TEXT), hover_color: (C_ACCENT_TEXT), pressed_color: (C_ACCENT) }
        cemoji := CustomEmoji{}
    }

    // Icons are Lucide SVGs (resources/icons, ISC) so every glyph shares one grid and stroke.
    let RoundAction = Button{
        width: 32, height: 32, margin: 0, padding: 0, spacing: 0
        align: Align{ x: 0.5, y: 0.5 }
        label_walk: Walk{ width: 0, height: 0 }
        icon_walk: Walk{ width: 14, height: 14 }
        draw_bg +: {
            retro: uniform(RETRO)
            aero: uniform(AERO)
            dark: uniform(DARK)
            pixel: fn() {
                if self.retro > 0.5 { return Retro.bevel(self.pos * self.rect_size, self.rect_size, mix(#c0c0c0, #404040, self.dark), self.down, self.dark); }
                if self.aero > 0.5 {
                    let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                    sdf.box(0.5, 0.5, self.rect_size.x - 1.0, self.rect_size.y - 1.0, 3.0);
                    sdf.fill_keep(Aero.face(self.pos.y, 1.0, self.down, self.dark));
                    sdf.stroke(Aero.edge(1.0, self.down, self.dark), 1.0);
                    return sdf.result * max(max(self.hover, self.focus), self.down);
                }
                let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                sdf.box(0.5, 0.5, self.rect_size.x - 1.0, self.rect_size.y - 1.0, 8.0);
                let fill = mix(mix(#33476a12, #b4c7df1c, self.dark), mix(#33476a24, #b4c7df3a, self.dark), max(self.hover, self.focus));
                sdf.fill_keep(mix(fill, #0d182b77, self.down));
                sdf.stroke(mix(mix(#33476a30, #b4c7df30, self.dark), mix(#3b7de0, #85c7ff, self.dark), self.focus), 0.8);
                return sdf.result;
            }
        }
        draw_text +: { get_color: fn() { return #00000000; } }
        draw_icon +: { color: (C_ICON), svg: crate_resource("self:resources/icons/search.svg") }
    }

    // A bare icon for inline actions: no chip until hovered.
    let IconAction = RoundAction{
        width: 30, height: 30
        draw_bg +: {
            aero: uniform(AERO)
            dark: uniform(DARK)
            pixel: fn() {
                if self.retro > 0.5 {
                    if max(self.hover, self.down) > 0.01 { return Retro.bevel(self.pos * self.rect_size, self.rect_size, mix(#c0c0c0, #404040, self.dark), self.down, self.dark); }
                    return #00000000;
                }
                if self.aero > 0.5 {
                    let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                    sdf.box(0.5, 0.5, self.rect_size.x - 1.0, self.rect_size.y - 1.0, 3.0);
                    sdf.fill_keep(Aero.face(self.pos.y, 1.0, self.down, self.dark));
                    sdf.stroke(Aero.edge(1.0, self.down, self.dark), 1.0);
                    return sdf.result * max(self.hover, self.down);
                }
                let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                sdf.box(1.0, 1.0, self.rect_size.x - 2.0, self.rect_size.y - 2.0, 5.0);
                sdf.fill(mix(mix(#ffffff00, mix(#33476a24, #b4c7df3a, self.dark), max(self.hover, self.focus)), #0d182b77, self.down));
                return sdf.result;
            }
        }
        draw_icon +: { color: (C_TEXT_2) }
    }

    // Real glass: samples the window behind it and blurs it (Makepad gauss
    // capture); the tint keeps text over busy bubbles readable.
    let FrostedSurface = LensedRoundedView{
        width: Fill, height: Fill
        draw_bg +: {
            corner_radius: #(skin::pick(11.0, 0.0, 0.0))
            blur_level: #(skin::pick4(4.0, 0.0, 0.0, 0.0))
            edge_blur_level: 0.0
            lensing_strength: #(skin::pick4(10.0, 0.0, 0.0, 0.0))
            tint_color: (C_SURFACE)
            tint_alpha: #(skin::pick4(0.5, 1.0, 1.0, 1.0))
            rim_alpha: #(skin::pick4(0.6, 0.0, 0.0, 0.08))
            specular_strength: #(skin::pick4(0.04, 0.0, 0.0, 0.0))
            fallback_color: (C_SURFACE)
            // A tight, faint shadow: the stock 18 px halo read as a dark smear.
            shadow_radius: 8.0
            shadow_sigma: 3.0
            shadow_offset: vec2(0.0, 2.0)
            shadow_alpha: 0.5
        }
    }

    let ModuleCard = GlassIsland{
        width: Fill, height: Fit, flow: Right
        align: Align{ y: 0.5 }, padding: 20, spacing: 16
        draw_bg +: { corner: 33.0, tint: #(skin::color(0x1f2c3c, 0xffffff, 0x404040, 0xc0c0c0, 0x223047, 0xffffff)), transmission: 0.16, edge_light: 0.14, surface_alpha: 0.94 }
    }

    let SegmentButton = Button{
        width: Fill, height: 28, margin: 0
        padding: Inset{ left: 4, right: 4 }
        draw_bg +: {
            border_radius: 10.0, border_size: 0.0, color_dither: 0.0
            color: (C_CONTROL), color_hover: (C_CONTROL_HOVER), color_down: (C_CONTROL_DOWN), color_focus: (C_CONTROL_HOVER)
            retro: uniform(RETRO)
            aero: uniform(AERO)
            dark: uniform(DARK)
            pixel: fn() {
                let p = self.pos * self.rect_size;
                if self.retro > 0.5 { return Retro.bevel(p, self.rect_size, mix(#c0c0c0, #404040, self.dark), self.down, self.dark); }
                if self.aero > 0.5 {
                    let sdf = Sdf2d.viewport(p);
                    sdf.box(0.5, 0.5, self.rect_size.x - 1.0, self.rect_size.y - 1.0, 3.0);
                    sdf.fill_keep(Aero.face(self.pos.y, max(self.hover, self.focus), self.down, self.dark));
                    sdf.stroke(Aero.edge(max(self.hover, self.focus), self.down, self.dark), 1.0);
                    return sdf.result;
                }
                let sdf = Sdf2d.viewport(p);
                sdf.box(0.0, 0.0, self.rect_size.x, self.rect_size.y, self.border_radius);
                sdf.fill(self.face_fill());
                return sdf.result;
            }
        }
        draw_text +: {
            color: (C_TEXT_2), color_hover: (C_TEXT_BRIGHT), color_down: (C_TEXT_BRIGHT), color_focus: (C_TEXT_BRIGHT)
            text_style: theme.font_bold { font_size: 10.5 }
        }
    }

    let SelectorButton = SegmentButton{
        draw_bg +: {
            selected: instance(0.0)
            selected_top: uniform(C_SELECTED_TOP)
            selected_bottom: uniform(C_SELECTED_BOTTOM)
            corner: uniform(21.0)
            // 90s skin: list rows have no button face until chosen.
            flat: uniform(0.0)
            aero: uniform(AERO)
            dark: uniform(DARK)
            pixel: fn() {
                if self.aero > 0.5 {
                    let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                    sdf.box(0.5, 0.5, self.rect_size.x - 1.0, self.rect_size.y - 1.0, 3.0);
                    if self.flat > 0.5 {
                        // Explorer rows: nothing until hovered, blue gradient when chosen.
                        let on = max(self.selected, self.hover * 0.6);
                        sdf.fill_keep(Aero.selection(self.pos.y, self.selected, self.dark));
                        sdf.stroke(mix(mix(#b8d6fb, #35598a, self.dark), mix(#7da2ce, #6fa3e0, self.dark), self.selected), 1.0);
                        return sdf.result * on;
                    }
                    let lit = max(self.selected, self.hover);
                    sdf.fill_keep(mix(Aero.face(self.pos.y, self.hover, self.down, self.dark), Aero.selection(self.pos.y, 1.0, self.dark), self.selected));
                    sdf.stroke(mix(mix(#707070, #101a28, self.dark), mix(#3c7fb1, #6fb0ea, self.dark), lit), 1.0);
                    return sdf.result;
                }
                if self.retro > 0.5 {
                    let p = self.pos * self.rect_size;
                    if self.flat > 0.5 {
                        if self.selected > 0.5 { return Retro.bevel(p, self.rect_size, mix(#d4d4d4, #4c4c4c, self.dark), 1.0, self.dark); }
                        return mix(#00000000, #0000ff18, self.hover);
                    }
                    return Retro.bevel(p, self.rect_size, mix(mix(#c0c0c0, #404040, self.dark), mix(#d4d4d4, #4c4c4c, self.dark), self.selected), max(self.selected, self.down), self.dark);
                }
                let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                let radius = max(0.0, (min(self.corner, min(self.rect_size.x, self.rect_size.y)) - 1.0) * 0.25);
                sdf.box(0.5, 0.5, self.rect_size.x - 1.0, self.rect_size.y - 1.0, radius);
                let base = mix(#ffffff00, mix(self.selected_top, self.selected_bottom, self.pos.y), self.selected);
                let hover = mix(base, mix(#33476a, #ffffff, self.dark), self.hover * 0.07);
                sdf.fill_keep(mix(hover, #00000077, self.down * 0.35));
                let rim = mix(#ffffff00, #ffffff25, self.selected * (1.0 - self.pos.y));
                sdf.stroke(mix(rim, mix(#3b7de0, #85c7ff, self.dark), self.focus * (1.0 - self.down)), 0.65);
                return sdf.result;
            }
        }
        animator +: {
            selection: {
                default: @off,
                off: AnimatorState{
                    from: {all: Forward {duration: 0.14}}
                    ease: OutQuad
                    apply: {draw_bg: {selected: 0.0}}
                }
                on: AnimatorState{
                    from: {all: Forward {duration: 0.14}}
                    ease: OutQuad
                    apply: {draw_bg: {selected: 1.0}}
                }
            }
        }
    }

    let RailButton = SelectorButton{
        width: Fill, height: 36, align: Align{ x: 0.5, y: 0.80 }
        draw_bg +: { corner: 21.0, selected_top: (C_SELECTED_TOP), selected_bottom: (C_SELECTED_BOTTOM) }
        draw_text +: { text_style: theme.font_regular { font_size: 9.5 } }
    }

    // In the glass skin the chosen service is a soft frosted pill, not a filled tab.
    let ServiceButton = SelectorButton{
        width: #(skin::pick(104.0, 118.0, 118.0)), height: #(skin::pick(30.0, 34.0, 34.0))
        draw_bg +: {
            corner: 99.0
            selected_top: #(skin::rgba(0xffffff26, 0xffffffd9, 0x505050ff, 0xd4d4d4ff, 0x2a4d7dff, 0xdcebfcff))
            selected_bottom: #(skin::rgba(0xffffff14, 0xffffffb3, 0x505050ff, 0xd4d4d4ff, 0x244576ff, 0xc1dbfcff))
        }
    }

    let NavItemButton = SelectorButton{
        height: 36
        draw_bg +: { flat: 1.0 }
        padding: Inset{ left: 12, right: 12 }
        align: Align{ x: 0.0, y: 0.5 }
        draw_bg +: { corner: 21.0, selected_top: (C_SELECTED_TOP), selected_bottom: (C_SELECTED_BOTTOM) }
        draw_text +: {
            text_style: theme.font_regular { font_size: 11.5 }
        }
    }

    let ChatAction = Button{
        height: 24, margin: 0
        padding: Inset{ left: 8, right: 8 }
        draw_bg +: { pixel: fn() { return #00000000; } }
        draw_text +: {
            color: (C_TEXT_2), color_hover: (C_ACCENT_TEXT), color_down: (C_ACCENT), color_focus: (C_ACCENT)
            text_style +: { font_size: 10.5 }
        }
    }

    // One poll answer: before voting it is a choice, after it shows the share.
    let PollOption = Button{
        width: Fill, height: Fit, margin: 0
        padding: Inset{ left: 10, right: 10, top: 7, bottom: 7 }
        align: Align{ x: 0.0, y: 0.5 }
        draw_bg +: {
            share: instance(0.0)
            chosen: instance(0.0)
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                sdf.box(0.0, 0.0, self.rect_size.x, self.rect_size.y, 8.0)
                sdf.fill(mix(#ffffff0a, #ffffff16, max(self.hover, self.focus)))
                if self.pos.x < self.share {
                    sdf.box(0.0, 0.0, self.rect_size.x, self.rect_size.y, 8.0)
                    sdf.fill(mix(#5aa9ff33, #5aa9ff55, self.chosen))
                }
                return sdf.result
            }
        }
        draw_text +: {
            color: (C_TEXT), color_hover: (C_TEXT_BRIGHT), color_down: (C_TEXT_BRIGHT), color_focus: (C_TEXT)
            text_style +: { font_size: 10.5 }
        }
    }

    let BotButton = Button{
        width: Fill, height: 32, margin: 0
        padding: Inset{ left: 6, right: 6 }
        draw_bg +: {
            border_radius: 8.0, border_size: 0.0, color_dither: 0.0
            color: #ffffff12, color_hover: #ffffff20, color_down: #ffffff2a, color_focus: #ffffff20
        }
        draw_text +: {
            color: (C_ACCENT_TEXT), color_hover: (C_TEXT_BRIGHT), color_down: (C_TEXT_BRIGHT), color_focus: (C_ACCENT_TEXT)
            text_style: theme.font_bold { font_size: 10.5 }
        }
    }

    let StickerTile = View{
        width: Fill, height: 80, flow: Overlay, event_order: EventOrder.Up
        sticker_art := Image{ visible: false, width: Fill, height: Fill, fit: Smallest }
        sticker_send := ChatAction{ width: Fill, height: Fill, text: "", draw_text +: { text_style +: { font_size: 18 } } }
    }

    let ReplyQuote = Button{
        width: Fill, height: 24, margin: 0
        align: Align{ y: 0.5 }
        padding: Inset{ left: 8, right: 8 }
        draw_bg +: {
            border_radius: 6.0, border_size: 0.0, color_dither: 0.0
            color: #00000032, color_hover: #0000004a, color_down: #00000060, color_focus: #0000004a
        }
        draw_text +: {
            color: (C_TEXT), color_hover: (C_TEXT), color_down: (C_TEXT_BRIGHT), color_focus: (C_TEXT)
            text_style +: { font_size: 10.5 }
        }
    }

    let MessageQuote = RoundedView{
        width: Fill, height: 46, flow: Overlay, visible: false
        draw_bg +: { color: #0b1c3377, border_radius: 3.0 }
        View{
            width: Fill, height: Fill, flow: Right, spacing: 8, padding: Inset{ right: 8 }
            RoundedView{
                width: 3, height: Fill
                draw_bg +: { color: (C_ACCENT), border_radius: 1.0 }
            }
            View{
                width: Fill, height: Fill, flow: Down, align: Align{ y: 0.5 }, spacing: 2
                quote_author := StrongLabel{ width: Fill, draw_text +: { color: (C_ACCENT_TEXT), text_style +: { font_size: 11.5 } } }
                quote_body := SmallLabel{ width: Fill, draw_text +: { color: (C_TEXT), text_style +: { font_size: 10.5 } } }
            }
        }
        original := ChatAction{ width: Fill, height: Fill, text: "" }
    }

    // Time and receipts; over a bare photo it becomes a dark pill on the image.
    // Telegram's voice waveform: 32 rounded bars standing on the baseline, the
    // played part lit. A draw holds 32 instance floats, so each float carries
    // two 5-bit levels (high * 32 + low).
    let VoiceWave = View{
        width: Fill, height: 22, show_bg: true
        draw_bg +: {
            w0: instance(vec4(0.0)) w1: instance(vec4(0.0)) w2: instance(vec4(0.0)) w3: instance(vec4(0.0))
            progress: instance(0.0)
            lit: uniform(C_ACCENT_TEXT)
            dim: uniform(#a6cfff4d)
            level: fn(i: float) -> float {
                let j = floor(i / 2.0)
                var four = self.w3
                if j < 11.5 { four = self.w2 }
                if j < 7.5 { four = self.w1 }
                if j < 3.5 { four = self.w0 }
                let c = j - 4.0 * floor(j / 4.0)
                let pick = vec4(step(c, 0.5), step(0.5, c) * step(c, 1.5), step(1.5, c) * step(c, 2.5), step(2.5, c))
                let packed = floor(dot(four, pick) + 0.5)
                let high = floor(packed / 32.0)
                let low = packed - high * 32.0
                return mix(high, low, step(0.5, i - 2.0 * j)) / 31.0
            }
            pixel: fn() {
                let size = self.rect_size
                let slot = size.x / 32.0
                let i = floor(self.pos.x * 32.0)
                let bar = min(3.0, slot * 0.55)
                let h = max(3.0, self.level(i) * size.y)
                let x = (i + 0.5) * slot
                let sdf = Sdf2d.viewport(self.pos * size)
                sdf.box(x - bar * 0.5, size.y - h, bar, h, bar * 0.5)
                sdf.fill(mix(self.dim, self.lit, step(x, self.progress * size.x)))
                return sdf.result
            }
        }
    }

    let MetaPill = RoundedView{
        width: Fit, height: Fit, flow: Right, align: Align{ y: 0.5 }, spacing: 4
        draw_bg +: { color: #0000, border_radius: 9.0 }
    }

    // One line of the bot's keyboard under the composer.
    let KeyButton = BotButton{
        visible: false, height: 38
        draw_bg +: { color: (C_SURFACE_RAISED) }
        draw_text +: { color: (C_TEXT), color_focus: (C_TEXT) }
    }
    let BotKeyRow = View{
        visible: false, width: Fill, height: Fit, flow: Right, spacing: 6, margin: Inset{ bottom: 4 }
        key0 := KeyButton{} key1 := KeyButton{} key2 := KeyButton{} key3 := KeyButton{}
        key4 := KeyButton{} key5 := KeyButton{} key6 := KeyButton{} key7 := KeyButton{}
    }

    let AlbumTile = RoundedView{
        flow: Overlay, event_order: EventOrder.Up, draw_bg +: { color: (C_SURFACE_RAISED), border_radius: 6.0 }
        art := Image{width: Fill, height: Fill, fit: Biggest, draw_bg +: { border_radius: 6.0 }}
        open_photo := ChatAction{width: Fill, height: Fill, text: ""}
    }

    let FileButton = RoundAction{
        width: 40, height: 40, text: "Скачать"
        icon_walk: Walk{ width: 18, height: 18 }
        draw_bg +: {
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                sdf.circle(self.rect_size.x * 0.5, self.rect_size.y * 0.5, self.rect_size.x * 0.5 - 0.5);
                sdf.fill(mix(mix(#358ad5, #489aec, max(self.hover, self.focus)), #277ab9, self.down));
                return sdf.result;
            }
        }
        draw_icon +: { color: #ffffff, svg: crate_resource("self:resources/icons/download.svg") }
    }
    // One more file of the same post.
    let FileLine = View{
        visible: false, width: Fill, height: Fit, flow: Right, spacing: 10, align: Align{ y: 0.5 }
        margin: Inset{ top: 8 }
        View{ width: 40, height: 40, file_save := FileButton{} }
        View{
            width: Fill, height: Fit, flow: Down, spacing: 4
            file_name := StrongLabel{ width: Fill, flow: Right }
            file_size := SmallLabel{ width: Fill }
        }
    }
    let MessageMedia = View{
        visible: false, width: Fill, height: Fit, flow: Down, spacing: 4
        reveal_media := ChatAction{
            visible: false, width: Fill, height: 80, text: "Спойлер · Показать"
            draw_bg +: { pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                sdf.box(0.0, 0.0, self.rect_size.x, self.rect_size.y, 10.0);
                sdf.fill(mix(#334966, #425e80, self.hover));
                return sdf.result;
            } }
            draw_text +: { color: (C_TEXT) }
        }
        mosaic := View{
            visible: false, width: Fill, height: Fit, flow: Right{wrap: true}, spacing: 2
            photo_0 := AlbumTile{}
            photo_1 := AlbumTile{}
            photo_2 := AlbumTile{}
            photo_3 := AlbumTile{}
            photo_4 := AlbumTile{}
            photo_5 := AlbumTile{}
            photo_6 := AlbumTile{}
            photo_7 := AlbumTile{}
            photo_8 := AlbumTile{}
            photo_9 := AlbumTile{}
        }
        post_photo_frame := View{
            visible: false, width: Fill, height: Fit, flow: Overlay, event_order: EventOrder.Up
            post_photo := Image{
                width: Fill, height: Fill, fit: Stretch
                // Top and bottom corners apart, so a captioned photo meets the bubble's top.
                draw_bg +: {
                    bottom_radius: instance(0.0)
                    pixel: fn() {
                        let color = mix(self.get_color(), #3, self.async_load)
                        let picture = Pal.premul(vec4(color.xyz, color.w * self.opacity))
                        if self.border_radius <= 0.0 && self.bottom_radius <= 0.0 {
                            return picture
                        }
                        let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                        sdf.box_all(0.0, 0.0, self.rect_size.x, self.rect_size.y,
                            self.border_radius, self.border_radius, self.bottom_radius, self.bottom_radius)
                        sdf.fill_keep_premul(picture)
                        return sdf.result
                    }
                }
            }
            post_play := View{
                visible: false, width: Fill, height: Fill, align: Align{ x: 0.5, y: 0.5 }
                RoundedView{
                    width: 46, height: 46, align: Align{ x: 0.5, y: 0.5 }, padding: Inset{ left: 3 }
                    draw_bg +: { color: #0c1420b8, border_radius: 23.0 }
                    Icon{ icon_walk: Walk{ width: 22, height: 22 }, draw_icon +: { color: #f2f6fb, svg: crate_resource("self:resources/icons/play.svg") } }
                }
            }
            post_photo_open := ChatAction{ width: Fill, height: Fill, text: "" }
        }
        // Like Telegram: a file or voice note sits straight on the bubble, no inner card.
        document_card := View{
            visible: false, width: Fill, height: Fit, flow: Right, spacing: 10
            align: Align{ y: 0.5 }
            file_slot := View{ visible: false, width: 40, height: 40, document_save := FileButton{} }
            voice_play := RoundAction{
                visible: false, width: 40, height: 40, text: ""
                icon_walk: Walk{ width: 16, height: 16 }
                draw_bg +: {
                    pixel: fn() {
                        let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                        sdf.circle(self.rect_size.x * 0.5, self.rect_size.y * 0.5, self.rect_size.x * 0.5 - 0.5);
                        sdf.fill(mix(mix(#358ad5, #489aec, max(self.hover, self.focus)), #277ab9, self.down));
                        return sdf.result;
                    }
                }
                draw_icon +: { color: #ffffff, svg: crate_resource("self:resources/icons/play.svg") }
            }
            View{
                width: Fill, height: Fit, flow: Down, spacing: 4
                voice_wave := VoiceWave{ visible: false }
                document_name := StrongLabel{ width: Fill, flow: Right }
                document_size := SmallLabel{ width: Fill }
            }
            voice_speed := ChatAction{ visible: false, text: "1x", height: 30 }
        }
        file_1 := FileLine{}
        file_2 := FileLine{}
        file_3 := FileLine{}
        file_4 := FileLine{}
        file_5 := FileLine{}
        file_6 := FileLine{}
        file_7 := FileLine{}
        file_8 := FileLine{}
        file_9 := FileLine{}
        poll_card := View{
            visible: false, width: Fill, height: Fit, flow: Down, spacing: 4
            poll_question := StrongLabel{ width: Fill, flow: Right{wrap: true} }
            poll_kind := SmallLabel{ width: Fill }
            View{
                width: Fill, height: Fit, flow: Down, spacing: 2
                poll_opt0 := PollOption{ visible: false }
                poll_opt1 := PollOption{ visible: false }
                poll_opt2 := PollOption{ visible: false }
                poll_opt3 := PollOption{ visible: false }
                poll_opt4 := PollOption{ visible: false }
                poll_opt5 := PollOption{ visible: false }
                poll_opt6 := PollOption{ visible: false }
                poll_opt7 := PollOption{ visible: false }
                poll_opt8 := PollOption{ visible: false }
                poll_opt9 := PollOption{ visible: false }
            }
            poll_footer := SmallLabel{ width: Fill }
        }
        post_link := GlassIsland{
            visible: false, width: Fill, height: Fit
            flow: Right, padding: 8, spacing: 8
            draw_bg +: { corner: 21.0, tint: (C_SURFACE_HIGH), transmission: 0.36, surface_alpha: 0.77 }
            View{
                width: Fill, height: Fit, flow: Down, spacing: 2
                post_link_site := SmallLabel{ width: Fill, draw_text +: { color: (C_ACCENT_TEXT) } }
                post_link_title := ReplyQuote{
                    align: Align{ x: 0.0, y: 0.5 }, padding: 0
                    draw_bg +: { color: #00000000, color_hover: #ffffff10 }
                    draw_text +: { text_style: theme.font_bold { font_size: 11.5 } }
                }
                post_link_summary := SmallLabel{ width: Fill, flow: Right{wrap: true} }
            }
            post_link_photo := Image{
                visible: false, width: 68, height: 68, fit: Smallest
            }
        }
    }

    let PillInput = TextInput{
        margin: 0, padding: Inset{ left: 12, right: 12, top: 9, bottom: 9 }
        draw_bg +: {
            color: (C_FIELD), color_hover: (C_FIELD_HOVER), color_empty: (C_FIELD)
            color_focus: (C_FIELD_HOVER), color_down: (C_FIELD_HOVER)
            border_radius: #(skin::pick(8.0, 0.0, 2.0)), border_size: #(skin::pick(1.0, 2.0, 1.0)), color_dither: 0.0
            border_color_1: (C_LINE), border_color_2: (C_LINE)
            border_color_1_empty: (C_LINE), border_color_2_empty: (C_LINE)
            border_color_1_focus: (C_ACCENT), border_color_2_focus: (C_ACCENT)
        }
        draw_text +: {
            color: (C_TEXT), color_focus: (C_TEXT_BRIGHT)
            color_empty: (C_TEXT_2), color_empty_hover: (C_TEXT_2), color_empty_focus: (C_TEXT_2)
            text_style +: { font_size: 11.5 }
        }
    }

    let SearchInput = PillInput{
        height: 32, width: Fill
        padding: Inset{ left: 12, right: 12, top: 8, bottom: 8 }
        empty_text: "Поиск"
        draw_bg +: {
            retro: uniform(RETRO)
            aero: uniform(AERO)
            dark: uniform(DARK)
            pixel: fn() {
                let p = self.pos * self.rect_size;
                if self.retro > 0.5 { return Retro.bevel(p, self.rect_size, mix(#ffffff, #1e1e1e, self.dark), 1.0, self.dark); }
                if self.aero > 0.5 {
                    let sdf = Sdf2d.viewport(p);
                    sdf.box(0.5, 0.5, self.rect_size.x - 1.0, self.rect_size.y - 1.0, 2.0);
                    sdf.fill_keep(mix(#ffffff, #1b2433, self.dark));
                    sdf.stroke(mix(#abadb3, #3d4b60, self.dark), 1.0);
                    return sdf.result;
                }
                let sdf = Sdf2d.viewport(p);
                let radius = max(0.0, (min(self.rect_size.x, self.rect_size.y) - 1.0) * 0.25);
                sdf.box(0.5, 0.5, self.rect_size.x - 1.0, self.rect_size.y - 1.0, radius);
                sdf.fill_keep(mix(mix(self.color, self.color_hover, self.hover), self.color_focus, self.focus));
                sdf.stroke(mix(mix(#33476a30, #b4c7df30, self.dark), mix(#3b7de0, #85c7ff, self.dark), self.focus), 0.6);
                return sdf.result;
            }
        }
    }

    let SendButton = Button{
        width: 44, height: 36, margin: 0, padding: 0
        text: ""
        align: Align{ x: 0.5, y: 0.5 }
        icon_walk: Walk{ width: 18, height: 18 }
        draw_icon +: { color: #(skin::color(0xffffff, 0xffffff, 0xe0e0e0, 0x000000, 0xe6eef8, 0x1e395b)), svg: crate_resource("self:resources/icons/send-horizontal.svg") }
        draw_bg +: {
            color: (C_PRIMARY), color_hover: (C_PRIMARY_HOVER), color_down: (C_PRIMARY_DOWN), color_focus: (C_PRIMARY_HOVER)
            // Corner radii; 1 on the side where the arrow joins.
            left: uniform(10.0)
            right: uniform(10.0)
            retro: uniform(RETRO)
            aero: uniform(AERO)
            dark: uniform(DARK)
            pixel: fn() {
                if self.retro > 0.5 { return Retro.bevel(self.pos * self.rect_size, self.rect_size, mix(#c0c0c0, #404040, self.dark), self.down, self.dark); }
                if self.aero > 0.5 {
                    // The default dialog button: a blue rim and a faint blue face.
                    let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                    sdf.box(0.5, 0.5, self.rect_size.x - 1.0, self.rect_size.y - 1.0, 3.0);
                    sdf.fill_keep(Aero.face(self.pos.y, max(self.hover, 0.35), self.down, self.dark));
                    sdf.stroke(mix(#3c7fb1, #6fb0ea, self.dark), 1.0);
                    return sdf.result;
                }
                let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                sdf.box_x(0.5, 0.5, self.rect_size.x - 1.0, self.rect_size.y - 1.0, self.left, self.right);
                let color = mix(mix(self.color, self.color_focus, self.focus), self.color_hover, self.hover);
                sdf.fill_keep(mix(mix(color, self.color_down, self.down), #42464d, self.disabled));
                sdf.stroke(mix(#ffffff00, #ffffff, self.focus * (1.0 - self.disabled)), 0.8);
                return sdf.result;
            }
        }
        draw_text +: {
            color: (C_PANEL), color_hover: (C_PANEL), color_down: (C_PANEL), color_focus: (C_PANEL)
            color_disabled: (C_TEXT_3)
            text_style: theme.font_bold { font_size: 16 }
        }
    }

    let MessageMenuOverlay = #(MessageMenuOverlay::register_widget(vm)){}

    let ReactionChip = SelectorButton{
        width: Fit, height: 25, margin: 0, padding: Inset{ left: 8, right: 8 }
        draw_bg +: {
            corner: 99.0, selected_top: (C_SELECTED_TOP), selected_bottom: (C_SELECTED_BOTTOM)
            pixel: fn() {
                let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                sdf.box(0.5, 0.5, self.rect_size.x - 1.0, self.rect_size.y - 1.0, 6.0);
                let base = mix(mix(#33476a24, #a6cfff29, self.dark), mix(self.selected_top, self.selected_bottom, self.pos.y), self.selected);
                sdf.fill_keep(mix(base, #d1e6ff, self.hover * 0.11));
                sdf.stroke(mix(mix(#33476a30, #aecfff35, self.dark), mix(#2f6fd0, #a5d1ff, self.dark), self.selected), mix(0.65, 1.0, self.selected));
                return sdf.result;
            }
        }
        draw_text +: { color: (C_TEXT), color_disabled: (C_TEXT_3), text_style +: { font_size: 11.5 } }
    }

    set_type_default() do #(crate::board_view::DrawBoardCard::script_shader(vm)){ ..mod.draw.DrawQuad }
    set_type_default() do #(crate::board_view::DrawBoardPhoto::script_shader(vm)){ ..mod.draw.DrawQuad }
    set_type_default() do #(crate::board_view::DrawBoardGrid::script_shader(vm)){ ..mod.draw.DrawQuad }
    let BoardCanvas = #(crate::board_view::BoardView::register_widget(vm)){
        width: Fill, height: Fill
        corner: #(skin::pick(6.0, 1.0, 2.0))
        line_color: #(skin::color(0x85c7ff, 0x3b7de0, 0x00a0a0, 0x000080, 0x6fb0ea, 0xffffff)) // C_ACCENT, but white on the blue of Aero
        draw_grid +: {
            dot: uniform(C_TEXT_3)
            pixel: fn() {
                let p = self.pos * self.rect_size - vec2(self.offset_x, self.offset_y) + vec2(self.step * 0.5, self.step * 0.5);
                let cell = fract(p / self.step) * self.step - vec2(self.step * 0.5, self.step * 0.5);
                let a = (1.0 - smoothstep(0.7, 1.7, length(cell))) * 0.45;
                return vec4(self.dot.rgb * a, a);
            }
        }
        draw_card +: {
            face: uniform(C_SURFACE)
            note: uniform(#(skin::color(0x4a4326, 0xfff3c4, 0x3a3a28, 0xffffe1, 0x454026, 0xfffbd6)))
            rim: uniform(C_LINE)
            focus: uniform(C_ACCENT)
            round_face: uniform(C_PRIMARY)
            retro: uniform(RETRO)
            dark: uniform(DARK)
            pixel: fn() {
                let p = self.pos * self.rect_size;
                let sdf = Sdf2d.viewport(p);
                let keep = 1.0 - self.dim * 0.6; // the surface stays solid, so that a dimmed text is still read
                if self.kind > 4.5 {
                    return vec4(self.tint.rgb, 1.0) * keep;
                }
                if self.kind > 3.5 {
                    sdf.box(1.0, 1.0, self.rect_size.x - 2.0, self.rect_size.y - 2.0, mix(self.rect_size.y * 0.25, 1.0, self.retro));
                    sdf.fill(self.round_face);
                    return sdf.result * keep;
                }
                if self.kind > 2.5 {
                    sdf.box(1.0, 1.0, self.rect_size.x - 2.0, self.rect_size.y - 2.0, max(self.corner, 1.0));
                    let fill = mix(0.10, 0.16, self.selected);
                    sdf.fill_keep(vec4(self.tint.rgb, fill));
                    sdf.stroke(vec4(self.tint.rgb, mix(0.55, 1.0, self.selected)), mix(1.0, 2.0, self.selected));
                    return sdf.result;
                }
                if self.kind > 1.5 {
                    let r = self.rect_size.x * 0.5;
                    sdf.circle(r, r, r - 0.5);
                    sdf.fill(self.round_face);
                    return sdf.result * keep;
                }
                let base = mix(self.note, self.face, step(0.5, self.kind));
                let face = mix(base, vec4(self.tint.rgb, 1.0), self.tint.a * 0.22 * keep);
                if self.retro > 0.5 {
                    let shown = Retro.bevel(p, self.rect_size, face, 0.0, self.dark);
                    return mix(shown, Retro.frame(p, self.rect_size, shown, self.dark), self.selected);
                }
                sdf.box(1.0, 1.0, self.rect_size.x - 2.0, self.rect_size.y - 2.0, max(self.corner, 1.0));
                sdf.fill_keep(face);
                sdf.stroke(mix(mix(self.rim, self.tint, self.tint.a * keep), self.focus, self.selected), mix(1.0, 2.0, self.selected));
                return sdf.result;
            }
        }
        draw_photo +: {
            photo: texture_2d(float)
            pixel: fn() {
                let keep = 1.0 - self.dim * 0.5;
                if self.square > 0.5 {
                    return vec4(self.photo.sample(self.pos).rgb, 1.0) * keep;
                }
                let r = self.rect_size.x * 0.5;
                let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                sdf.circle(r, r, r - 0.5);
                sdf.fill(vec4(self.photo.sample(self.pos).rgb, 1.0));
                return sdf.result * keep;
            }
        }
        icon_coin +: { color: (C_ON_PRIMARY), svg: crate_resource("self:resources/icons/bitcoin.svg") }
        icon_wallet +: { color: (C_ON_PRIMARY), svg: crate_resource("self:resources/icons/wallet.svg") }
        icon_mail +: { color: (C_ON_PRIMARY), svg: crate_resource("self:resources/icons/mail.svg") }
        icon_phone +: { color: (C_ON_PRIMARY), svg: crate_resource("self:resources/icons/phone.svg") }
        icon_link +: { color: (C_ON_PRIMARY), svg: crate_resource("self:resources/icons/link.svg") }
        icon_globe +: { color: (C_ON_PRIMARY), svg: crate_resource("self:resources/icons/globe.svg") }
        icon_network +: { color: (C_ON_PRIMARY), svg: crate_resource("self:resources/icons/network.svg") }
        icon_name +: { color: (C_ON_PRIMARY), svg: crate_resource("self:resources/icons/at-sign.svg") }
        icon_hash +: { color: (C_ON_PRIMARY), svg: crate_resource("self:resources/icons/hash.svg") }
        icon_place +: { color: (C_ON_PRIMARY), svg: crate_resource("self:resources/icons/map-pin.svg") }
        icon_person +: { color: (C_ON_PRIMARY), svg: crate_resource("self:resources/icons/user.svg") }
        icon_other +: { color: (C_ON_PRIMARY), svg: crate_resource("self:resources/icons/tag.svg") }
        icon_file +: { color: (C_ON_PRIMARY), svg: crate_resource("self:resources/icons/file-text.svg") }
        icon_image +: { color: (C_ON_PRIMARY), svg: crate_resource("self:resources/icons/image.svg") }
        draw_more +: { color: (C_ACCENT), text_style: theme.font_bold { font_size: 9.5 } }
        draw_title +: { color: (C_TEXT), text_style: theme.font_bold { font_size: 11.5 } }
        draw_small +: { color: (C_TEXT_2), text_style: theme.font_regular { font_size: 9.5 } }
        draw_body +: { color: (C_TEXT), text_style: theme.font_regular { font_size: 11.5 } }
        draw_mark +: { color: (C_DANGER), text_style: theme.font_bold { font_size: 9.5 } }
        draw_initial +: { color: (C_ON_PRIMARY), text_style: theme.font_bold { font_size: 11.5 } }
    }
    let BoardTab = SelectorButton{ width: Fit, height: 32, padding: Inset{ left: 12, right: 12 }, draw_bg +: { corner: 16.0 } }
    let BoardButton = SegmentButton{ width: Fit, height: 32, padding: Inset{ left: 12, right: 12 } }
    let KindChip = SelectorButton{ width: Fit, height: 28, padding: Inset{ left: 9, right: 9 } }
    let LocationMap = #(crate::map_view::MapView::register_widget(vm)){
        width: Fill, height: Fill
        draw_bg +: { color: (C_SURFACE) pixel: fn() { return vec4(self.color.rgb, 1.0) } }
        draw_tile +: {
            photo: texture_2d(float)
            pixel: fn() { return vec4(self.photo.sample(self.pos).rgb, 1.0) }
        }
        // Dark on the light map in every skin.
        draw_pin +: { color: #c0202c, svg: crate_resource("self:resources/icons/map-pin.svg") }
    }
    let OnlineChart = #(crate::online_chart::OnlineChart::register_widget(vm)){
        width: Fill, height: 344
        draw_bar +: { color: (C_ACCENT) }
        draw_text +: { color: (C_TEXT), text_style: theme.font_regular { font_size: 9.5 } }
    }
    let BoardTimeline = #(crate::board_timeline::BoardTimeline::register_widget(vm)){
        width: Fill, height: Fill
        draw_bar +: { color: (C_ACCENT) }
        draw_text +: { color: (C_TEXT), text_style: theme.font_regular { font_size: 9.5 } }
    }
    let ReactionStrip = #(ReactionStrip::register_widget(vm)){
        width: Fill, height: Fit, flow: Right{wrap: true}, spacing: 4
        chip: ReactionChip{}
        // Leaves room for the picture drawn over it.
        custom_chip: ReactionChip{ padding: Inset{ left: 29, right: 8 } }
        picture: Image{ width: 17, height: 17, fit: Stretch, margin: Inset{ left: 8 } }
    }

    let QuickReaction = ReactionChip{
        width: Fill, height: 28, padding: 0
        draw_text +: { text_style +: { font_size: 14 } }
    }

    let CalendarDay = SelectorButton{ width: Fill, height: 30, text: "" }
    let CalendarWeek = View{
        width: Fill, height: Fit, flow: Right, spacing: 2
        day_0 := CalendarDay{} day_1 := CalendarDay{} day_2 := CalendarDay{} day_3 := CalendarDay{}
        day_4 := CalendarDay{} day_5 := CalendarDay{} day_6 := CalendarDay{}
    }
    let WeekDay = View{ width: Fill, height: Fit, align: Align{ x: 0.5 } }
    let MessageMenuItem = Button{
        width: Fill, height: 32, margin: 0
        align: Align{ x: 0.0, y: 0.5 }, padding: Inset{ left: 12, right: 8 }, spacing: 12
        icon_walk: Walk{ width: 16, height: 16 }
        draw_icon +: { color: (C_ICON) }
        draw_bg +: {
            border_radius: 10.0, border_size: 0.0, color_dither: 0.0
            color: #ffffff00, color_hover: #c7ddf52b, color_focus: #c7ddf52b
            color_down: #c7ddf543, color_disabled: #ffffff00
        }
        draw_text +: {
            color: (C_TEXT), color_hover: (C_TEXT_BRIGHT), color_focus: (C_TEXT_BRIGHT), color_down: (C_TEXT_BRIGHT)
            color_disabled: #a9b6c47a
            text_style: theme.font_regular { font_size: 11.5 }
        }
    }

    // Shown over the canvas at the cursor; `chat_ui/board_tools.rs` picks the rows and the height.
    let BoardMenuItem = MessageMenuItem{ height: 30, visible: false }
    let BoardMenu = View{
        width: 248, height: Fit, visible: false
        FrostedSurface{
            height: Fit, flow: Down, padding: 8, spacing: 2
            bm_note := BoardMenuItem{ text: "Заметка здесь", draw_icon +: { svg: crate_resource("self:resources/icons/sticky-note.svg") } }
            bm_card := BoardMenuItem{ text: "Карточка здесь", draw_icon +: { svg: crate_resource("self:resources/icons/tag.svg") } }
            bm_area := BoardMenuItem{ text: "Рамка здесь", draw_icon +: { svg: crate_resource("self:resources/icons/group.svg") } }
            bm_paste := BoardMenuItem{ text: "Вставить", draw_icon +: { svg: crate_resource("self:resources/icons/plus.svg") } }
            bm_all := BoardMenuItem{ text: "Выбрать всё", draw_icon +: { svg: crate_resource("self:resources/icons/check-check.svg") } }
            bm_fit := BoardMenuItem{ text: "Показать всё", draw_icon +: { svg: crate_resource("self:resources/icons/maximize.svg") } }
            bm_snap := BoardMenuItem{ text: "Привязка к сетке", draw_icon +: { svg: crate_resource("self:resources/icons/square.svg") } }
            bm_open := BoardMenuItem{ text: "Открыть чат", draw_icon +: { svg: crate_resource("self:resources/icons/message-circle.svg") } }
            bm_edit := BoardMenuItem{ text: "Изменить", draw_icon +: { svg: crate_resource("self:resources/icons/pencil.svg") } }
            bm_expand := BoardMenuItem{ text: "Развернуть", draw_icon +: { svg: crate_resource("self:resources/icons/maximize.svg") } }
            bm_copy := BoardMenuItem{ text: "Копировать", draw_icon +: { svg: crate_resource("self:resources/icons/copy.svg") } }
            bm_double := BoardMenuItem{ text: "Дублировать", draw_icon +: { svg: crate_resource("self:resources/icons/plus.svg") } }
            bm_extract := BoardMenuItem{ text: "Найти данные в тексте", draw_icon +: { svg: crate_resource("self:resources/icons/search.svg") } }
            bm_near := BoardMenuItem{ text: "Показать соседей", draw_icon +: { svg: crate_resource("self:resources/icons/zoom-in.svg") } }
            bm_near_2 := BoardMenuItem{ text: "Соседи в 2 шага", draw_icon +: { svg: crate_resource("self:resources/icons/zoom-out.svg") } }
            bm_path := BoardMenuItem{ text: "Путь отсюда…", draw_icon +: { svg: crate_resource("self:resources/icons/forward.svg") } }
            bm_snapshot := BoardMenuItem{ text: "Архивный снимок", draw_icon +: { svg: crate_resource("self:resources/icons/archive.svg") } }
            bm_role := BoardMenuItem{ text: "Роль", draw_icon +: { svg: crate_resource("self:resources/icons/star.svg") } }
            bm_row := BoardMenuItem{ text: "В ряд", draw_icon +: { svg: crate_resource("self:resources/icons/ellipsis.svg") } }
            bm_column := BoardMenuItem{ text: "В столбец", draw_icon +: { svg: crate_resource("self:resources/icons/menu.svg") } }
            bm_grid := BoardMenuItem{ text: "Сеткой", draw_icon +: { svg: crate_resource("self:resources/icons/layout-dashboard.svg") } }
            bm_around := BoardMenuItem{ text: "Рамка вокруг", draw_icon +: { svg: crate_resource("self:resources/icons/group.svg") } }
            bm_name := BoardMenuItem{ text: "Подпись", draw_icon +: { svg: crate_resource("self:resources/icons/pencil.svg") } }
            bm_arrow := BoardMenuItem{ text: "Стрелка", draw_icon +: { svg: crate_resource("self:resources/icons/forward.svg") } }
            bm_sure := BoardMenuItem{ text: "Уверенность", draw_icon +: { svg: crate_resource("self:resources/icons/check.svg") } }
            bm_bold := BoardMenuItem{ text: "Толстая линия", draw_icon +: { svg: crate_resource("self:resources/icons/menu.svg") } }
            bm_evidence := BoardMenuItem{ text: "Показать основание", draw_icon +: { svg: crate_resource("self:resources/icons/search.svg") } }
            bm_inside := BoardMenuItem{ text: "Выбрать карточки внутри", draw_icon +: { svg: crate_resource("self:resources/icons/check-check.svg") } }
            bm_color := BoardMenuItem{ text: "Цвет", draw_icon +: { svg: crate_resource("self:resources/icons/sliders-horizontal.svg") } }
            bm_delete := BoardMenuItem{ text: "Удалить", draw_icon +: { color: (C_DANGER), svg: crate_resource("self:resources/icons/trash.svg") }, draw_text +: { color: (C_DANGER) } }
        }
    }
    let BoardFact = View{
        visible: false, width: Fill, height: Fit, flow: Down, spacing: 4
        fact_text := SmallLabel{ width: Fill, flow: Right{ wrap: true } }
        View{
            width: Fill, height: Fit, flow: Right, spacing: 4
            fact_open_0 := BoardButton{ text: "", visible: false }
            fact_open_1 := BoardButton{ text: "", visible: false }
            fact_open_2 := BoardButton{ text: "", visible: false }
            fact_pin := BoardButton{ text: "На доску" }
        }
    }
    let BoardToolsPanel = View{
        width: Fill, height: Fit, flow: Down, spacing: 8
        GlassCapsule{
            width: Fit, height: Fit, flow: Right, spacing: 4, padding: 4, align: Align{ y: 0.5 }
            tool_filter := BoardTab{ text: "Фильтр" }
            tool_layout := BoardButton{ text: "Разложить" }
            tool_timeline := BoardTab{ text: "Таймлайн" }
            tool_people := BoardButton{ text: "Пересечения", visible: false }
            tool_check := BoardButton{ text: "Проверить снимки" }
            tool_files := BoardTab{ text: "Файл", visible: false }
        }
        tool_shown := GlassCapsule{
            visible: false, width: Fit, height: Fit, flow: Right, spacing: 8, padding: Inset{ left: 14, right: 4, top: 4, bottom: 4 }, align: Align{ y: 0.5 }
            tool_shown_text := SmallLabel{ text: "" }
            tool_show_all := BoardButton{ text: "Показать всё" }
        }
        tool_filter_box := GlassIsland{
            visible: false, width: 430, height: Fit, flow: Down, spacing: 8, padding: 14
            tool_filter_text := SearchInput{ empty_text: "Текст на карточке" }
            View{
                width: Fill, height: Fit, flow: Right{ wrap: true }, spacing: 4
                tool_notes := BoardTab{ text: "Заметки" }
                tool_messages := BoardTab{ text: "Сообщения" }
                tool_persons := BoardTab{ text: "Люди" }
                tool_entities := BoardTab{ text: "Данные" }
                tool_attached := BoardTab{ text: "Файлы" }
            }
            View{
                width: Fill, height: Fit, flow: Right{ wrap: true }, spacing: 4
                tool_color := BoardButton{ text: "Любой цвет" }
                tool_role := BoardButton{ text: "Любая роль" }
                tool_sure := BoardTab{ text: "Без гипотез" }
            }
        }
        tool_files_box := GlassIsland{
            visible: false, width: 430, height: Fit, flow: Down, spacing: 8, padding: 14
            SmallLabel{ width: Fill, flow: Right{ wrap: true }, text: "Файл сохраняется открытым текстом. Остаются чужие имена и тексты, а также ваши @username и телефон, если они написаны в тексте; у карточек с неизвестным аккаунтом — и ваше имя." }
            View{
                width: Fill, height: Fit, flow: Right{ wrap: true }, spacing: 4
                tool_markdown := BoardButton{ text: "Markdown" }
                tool_html := BoardButton{ text: "HTML" }
                tool_graphml := BoardButton{ text: "GraphML" }
                tool_json := BoardButton{ text: "JSON" }
                tool_csv := BoardButton{ text: "CSV" }
            }
            tool_censor := BoardTab{ text: "Скрывать идентификаторы" }
            SmallLabel{ width: Fill, flow: Right{ wrap: true }, text: "Архив .napas — текущая доска под отдельным паролем. Не берите мастер-пароль; забытый пароль не восстановить. Самих файлов и отпечатков снимков в архиве нет." }
            tool_password := PillInput{ width: Fill, height: 36, empty_text: "Пароль архива", is_password: true }
            tool_password_2 := PillInput{ width: Fill, height: 36, empty_text: "Повторите пароль (для сохранения)", is_password: true }
            View{
                width: Fill, height: Fit, flow: Right, spacing: 4
                tool_seal := BoardButton{ text: "Сохранить архив" }
                tool_unseal := BoardButton{ text: "Открыть архив" }
            }
        }
        tool_facts_box := GlassIsland{
            visible: false, width: 430, height: Fit, flow: Down, spacing: 10, padding: 14
            tool_facts_note := SmallLabel{ width: Fill, flow: Right{ wrap: true } }
            tool_fact_0 := BoardFact{}
            tool_fact_1 := BoardFact{}
            tool_fact_2 := BoardFact{}
            tool_fact_3 := BoardFact{}
            View{
                width: Fill, height: Fit, flow: Right, spacing: 4
                tool_facts_next := BoardButton{ text: "Дальше", visible: false }
                tool_facts_close := BoardButton{ text: "Закрыть" }
            }
        }
        tool_snapshot_box := GlassIsland{
            visible: false, width: 430, height: Fit, flow: Down, spacing: 8, padding: 14
            tool_snapshot_note := SmallLabel{ width: Fill, flow: Right{ wrap: true } }
            ScrollYView{
                width: Fill, height: 130
                tool_snapshot_text := SmallLabel{ width: Fill, flow: Right{ wrap: true } }
            }
            tool_snapshot_close := BoardButton{ text: "Закрыть" }
        }
    }

    // Icon over a caption, like the round actions under a Telegram profile.
    let ProfileAction = Button{
        width: Fill, height: 56, flow: Down, spacing: 4, margin: 0
        align: Align{ x: 0.5, y: 0.5 }, padding: 6
        icon_walk: Walk{ width: 20, height: 20 }
        draw_icon +: { color: (C_ACCENT_TEXT) }
        draw_bg +: {
            border_radius: 10.0, border_size: 0.0, color_dither: 0.0
            color: #ffffff10, color_hover: #ffffff1c, color_focus: #ffffff1c, color_down: #ffffff28
        }
        draw_text +: {
            color: (C_TEXT), color_hover: (C_TEXT_BRIGHT), color_focus: (C_TEXT_BRIGHT), color_down: (C_TEXT_BRIGHT)
            text_style: theme.font_regular { font_size: 9.5 }
        }
    }

    let SettingsTab = NavItemButton{
        width: Fill, spacing: 12
        icon_walk: Walk{ width: 16, height: 16 }
        draw_icon +: { color: (C_ICON) }
    }

    let SettingsItem = MessageMenuItem{
        height: 42, spacing: 18, padding: Inset{ left: 14, right: 8 }
        icon_walk: Walk{ width: 20, height: 20 }
        draw_text +: { text_style: theme.font_regular { font_size: 12 } }
    }
    // The darker strip Telegram puts between groups of settings.
    let PollRow = View{
        width: Fill, height: Fit, flow: Right, spacing: 6, align: Align{ y: 0.5 }, visible: false
        poll_correct := CheckBox{ visible: false, text: "" }
        poll_option := SearchInput{ width: Fill, empty_text: "Вариант ответа" }
        Tip{ text: "Убрать", poll_remove := IconAction{ text: "Убрать", draw_icon +: { svg: crate_resource("self:resources/icons/x.svg") } } }
    }
    let SettingsGap = View{ width: Fill, height: 8, margin: Inset{ top: 4, bottom: 4 }, show_bg: true, draw_bg +: { color: #00000030 } }
    let SettingsHint = SmallLabel{ width: Fill, padding: Inset{ left: 4, right: 4, top: 2 }, flow: Right{ wrap: true } }
    // Previous, play or pause, next: in the «Музыка» tab and on the island.
    // A clickable row of the home page: an unread chat or a reminder.
    let HomeRow = View{
        width: Fill, height: 54, flow: Overlay, visible: false
        home_pick := NavItemButton{ height: 54, text: "" }
        View{
            width: Fill, height: Fill, flow: Right, align: Align{ y: 0.5 }
            padding: Inset{ left: 8, right: 10 }, spacing: 10
            Avatar{}
            View{
                width: Fill, height: Fit, flow: Down, spacing: 2
                home_title := StrongLabel{ width: Fill, max_lines: 1, text_overflow: Ellipsis, draw_text +: { text_style +: { font_size: 11.5 } } }
                home_preview := SmallLabel{ width: Fill, max_lines: 1, text_overflow: Ellipsis }
            }
            home_badge := RoundedView{
                width: Fit, height: 20, align: Align{ x: 0.5, y: 0.5 }
                padding: Inset{ left: 8, right: 8 }
                draw_bg +: { color: (C_PRIMARY), border_radius: 99.0 }
                home_count := StrongLabel{ draw_text +: { color: (C_ON_PRIMARY), text_style +: { font_size: 10.5 } } }
            }
        }
    }
    let ReminderRow = View{
        width: Fill, height: 54, flow: Overlay, visible: false
        home_pick := NavItemButton{ height: 54, text: "" }
        View{
            width: Fill, height: Fill, flow: Right, align: Align{ y: 0.5 }
            padding: Inset{ left: 16, right: 10 }, spacing: 18
            Icon{ icon_walk: Walk{ width: 18, height: 18 }, draw_icon +: { color: (C_ACCENT_TEXT), svg: crate_resource("self:resources/icons/bell.svg") } }
            View{
                width: Fill, height: Fit, flow: Down, spacing: 2
                home_title := StrongLabel{ width: Fill, max_lines: 1, text_overflow: Ellipsis, draw_text +: { text_style +: { font_size: 11.5 } } }
                home_preview := SmallLabel{ width: Fill }
            }
        }
    }
    let HomeHead = SmallLabel{ margin: Inset{ top: 8 }, draw_text +: { color: (C_TEXT_2), text_style: theme.font_bold { font_size: 9.5 } } }
    let KeyRow = View{ width: Fill, height: Fit, flow: Right, align: Align{ y: 0.5 } }
    let MusicControls = View{
        width: Fit, height: Fit, flow: Right, spacing: 4, align: Align{ y: 0.5 }
        Tip{ text: "Предыдущий", music_prev := RoundAction{ width: 32, height: 32, text: "Предыдущий", draw_icon +: { svg: crate_resource("self:resources/icons/skip-back.svg") } } }
        Tip{ text: "Играть", music_play := RoundAction{ width: 32, height: 32, text: "Играть", draw_icon +: { svg: crate_resource("self:resources/icons/play.svg") } } }
        Tip{ text: "Пауза", music_pause := RoundAction{ width: 32, height: 32, text: "Пауза", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/pause.svg") } } }
        Tip{ text: "Следующий", music_next := RoundAction{ width: 32, height: 32, text: "Следующий", draw_icon +: { svg: crate_resource("self:resources/icons/skip-forward.svg") } } }
    }
    // Dynamic Island in the colours of the chosen style: a pill that grows into a card.
    // Four equalizer bars; `phase` moves them while `playing` is 1.
    let IslandBars = View{
        width: 22, height: 16, show_bg: true
        draw_bg +: {
            phase: uniform(0.0)
            playing: uniform(1.0)
            pixel: fn() {
                let idx = floor(self.pos.x * 4.0);
                let local = fract(self.pos.x * 4.0);
                let speed = 1.6 + idx * 0.45;
                let wave = 0.5 + 0.5 * sin(self.phase * speed + idx * 1.7);
                let height = 0.22 + 0.78 * wave * self.playing;
                let inside = step(0.16, local) * step(local, 0.84) * step(1.0 - height, self.pos.y);
                return vec4(0.12, 0.84, 0.38, 1.0) * inside;
            }
        }
    }
    // Turned clockwise by quarters: a place on screen is turned back before the picture is fitted.
    let TurnVideo = Video{
        width: Fill, height: Fill
        draw_bg +: {
            turn: uniform(0.0)
            get_color: fn() -> vec4 {
                let mut at = self.pos - vec2(0.5, 0.5);
                let mut dst = self.rect_size;
                if self.turn > 2.5 { at = vec2(-at.y, at.x); dst = vec2(dst.y, dst.x); }
                else if self.turn > 1.5 { at = vec2(-at.x, -at.y); }
                else if self.turn > 0.5 { at = vec2(at.y, -at.x); dst = vec2(dst.y, dst.x); }
                let src = self.source_size;
                if src.x <= 0.0 || src.y <= 0.0 || dst.x <= 0.0 || dst.y <= 0.0 { return self.sample_picture(at + vec2(0.5, 0.5)); }
                let room = dst / src;
                let scale = mix(min(room.x, room.y), max(room.x, room.y), self.fit_cover);
                let uv = at * room / scale + vec2(0.5, 0.5);
                if uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0 { return vec4(0.0, 0.0, 0.0, 0.0); }
                return self.sample_picture(uv);
            }
        }
    }
    let IslandProgress = View{
        width: Fill, height: 4, show_bg: true
        draw_bg +: {
            progress: uniform(0.0)
            ink: uniform(C_ICON)
            pixel: fn() {
                let lit = step(self.pos.x, self.progress);
                return self.ink * mix(0.3, 1.0, lit);
            }
        }
    }
    let IslandFace = View{
        width: Fill, height: Fill, flow: Overlay, show_bg: true
        draw_bg +: {
            radius: uniform(19.0)
            face: uniform(C_PANEL)
            retro: uniform(RETRO)
            aero: uniform(AERO)
            dark: uniform(DARK)
            pixel: fn() {
                if self.retro > 0.5 { return Retro.frame(self.pos * self.rect_size, self.rect_size, mix(#ffffe1, #3a3a28, self.dark), self.dark); }
                if self.aero > 0.5 {
                    // A tray balloon.
                    let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                    sdf.box(0.5, 0.5, self.rect_size.x - 1.0, self.rect_size.y - 1.0, 4.0);
                    sdf.fill_keep(mix(mix(#ffffff, #2a3446, self.dark), mix(#e4e5f0, #1e2636, self.dark), self.pos.y));
                    sdf.stroke(mix(#767676, #4a5a72, self.dark), 1.0);
                    return sdf.result;
                }
                let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                let radius = min(self.radius, min(self.rect_size.x, self.rect_size.y) * 0.5);
                sdf.box(0.0, 0.0, self.rect_size.x, self.rect_size.y, radius);
                sdf.fill(self.face);
                return sdf.result;
            }
        }
        // Under the content, so the music buttons drawn later take their own clicks.
        island_open := ChatAction{ width: Fill, height: Fill, text: "" }
        // Compact: the cover and the equalizer at the pill's two ends.
        island_compact := View{
            visible: false, width: Fill, height: Fill, flow: Right, align: Align{ y: 0.5 }
            padding: Inset{ left: 7, right: 14 }
            island_mini := Avatar{ width: 24, height: 24 }
            View{ width: Fill, height: 1 }
            island_mini_bars := IslandBars{}
        }
        // The playing track: cover, names, a line of the lyrics, time and buttons.
        island_card := View{
            visible: false, width: Fill, height: Fill, flow: Down, spacing: 10
            padding: Inset{ left: 18, right: 18, top: 16, bottom: 12 }
            View{
                width: Fill, height: Fit, flow: Right, spacing: 12, align: Align{ y: 0.5 }
                island_cover := Avatar{ width: 52, height: 52 }
                View{
                    width: Fill, height: Fit, flow: Down, spacing: 3
                    island_track := StrongLabel{ width: Fill }
                    island_artist := SmallLabel{ width: Fill }
                }
                island_bars := IslandBars{ width: 26, height: 20 }
            }
            island_lyric := Label{ width: Fill, draw_text +: { color: (C_TEXT_BRIGHT), text_style: theme.font_bold { font_size: 12 } } }
            View{
                width: Fill, height: Fit, flow: Right, spacing: 8, align: Align{ y: 0.5 }
                island_elapsed := SmallLabel{ width: 38 }
                island_progress := IslandProgress{}
                island_left := SmallLabel{ width: 42 }
            }
            View{
                width: Fill, height: Fit, flow: Right, align: Align{ y: 0.5 }
                View{ width: Fill, height: 1 }
                island_controls := MusicControls{}
                island_volume_row := View{
                    width: Fill, height: Fit, flow: Right, spacing: 6, align: Align{ x: 1.0, y: 0.5 }
                    Icon{ icon_walk: Walk{ width: 14, height: 14 }, draw_icon +: { color: (C_ICON), svg: crate_resource("self:resources/icons/volume-2.svg") } }
                    island_volume := IslandProgress{ width: 80 }
                }
            }
        }
        // A message: the chat's photo, its name and the text.
        island_message := View{
            visible: false, width: Fill, height: Fill, flow: Right, spacing: 12
            padding: Inset{ left: 14, right: 22 }, align: Align{ y: 0.5 }
            island_avatar := Avatar{ width: 44, height: 44 }
            View{
                width: Fill, height: Fit, flow: Down, spacing: 3
                island_title := StrongLabel{ width: Fill }
                island_text := SmallLabel{ width: Fill }
            }
        }
    }

    let SettingsField = View{ width: Fill, height: 42, flow: Right, spacing: 14, align: Align{ y: 0.5 }, padding: Inset{ left: 14, right: 4 } }
    let SettingsFieldName = Label{ width: 150, draw_text +: { color: (C_TEXT), text_style +: { font_size: 12 } } }
    // A privacy key: its name, exception counts and the three main options.
    let PrivacyRow = View{
        width: Fill, height: 38, flow: Right, spacing: 4, align: Align{ y: 0.5 }, padding: Inset{ left: 4 }
        name := Label{ width: Fill, draw_text +: { color: (C_TEXT), text_style +: { font_size: 11.5 } } }
        except := SmallLabel{ width: Fit, margin: Inset{ right: 4 } }
        all := SelectorButton{ text: "Все", width: Fit, height: 30, padding: Inset{ left: 10, right: 10 } }
        contacts := SelectorButton{ text: "Мои контакты", width: Fit, height: 30, padding: Inset{ left: 10, right: 10 } }
        nobody := SelectorButton{ text: "Никто", width: Fit, height: 30, padding: Inset{ left: 10, right: 10 } }
    }
    let AutoloadRow = View{
        width: Fill, height: 38, flow: Right, spacing: 4, align: Align{ y: 0.5 }
        name := SmallLabel{ width: Fill, draw_text +: { color: (C_TEXT) } }
        enabled := SelectorButton{ width: 64, height: 30 }
        limit := ChatAction{ width: 128, height: 30 }
    }

    // A chat type's default: chosen buttons are on.
    let NotifyRow = View{
        width: Fill, height: 38, flow: Right, spacing: 4, align: Align{ y: 0.5 }, padding: Inset{ left: 4 }
        name := Label{ width: Fill, draw_text +: { color: (C_TEXT), text_style +: { font_size: 11.5 } } }
        sound := SelectorButton{ text: "Уведомления", width: Fit, height: 30, padding: Inset{ left: 10, right: 10 } }
        preview := SelectorButton{ text: "Текст сообщения", width: Fit, height: 30, padding: Inset{ left: 10, right: 10 } }
    }

    startup() do #(App::script_component(vm)){
        ui: Root{
            main_window := Window{
                window +: { inner_size: vec2(1140, 760), title: "Napas Client" }
                pass +: { clear_color: (C_BG) }
                caption_bar +: {
                    draw_bg +: { color: #(skin::color(0x10131f, 0xe9ecf4, 0x000060, 0x000080, 0x1d3a63, 0x9ab9de)) }
                    caption_label +: { label +: { text: "Napas Client", draw_text +: { color: #(skin::color(0xe8eff8, 0x1b2230, 0xffffff, 0xffffff, 0xe6eef8, 0x000000)) } } }
                }
                body +: {
                    workspace := View{
                    width: Fill, height: Fill, flow: Overlay, event_order: EventOrder.Up
                    // The glass wallpaper, once, under every screen.
                    View{
                        width: Fill, height: Fill, show_bg: true
                        draw_bg +: {
                            dark: uniform(DARK)
                            plain: uniform(PLAIN)
                            bg: uniform(C_BG)
                            pixel: fn() {
                                if self.plain > 0.5 { return self.bg; }
                                return NapasMaterial.backdrop(self.rect_pos + self.pos * self.rect_size, 0.0, self.dark);
                            }
                        }
                    }
                    // Snow or rain on the wallpaper only: the glass islands with text cover it.
                    // Reads `draw_pass.time`, so while it is on the window repaints every frame;
                    // hidden (no weather) it costs nothing.
                    weather_layer := View{
                        width: Fill, height: Fill, visible: #(skin::weather_on())
                        show_bg: true
                        draw_bg +: {
                            weather: uniform(#(skin::weather()))
                            dark: uniform(DARK)
                            pixel: fn() {
                                let p = self.pos * self.rect_size;
                                let t = self.draw_pass.time;
                                if self.weather > 1.5 {
                                    let near = Weather.rain(p, t, 34.0, 900.0, 26.0);
                                    let far = Weather.rain(p + vec2(13.0, 0.0), t, 23.0, 620.0, 16.0) * 0.5;
                                    let a = max(near, far) * mix(0.22, 0.28, self.dark);
                                    return vec4(mix(#x4a6f98, #xc4dcff, self.dark).rgb * a, a);
                                }
                                let near = Weather.snow(p, t, 80.0, 40.0, 2.6);
                                let mid = Weather.snow(p + vec2(31.0, 17.0), t, 56.0, 26.0, 1.9) * 0.6;
                                let far = Weather.snow(p + vec2(11.0, 53.0), t, 38.0, 15.0, 1.3) * 0.35;
                                let a = max(near, max(mid, far)) * mix(0.55, 0.6, self.dark);
                                return vec4(mix(#xf4f8ff, #xffffff, self.dark).rgb * a, a);
                            }
                        }
                    }
                    app_body := View{
                    width: Fill, height: Fill, flow: Down
                    Surface{
                        width: Fill, height: 56, flow: Right
                        padding: Inset{ left: 20, right: 12, top: 4, bottom: 4 }
                        spacing: 4, align: Align{ y: 0.5 }
                        NapasMark{ width: 30, height: 30 }
                        StrongLabel{ text: "Napas", margin: Inset{ left: 8, right: 16 }, draw_text +: { text_style +: { font_size: 13 } } }
                        persona_pick := MessageMenuItem{
                            width: 190, height: 30, margin: Inset{ right: 16 }
                            icon_walk: Walk{ width: 14, height: 14 }
                            draw_icon +: { svg: crate_resource("self:resources/icons/chevron-down.svg") }
                        }
                        service_tabs := GlassCapsule{
                            width: Fit, height: Fit, flow: Right, spacing: 2, padding: 3
                            draw_bg +: { transmission: 0.78, edge_light: 0.6 }
                            home_service := ServiceButton{ text: "Главная" }
                            discord_service := ServiceButton{ text: "Discord" }
                            telegram_service := ServiceButton{ text: "Telegram", visible: false }
                            board_service := ServiceButton{ text: "Доска" }
                            music_service := ServiceButton{ text: "Музыка", visible: false }
                        }
                        Tip{ text: "Настройки", settings_open := RoundAction{ text: "Настройки", margin: Inset{ left: 8 }, draw_icon +: { svg: crate_resource("self:resources/icons/sliders-horizontal.svg") } } }
                    }
                    View{
                    width: Fill, height: Fill, flow: Overlay
                    chat_root := Surface{
                        width: Fill, height: Fill
                        flow: Right
                        padding: #(skin::pick4(10.0, 0.0, 0.0, 0.0))
                        spacing: #(skin::pick4(10.0, 1.0, 1.0, 1.0))

                        navigation := GlassIsland{
                            width: Fit, height: Fill, flow: Right
                            draw_bg +: { corner: #(skin::pick4(49.0, 49.0, 49.0, 1.0)), tint: (C_SURFACE), transmission: 0.62, surface_alpha: 0.96, edge_light: 0.9, frost: 60.0, sunk: 1.0 }

                            telegram_rail := SolidView{
                                visible: false, width: 82, height: Fill, flow: Down, show_bg: true, draw_bg +: { color: (C_PANEL_BG) }
                                padding: Inset{ top: 16, bottom: 16 }, spacing: 8
                                Tip{
                                    text: "Избранное", place: Right
                                    saved_messages := RailButton{
                                        visible: false, height: 36, text: "", spacing: 0
                                        icon_walk: Walk{ width: 16, height: 16 }, label_walk: Walk{ width: 0, height: 0 }
                                        draw_icon +: { color: (C_ICON), svg: crate_resource("self:resources/icons/star.svg") }
                                        align: Align{ x: 0.5, y: 0.5 }
                                    }
                                }
                                folder_list := PortalList{
                                    width: Fill, height: Fill, reuse_items: true, align_top_when_empty: true
                                    scroll_bar +: { bar_size: 0.0 }
                                    RailFolder := View{
                                        width: Fill, height: 62, flow: Overlay
                                        folder_pick := RailButton{
                                            height: 62, align: Align{ x: 0.5, y: 0.82 }
                                            draw_bg +: {
                                                corner: 21.0
                                                selected_top: #(skin::color(0x3a6596, 0xffffff, 0x505050, 0xd4d4d4, 0x2a4d7d, 0xdcebfc))
                                                selected_bottom: #(skin::color(0x2f5480, 0xf1f6ff, 0x505050, 0xd4d4d4, 0x244576, 0xc1dbfc))
                                            }
                                            draw_text +: { text_style +: { font_size: 9.5 } }
                                        }
                                        folder_glyph := View{
                                            width: Fill, height: 35, align: Align{ x: 0.5, y: 1.0 }
                                            folder_symbol := Icon{ icon_walk: Walk{ width: 22, height: 22 }, draw_icon +: { color: (C_ICON), svg: crate_resource("self:resources/icons/folder.svg") } }
                                        }
                                        View{
                                            width: Fill, height: 44, padding: Inset{ right: 4, top: 2 }
                                            align: Align{ x: 1.0, y: 0.0 }
                                            folder_badge := RoundedView{
                                                width: Fit, height: 19, padding: Inset{ left: 7, right: 7 }
                                                align: Align{ x: 0.5, y: 0.5 }
                                                draw_bg +: { color: (C_PRIMARY), border_radius: 99.0, border_size: 0.0 }
                                                folder_count := StrongLabel{ draw_text +: { color: #ffffff, text_style +: { font_size: 10.5 } } }
                                            }
                                        }
                                    }
                                }
                                View{
                                    width: Fill, height: Fit, flow: Down, align: Align{ x: 0.5 }, spacing: 4
                                    View{
                                        width: 40, height: 40, flow: Overlay
                                        Tip{ text: "Профиль", telegram_profile := RoundAction{ width: Fill, height: Fill, text: "Профиль", draw_icon +: { svg: crate_resource("self:resources/icons/circle-user-round.svg") } } }
                                        profile_avatar := Avatar{ width: Fill, height: Fill, visible: false }
                                    }
                                    account_badge := SmallLabel{ draw_text +: { text_style +: { font_size: 9.5 } } }
                                }
                            }

                            View{
                                width: 366, height: Fill, flow: Down
                                padding: Inset{ bottom: 8 }, spacing: 0

                                View{
                                    visible: false
                                    service_title := StrongLabel{ text: "Чаты" }
                                }
                                View{
                                    width: Fill, height: 56, padding: Inset{left: 8, right: 8}, align: Align{y: 0.5}, spacing: 4
                                    show_bg: true, draw_bg +: { color: (C_PANEL_BG) }
                                    search_box := GlassCapsule{
                                        width: Fill, height: 36, flow: Right, align: Align{ y: 0.5 }
                                        padding: Inset{ left: 12, right: 8 }, spacing: 4
                                        draw_bg +: { tint: (C_SURFACE_RAISED), transmission: 0.24, surface_alpha: 0.88, edge_light: 0.18 }
                                        Icon{ icon_walk: Walk{ width: 16, height: 16 }, draw_icon +: { color: (C_ICON), svg: crate_resource("self:resources/icons/search.svg") } }
                                        search := SearchInput{
                                            width: Fill, empty_text: "Поиск"
                                            draw_bg +: { pixel: fn() { return #00000000; } }
                                        }
                                        story_faces := View{
                                            visible: false, width: Fit, height: 32, flow: Overlay, align: Align{ x: 0.5, y: 0.5 }
                                            View{
                                                width: Fit, height: Fit, flow: Right, padding: Inset{ left: 9 }
                                                story_face_a := SmallStoryFace{}
                                                story_face_b := SmallStoryFace{}
                                                story_face_c := SmallStoryFace{}
                                            }
                                            Tip{ text: "Истории", width: Fill, height: Fill, story_unfold := ChatAction{ width: Fill, height: Fill, text: "" } }
                                        }
                                        Tip{ text: "Свернуть истории", story_fold := IconAction{ text: "Свернуть истории", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/arrow-up.svg") } } }
                                    }
                                    Tip{ text: "Новый…", new_chat := IconAction{ text: "Новый…", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/plus.svg") } } }
                                }
                                View{ width: Fill, height: 1, show_bg: true, draw_bg +: { color: (C_LINE) } }
                                story_bar := View{
                                    visible: false, width: Fill, height: 88, padding: Inset{ left: 4, right: 4 }
                                    story_list := PortalList{
                                        width: Fill, height: Fill, flow: Right, reuse_items: true, use_vertical_finger_scroll: true
                                        StoryItem := View{
                                            width: 84, height: 84, flow: Overlay
                                            story_open := MessageMenuItem{ height: Fill, text: "" }
                                            View{
                                                width: Fill, height: Fill, flow: Down, spacing: 5, align: Align{ x: 0.5 }, padding: Inset{ top: 7, left: 4, right: 4 }
                                                story_face := StoryFace{}
                                                story_name := SmallLabel{ flow: Right }
                                            }
                                        }
                                    }
                                }
                                discord_tabs := GlassIsland{
                                    width: Fill, height: Fit, flow: Down
                                    padding: 4, spacing: 4
                                    draw_bg +: { corner: 21.0, surface_alpha: 0.77 }
                                    View{
                                        width: Fill, height: Fit, flow: Right, spacing: 4
                                        guild_tab := SelectorButton{ text: "Серверы" }
                                        dm_tab := SelectorButton{ text: "ЛС" }
                                    }
                                    View{
                                        width: Fill, height: Fit, flow: Right, spacing: 4
                                        group_tab := SelectorButton{ text: "Группы" }
                                        friend_tab := SelectorButton{ text: "Друзья" }
                                    }
                                }
                                nav_list := PortalList{
                                    width: Fill, height: Fill
                                    reuse_items: true
                                    NavRow := View{
                                        width: Fill, height: 36, flow: Overlay
                                        nav_pick := NavItemButton{}
                                    }
                                    DialogRow := View{
                                        width: Fill, height: 62, flow: Overlay
                                        nav_pick := NavItemButton{
                                            height: 62, text: ""
                                            draw_bg +: { corner: 21.0, selected_top: (C_SELECTED_TOP), selected_bottom: (C_SELECTED_BOTTOM) }
                                            draw_text +: { get_color: fn() { return #00000000; } }
                                        }
                                        View{
                                            width: Fill, height: Fill, flow: Right, align: Align{ y: 0.5 }
                                            padding: Inset{ left: 8, right: 8 }, spacing: 8
                                            Avatar{}
                                            View{
                                                width: Fill, height: Fit, flow: Down, spacing: 2
                                                View{
                                                    width: Fill, height: Fit, flow: Right, spacing: 4, align: Align{ y: 0.5 }
                                                    nav_title := StrongLabel{ width: Fill, flow: Right, draw_text +: { text_style +: { font_size: 11.5 } } }
                                                }
                                                nav_preview := SmallLabel{ width: Fill, flow: Right, draw_text +: { color: (C_TEXT_2), text_style +: { font_size: 10.5 } } }
                                            }
                                            View{
                                                width: Fit, height: 44, flow: Down, align: Align{ x: 1.0 }, spacing: 4
                                                padding: Inset{ top: 4 }
                                                View{
                                                    width: Fit, height: 16, flow: Right, spacing: 2, align: Align{ y: 0.5 }
                                                    nav_pin := View{
                                                        width: Fit, height: Fit, visible: false
                                                        Icon{ icon_walk: Walk{ width: 12, height: 12 }, draw_icon +: { color: (C_ICON), svg: crate_resource("self:resources/icons/pin.svg") } }
                                                    }
                                                    nav_sent := Receipt{}
                                                    nav_read := ReadReceipt{}
                                                    nav_time := SmallLabel{ draw_text +: { text_style +: { font_size: 9.5 } } }
                                                }
                                                nav_badge := RoundedView{
                                                    width: Fit, height: 20, align: Align{ x: 0.5, y: 0.5 }, visible: false
                                                    padding: Inset{ left: 8, right: 8 }
                                                    draw_bg +: { color: (C_PRIMARY), border_radius: 99.0 }
                                                    nav_count := StrongLabel{ draw_text +: { color: (C_ON_PRIMARY), text_style +: { font_size: 10.5 } } }
                                                }
                                                nav_muted_badge := RoundedView{
                                                    width: Fit, height: 20, align: Align{ x: 0.5, y: 0.5 }, visible: false
                                                    padding: Inset{ left: 8, right: 8 }
                                                    draw_bg +: { color: (C_SURFACE_HIGH), border_radius: 99.0 }
                                                    nav_muted_count := StrongLabel{ draw_text +: { color: (C_TEXT_2), text_style +: { font_size: 10.5 } } }
                                                }
                                            }
                                        }
                                    }
                                }
                                discord_account := GlassIsland{
                                    width: Fill, height: 32, flow: Right
                                    padding: Inset{ left: 8, right: 4 }, spacing: 4, align: Align{ y: 0.5 }
                                    draw_bg +: { corner: 13.0 }
                                    discord_account_badge := SmallLabel{ width: Fill, text: "Local", draw_text +: { color: (C_TEXT_2) } }
                                    logout := ChatAction{ text: "Выйти", visible: false }
                                }
                            }
                        }

                        conversation := GlassIsland{
                            width: Fill, height: Fill, flow: Down, event_order: EventOrder.Up, new_batch: true
                            draw_bg +: { corner: #(skin::pick4(49.0, 49.0, 49.0, 1.0)), transmission: 0.66, surface_alpha: 0.96, tint: (C_CHAT), edge_light: 0.9, frost: 60.0, sunk: 1.0 }

                            chat_top := View{
                                width: Fill, height: Fit, flow: Down, spacing: 4
                                margin: 0
                                chat_header := View{
                                    width: Fill, height: 56, flow: Right
                                    align: Align{ y: 0.5 }, cursor: Default
                                    padding: Inset{ left: 12, right: 12 }, spacing: 12
                                    show_bg: true, draw_bg +: { color: (C_PANEL_BG) }
                                    nav_toggle := ChatAction{ text: "Меню", visible: false }
                                    // Searches this chat's messages; the chat list search looks for chats.
                                    chat_search := SearchInput{ width: Fill, visible: false, empty_text: "Поиск в чате" }
                                    // Avatar and title open the profile, like Telegram's header.
                                    chat_identity := View{
                                        width: Fill, height: Fit, flow: Overlay
                                        View{
                                            width: Fill, height: Fit, flow: Right, spacing: 12, align: Align{ y: 0.5 }
                                            channel_icon := Avatar{ width: 40, height: 40 }
                                            chat_title_block := View{
                                                width: Fill, height: Fit, flow: Down, spacing: 2
                                                channel_title := StrongLabel{ width: Fill, text: "general", draw_text +: { text_style: theme.font_bold { font_size: 13 } } }
                                                channel_context := SmallLabel{ width: Fill, text: "Discord / Napas Studio", draw_text +: { color: (C_TEXT_2), text_style +: { font_size: 9.5 } } }
                                            }
                                        }
                                        open_profile := ChatAction{ width: Fill, height: Fill, text: "" }
                                    }
                                    Tip{ text: "Поиск", focus_search := RoundAction{ text: "Поиск" } }
                                    Tip{ text: "Сбросить поиск", clear_search := RoundAction{ text: "Сбросить поиск", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/x.svg") } } }
                                    Tip{ text: "Ещё", dialog_options_toggle := RoundAction{ text: "Ещё", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/ellipsis.svg") } } }
                                }
                                View{ width: Fill, height: 1, show_bg: true, draw_bg +: { color: (C_LINE) } }
                                comment_post := ChatAction{
                                    visible: false, width: Fill, height: 38
                                    align: Align{ x: 0.0, y: 0.5 }
                                    padding: Inset{ left: 14, right: 14 }
                                    draw_text +: { color: (C_ACCENT_TEXT) }
                                    text: ""
                                }
                                pinned_bar := GlassIsland{
                                    visible: false, width: Fill, height: 40, flow: Right
                                    padding: Inset{ left: 12, right: 8 }, align: Align{ y: 0.5 }, spacing: 4
                                    View{ width: 3, height: 28, show_bg: true, draw_bg +: {color: (C_PRIMARY)} }
                                    draw_bg +: { corner: 21.0, tint: (C_SURFACE_RAISED), transmission: 0.33, surface_alpha: 0.84 }
                                    View{
                                        width: Fill, height: Fill, flow: Overlay, event_order: EventOrder.Up, clip_x: true
                                        View{
                                            width: Fill, height: Fill, flow: Down, align: Align{ y: 0.5 }, spacing: 2
                                            SmallLabel{ text: "Закреплённое сообщение", draw_text +: { color: (C_ACCENT_TEXT) } }
                                            pinned_preview := SmallLabel{ width: Fill, flow: Right, draw_text +: { color: (C_TEXT) } }
                                        }
                                        pinned_jump := ChatAction{ width: Fill, height: Fill, text: "" }
                                    }
                                    Tip{ text: "Следующее", pinned_next := IconAction{ text: "Следующее", draw_icon +: { svg: crate_resource("self:resources/icons/chevron-down.svg") } } }
                                    Tip{ text: "Открепить", pinned_unpin := IconAction{ text: "Открепить", draw_icon +: { svg: crate_resource("self:resources/icons/x.svg") } } }
                                }
                            }

                            View{
                              width: Fill, height: Fill, flow: Overlay, event_order: EventOrder.Up
                              chat := PortalList{
                                width: Fill, height: Fill
                                margin: Inset{ left: 0, right: 0, top: 0, bottom: 0 }
                                clip_x: true, clip_y: true
                                reuse_items: true
                                capture_overload: false
                                // A mouse drag picks messages (`message_menu_event`); a finger still scrolls.
                                drag_scrolling: #(cfg!(target_os = "android"))
                                auto_tail: true
                                align_top_when_empty: false
                                SearchRow := View{
                                    width: Fill, height: Fit, padding: Inset{ left: 16, right: 16, top: 8 }
                                    result := NavItemButton{ height: 38 }
                                }
                                FriendRow := View{
                                    width: Fill, height: Fit, padding: Inset{ left: 20, right: 20, top: 4, bottom: 4 }
                                    IncomingBubble{
                                        spacing: 4
                                        friend := StrongLabel{}
                                        presence := SmallLabel{}
                                    }
                                }
                                MessageRow := View{
                                    width: Fill, height: Fit, flow: Down
                                    date_line := View{
                                        width: Fill, height: Fit, align: Align{ x: 0.5 }, visible: false
                                        padding: Inset{ top: 8, bottom: 4 }
                                        GlassCapsule{
                                            width: Fit, height: 24, align: Align{ y: 0.5 }
                                            padding: Inset{ left: 12, right: 12 }
                                            draw_bg +: { tint: (C_SURFACE_HIGH), transmission: 0.27, surface_alpha: 0.69, edge_light: 0.37 }
                                            date_text := SmallLabel{ draw_text +: { color: (C_TEXT) } }
                                        }
                                    }
                                    message_lane := SolidView{
                                        width: Fill, height: Fit, flow: Right, spacing: 8
                                        // The selection tint (rows.rs); transparent otherwise.
                                        show_bg: true, draw_bg +: { color: #0000 }
                                        padding: Inset{ left: 20, top: 4, bottom: 4, right: 20 }
                                        avatar_slot := View{
                                            width: 32, height: Fit
                                            sender_avatar := Avatar{ width: 32, height: 32 }
                                        }
                                        message_column := View{
                                            width: Fill, height: Fit, flow: Down, spacing: 4
                                            author_header := View{
                                                width: Fit, height: Fit, visible: false
                                                author := StrongLabel{ draw_text +: { text_style +: { font_size: 11.5 } } }
                                            }
                                            bubble := IncomingBubble{
                                                spacing: 4
                                                post_header := View{
                                                    width: Fill, height: Fit, visible: false
                                                    post_author := SmallLabel{ width: Fill, draw_text +: { color: (C_ACCENT_TEXT) } }
                                                }
                                                forwarded := SmallLabel{ visible: false, width: Fill, draw_text +: { color: (C_ACCENT_TEXT), text_style: theme.font_bold { font_size: 10 } } }
                                                quote := MessageQuote{}
                                                media := MessageMedia{}
                                                message_body := View{
                                                    width: Fill, height: Fit
                                                    message := MessageText{}
                                                }
                                                reactions := ReactionStrip{}
                                                metadata := View{
                                                    width: Fit, height: Fit, align: Align{ x: 1.0, y: 0.5 }
                                                    meta_pill := MetaPill{
                                                        details := SmallLabel{ draw_text +: { text_style +: { font_size: 9.5 } } }
                                                    }
                                                }
                                                post_comments := ChatAction{
                                                    visible: false, width: Fill, height: 28, text: ""
                                                    padding: Inset{ top: 4 }, spacing: 6, align: Align{ x: 0.0, y: 0.5 }
                                                    icon_walk: Walk{ width: 14, height: 14 }
                                                    draw_bg +: {
                                                        // A hairline between the post and its comments.
                                                        pixel: fn() { return #8fb4dc * 0.2 * step(self.pos.y * self.rect_size.y, 1.0); }
                                                    }
                                                    draw_text +: { color: (C_ACCENT_TEXT) }
                                                    draw_icon +: { color: (C_ACCENT_TEXT), svg: crate_resource("self:resources/icons/message-circle.svg") }
                                                }
                                            }
                                            bot_buttons := View{
                                                visible: false, width: Fill, height: Fit, flow: Down, spacing: 4
                                                    bot_row0 := View{
                                                        visible: false, width: Fill, height: Fit, flow: Right, spacing: 4
                                                        bot_btn00 := BotButton{ visible: false }
                                                        bot_btn01 := BotButton{ visible: false }
                                                        bot_btn02 := BotButton{ visible: false }
                                                        bot_btn03 := BotButton{ visible: false }
                                                    }
                                                    bot_row1 := View{
                                                        visible: false, width: Fill, height: Fit, flow: Right, spacing: 4
                                                        bot_btn10 := BotButton{ visible: false }
                                                        bot_btn11 := BotButton{ visible: false }
                                                        bot_btn12 := BotButton{ visible: false }
                                                        bot_btn13 := BotButton{ visible: false }
                                                    }
                                                    bot_row2 := View{
                                                        visible: false, width: Fill, height: Fit, flow: Right, spacing: 4
                                                        bot_btn20 := BotButton{ visible: false }
                                                        bot_btn21 := BotButton{ visible: false }
                                                        bot_btn22 := BotButton{ visible: false }
                                                        bot_btn23 := BotButton{ visible: false }
                                                    }
                                                    bot_row3 := View{
                                                        visible: false, width: Fill, height: Fit, flow: Right, spacing: 4
                                                        bot_btn30 := BotButton{ visible: false }
                                                        bot_btn31 := BotButton{ visible: false }
                                                        bot_btn32 := BotButton{ visible: false }
                                                        bot_btn33 := BotButton{ visible: false }
                                                    }
                                                    bot_row4 := View{
                                                        visible: false, width: Fill, height: Fit, flow: Right, spacing: 4
                                                        bot_btn40 := BotButton{ visible: false }
                                                        bot_btn41 := BotButton{ visible: false }
                                                        bot_btn42 := BotButton{ visible: false }
                                                        bot_btn43 := BotButton{ visible: false }
                                                    }
                                                    bot_row5 := View{
                                                        visible: false, width: Fill, height: Fit, flow: Right, spacing: 4
                                                        bot_btn50 := BotButton{ visible: false }
                                                        bot_btn51 := BotButton{ visible: false }
                                                        bot_btn52 := BotButton{ visible: false }
                                                        bot_btn53 := BotButton{ visible: false }
                                                    }
                                            }
                                        }
                                        Tip{ text: "Переслать", share_post := RoundAction{ visible: false, text: "Переслать", draw_icon +: { svg: crate_resource("self:resources/icons/forward.svg") } } }
                                    }
                                }
                                AlbumContinuation := View{width: Fill, height: 0.01}
                                LocalRow := View{
                                    width: Fill, height: Fit, flow: Down
                                    date_line := View{
                                        width: Fill, height: Fit, align: Align{ x: 0.5 }, visible: false
                                        padding: Inset{ top: 8, bottom: 4 }
                                        GlassCapsule{
                                            width: Fit, height: 24, align: Align{ y: 0.5 }
                                            padding: Inset{ left: 12, right: 12 }
                                            draw_bg +: { tint: (C_SURFACE_HIGH), transmission: 0.27, surface_alpha: 0.69, edge_light: 0.37 }
                                            date_text := SmallLabel{ draw_text +: { color: (C_TEXT) } }
                                        }
                                    }
                                    message_lane := SolidView{
                                        width: Fill, height: Fit, flow: Right, align: Align{ x: 1.0 }
                                        show_bg: true, draw_bg +: { color: #0000 }
                                        padding: Inset{ left: 20, top: 4, bottom: 4, right: 20 }
                                        own_slot := View{
                                            visible: false, width: 32, height: Fit
                                            own_avatar := Avatar{ width: 32, height: 32 }
                                        }
                                        message_column := View{
                                            width: Fill, height: Fit, flow: Down, spacing: 4, align: Align{ x: 1.0 }
                                            bubble := LocalBubble{
                                                spacing: 4
                                                forwarded := SmallLabel{ visible: false, width: Fill, draw_text +: { color: (C_ACCENT_TEXT), text_style: theme.font_bold { font_size: 10 } } }
                                                quote := MessageQuote{}
                                                media := MessageMedia{}
                                                message_body := View{
                                                    width: Fill, height: Fit
                                                    message := MessageText{}
                                                }
                                                reactions := ReactionStrip{}
                                                metadata := View{
                                                    width: Fit, height: Fit, align: Align{ x: 1.0, y: 0.5 }
                                                    meta_pill := MetaPill{
                                                    details := SmallLabel{ draw_text +: { text_style +: { font_size: 9.5 } } }
                                                    sent_check := Receipt{}
                                                    read_check := ReadReceipt{}
                                                    }
                                                }
                                            }
                                            bot_buttons := View{
                                                visible: false, width: Fill, height: Fit, flow: Down, spacing: 4
                                                    bot_row0 := View{
                                                        visible: false, width: Fill, height: Fit, flow: Right, spacing: 4
                                                        bot_btn00 := BotButton{ visible: false }
                                                        bot_btn01 := BotButton{ visible: false }
                                                        bot_btn02 := BotButton{ visible: false }
                                                        bot_btn03 := BotButton{ visible: false }
                                                    }
                                                    bot_row1 := View{
                                                        visible: false, width: Fill, height: Fit, flow: Right, spacing: 4
                                                        bot_btn10 := BotButton{ visible: false }
                                                        bot_btn11 := BotButton{ visible: false }
                                                        bot_btn12 := BotButton{ visible: false }
                                                        bot_btn13 := BotButton{ visible: false }
                                                    }
                                                    bot_row2 := View{
                                                        visible: false, width: Fill, height: Fit, flow: Right, spacing: 4
                                                        bot_btn20 := BotButton{ visible: false }
                                                        bot_btn21 := BotButton{ visible: false }
                                                        bot_btn22 := BotButton{ visible: false }
                                                        bot_btn23 := BotButton{ visible: false }
                                                    }
                                                    bot_row3 := View{
                                                        visible: false, width: Fill, height: Fit, flow: Right, spacing: 4
                                                        bot_btn30 := BotButton{ visible: false }
                                                        bot_btn31 := BotButton{ visible: false }
                                                        bot_btn32 := BotButton{ visible: false }
                                                        bot_btn33 := BotButton{ visible: false }
                                                    }
                                                    bot_row4 := View{
                                                        visible: false, width: Fill, height: Fit, flow: Right, spacing: 4
                                                        bot_btn40 := BotButton{ visible: false }
                                                        bot_btn41 := BotButton{ visible: false }
                                                        bot_btn42 := BotButton{ visible: false }
                                                        bot_btn43 := BotButton{ visible: false }
                                                    }
                                                    bot_row5 := View{
                                                        visible: false, width: Fill, height: Fit, flow: Right, spacing: 4
                                                        bot_btn50 := BotButton{ visible: false }
                                                        bot_btn51 := BotButton{ visible: false }
                                                        bot_btn52 := BotButton{ visible: false }
                                                        bot_btn53 := BotButton{ visible: false }
                                                    }
                                            }
                                        }
                                    }
                                }
                              }
                              down_overlay := View{
                                visible: false, width: Fill, height: Fill, flow: Down
                                align: Align{ x: 1.0, y: 1.0 }, padding: Inset{ right: 16, bottom: 12 }
                                View{
                                    width: Fit, height: Fit, flow: Down, align: Align{ x: 0.5 }, spacing: 4
                                    down_badge := RoundedView{
                                        width: Fit, height: 20, padding: Inset{ left: 8, right: 8 }
                                        align: Align{ y: 0.5 }
                                        draw_bg +: { color: (C_PRIMARY), border_radius: 99.0 }
                                        down_count := StrongLabel{ draw_text +: { color: (C_ON_PRIMARY), text_style +: { font_size: 10.5 } } }
                                    }
                                    scroll_down := SendButton{
                                        width: 36, text: "К новым сообщениям", label_walk: Walk{ width: 0, height: 0 }, spacing: 0
                                        draw_text +: { get_color: fn() { return #00000000; } }
                                        draw_icon +: { svg: crate_resource("self:resources/icons/arrow-down.svg") }
                                    }
                                }
                              }
                            }

                            View{
                                width: Fill, height: Fit, flow: Down
                                chat_footer := View{
                                    width: Fill, height: Fit, flow: Down, cursor: Default
                                    View{
                                        width: Fill, height: Fit, flow: Down, spacing: 4
                                        padding: Inset{ left: 20, right: 20, top: 4 }
                                        status := SmallLabel{ width: Fill, visible: false }
                                        selection_bar := GlassIsland{
                                            visible: false, width: Fill, height: Fit, flow: Right, align: Align{ y: 0.5 }
                                            padding: Inset{ left: 12, right: 8, top: 6, bottom: 6 }, spacing: 4
                                            selection_count := StrongLabel{ width: Fill, text: "Выбрано: 0" }
                                            selection_copy := ChatAction{ text: "Копировать" }
                                            selection_forward := ChatAction{ text: "Переслать" }
                                            selection_delete := ChatAction{ text: "Удалить" }
                                            selection_cancel := ChatAction{ text: "Отмена" }
                                        }
                                        edit_history := GlassIsland{
                                            visible: false, width: Fill, height: 160, flow: Down
                                            padding: 12, spacing: 4
                                            View{
                                                width: Fill, height: Fit, flow: Right, align: Align{ y: 0.5 }
                                                message_detail_title := StrongLabel{ width: Fill, text: "История правок" }
                                                close_edit_history := ChatAction{ text: "Закрыть" }
                                            }
                                            edit_history_scroll := ScrollYView{
                                                width: Fill, height: Fill, flow: Down
                                                edit_history_body := SmallLabel{
                                                    width: Fill, height: Fit
                                                    flow: Right{wrap: true}
                                                }
                                            }
                                        }
                                        inline_panel := GlassIsland{
                                            visible: false, width: Fill, height: Fit, flow: Down
                                            padding: 8, spacing: 2
                                            inline_title := SmallLabel{ width: Fill, padding: Inset{ left: 6, bottom: 2 }, draw_text +: { color: (C_ACCENT_TEXT) } }
                                            inline_grid := View{
                                                visible: false, width: Fill, height: Fit, flow: Right{ wrap: true }, spacing: 4
                                                View{ width: 104, height: 104, flow: Overlay, inline_tile_0 := View{ visible: false, width: Fill, height: Fill, flow: Overlay
                                                    inline_img_0 := Image{ width: Fill, height: Fill, fit: Biggest, draw_bg +: { border_radius: 6.0 } }
                                                    inline_pick_0 := ChatAction{ width: Fill, height: Fill, text: "" }
                                                } }
                                                View{ width: 104, height: 104, flow: Overlay, inline_tile_1 := View{ visible: false, width: Fill, height: Fill, flow: Overlay
                                                    inline_img_1 := Image{ width: Fill, height: Fill, fit: Biggest, draw_bg +: { border_radius: 6.0 } }
                                                    inline_pick_1 := ChatAction{ width: Fill, height: Fill, text: "" }
                                                } }
                                                View{ width: 104, height: 104, flow: Overlay, inline_tile_2 := View{ visible: false, width: Fill, height: Fill, flow: Overlay
                                                    inline_img_2 := Image{ width: Fill, height: Fill, fit: Biggest, draw_bg +: { border_radius: 6.0 } }
                                                    inline_pick_2 := ChatAction{ width: Fill, height: Fill, text: "" }
                                                } }
                                                View{ width: 104, height: 104, flow: Overlay, inline_tile_3 := View{ visible: false, width: Fill, height: Fill, flow: Overlay
                                                    inline_img_3 := Image{ width: Fill, height: Fill, fit: Biggest, draw_bg +: { border_radius: 6.0 } }
                                                    inline_pick_3 := ChatAction{ width: Fill, height: Fill, text: "" }
                                                } }
                                                View{ width: 104, height: 104, flow: Overlay, inline_tile_4 := View{ visible: false, width: Fill, height: Fill, flow: Overlay
                                                    inline_img_4 := Image{ width: Fill, height: Fill, fit: Biggest, draw_bg +: { border_radius: 6.0 } }
                                                    inline_pick_4 := ChatAction{ width: Fill, height: Fill, text: "" }
                                                } }
                                                View{ width: 104, height: 104, flow: Overlay, inline_tile_5 := View{ visible: false, width: Fill, height: Fill, flow: Overlay
                                                    inline_img_5 := Image{ width: Fill, height: Fill, fit: Biggest, draw_bg +: { border_radius: 6.0 } }
                                                    inline_pick_5 := ChatAction{ width: Fill, height: Fill, text: "" }
                                                } }
                                                View{ width: 104, height: 104, flow: Overlay, inline_tile_6 := View{ visible: false, width: Fill, height: Fill, flow: Overlay
                                                    inline_img_6 := Image{ width: Fill, height: Fill, fit: Biggest, draw_bg +: { border_radius: 6.0 } }
                                                    inline_pick_6 := ChatAction{ width: Fill, height: Fill, text: "" }
                                                } }
                                                View{ width: 104, height: 104, flow: Overlay, inline_tile_7 := View{ visible: false, width: Fill, height: Fill, flow: Overlay
                                                    inline_img_7 := Image{ width: Fill, height: Fill, fit: Biggest, draw_bg +: { border_radius: 6.0 } }
                                                    inline_pick_7 := ChatAction{ width: Fill, height: Fill, text: "" }
                                                } }
                                            }
                                            inline_0 := MessageMenuItem{ visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/bot.svg") } }
                                            inline_1 := MessageMenuItem{ visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/bot.svg") } }
                                            inline_2 := MessageMenuItem{ visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/bot.svg") } }
                                            inline_3 := MessageMenuItem{ visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/bot.svg") } }
                                            inline_4 := MessageMenuItem{ visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/bot.svg") } }
                                            inline_5 := MessageMenuItem{ visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/bot.svg") } }
                                            inline_6 := MessageMenuItem{ visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/bot.svg") } }
                                            inline_7 := MessageMenuItem{ visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/bot.svg") } }
                                        }
                                        typing_indicator := View{
                                            width: Fill, height: Fit, visible: false
                                            typing := SmallLabel{ draw_text +: { color: (C_ACCENT_TEXT) } }
                                        }
                                        quote_picker := GlassIsland{
                                            visible: false, width: Fill, height: Fit, flow: Down, spacing: 8, padding: 12
                                            SmallLabel{ text: "Выделите фрагмент исходного сообщения" }
                                            quote_source := PillInput{ width: Fill, height: 112, is_multiline: true, submit_on_enter: false }
                                            View{ width: Fill, height: Fit, flow: Right, spacing: 8
                                                quote_apply := ChatAction{ text: "Ответить с цитатой" }
                                                quote_cancel := ChatAction{ text: "Отмена" }
                                            }
                                        }
                                        compose_context := View{
                                            width: Fill, height: Fit, flow: Right, spacing: 8, visible: false, align: Align{ y: 0.5 }
                                            compose_title := SmallLabel{ width: Fill, draw_text +: { color: (C_ACCENT_TEXT) } }
                                            cancel_compose := ChatAction{ text: "Отмена" }
                                        }
                                        attachment_draft := GlassIsland{
                                            visible: false, width: Fill, height: Fit, flow: Right, spacing: 4
                                            padding: Inset{ left: 12, right: 4, top: 4, bottom: 4 }, align: Align{ y: 0.5 }
                                            draw_bg +: { corner: 21.0, tint: (C_SURFACE_RAISED), transmission: 0.36, surface_alpha: 0.82 }
                                            attachment_name := SmallLabel{ width: Fill, flow: Right, draw_text +: { color: (C_TEXT) } }
                                            attachment_mode := ChatAction{ text: "Как файл" }
                                            Tip{ text: "Убрать", attachment_remove := IconAction{ text: "Убрать", draw_icon +: { svg: crate_resource("self:resources/icons/x.svg") } } }
                                        }
                                        upload_strip := GlassIsland{
                                            visible: false, width: Fill, height: Fit, flow: Down, spacing: 4
                                            padding: Inset{ left: 12, right: 4, top: 4, bottom: 6 }
                                            draw_bg +: { corner: 21.0, tint: (C_SURFACE_RAISED), transmission: 0.36, surface_alpha: 0.82 }
                                            View{
                                                width: Fill, height: Fit, flow: Right, spacing: 4, align: Align{ y: 0.5 }
                                                upload_label := SmallLabel{ width: Fill, draw_text +: { color: (C_TEXT) } }
                                                Tip{ text: "Отменить", upload_cancel := IconAction{ text: "Отменить", draw_icon +: { svg: crate_resource("self:resources/icons/x.svg") } } }
                                            }
                                            upload_bar := IslandProgress{ margin: Inset{ right: 8 } }
                                        }
                                    }

                                    link_join_bar := View{
                                        visible: false, width: Fill, height: Fit, flow: Right, spacing: 8
                                        align: Align{ y: 0.5 }, padding: Inset{ left: 16, right: 12, top: 8, bottom: 8 }
                                        link_join_label := SmallLabel{ width: Fill }
                                        link_join_cancel := ChatAction{ text: "Отмена", height: 32 }
                                        link_join := ChatAction{ text: "Вступить", height: 32 }
                                    }
                                    read_only_bar := View{
                                        visible: false, width: Fill, height: 44, align: Align{ x: 0.5, y: 0.5 }
                                        SmallLabel{ text: "Канал только для чтения" }
                                    }
                                    round_preview := View{
                                        visible: false, width: Fill, height: Fit, align: Align{ x: 0.5 }
                                        padding: Inset{ top: 8 }
                                        View{
                                            width: 200, height: 200
                                            round_preview_image := Image{
                                                width: Fill, height: Fill, fit: Stretch
                                                draw_bg +: { border_radius: 100.0 }
                                            }
                                        }
                                    }
                                    suggestions := View{
                                        visible: false, width: Fill, height: 64, flow: Right, spacing: 4
                                        suggestion_a := StickerTile{height: 64}
                                        suggestion_b := StickerTile{height: 64}
                                        suggestion_c := StickerTile{height: 64}
                                        suggestion_d := StickerTile{height: 64}
                                        suggestion_e := StickerTile{height: 64}
                                        suggestion_f := StickerTile{height: 64}
                                    }
                                    composer := View{
                                        width: Fill, height: Fit
                                        padding: Inset{ left: 12, top: 8, bottom: 12, right: 12 }
                                        GlassCapsule{
                                            width: Fill, height: Fit, flow: Right
                                            padding: Inset{ left: 8, right: 8, top: 4, bottom: 4 }
                                            spacing: 8, align: Align{ y: 0.5 }
                                            draw_bg +: { tint: (C_SURFACE_RAISED), transmission: 0.15, surface_alpha: 0.96, edge_light: 0.24 }
                                            Tip{ text: "Прикрепить файл", attach_open := RoundAction{ visible: false, text: "", draw_icon +: { svg: crate_resource("self:resources/icons/plus.svg") } } }
                                            draft := TextInput{
                                                width: Fill, height: Fit{ min: FitBound.Abs(40), max: FitBound.Abs(160) }, margin: 0
                                                is_multiline: true, submit_on_enter: true
                                                keep_focus_on_submit: true
                                                padding: Inset{ left: 8, right: 8, top: 12, bottom: 12 }
                                                empty_text: "Сообщение…"
                                                draw_bg +: { pixel: fn() { return #00000000; } }
                                                draw_text +: {
                                                    color: (C_TEXT), color_focus: (C_TEXT_BRIGHT)
                                                    color_empty: (C_TEXT_2), color_empty_hover: (C_TEXT_2), color_empty_focus: (C_TEXT_2)
                                                    text_style +: { font_size: 11.5 }
                                                }
                                            }
                                            record_status := SmallLabel{
                                                visible: false, width: Fill, height: Fit, margin: Inset{ left: 8 }
                                                draw_text +: { color: (C_DANGER) }
                                            }
                                            Tip{ text: "Удалить запись", record_cancel := RoundAction{ visible: false, text: "", draw_icon +: { svg: crate_resource("self:resources/icons/x.svg") } } }
                                            Tip{ text: "Эмодзи и стикеры", choose_sticker := RoundAction{ visible: false, text: "", draw_icon +: { svg: crate_resource("self:resources/icons/sticker.svg") } } }
                                            Tip{ text: "Записать голосовое или кружок", record_voice := RoundAction{ visible: false, text: "", draw_icon +: { svg: crate_resource("self:resources/icons/mic.svg") } } }
                                            send_split := View{
                                                width: Fit, height: Fit, flow: Right, spacing: 1
                                                send := SendButton{}
                                                send_more := SendButton{
                                                    visible: false, width: 30, icon_walk: Walk{ width: 14, height: 14 }
                                                    draw_icon +: { svg: crate_resource("self:resources/icons/chevron-down.svg") }
                                                    draw_bg +: { left: 1.0 }
                                                }
                                            }
                                        }
                                    }
                                    bot_keys := ScrollYView{
                                        visible: false, width: Fill, height: 42, flow: Down
                                        padding: Inset{ left: 12, right: 12 }, margin: Inset{ bottom: 8 }
                                        key_row0 := BotKeyRow{}
                                        key_row1 := BotKeyRow{}
                                        key_row2 := BotKeyRow{}
                                        key_row3 := BotKeyRow{}
                                        key_row4 := BotKeyRow{}
                                        key_row5 := BotKeyRow{}
                                        key_row6 := BotKeyRow{}
                                        key_row7 := BotKeyRow{}
                                        key_row8 := BotKeyRow{}
                                        key_row9 := BotKeyRow{}
                                    }
                                }
                            }
                        }
                        stickers := SolidView{
                            width: 298, height: Fill, flow: Down, spacing: 8, padding: 12, visible: false
                            show_bg: true, draw_bg +: {color: (C_PANEL)}
                            View{
                                width: Fill, height: Fit, flow: Right, spacing: 2
                                tab_emoji := SelectorButton{text: "Эмодзи", width: Fill, height: 36}
                                tab_packs := SelectorButton{text: "Стикеры", width: Fill, height: 36}
                                tab_gifs := SelectorButton{text: "GIF", width: Fill, height: 36}
                                Tip{ text: "Закрыть", stickers_close := IconAction{ text: "Закрыть", draw_icon +: { svg: crate_resource("self:resources/icons/x.svg") } } }
                            }
                            emoji_panel := View{
                                visible: false, width: Fill, height: Fill, flow: Down, spacing: 6
                                emoji_search := PillInput{ width: Fill, height: 32, empty_text: "Поиск эмодзи: огонь, сердце, smile" }
                                emoji_grid := PortalList{
                                    width: Fill, height: Fill
                                    EmojiRow := View{
                                        width: Fill, height: 42, flow: Right
                                        emoji_0 := ChatAction{width: Fill, height: 42, padding: 0, draw_text +: {text_style +: {font_size: 17}}}
                                        emoji_1 := ChatAction{width: Fill, height: 42, padding: 0, draw_text +: {text_style +: {font_size: 17}}}
                                        emoji_2 := ChatAction{width: Fill, height: 42, padding: 0, draw_text +: {text_style +: {font_size: 17}}}
                                        emoji_3 := ChatAction{width: Fill, height: 42, padding: 0, draw_text +: {text_style +: {font_size: 17}}}
                                        emoji_4 := ChatAction{width: Fill, height: 42, padding: 0, draw_text +: {text_style +: {font_size: 17}}}
                                        emoji_5 := ChatAction{width: Fill, height: 42, padding: 0, draw_text +: {text_style +: {font_size: 17}}}
                                        emoji_6 := ChatAction{width: Fill, height: 42, padding: 0, draw_text +: {text_style +: {font_size: 17}}}
                                    }
                                }
                            }
                            picker_media := View{
                                width: Fill, height: Fill, flow: Down, spacing: 8
                                View{
                                    width: Fill, height: Fit, flow: Right, align: Align{y: 0.5}
                                    Tip{ text: "Назад", pack_prev := IconAction{ text: "Назад", draw_icon +: { svg: crate_resource("self:resources/icons/chevron-left.svg") } } }
                                    pack_title := SmallLabel{width: Fill, flow: Right{wrap: true}}
                                    Tip{ text: "Вперёд", pack_next := IconAction{ text: "Вперёд", draw_icon +: { svg: crate_resource("self:resources/icons/chevron-right.svg") } } }
                                }
                                sticker_tiles := PortalList{
                                    width: Fill, height: Fill, reuse_items: true, align_top_when_empty: true
                                    PackHeading := View{
                                        width: Fill, height: 36, align: Align{y: 0.5}
                                        title := SmallLabel{width: Fill, flow: Right}
                                    }
                                    StickerRow := View{
                                        width: Fill, height: 84, flow: Right, spacing: 4
                                        sticker_a := StickerTile{}
                                        sticker_b := StickerTile{}
                                        sticker_c := StickerTile{}
                                    }
                                }
                                sticker_info := SmallLabel{width: Fill, flow: Right{wrap: true}}
                            }
                        }
                    }

                    telegram_screen := Surface{
                        visible: false
                        width: Fill, height: Fill, align: Align{ x: 0.5, y: 0.5 }
                        GlassIsland{
                            width: 354, height: Fit, flow: Down, padding: 20, spacing: 8
                            StrongLabel{ text: "Вход в Telegram", draw_text +: { text_style: theme.font_bold { font_size: 17 } } }
                            telegram_api := View{
                                width: Fill, height: Fit, flow: Down, spacing: 8, visible: false
                                telegram_api_id := PillInput{ width: Fill, height: 36, empty_text: "API ID" }
                                telegram_api_hash := PillInput{ width: Fill, height: 36, empty_text: "API hash", is_password: true }
                            }
                            telegram_phone_row := View{
                                width: Fill, height: Fit, visible: false
                                telegram_phone := PillInput{ width: Fill, height: 36, empty_text: "+380…" }
                            }
                            telegram_code_row := View{
                                width: Fill, height: Fit, visible: false
                                telegram_code := PillInput{ width: Fill, height: 36, empty_text: "Код подтверждения", is_password: true }
                            }
                            telegram_password_row := View{
                                width: Fill, height: Fit, visible: false
                                telegram_password := PillInput{ width: Fill, height: 36, empty_text: "Облачный пароль", is_password: true }
                            }
                            telegram_qr_row := View{
                                width: Fill, height: Fit, visible: false, align: Align{ x: 0.5 }
                                telegram_qr_box := View{
                                    width: 228, height: 228
                                    telegram_qr := Image{ width: Fill, height: Fill, fit: Stretch }
                                }
                            }
                            telegram_status := SmallLabel{ width: Fill }
                            View{
                                width: Fill, height: Fit, flow: Right, spacing: 8, align: Align{ y: 0.5 }
                                telegram_submit := SegmentButton{ text: "Продолжить", height: 34 }
                                telegram_back := ChatAction{ text: "Назад в чаты" }
                            }
                            telegram_qr_toggle := ChatAction{ text: "Войти по QR-коду", visible: false }
                        }
                    }

                    login_screen := Surface{
                        visible: false
                        width: Fill, height: Fill
                        align: Align{ x: 0.5, y: 0.5 }
                        GlassIsland{
                            width: 400, height: Fit, flow: Down
                            padding: 24, spacing: 8
                            View{
                                width: Fill, height: Fit, flow: Right, spacing: 12, align: Align{ y: 0.5 }
                                NapasMark{}
                                View{
                                    width: Fill, height: Fit, flow: Down, spacing: 4
                                    StrongLabel{ text: "Вход в Discord", draw_text +: { text_style: theme.font_bold { font_size: 17 } } }
                                    SmallLabel{ text: "Подключение из .env" }
                                }
                            }
                            login_ack := CheckBox{ text: "Это мой аккаунт, вхожу сам" }
                            credentials_form := View{
                                width: Fill, height: Fit, flow: Down, spacing: 8
                                login_name := PillInput{ width: Fill, height: 36, empty_text: "Email или телефон" }
                                login_password := PillInput{ width: Fill, height: 36, empty_text: "Пароль", is_password: true }
                                login_submit := SegmentButton{ text: "Войти", height: 34 }
                            }
                            mfa_form := View{
                                visible: false
                                width: Fill, height: Fit, flow: Down, spacing: 8
                                SmallLabel{ width: Fill, text: "Код двухфакторной аутентификации" }
                                View{
                                    width: Fill, height: Fit, flow: Right, spacing: 4
                                    mfa_totp := SegmentButton{ text: "Приложение" }
                                    mfa_sms := SegmentButton{ text: "SMS" }
                                    mfa_backup := SegmentButton{ text: "Резервный" }
                                }
                                mfa_code := PillInput{ width: Fill, height: 36, empty_text: "Код" }
                                View{
                                    width: Fill, height: Fit, flow: Right, spacing: 4
                                    mfa_submit := SegmentButton{ text: "Подтвердить" }
                                    mfa_send_sms := SegmentButton{ text: "Отправить SMS" }
                                }
                            }
                            login_cancel := ChatAction{ text: "Назад", visible: false }
                            Line{}
                            token_input := PillInput{ width: Fill, height: 36, empty_text: "Или вставьте токен сессии", is_password: true }
                            token_submit := SegmentButton{ text: "Войти по токену", height: 30 }
                            login_status := SmallLabel{ width: Fill }
                            login_preview := ChatAction{ text: "Локальный просмотр без входа" }
                        }
                    }
                    music_screen := Surface{
                        visible: false, width: Fill, height: Fill
                        ScrollYView{
                            width: Fill, height: Fill, flow: Down, align: Align{ x: 0.5 }
                            music_panel := View{
                            width: Fill, height: Fit, flow: Down
                            padding: Inset{ top: 36, bottom: 32, left: 24, right: 24 }, spacing: 12
                            StrongLabel{ text: "Музыка", margin: Inset{ bottom: 4 }, draw_text +: { text_style: theme.font_bold { font_size: 26 } } }
                            SmallLabel{ text: "ИСТОЧНИКИ", draw_text +: { color: (C_TEXT_2), text_style: theme.font_bold { font_size: 9.5 } } }
                            ModuleCard{
                                // Simple Icons mark (CC0) on Spotify's green.
                                View{
                                    width: 44, height: 44, flow: Overlay, align: Align{ x: 0.5, y: 0.5 }, show_bg: true
                                    draw_bg +: { pixel: fn() {
                                        let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                                        sdf.circle(22.0, 22.0, 22.0);
                                        sdf.fill(#x1ed760);
                                        return sdf.result;
                                    } }
                                    Icon{ icon_walk: Walk{ width: 26, height: 26 }, draw_icon +: { color: #000000, svg: crate_resource("self:resources/icons/spotify.svg") } }
                                }
                                View{
                                    width: Fill, height: Fit, flow: Down, spacing: 4
                                    StrongLabel{ text: "Spotify" }
                                    spotify_status := SmallLabel{ width: Fill, text: "Выключено" }
                                }
                                spotify_enabled := ToggleFlat{ text: "Выкл", draw_bg +: { color_active: (C_PRIMARY) } }
                            }
                            SmallLabel{ text: "СЕЙЧАС ИГРАЕТ", margin: Inset{ top: 20 }, draw_text +: { color: (C_TEXT_2), text_style: theme.font_bold { font_size: 9.5 } } }
                            ModuleCard{
                                spacing: 16, align: Align{ y: 0.5 }
                                music_cover := Avatar{ visible: false, width: 96, height: 96 }
                                View{
                                    width: Fill, height: Fit, flow: Down, spacing: 6
                                    music_track := StrongLabel{ width: Fill, text: "Ничего не играет", draw_text +: { text_style: theme.font_bold { font_size: 17 } } }
                                    music_artist := SmallLabel{ width: Fill }
                                    music_controls := MusicControls{ visible: false, margin: Inset{ top: 10 } }
                                    music_volume_row := View{
                                        visible: false, width: 240, height: Fit, flow: Right, spacing: 8, align: Align{ y: 0.5 }, margin: Inset{ top: 6 }
                                        Icon{ icon_walk: Walk{ width: 16, height: 16 }, draw_icon +: { color: (C_TEXT_2), svg: crate_resource("self:resources/icons/volume-2.svg") } }
                                        music_volume := IslandProgress{ height: 5 }
                                    }
                                }
                            }
                            SmallLabel{ text: "ОСТРОВ", margin: Inset{ top: 20 }, draw_text +: { color: (C_TEXT_2), text_style: theme.font_bold { font_size: 9.5 } } }
                            ModuleCard{
                                View{
                                    width: Fill, height: Fit, flow: Down, spacing: 4
                                    StrongLabel{ text: "Dynamic Island" }
                                    SmallLabel{ width: Fill, text: "Трек и новые сообщения сверху окна, а когда Napas свёрнут — сверху экрана" }
                                }
                                island_enabled := ToggleFlat{ text: "Вкл", draw_bg +: { color_active: (C_PRIMARY) } }
                            }
                            ModuleCard{
                                View{
                                    width: Fill, height: Fit, flow: Down, spacing: 4
                                    StrongLabel{ text: "Тексты песен" }
                                    SmallLabel{ width: Fill, text: "Название, исполнитель и альбом трека уходят на lrclib.net" }
                                }
                                lyrics_enabled := ToggleFlat{ text: "Вкл", draw_bg +: { color_active: (C_PRIMARY) } }
                            }
                            }
                        }
                    }
                    settings_screen := Surface{
                        visible: false, width: Fill, height: Fill, flow: Right, align: Align{ x: 0.5 }
                        settings_panel := View{
                        width: Fill, height: Fill, flow: Right, spacing: 24
                        padding: Inset{ left: 24, right: 24, top: 24 }
                        ScrollYView{
                            width: 220, height: Fill, flow: Down, spacing: 2
                            SmallLabel{ text: "NAPAS", margin: Inset{ left: 12, top: 0, bottom: 4 }, draw_text +: { color: (C_TEXT_2), text_style: theme.font_bold { font_size: 9.5 } } }
                            tab_look := SettingsTab{ text: "Оформление", draw_icon +: { svg: crate_resource("self:resources/icons/sliders-horizontal.svg") } }
                            tab_start := SettingsTab{ text: "Запуск и уведомления", draw_icon +: { svg: crate_resource("self:resources/icons/bell.svg") } }
                            tab_vault := SettingsTab{ text: "Сейф", draw_icon +: { svg: crate_resource("self:resources/icons/lock.svg") } }
                            tab_storage := SettingsTab{ text: "Хранилище", draw_icon +: { svg: crate_resource("self:resources/icons/folder.svg") } }
                            tab_persona := SettingsTab{ text: "Персоны", draw_icon +: { svg: crate_resource("self:resources/icons/user-round.svg") } }
                            SmallLabel{ text: "TELEGRAM", margin: Inset{ left: 12, top: 16, bottom: 4 }, draw_text +: { color: (C_TEXT_2), text_style: theme.font_bold { font_size: 9.5 } } }
                            settings_telegram_hint := SmallLabel{ width: Fill, margin: Inset{ left: 12 }, flow: Right{ wrap: true }, text: "Появятся, когда открыт Telegram" }
                            settings_profile := SettingsTab{ text: "Мой аккаунт", draw_icon +: { svg: crate_resource("self:resources/icons/circle-user-round.svg") } }
                            settings_notifications := SettingsTab{ text: "Уведомления и звуки", draw_icon +: { svg: crate_resource("self:resources/icons/bell.svg") } }
                            settings_privacy := SettingsTab{ text: "Конфиденциальность", draw_icon +: { svg: crate_resource("self:resources/icons/lock.svg") } }
                            settings_autoload := SettingsTab{ text: "Автозагрузка медиа", draw_icon +: { svg: crate_resource("self:resources/icons/sliders-horizontal.svg") } }
                            settings_folders_open := SettingsTab{ text: "Папки", draw_icon +: { svg: crate_resource("self:resources/icons/folder.svg") } }
                            settings_contacts := SettingsTab{ text: "Контакты", draw_icon +: { svg: crate_resource("self:resources/icons/user-round.svg") } }
                            settings_sessions := SettingsTab{ text: "Активные сеансы", draw_icon +: { svg: crate_resource("self:resources/icons/shield-user.svg") } }
                        }
                        ScrollYView{
                            width: Fill, height: Fill, flow: Down
                            View{
                                width: Fill, height: Fit, flow: Down, spacing: 12, padding: Inset{ bottom: 32 }
                                View{
                                    width: Fill, height: Fit, flow: Right, align: Align{ y: 0.5 }
                                    settings_title := StrongLabel{ width: Fill, draw_text +: { text_style: theme.font_bold { font_size: 20 } } }
                                    Tip{ text: "Закрыть настройки", settings_close := IconAction{ text: "Закрыть настройки", draw_icon +: { svg: crate_resource("self:resources/icons/x.svg") } } }
                                }
                                page_look := View{
                                    visible: false, width: Fill, height: Fit, flow: Down, spacing: 12
                                    ModuleCard{
                                        flow: Down, align: Align{ y: 0.0 }, spacing: 8
                                        SmallLabel{ width: Fill, text: "Меняется весь вид: цвета, рамки, кнопки, сообщения и остров. У каждого стиля есть тёмный и светлый вариант. Выбор сохраняется." }
                                        View{
                                            width: Fill, height: Fit, flow: Right, spacing: 8
                                            skin_glass := SelectorButton{ width: Fill, height: 34, text: "Тёмное стекло" }
                                            skin_retro := SelectorButton{ width: Fill, height: 34, text: "90-е" }
                                            skin_aero := SelectorButton{ width: Fill, height: 34, text: "Windows 7" }
                                            skin_plain := SelectorButton{ width: Fill, height: 34, text: "Обычный" }
                                        }
                                        View{
                                            width: Fill, height: Fit, flow: Right, spacing: 8
                                            skin_dark := SelectorButton{ width: Fill, height: 34, text: "Тёмная" }
                                            skin_light := SelectorButton{ width: Fill, height: 34, text: "Светлая" }
                                        }
                                        View{
                                            width: Fill, height: Fit, flow: Right, spacing: 8
                                            weather_none := SelectorButton{ width: Fill, height: 34, text: "Без погоды" }
                                            weather_snow := SelectorButton{ width: Fill, height: 34, text: "Снег" }
                                            weather_rain := SelectorButton{ width: Fill, height: 34, text: "Дождь" }
                                        }
                                    }
                                    ModuleCard{
                                        View{
                                            width: Fill, height: Fit, flow: Down, spacing: 4
                                            StrongLabel{ text: "Свои сообщения справа" }
                                            SmallLabel{ width: Fill, text: "В чатах Telegram. Выключено — все сообщения слева, как в Telegram Desktop на широком экране." }
                                        }
                                        own_right_on := ToggleFlat{ text: "Выкл", draw_bg +: { color_active: (C_PRIMARY) } }
                                    }
                                    ModuleCard{
                                        View{
                                            width: Fill, height: Fit, flow: Down, spacing: 4
                                            StrongLabel{ text: "Перевод сообщений" }
                                            SmallLabel{ width: Fill, text: "Пункт «Перевести» в меню сообщения." }
                                        }
                                        menu_translate_on := ToggleFlat{ text: "Выкл", draw_bg +: { color_active: (C_PRIMARY) } }
                                    }
                                    ModuleCard{
                                        View{
                                            width: Fill, height: Fit, flow: Down, spacing: 4
                                            StrongLabel{ text: "Напоминания" }
                                            SmallLabel{ width: Fill, text: "Пункт «Напомнить через…» в меню сообщения: Napas сам напомнит о нём. В официальном Telegram такого нет." }
                                        }
                                        menu_remind_on := ToggleFlat{ text: "Выкл", draw_bg +: { color_active: (C_PRIMARY) } }
                                    }
                                    ModuleCard{
                                        View{
                                            width: Fill, height: Fit, flow: Down, spacing: 4
                                            StrongLabel{ text: "Режим отладки" }
                                            SmallLabel{ width: Fill, text: "Пункт «Скопировать отладку» в меню сообщения. Нужен, чтобы разбирать ошибки." }
                                        }
                                        menu_debug_on := ToggleFlat{ text: "Выкл", draw_bg +: { color_active: (C_PRIMARY) } }
                                    }
                                }
                                page_start := View{
                                    visible: false, width: Fill, height: Fit, flow: Down, spacing: 12
                                    ModuleCard{
                                        View{
                                            width: Fill, height: Fit, flow: Down, spacing: 4
                                            StrongLabel{ text: "Запускать вместе с Windows" }
                                            SmallLabel{ width: Fill, text: "Napas стартует свёрнутым в трей. Закрытие окна тоже прячет его в трей: сообщения приходят, новые показывает остров. Выход — в меню значка в трее." }
                                        }
                                        autostart_enabled := ToggleFlat{ text: "Выкл", draw_bg +: { color_active: (C_PRIMARY) } }
                                    }
                                    anonymous_card := ModuleCard{
                                        visible: false
                                        View{
                                            width: Fill, height: Fit, flow: Down, spacing: 4
                                            StrongLabel{ text: "Анонимные уведомления" }
                                            SmallLabel{ width: Fill, text: "Скрывать имя, фото и текст сообщения на острове и в уведомлениях Windows. Чтобы ответить, откройте чат." }
                                        }
                                        anonymous_enabled := ToggleFlat{ text: "Вкл", draw_bg +: { color_active: (C_PRIMARY) } }
                                    }
                                }
                                page_vault := View{
                                    visible: false, width: Fill, height: Fit, flow: Down, spacing: 12
                                    ModuleCard{
                                        flow: Down, align: Align{ y: 0.0 }, spacing: 8
                                        View{
                                            width: Fill, height: Fit, flow: Right, align: Align{ y: 0.5 }
                                            View{
                                                width: Fill, height: Fit, flow: Down, spacing: 4
                                                StrongLabel{ text: "Шифрование профиля" }
                                                SmallLabel{ width: Fill, text: "База, медиа и сессии зашифрованы. Блокировка: Ctrl+Shift+L, после 10 минут простоя и вместе с Windows. Ctrl+Alt+Shift+L из любого окна — экстренный выход." }
                                            }
                                            vault_lock := SegmentButton{ width: 130, text: "Заблокировать", height: 34 }
                                        }
                                        Line{}
                                        StrongLabel{ text: "Быстрый вход по PIN (TPM)" }
                                        SmallLabel{ width: Fill, text: "Ключ хранится в чипе этого ПК: PIN проверяет сам чип и блокируется после ошибок. На другом ПК PIN не сработает, мастер-пароль работает всегда." }
                                        View{
                                            width: Fill, height: Fit, flow: Right, spacing: 12, align: Align{ y: 0.5 }
                                            vault_pin := PillInput{ width: 160, height: 36, empty_text: "PIN, 6–10 цифр", is_password: true }
                                            vault_pin_toggle := SegmentButton{ width: 150, text: "Включить PIN", height: 34 }
                                            vault_pin_status := SmallLabel{ width: Fill }
                                        }
                                        Line{}
                                        StrongLabel{ text: "Сменить мастер-пароль" }
                                        vault_old := PillInput{ width: Fill, height: 36, empty_text: "Текущий пароль", is_password: true }
                                        vault_new := PillInput{ width: Fill, height: 36, empty_text: "Новый пароль", is_password: true }
                                        vault_new_2 := PillInput{ width: Fill, height: 36, empty_text: "Повторите новый пароль", is_password: true }
                                        View{
                                            width: Fill, height: Fit, flow: Right, spacing: 12, align: Align{ y: 0.5 }
                                            vault_change := SegmentButton{ width: 130, text: "Сменить", height: 34 }
                                            vault_change_status := SmallLabel{ width: Fill }
                                        }
                                        Line{}
                                        StrongLabel{ text: "Копия сейфа" }
                                        SmallLabel{ width: Fill, flow: Right{ wrap: true }, text: "Если файл vault.bin пропадёт или испортится, данные не откроет даже верный пароль. Держите копию на другом диске: сами данные она не содержит. Копия открывается тем паролем, который был при её создании, поэтому после смены пароля сделайте новую и удалите старую." }
                                        View{
                                            width: Fill, height: Fit, flow: Right, spacing: 12, align: Align{ y: 0.5 }
                                            vault_backup_password := PillInput{ width: 220, height: 36, empty_text: "Мастер-пароль", is_password: true }
                                            vault_backup := SegmentButton{ width: 170, text: "Сохранить копию…", height: 34 }
                                            vault_backup_status := SmallLabel{ width: Fill }
                                        }
                                    }
                                }
                                page_storage := View{
                                    visible: false, width: Fill, height: Fit, flow: Down, spacing: 12
                                    ModuleCard{
                                        flow: Down, align: Align{ y: 0.0 }, spacing: 16
                                        View{
                                            width: Fill, height: Fit, flow: Right, align: Align{ y: 0.5 }
                                            View{
                                                width: Fill, height: Fit, flow: Down, spacing: 4
                                                StrongLabel{ text: "Дисковый кэш" }
                                                cache_size := SmallLabel{ text: "Вычисляю размер…" }
                                            }
                                            clear_cache := SegmentButton{ width: 106, text: "Очистить", height: 34 }
                                        }
                                        storage_telegram := View{
                                            visible: false, width: Fill, height: Fit, flow: Down, spacing: 16
                                            Line{}
                                            View{
                                                width: Fill, height: Fit, flow: Right, spacing: 12, align: Align{ y: 0.5 }
                                                View{
                                                    width: Fill, height: Fit, flow: Down, spacing: 4
                                                    StrongLabel{ text: "База сообщений Telegram" }
                                                    vacuum_status := SmallLabel{ width: Fill, flow: Right{ wrap: true } }
                                                }
                                                vacuum := SegmentButton{ width: 106, text: "Сжать БД", height: 34 }
                                            }
                                            Line{}
                                            View{
                                                width: Fill, height: Fit, flow: Down, spacing: 4
                                                StrongLabel{ text: "Архив Telegram" }
                                                archive_size := SmallLabel{ width: Fill, flow: Right{ wrap: true } }
                                                SmallLabel{ width: Fill, flow: Right{ wrap: true }, text: "Файлы с досок и сохранённые копии. Очистка кэша архив не трогает." }
                                            }
                                        }
                                        Line{}
                                        View{
                                            width: Fill, height: Fit, flow: Right, spacing: 12, align: Align{ y: 0.5 }
                                            View{
                                                width: Fill, height: Fit, flow: Down, spacing: 4
                                                StrongLabel{ text: "Папка профиля" }
                                                profile_path := SmallLabel{ width: Fill }
                                            }
                                            open_folder := SegmentButton{ width: 160, height: 34, text: "Открыть папку", spacing: 6, icon_walk: Walk{ width: 14, height: 14 }, draw_icon +: { color: (C_ICON), svg: crate_resource("self:resources/icons/folder.svg") } }
                                        }
                                    }
                                }
                                page_persona := View{
                                    visible: false, width: Fill, height: Fit, flow: Down, spacing: 8
                                    View{
                                        width: Fill, height: Fit, flow: Right, spacing: 12, align: Align{ y: 0.5 }
                                        SmallLabel{ width: Fill, flow: Right{ wrap: true }, text: "У каждой персоны свои аккаунты, сообщения и медиа. Работает только активная." }
                                        group_add := SegmentButton{ width: 120, height: 34, text: "Группа", spacing: 6, icon_walk: Walk{ width: 14, height: 14 }, draw_icon +: { color: (C_ICON), svg: crate_resource("self:resources/icons/plus.svg") } }
                                    }
                                    group_files := View{
                                        width: Fill, height: Fit, flow: Right, spacing: 12, align: Align{ y: 0.5 }
                                        SmallLabel{ width: Fill, flow: Right{ wrap: true }, text: "Группу можно перенести файлом под паролем: имена, прокси с логинами, часовой пояс и сон. Входа в аккаунты и сообщений в файле нет. Сохранить: карандаш у группы." }
                                        group_password := PillInput{ width: 190, height: 36, empty_text: "Пароль файла", is_password: true }
                                        group_import := SegmentButton{ width: 150, height: 34, text: "Добавить из файла" }
                                    }
                                    persona_status := SmallLabel{ width: Fill, flow: Right{ wrap: true } }
                                    persona_box := View{
                                        width: Fill, height: 480
                                        persona_list := PortalList{
                                            width: Fill, height: Fill, clip_x: true, clip_y: true
                                            GroupRow := View{
                                                width: Fill, height: Fit, padding: Inset{ top: 8, bottom: 2 }
                                                RoundedView{
                                                    width: Fill, height: 46, flow: Right, spacing: 8, align: Align{ y: 0.5 }, padding: Inset{ left: 14, right: 8 }
                                                    show_bg: true, draw_bg +: { color: (C_CONTROL), border_radius: #(skin::pick4(10.0, 10.0, 10.0, 1.0)) }
                                                    group_name := StrongLabel{ draw_text +: { text_style +: { font_size: 12 } } }
                                                    group_count := SmallLabel{ width: Fill }
                                                    Tip{ text: "Изменить группу", group_edit := IconAction{ text: "Изменить группу", draw_icon +: { svg: crate_resource("self:resources/icons/pencil.svg") } } }
                                                    person_add := SegmentButton{ width: 118, height: 32, text: "Персона", spacing: 6, icon_walk: Walk{ width: 14, height: 14 }, draw_icon +: { color: (C_ICON), svg: crate_resource("self:resources/icons/plus.svg") } }
                                                }
                                            }
                                            PersonRow := View{
                                                width: Fill, height: 56, flow: Right, spacing: 12, align: Align{ y: 0.5 }, padding: Inset{ left: 12, right: 8 }
                                                person_avatar := Avatar{ width: 36, height: 36 }
                                                View{
                                                    width: Fill, height: Fit, flow: Down, spacing: 2
                                                    person_name := StrongLabel{ width: Fill }
                                                    person_info := SmallLabel{ width: Fill }
                                                }
                                                person_active := SmallLabel{ text: "Активна", draw_text +: { color: (C_ACCENT_TEXT) } }
                                                person_switch := SegmentButton{ width: 120, height: 32, text: "Переключить" }
                                                Tip{ text: "Настройки персоны", person_edit := IconAction{ text: "Настройки персоны", draw_icon +: { svg: crate_resource("self:resources/icons/pencil.svg") } } }
                                            }
                                            GroupNew := View{
                                                width: Fill, height: Fit, flow: Right, spacing: 8, align: Align{ y: 0.5 }, padding: Inset{ left: 12, right: 12, top: 6, bottom: 6 }
                                                form_name := PillInput{ width: Fill, height: 36, empty_text: "Название группы" }
                                                form_save := SegmentButton{ width: 110, height: 34, text: "Создать" }
                                                form_cancel := SegmentButton{ width: 90, height: 34, text: "Отмена" }
                                            }
                                            GroupForm := View{
                                                width: Fill, height: Fit, flow: Right, spacing: 8, align: Align{ y: 0.5 }, padding: Inset{ left: 12, right: 12, top: 6, bottom: 6 }
                                                form_name := PillInput{ width: Fill, height: 36, empty_text: "Название группы" }
                                                form_export := SegmentButton{ width: 90, height: 34, text: "В файл…" }
                                                form_delete := SegmentButton{ width: 100, height: 34, text: "Удалить" }
                                                form_save := SegmentButton{ width: 110, height: 34, text: "Сохранить" }
                                                form_cancel := SegmentButton{ width: 90, height: 34, text: "Отмена" }
                                            }
                                            PersonNew := View{
                                                width: Fill, height: Fit, flow: Right, spacing: 8, align: Align{ y: 0.5 }, padding: Inset{ left: 12, right: 12, top: 6, bottom: 6 }
                                                form_name := PillInput{ width: Fill, height: 36, empty_text: "Имя новой персоны" }
                                                form_save := SegmentButton{ width: 110, height: 34, text: "Создать" }
                                                form_cancel := SegmentButton{ width: 90, height: 34, text: "Отмена" }
                                            }
                                            PersonForm := View{
                                                width: Fill, height: Fit, flow: Down, spacing: 8, padding: Inset{ left: 60, right: 12, top: 4, bottom: 16 }
                                                SmallLabel{ text: "Имя" }
                                                form_name := PillInput{ width: Fill, height: 36, empty_text: "Персона" }
                                                form_proxy_state := SmallLabel{ width: Fill, flow: Right{ wrap: true } }
                                                View{
                                                    width: Fill, height: Fit, flow: Right, spacing: 8, align: Align{ y: 0.5 }
                                                    form_proxy := PillInput{ width: Fill, height: 36, empty_text: "socks5://логин:пароль@хост:порт", is_password: true }
                                                    form_proxy_drop := SegmentButton{ width: 140, height: 34, text: "Убрать прокси" }
                                                }
                                                View{
                                                    width: Fill, height: Fit, flow: Right, spacing: 8
                                                    View{
                                                        width: Fill, height: Fit, flow: Down, spacing: 4
                                                        SmallLabel{ text: "Часовой пояс" }
                                                        form_zone := SegmentButton{ width: Fill, height: 36 }
                                                    }
                                                    View{
                                                        width: Fill, height: Fit, flow: Down, spacing: 4
                                                        SmallLabel{ text: "Сон" }
                                                        form_sleep := SegmentButton{ width: Fill, height: 36 }
                                                    }
                                                }
                                                View{
                                                    width: Fill, height: Fit, flow: Right, spacing: 12, align: Align{ y: 0.5 }
                                                    View{
                                                        width: Fill, height: Fit, flow: Down, spacing: 2
                                                        StrongLabel{ text: "Режим призрака" }
                                                        SmallLabel{ width: Fill, flow: Right{ wrap: true }, text: "Без отметки «прочитано», просмотра историй и статуса «печатает»." }
                                                    }
                                                    form_ghost := ToggleFlat{ text: "Выкл", draw_bg +: { color_active: (C_PRIMARY) } }
                                                }
                                                View{
                                                    width: Fill, height: Fit, flow: Right, spacing: 8, align: Align{ y: 0.5 }
                                                    form_save := SegmentButton{ width: 110, height: 34, text: "Сохранить" }
                                                    form_cancel := SegmentButton{ width: 90, height: 34, text: "Отмена" }
                                                    View{ width: Fill, height: 1 }
                                                    form_delete := SegmentButton{ width: 130, height: 34, text: "Удалить" }
                                                }
                                            }
                                        }
                                    }
                                }
                                own_profile_form := View{
                                    visible: false, width: Fill, height: Fit, flow: Down, spacing: 4
                                    View{
                                        width: Fill, height: Fit, flow: Down, spacing: 4, align: Align{ x: 0.5 }, padding: Inset{ top: 4, bottom: 12 }
                                        View{
                                            width: 100, height: 100, flow: Overlay, align: Align{ x: 1.0, y: 1.0 }
                                            own_avatar := Avatar{ width: 100, height: 100 }
                                            Tip{ text: "Сменить фото", own_photo := RoundAction{ draw_icon +: { svg: crate_resource("self:resources/icons/camera.svg") } } }
                                        }
                                        own_name := StrongLabel{ draw_text +: { text_style: theme.font_bold { font_size: 13.5 } } }
                                        SmallLabel{ text: "в сети", draw_text +: { color: (C_ACCENT_TEXT) } }
                                    }
                                    SmallLabel{ text: "О себе", padding: Inset{ left: 4 } }
                                    own_about := SearchInput{ width: Fill, empty_text: "Пара слов о себе" }
                                    SettingsHint{ text: "Любые подробности: возраст, род занятий или город. Пример: 23 года, дизайнер из Киева." }
                                    SettingsGap{}
                                    SettingsField{ Icon{ icon_walk: Walk{ width: 20, height: 20 }, draw_icon +: { color: (C_ICON), svg: crate_resource("self:resources/icons/circle-user-round.svg") } } SettingsFieldName{ text: "Имя" } own_first := SearchInput{ width: Fill, empty_text: "Имя" } own_last := SearchInput{ width: Fill, empty_text: "Фамилия" } }
                                    SettingsField{ Icon{ icon_walk: Walk{ width: 20, height: 20 }, draw_icon +: { color: (C_ICON), svg: crate_resource("self:resources/icons/phone.svg") } } SettingsFieldName{ text: "Телефон" } own_phone := Label{ width: Fill, align: Align{ x: 1.0 }, draw_text +: { color: (C_ACCENT_TEXT), text_style +: { font_size: 11.5 } } } }
                                    SettingsField{ Icon{ icon_walk: Walk{ width: 20, height: 20 }, draw_icon +: { color: (C_ICON), svg: crate_resource("self:resources/icons/at-sign.svg") } } SettingsFieldName{ text: "Имя пользователя" } own_username := SearchInput{ width: Fill, empty_text: "username" } }
                                    SettingsHint{ text: "По имени пользователя вас могут найти в Telegram без номера телефона." }
                                    View{
                                        width: Fill, height: Fit, flow: Right, spacing: 4, padding: Inset{ top: 8 }
                                        own_save := SegmentButton{ text: "Сохранить", width: 110, height: 32 }
                                        own_photo_delete := SegmentButton{ text: "Удалить фото", width: 120, height: 32 }
                                    }
                                    own_status := SmallLabel{ width: Fill, text: "" }
                                    telegram_logout := SettingsItem{ text: "Выйти", draw_icon +: { color: (C_DANGER), svg: crate_resource("self:resources/icons/log-out.svg") }, draw_text +: { color: (C_DANGER), color_hover: (C_DANGER_HOVER), color_focus: (C_DANGER_HOVER), color_down: (C_DANGER_HOVER) } }
                                }
                                settings_folders := View{
                                    visible: false, width: Fill, height: Fit, flow: Down, spacing: 8
                                    View{
                                        width: Fill, height: Fit, flow: Right{ wrap: true }, spacing: 4
                                sfolder_0 := SelectorButton{ visible: false, width: Fit, height: 30, padding: Inset{ left: 12, right: 12 } }
                                sfolder_1 := SelectorButton{ visible: false, width: Fit, height: 30, padding: Inset{ left: 12, right: 12 } }
                                sfolder_2 := SelectorButton{ visible: false, width: Fit, height: 30, padding: Inset{ left: 12, right: 12 } }
                                sfolder_3 := SelectorButton{ visible: false, width: Fit, height: 30, padding: Inset{ left: 12, right: 12 } }
                                sfolder_4 := SelectorButton{ visible: false, width: Fit, height: 30, padding: Inset{ left: 12, right: 12 } }
                                sfolder_5 := SelectorButton{ visible: false, width: Fit, height: 30, padding: Inset{ left: 12, right: 12 } }
                                sfolder_6 := SelectorButton{ visible: false, width: Fit, height: 30, padding: Inset{ left: 12, right: 12 } }
                                sfolder_7 := SelectorButton{ visible: false, width: Fit, height: 30, padding: Inset{ left: 12, right: 12 } }
                                    }
                                    folder_editor := View{
                                        width: Fill, height: Fit, flow: Right, spacing: 4, align: Align{ y: 0.5 }, visible: false
                                        folder_title := SearchInput{ width: Fill, empty_text: "Название" }
                                        Tip{ text: "Прочитать всё", folder_read := IconAction{ text: "Прочитать всё", draw_icon +: { svg: crate_resource("self:resources/icons/check-check.svg") } } }
                                        Tip{ text: "Переименовать", folder_rename := IconAction{ text: "Переименовать", draw_icon +: { svg: crate_resource("self:resources/icons/pencil.svg") } } }
                                        Tip{ text: "Выше", folder_up := IconAction{ text: "Выше", draw_icon +: { svg: crate_resource("self:resources/icons/arrow-up.svg") } } }
                                        Tip{ text: "Ниже", folder_down := IconAction{ text: "Ниже", draw_icon +: { svg: crate_resource("self:resources/icons/arrow-down.svg") } } }
                                        Tip{ text: "Удалить папку", folder_delete := IconAction{ text: "Удалить папку", draw_icon +: { color: (C_DANGER), svg: crate_resource("self:resources/icons/trash.svg") } } }
                                    }
                                    View{
                                        width: Fill, height: Fit, flow: Right, spacing: 4, align: Align{ y: 0.5 }
                                        folder_new_name := SearchInput{ width: Fill, empty_text: "Новая папка" }
                                        Tip{ text: "Создать папку", folder_create := IconAction{ text: "Создать папку", draw_icon +: { svg: crate_resource("self:resources/icons/folder-plus.svg") } } }
                                    }
                                    folder_hint := SmallLabel{ width: Fill, text: "Чаты добавляются в папку правым кликом в списке." }
                                }
                                settings_contacts_page := View{
                                    visible: false, width: Fill, height: Fit, flow: Down, spacing: 4
                                    contacts_status := SmallLabel{ width: Fill, text: "" }
                                    contact_box := View{
                                        width: Fill, height: 360
                                        contact_list := PortalList{
                                            width: Fill, height: Fill
                                            clip_x: true, clip_y: true, reuse_items: true
                                            ContactRow := View{
                                                width: Fill, height: Fit, flow: Right, spacing: 4, align: Align{ y: 0.5 }
                                                View{
                                                    width: Fill, height: 54, flow: Overlay
                                                    contact_open := MessageMenuItem{ height: Fill, text: "" }
                                                    View{
                                                        width: Fill, height: Fill, flow: Right, spacing: 12, align: Align{ y: 0.5 }, padding: Inset{ left: 8, right: 8 }
                                                        contact_avatar := Avatar{ width: 40, height: 40 }
                                                        View{
                                                            width: Fill, height: Fit, flow: Down, spacing: 3
                                                            contact_name := StrongLabel{ width: Fill }
                                                            contact_presence := SmallLabel{ width: Fill }
                                                        }
                                                    }
                                                }
                                                Tip{ text: "Удалить из контактов", contact_delete := IconAction{ text: "Удалить из контактов", draw_icon +: { color: (C_DANGER), svg: crate_resource("self:resources/icons/user-x.svg") } } }
                                            }
                                        }
                                    }
                                }
                                settings_sessions_page := View{
                                    visible: false, width: Fill, height: Fit, flow: Down, spacing: 4
                                    sessions_status := SmallLabel{ width: Fill, text: "" }
                                    session_box := View{
                                        width: Fill, height: 360
                                        session_list := PortalList{
                                            width: Fill, height: Fill
                                            clip_x: true, clip_y: true, reuse_items: true
                                            SessionRow := View{
                                                width: Fill, height: Fit, flow: Right, spacing: 8, align: Align{ y: 0.5 }
                                                padding: Inset{ left: 12, right: 4, top: 6, bottom: 6 }
                                                session_text := Label{ width: Fill, flow: Right{ wrap: true }, draw_text +: { color: (C_TEXT), text_style +: { font_size: 11.5 } } }
                                                session_end := SegmentButton{ text: "Завершить", width: 110, height: 30 }
                                            }
                                        }
                                    }
                                }
                                account_page := View{
                                    visible: false, width: Fill, height: Fit, flow: Down, spacing: 4
                                    privacy_rows := View{
                                        width: Fill, height: Fit, flow: Down, spacing: 2
                                        privacy_phone := PrivacyRow{}
                                        privacy_last_seen := PrivacyRow{}
                                        privacy_photo := PrivacyRow{}
                                        privacy_forwards := PrivacyRow{}
                                        privacy_calls := PrivacyRow{}
                                        privacy_invites := PrivacyRow{}
                                        privacy_about := PrivacyRow{}
                                        SettingsHint{ text: "«+N» и «−N» — сколько людей и чатов в исключениях: им можно или нельзя вопреки правилу. Списки исключений здесь не меняются, только в официальном приложении Telegram." }
                                    }
                                    autoload_rows := View{
                                        visible: false, width: Fill, height: Fit, flow: Down, spacing: 4
                                        View{ width: Fill, height: 36, flow: Right, spacing: 4
                                            auto_direct := SelectorButton{ text: "Личные", width: Fill, height: 32 }
                                            auto_groups := SelectorButton{ text: "Группы", width: Fill, height: 32 }
                                            auto_channels := SelectorButton{ text: "Каналы", width: Fill, height: 32 }
                                        }
                                        auto_photo := AutoloadRow{}
                                        auto_video := AutoloadRow{}
                                        auto_file := AutoloadRow{}
                                        auto_voice := AutoloadRow{}
                                        SettingsHint{ text: "Нажмите на размер, чтобы изменить предел. Для превью учитывается размер исходного файла. Вручную можно загрузить и более крупные вложения." }
                                    }
                                    notify_rows := View{
                                        width: Fill, height: Fit, flow: Down, spacing: 2
                                        notify_users := NotifyRow{}
                                        notify_chats := NotifyRow{}
                                        notify_broadcasts := NotifyRow{}
                                        SettingsHint{ text: "Для чатов этого типа без своей настройки звука. «Текст сообщения» выключен — в уведомлении только «Новое сообщение»." }
                                    }
                                    account_status := SmallLabel{ width: Fill, text: "" }
                                }
                            }
                        }
                        }
                    }
                    board_screen := Surface{
                        visible: false, width: Fill, height: Fill, flow: Overlay
                        board_canvas := BoardCanvas{ width: Fill, height: Fill }
                        board_timeline := BoardTimeline{ visible: false, width: Fill, height: Fill, margin: Inset{ left: 20, right: 20, top: 140, bottom: 68 } }
                        board_empty := View{
                            width: Fill, height: Fill, flow: Down, align: Center, spacing: 6
                            StrongLabel{ text: "Доска пуста", draw_text +: { text_style: theme.font_bold { font_size: 18 } } }
                            SmallLabel{ text: "Добавьте заметку или в меню сообщения и чата выберите «На доску»" }
                        }
                        View{
                            width: Fill, height: Fit, flow: Down, spacing: 8
                            padding: Inset{ left: 16, right: 16, top: 12 }
                            View{
                                width: Fill, height: Fit, flow: Right{ wrap: true }, align: Align{ y: 0.5 }, spacing: 8
                                GlassCapsule{
                                    width: Fit, height: Fit, flow: Right, spacing: 4, padding: 4
                                    Tip{ text: "Заметка", board_note := RoundAction{ text: "Заметка", draw_icon +: { svg: crate_resource("self:resources/icons/sticky-note.svg") } } }
                                    Tip{ text: "Карточка", board_card := RoundAction{ text: "Карточка", draw_icon +: { svg: crate_resource("self:resources/icons/tag.svg") } } }
                                    Tip{ text: "Рамка вокруг выбранного", board_zone := RoundAction{ text: "Рамка вокруг выбранного", draw_icon +: { svg: crate_resource("self:resources/icons/group.svg") } } }
                                    Tip{ text: "Найти карточку", board_find := RoundAction{ text: "Найти карточку", draw_icon +: { svg: crate_resource("self:resources/icons/search.svg") } } }
                                    Tip{ text: "Отменить", board_undo := RoundAction{ text: "Отменить", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/undo-2.svg") } } }
                                    Tip{ text: "Вернуть", board_redo := RoundAction{ text: "Вернуть", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/redo-2.svg") } } }
                                }
                                GlassCapsule{
                                    width: Fit, height: Fit, flow: Right, spacing: 4, padding: 4, align: Align{ y: 0.5 }
                                    board_tab_0 := BoardTab{ visible: false } board_tab_1 := BoardTab{ visible: false } board_tab_2 := BoardTab{ visible: false } board_tab_3 := BoardTab{ visible: false } board_tab_4 := BoardTab{ visible: false } board_tab_5 := BoardTab{ visible: false }
                                    Tip{ text: "Переименовать доску", board_rename := RoundAction{ text: "Переименовать доску", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/pencil.svg") } } }
                                    Tip{ text: "Новая доска", board_new := RoundAction{ text: "Новая доска", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/plus.svg") } } }
                                    Tip{ text: "Удалить пустую доску", board_drop := RoundAction{ text: "Удалить пустую доску", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/x.svg") } } }
                                }
                            }
                            board_tools := View{
                                visible: false, width: Fill, height: Fit
                                GlassCapsule{
                                    width: Fit, height: Fit, flow: Right, spacing: 4, padding: 4, align: Align{ y: 0.5 }
                                    board_name := BoardButton{ text: "Подпись" }
                                    board_arrow := BoardButton{ text: "Без стрелки" }
                                    board_guess := BoardButton{ text: "Факт" }
                                    board_color := BoardButton{ text: "Без цвета" }
                                    board_history := BoardButton{ text: "Хронология", visible: false }
                                    Tip{ text: "Удалить выбранное", board_delete := RoundAction{ text: "Удалить выбранное", draw_icon +: { svg: crate_resource("self:resources/icons/trash.svg") } } }
                                }
                            }
                            board_tools_panel := BoardToolsPanel{}
                            board_status := SmallLabel{ width: Fill }
                        }
                        View{
                            width: Fill, height: Fill, align: Align{ x: 0.0, y: 1.0 }, padding: 16
                            GlassCapsule{
                                width: Fit, height: Fit, flow: Right, spacing: 4, padding: 4, align: Align{ y: 0.5 }
                                Tip{ text: "Отдалить", board_zoom_out := RoundAction{ text: "Отдалить", draw_icon +: { svg: crate_resource("self:resources/icons/zoom-out.svg") } } }
                                board_zoom := BoardButton{ text: "100%" }
                                Tip{ text: "Приблизить", board_zoom_in := RoundAction{ text: "Приблизить", draw_icon +: { svg: crate_resource("self:resources/icons/zoom-in.svg") } } }
                                Tip{ text: "Показать всё", board_fit := RoundAction{ text: "Показать всё", draw_icon +: { svg: crate_resource("self:resources/icons/maximize.svg") } } }
                                board_snap := BoardTab{ text: "Сетка" }
                            }
                        }
                        board_online := View{
                            visible: false, width: Fill, height: Fill, align: Align{ x: 1.0, y: 1.0 }, padding: 16
                            GlassIsland{
                                width: 430, height: Fit, flow: Down, spacing: 10, padding: 14
                                board_watch_note := SmallLabel{ width: Fill, visible: false, flow: Right{ wrap: true } }
                                board_watch := BoardButton{ text: "Следить", visible: false }
                                board_unwatch := BoardButton{ text: "Не следить", visible: false }
                                board_chart := OnlineChart{}
                                board_history_box := ScrollYView{
                                    visible: false, width: Fill, height: 130
                                    board_history_text := SmallLabel{ width: Fill, flow: Right{ wrap: true } }
                                }
                            }
                        }
                        board_editor := View{
                            visible: false, width: Fill, height: Fill, align: Align{ x: 0.5, y: 1.0 }, padding: 20
                            GlassIsland{
                                width: 560, height: Fit, flow: Down, spacing: 8, padding: 10
                                board_kinds := View{
                                    visible: false, width: Fill, height: Fit, flow: Right{ wrap: true }, spacing: 4
                                    kind_0 := KindChip{} kind_1 := KindChip{} kind_2 := KindChip{} kind_3 := KindChip{} kind_4 := KindChip{} kind_5 := KindChip{} kind_6 := KindChip{} kind_7 := KindChip{} kind_8 := KindChip{} kind_9 := KindChip{} kind_10 := KindChip{} kind_11 := KindChip{} kind_12 := KindChip{} kind_13 := KindChip{} kind_14 := KindChip{} kind_15 := KindChip{} kind_16 := KindChip{} kind_17 := KindChip{} kind_18 := KindChip{} kind_19 := KindChip{} kind_20 := KindChip{} kind_21 := KindChip{} kind_22 := KindChip{} kind_23 := KindChip{} kind_24 := KindChip{} kind_25 := KindChip{}
                                }
                                View{
                                    width: Fill, height: Fit, flow: Right, align: Align{ y: 1.0 }, spacing: 8
                                    board_text := SearchInput{ width: Fill, height: Fit, is_multiline: true, empty_text: "Текст заметки" }
                                    board_save := SegmentButton{ text: "Готово", width: 90, height: 32 }
                                }
                            }
                        }
                        board_menu := BoardMenu{}
                    }
                    home_screen := Surface{
                        visible: false, width: Fill, height: Fill
                        home_scroll := ScrollYView{
                            width: Fill, height: Fill, flow: Down, align: Align{ x: 0.5 }
                            home_panel := View{
                            width: Fill, height: Fit, flow: Down
                            padding: Inset{ top: 36, bottom: 32, left: 24, right: 24 }, spacing: 12
                            StrongLabel{ text: "Главная", margin: Inset{ bottom: 4 }, draw_text +: { text_style: theme.font_bold { font_size: 26 } } }
                            home_columns := View{
                                width: Fill, height: Fit, flow: Right, spacing: 20
                                View{
                                    width: Fill, height: Fit, flow: Down, spacing: 10
                                    HomeHead{ text: "НЕПРОЧИТАННОЕ" }
                                    ModuleCard{
                                        flow: Down, align: Align{ y: 0.0 }, padding: 8, spacing: 2
                                        unread_0 := HomeRow{} unread_1 := HomeRow{} unread_2 := HomeRow{}
                                        unread_3 := HomeRow{} unread_4 := HomeRow{} unread_5 := HomeRow{}
                                        unread_note := SmallLabel{ width: Fill, margin: 8 }
                                    }
                                    reminders_box := View{
                                        width: Fill, height: Fit, flow: Down, spacing: 10, visible: false
                                        HomeHead{ text: "НАПОМИНАНИЯ" }
                                        ModuleCard{
                                            flow: Down, align: Align{ y: 0.0 }, padding: 8, spacing: 2
                                            reminder_0 := ReminderRow{} reminder_1 := ReminderRow{}
                                            reminder_2 := ReminderRow{} reminder_3 := ReminderRow{}
                                        }
                                    }
                                }
                                View{
                                    width: Fill, height: Fit, flow: Down, spacing: 10
                                    home_music := View{
                                        width: Fill, height: Fit, flow: Down, spacing: 10, visible: false
                                        HomeHead{ text: "СЕЙЧАС ИГРАЕТ" }
                                        ModuleCard{
                                            home_cover := Avatar{ width: 56, height: 56 }
                                            View{
                                                width: Fill, height: Fit, flow: Down, spacing: 4
                                                home_track := StrongLabel{ width: Fill, max_lines: 1, text_overflow: Ellipsis }
                                                home_artist := SmallLabel{ width: Fill, max_lines: 1, text_overflow: Ellipsis }
                                            }
                                            home_controls := MusicControls{}
                                        }
                                    }
                                    HomeHead{ text: "ПОДКЛЮЧЕНИЯ" }
                                    ModuleCard{
                                        // Brand marks are Simple Icons SVGs (CC0) on a disc in the brand colour.
                                        View{
                                            width: 44, height: 44, flow: Overlay, align: Align{ x: 0.5, y: 0.5 }, show_bg: true
                                            draw_bg +: { pixel: fn() {
                                                let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                                                sdf.circle(22.0, 22.0, 22.0);
                                                sdf.fill(#5865f2);
                                                return sdf.result;
                                            } }
                                            Icon{ icon_walk: Walk{ width: 24, height: 24 }, draw_icon +: { color: #ffffff, svg: crate_resource("self:resources/icons/discord.svg") } }
                                        }
                                        View{
                                            width: Fill, height: Fit, flow: Down, spacing: 4
                                            StrongLabel{ text: "Discord" }
                                            profile_discord := SmallLabel{ width: Fill }
                                        }
                                        discord_enabled := ToggleFlat{ text: "Вкл", draw_bg +: { color_active: (C_PRIMARY) } }
                                    }
                                    telegram_module := ModuleCard{
                                        // White under the mark so its cut-out plane reads white.
                                        View{
                                            width: 44, height: 44, flow: Overlay, align: Align{ x: 0.5, y: 0.5 }, show_bg: true
                                            draw_bg +: { pixel: fn() {
                                                let sdf = Sdf2d.viewport(self.pos * self.rect_size);
                                                sdf.circle(22.0, 22.0, 19.0);
                                                sdf.fill(#ffffff);
                                                return sdf.result;
                                            } }
                                            Icon{ icon_walk: Walk{ width: 44, height: 44 }, draw_icon +: { color: #26a5e4, svg: crate_resource("self:resources/icons/telegram.svg") } }
                                        }
                                        View{
                                            width: Fill, height: Fit, flow: Down, spacing: 4
                                            StrongLabel{ text: "Telegram" }
                                            profile_telegram_row := View{
                                                width: Fill, height: Fit
                                                profile_telegram := SmallLabel{ width: Fill }
                                            }
                                        }
                                        telegram_enabled := ToggleFlat{ text: "Вкл", draw_bg +: { color_active: (C_PRIMARY) } }
                                    }
                                }
                            }
                            SmallLabel{ text: "О ПРОГРАММЕ", margin: Inset{ top: 20 }, draw_text +: { color: (C_TEXT_2), text_style: theme.font_bold { font_size: 9.5 } } }
                            ModuleCard{
                                flow: Down, align: Align{ y: 0.0 }, spacing: 8
                                app_version := StrongLabel{}
                                app_changes := SmallLabel{ width: Fill, flow: Right{ wrap: true } }
                            }
                            home_status := SmallLabel{ width: Fill }
                            }

                        }
                    }

                    }
                    }
                    vault_screen := Surface{
                        visible: false
                        width: Fill, height: Fill
                        align: Align{ x: 0.5, y: 0.5 }
                        GlassIsland{
                            width: 380, height: Fit, flow: Down
                            padding: 24, spacing: 8
                            View{
                                width: Fill, height: Fit, flow: Right, spacing: 12, align: Align{ y: 0.5 }
                                NapasMark{}
                                View{
                                    width: Fill, height: Fit, flow: Down, spacing: 4
                                    vault_title := StrongLabel{ width: Fill, flow: Right{ wrap: true }, text: "Сейф Napas", draw_text +: { text_style: theme.font_bold { font_size: 16 } } }
                                    vault_hint := SmallLabel{ width: Fill }
                                }
                            }
                            vault_password := PillInput{ width: Fill, height: 36, empty_text: "Мастер-пароль", is_password: true }
                            vault_confirm := View{
                                visible: false, width: Fill, height: Fit
                                vault_password_2 := PillInput{ width: Fill, height: 36, empty_text: "Повторите пароль", is_password: true }
                            }
                            vault_submit := SegmentButton{ text: "Открыть", height: 34 }
                            vault_status := SmallLabel{ width: Fill }
                            vault_restore := SegmentButton{ visible: false, text: "Вернуть сейф из копии…", height: 34 }
                            vault_panic_hint := SmallLabel{ width: Fill, text: "Ctrl+Alt+Shift+L — экстренный выход из любого окна" }
                        }
                    }
                    // In the top bar's middle; `island.rs` moves it right of the tabs when they meet.
                    island_slot := View{
                        width: Fill, height: Fill, align: Align{ x: 0.5, y: 0.0 }, padding: Inset{ top: 9 }
                        island := IslandFace{ visible: false, width: 210, height: 38 }
                    }
                    message_overlay := MessageMenuOverlay{
                        content: View{
                            width: Fill, height: Fill, flow: Overlay
                            quick_reactions := View{
                                width: 208, height: 36, visible: false
                                FrostedSurface{
                                    flow: Right, padding: 4, spacing: 4
                                    draw_bg +: { corner_radius: 18.0 }
                                    react_fire := QuickReaction{ text: "🔥" }
                                    react_heart := QuickReaction{ text: "❤️" }
                                    react_like := QuickReaction{ text: "👍" }
                                    react_laugh := QuickReaction{ text: "😁" }
                                    react_cry := QuickReaction{ text: "😭" }
                                    react_shock := QuickReaction{ text: "🤯" }
                                }
                            }
                            // The profile of a chat or a person, over the chats like Telegram's boxes.
                            profile_layer := SolidView{
                                visible: false, width: Fill, height: Fill, flow: Overlay, align: Align{ x: 0.5, y: 0.5 }
                                draw_bg +: { color: #04070da0 }
                                profile_panel := View{
                                    width: 420, height: Fit
                                    FrostedSurface{
                                        height: Fit, flow: Down, padding: 16, spacing: 10
                                        draw_bg +: { tint_alpha: 0.82 }
                                        View{
                                            width: Fill, height: Fit, flow: Right, spacing: 4, align: Align{ y: 0.5 }
                                            Tip{ text: "Назад", gallery_back := IconAction{ text: "Назад", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/chevron-left.svg") } } }
                                            profile_title := StrongLabel{ width: Fill, text: "Информация", draw_text +: { text_style: theme.font_bold { font_size: 13 } } }
                                            Tip{ text: "Закрыть", profile_close := IconAction{ text: "Закрыть", draw_icon +: { svg: crate_resource("self:resources/icons/x.svg") } } }
                                        }
                                        profile_scroll := ScrollYView{
                                            width: Fill, height: Fit, flow: Down, spacing: 10
                                            View{
                                                width: Fill, height: Fit, flow: Down, spacing: 4, align: Align{ x: 0.5 }, padding: Inset{ bottom: 6 }
                                                View{
                                                    width: 96, height: 96, flow: Overlay
                                                    profile_big_avatar := Avatar{ width: 96, height: 96 }
                                                    profile_avatar_open := ChatAction{ width: Fill, height: Fill, text: "" }
                                                }
                                                profile_name := StrongLabel{ draw_text +: { text_style: theme.font_bold { font_size: 13.5 } } }
                                                profile_status := SmallLabel{ draw_text +: { color: (C_ACCENT_TEXT) } }
                                            }
                                            View{
                                                width: Fill, height: Fit, flow: Right, spacing: 8
                                                profile_message := ProfileAction{ text: "Сообщение", draw_icon +: { svg: crate_resource("self:resources/icons/message-circle.svg") } }
                                                profile_mute := ProfileAction{ text: "Звук", draw_icon +: { svg: crate_resource("self:resources/icons/bell.svg") } }
                                                profile_watch := ProfileAction{ visible: false, text: "Следить", draw_icon +: { svg: crate_resource("self:resources/icons/activity.svg") } }
                                                profile_contact := ProfileAction{ visible: false, text: "В контакты", draw_icon +: { svg: crate_resource("self:resources/icons/user-plus.svg") } }
                                                profile_leave := ProfileAction{ visible: false, text: "Покинуть", draw_icon +: { svg: crate_resource("self:resources/icons/log-out.svg") } }
                                                profile_more := ProfileAction{ text: "Ещё", draw_icon +: { svg: crate_resource("self:resources/icons/ellipsis.svg") } }
                                            }
                                            profile_stories := SegmentButton{ visible: false, width: Fill, height: 32 }
                                            profile_presence := SmallLabel{ width: Fill, visible: false, flow: Right{ wrap: true } }
                                            // A label adds its margin twice.
                                            profile_body := SmallLabel{ width: Fill, height: Fit, flow: Right{ wrap: true }, margin: Inset{ left: 6, right: 6 }, padding: 0 }
                                            profile_phone_row := View{
                                                visible: false, width: Fill, height: Fit, flow: Down, spacing: 2, padding: Inset{ left: 12, right: 12 }
                                                profile_phone := Label{ width: Fill, padding: 0, flow: Right{ wrap: true }, draw_text +: { color: (C_TEXT), text_style +: { font_size: 11.5 } } }
                                                SmallLabel{ text: "Телефон", padding: 0 }
                                            }
                                            profile_about_row := View{
                                                visible: false, width: Fill, height: Fit, flow: Down, spacing: 2, padding: Inset{ left: 12, right: 12 }
                                                profile_about := MessageText{ width: Fill }
                                                profile_about_note := SmallLabel{ text: "Описание", padding: 0 }
                                            }
                                            profile_username_row := View{
                                                visible: false, width: Fill, height: Fit, flow: Down, spacing: 2, padding: Inset{ left: 12, right: 12 }
                                                profile_username := Label{ width: Fill, padding: 0, flow: Right{ wrap: true }, draw_text +: { color: (C_TEXT), text_style +: { font_size: 11.5 } } }
                                                SmallLabel{ text: "Имя пользователя", padding: 0 }
                                            }
                                            profile_id_row := View{
                                                visible: false, width: Fill, height: Fit, flow: Down, padding: Inset{ left: 4, right: 12 }
                                                Tip{ text: "Скопировать", width: Fill, height: Fit, profile_id := ChatAction{ text: "", height: 24, padding: Inset{ left: 8, right: 8 } } }
                                                profile_id_note := SmallLabel{ text: "ID", padding: 0, margin: Inset{ left: 4 } }
                                            }
                                            profile_counts := View{
                                                visible: false, width: Fill, height: Fit, flow: Down, spacing: 6
                                                View{ width: Fill, height: 1, show_bg: true, draw_bg +: { color: (C_LINE) } }
                                                View{
                                                    width: Fill, height: Fit, flow: Down
                                                    count_photos := MessageMenuItem{ height: 38, visible: false, spacing: 20, icon_walk: Walk{ width: 18, height: 18 }, draw_icon +: { svg: crate_resource("self:resources/icons/image.svg") } }
                                                    count_videos := MessageMenuItem{ height: 38, visible: false, spacing: 20, icon_walk: Walk{ width: 18, height: 18 }, draw_icon +: { svg: crate_resource("self:resources/icons/video.svg") } }
                                                    count_files := MessageMenuItem{ height: 38, visible: false, spacing: 20, icon_walk: Walk{ width: 18, height: 18 }, draw_icon +: { svg: crate_resource("self:resources/icons/file-text.svg") } }
                                                    count_audio := MessageMenuItem{ height: 38, visible: false, spacing: 20, icon_walk: Walk{ width: 18, height: 18 }, draw_icon +: { svg: crate_resource("self:resources/icons/headphones.svg") } }
                                                    count_links := MessageMenuItem{ height: 38, visible: false, spacing: 20, icon_walk: Walk{ width: 18, height: 18 }, draw_icon +: { svg: crate_resource("self:resources/icons/link.svg") } }
                                                    count_polls := MessageMenuItem{ height: 38, visible: false, spacing: 20, icon_walk: Walk{ width: 18, height: 18 }, draw_icon +: { svg: crate_resource("self:resources/icons/chart-bar.svg") } }
                                                    count_voice := MessageMenuItem{ height: 38, visible: false, spacing: 20, icon_walk: Walk{ width: 18, height: 18 }, draw_icon +: { svg: crate_resource("self:resources/icons/mic.svg") } }
                                                    count_gifs := MessageMenuItem{ height: 38, visible: false, spacing: 20, icon_walk: Walk{ width: 18, height: 18 }, draw_icon +: { svg: crate_resource("self:resources/icons/image-play.svg") } }
                                                }
                                            }
                                            profile_members := View{
                                                visible: false, width: Fill, height: Fit, flow: Down, spacing: 6
                                                View{ width: Fill, height: 1, show_bg: true, draw_bg +: { color: (C_LINE) } }
                                                members_title := SmallLabel{ padding: 0, margin: Inset{ left: 6, top: 2 }, draw_text +: { color: (C_TEXT_2), text_style: theme.font_bold { font_size: 9.5 } } }
                                                member_list := FlatList{
                                                    width: Fill, height: Fit, flow: Down
                                                    MemberRow := View{
                                                        width: Fill, height: 54, flow: Overlay
                                                        member_open := MessageMenuItem{ height: Fill, text: "" }
                                                        View{
                                                            width: Fill, height: Fill, flow: Right, spacing: 12, align: Align{ y: 0.5 }, padding: Inset{ left: 12, right: 12 }
                                                            Avatar{ width: 40, height: 40 }
                                                            View{
                                                                width: Fill, height: Fit, flow: Down, spacing: 3
                                                                contact_name := StrongLabel{ width: Fill }
                                                                contact_presence := SmallLabel{ width: Fill }
                                                            }
                                                            member_role := SmallLabel{ draw_text +: { color: (C_ACCENT_TEXT) } }
                                                        }
                                                    }
                                                }
                                                members_more := SmallLabel{ visible: false, padding: 0, margin: Inset{ left: 6 } }
                                            }
                                        }
                                        gallery_panel := View{
                                            visible: false, width: Fill, height: 684, flow: Down
                                            gallery_status := SmallLabel{ width: Fill }
                                            gallery_list := PortalList{
                                                width: Fill, height: Fill, reuse_items: true, align_top_when_empty: true
                                                GalleryRow := View{
                                                    width: Fill, height: 64, flow: Overlay, event_order: EventOrder.Up
                                                    View{
                                                        width: Fill, height: Fill, flow: Right, spacing: 8, align: Align{ y: 0.5 }
                                                        gallery_thumb := Image{width: 60, height: 60, fit: Smallest}
                                                        gallery_title := SmallLabel{width: Fill, flow: Right{wrap: true}}
                                                    }
                                                    gallery_open := ChatAction{width: Fill, height: Fill, text: ""}
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            message_menu := View{
                                width: 208, height: Fit, visible: false
                                FrostedSurface{
                                    flow: Down, padding: 8, spacing: 4
                                    menu_reply := MessageMenuItem{ text: "Ответить", draw_icon +: { svg: crate_resource("self:resources/icons/reply.svg") } }
                                    menu_quote := MessageMenuItem{ text: "Ответить с цитатой", draw_icon +: { svg: crate_resource("self:resources/icons/reply.svg") } }
                                    menu_edit := MessageMenuItem{ text: "Изменить", draw_icon +: { svg: crate_resource("self:resources/icons/pencil.svg") } }
                                    menu_pin := MessageMenuItem{ text: "Закрепить", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/pin.svg") } }
                                    menu_copy := MessageMenuItem{ text: "Копировать", draw_icon +: { svg: crate_resource("self:resources/icons/copy.svg") } }
                                    menu_translate := MessageMenuItem{ text: "Перевести", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/languages.svg") } }
                                    menu_forward := MessageMenuItem{ text: "Переслать", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/forward.svg") } }
                                    menu_delete := MessageMenuItem{
                                        text: "Удалить"
                                        draw_text +: { color: (C_DANGER), color_hover: (C_DANGER_HOVER), color_focus: (C_DANGER_HOVER), color_down: (C_DANGER_HOVER) }
                                        draw_icon +: { color: (C_DANGER), svg: crate_resource("self:resources/icons/trash.svg") }
                                    }
                                    menu_board := MessageMenuItem{ text: "На доску", draw_icon +: { svg: crate_resource("self:resources/icons/layout-dashboard.svg") } }
                                    menu_select := MessageMenuItem{ text: "Выбрать", draw_icon +: { svg: crate_resource("self:resources/icons/check.svg") } }
                                    menu_remind := MessageMenuItem{ text: "Напомнить через…", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/bell.svg") } }
                                    remind_20 := MessageMenuItem{ text: "20 мин", visible: false }
                                    remind_60 := MessageMenuItem{ text: "1 час", visible: false }
                                    remind_180 := MessageMenuItem{ text: "3 часа", visible: false }
                                    remind_tomorrow := MessageMenuItem{ text: "завтра в 9:00", visible: false }
                                    menu_history := MessageMenuItem{ text: "История правок", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/file-clock.svg") } }
                                    // Admin actions act on the author, not the message: one entry opens them as a page.
                                    menu_members := MessageMenuItem{ text: "Модерация", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/shield-user.svg") } }
                                    menu_debug := MessageMenuItem{ text: "Скопировать отладку", draw_icon +: { svg: crate_resource("self:resources/icons/copy.svg") } }
                                }
                            }

                            // Right-click menu of a chat in the list, and the header's "⋯".
                            // The composer's "+".
                            attach_options := View{
                                width: 240, height: Fit, visible: false
                                FrostedSurface{
                                    height: Fit, flow: Down, padding: 8, spacing: 4
                                    attach_file := MessageMenuItem{ text: "Фото, видео или файл…", draw_icon +: { svg: crate_resource("self:resources/icons/image.svg") } }
                                    create_poll := MessageMenuItem{ text: "Опрос…", draw_icon +: { svg: crate_resource("self:resources/icons/chart-bar.svg") } }
                                    attach_location := MessageMenuItem{ text: "Геопозиция…", draw_icon +: { svg: crate_resource("self:resources/icons/map-pin.svg") } }
                                    attach_contact := MessageMenuItem{ text: "Контакт…", draw_icon +: { svg: crate_resource("self:resources/icons/contact.svg") } }
                                }
                            }
                            // The arrow at the send button, or a right click on the button itself.
                            send_options := View{
                                width: 240, height: Fit, visible: false
                                FrostedSurface{
                                    height: Fit, flow: Down, padding: 8, spacing: 4
                                    quiet_send := MessageMenuItem{ text: "Отправить без звука", draw_icon +: { svg: crate_resource("self:resources/icons/bell-off.svg") } }
                                    send_hour := MessageMenuItem{ text: "Через час", draw_icon +: { svg: crate_resource("self:resources/icons/clock.svg") } }
                                    send_tomorrow := MessageMenuItem{ text: "Завтра в 9:00", draw_icon +: { svg: crate_resource("self:resources/icons/clock.svg") } }
                                    schedule_toggle := MessageMenuItem{ text: "Выбрать дату…", draw_icon +: { svg: crate_resource("self:resources/icons/calendar.svg") } }
                                }
                            }
                            dialog_menu := View{
                                width: 240, height: Fit, visible: false
                                FrostedSurface{
                                    height: Fit, flow: Down, padding: 8, spacing: 4
                                    pin_dialog := MessageMenuItem{ text: "Закрепить", draw_icon +: { svg: crate_resource("self:resources/icons/pin.svg") } }
                                    archive_dialog := MessageMenuItem{ text: "В архив", draw_icon +: { svg: crate_resource("self:resources/icons/archive.svg") } }
                                    mute_dialog := MessageMenuItem{ text: "Выключить уведомления", draw_icon +: { svg: crate_resource("self:resources/icons/bell-off.svg") } }
                                    mark_read := MessageMenuItem{ text: "Отметить прочитанным", draw_icon +: { svg: crate_resource("self:resources/icons/check-check.svg") } }
                                    mark_unread := MessageMenuItem{ text: "Отметить непрочитанным", draw_icon +: { svg: crate_resource("self:resources/icons/message-circle.svg") } }
                                    clear_mentions := MessageMenuItem{ text: "Прочитать упоминания", draw_icon +: { svg: crate_resource("self:resources/icons/at-sign.svg") } }
                                    unpin_all := MessageMenuItem{ text: "Открепить все", draw_icon +: { svg: crate_resource("self:resources/icons/pin-off.svg") } }
                                    dialog_board := MessageMenuItem{ text: "На доску", draw_icon +: { svg: crate_resource("self:resources/icons/layout-dashboard.svg") } }
                                    dialog_folders := MessageMenuItem{ text: "Добавить в папку", draw_icon +: { svg: crate_resource("self:resources/icons/folder-plus.svg") } }
                                    dialog_back := MessageMenuItem{ text: "Назад", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/chevron-left.svg") } }
                                    dfolder_0 := MessageMenuItem{ visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/folder.svg") } }
                                    dfolder_1 := MessageMenuItem{ visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/folder.svg") } }
                                    dfolder_2 := MessageMenuItem{ visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/folder.svg") } }
                                    dfolder_3 := MessageMenuItem{ visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/folder.svg") } }
                                    dfolder_4 := MessageMenuItem{ visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/folder.svg") } }
                                    dfolder_5 := MessageMenuItem{ visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/folder.svg") } }
                                    dfolder_6 := MessageMenuItem{ visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/folder.svg") } }
                                    dfolder_7 := MessageMenuItem{ visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/folder.svg") } }
                                    topic_create_row := View{
                                        width: Fill, height: Fit, flow: Right, spacing: 4, visible: false, align: Align{ y: 0.5 }
                                        topic_new_name := SearchInput{ width: Fill, empty_text: "Новая тема" }
                                        Tip{ text: "Создать тему", topic_create := IconAction{ text: "Создать тему", draw_icon +: { svg: crate_resource("self:resources/icons/plus.svg") } } }
                                    }
                                    mute_hour := MessageMenuItem{ text: "На 1 час", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/bell-off.svg") } }
                                    mute_8h := MessageMenuItem{ text: "На 8 часов", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/bell-off.svg") } }
                                    mute_2d := MessageMenuItem{ text: "На 2 дня", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/bell-off.svg") } }
                                    mute_forever := MessageMenuItem{ text: "Навсегда", visible: false, draw_icon +: { color: (C_DANGER), svg: crate_resource("self:resources/icons/bell-off.svg") }, draw_text +: { color: (C_DANGER), color_hover: (C_DANGER_HOVER), color_focus: (C_DANGER_HOVER), color_down: (C_DANGER_HOVER) } }
                                    latest := MessageMenuItem{ text: "К новым сообщениям", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/arrow-down.svg") } }
                                    view_profile := MessageMenuItem{ text: "Открыть профиль", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/circle-user-round.svg") } }
                                    clear_history := MessageMenuItem{ text: "Очистить историю", visible: false, draw_icon +: { svg: crate_resource("self:resources/icons/x.svg") } }
                                    remove_dialog := MessageMenuItem{
                                        text: "Удалить чат"
                                        draw_text +: { color: (C_DANGER), color_hover: (C_DANGER_HOVER), color_focus: (C_DANGER_HOVER), color_down: (C_DANGER_HOVER) }
                                        draw_icon +: { color: (C_DANGER), svg: crate_resource("self:resources/icons/trash.svg") }
                                    }
                                }
                            }
                            // Settings, profile and moderation open over everything, like Telegram's boxes.
                            modal := SolidView{
                                visible: false, width: Fill, height: Fill, flow: Overlay, align: Align{ x: 0.5, y: 0.5 }
                                draw_bg +: { color: #04070da0 }
                                modal_card := View{
                                    width: 480, height: Fit
                                    FrostedSurface{
                                        height: Fit, flow: Down, padding: 16, spacing: 12
                                        draw_bg +: { tint_alpha: 0.82 }
                                        View{
                                            width: Fill, height: Fit, flow: Right, align: Align{ y: 0.5 }
                                            modal_title := StrongLabel{ width: Fill, draw_text +: { text_style: theme.font_bold { font_size: 13 } } }
                                            Tip{ text: "Закрыть", modal_close := IconAction{ text: "Закрыть", draw_icon +: { svg: crate_resource("self:resources/icons/x.svg") } } }
                                        }
                                        me_page := View{
                                            width: Fill, height: Fit, flow: Down, spacing: 14, visible: false
                                            View{
                                                width: Fill, height: Fit, flow: Down, spacing: 6, align: Align{ x: 0.5 }
                                                me_avatar := Avatar{ width: 84, height: 84 }
                                                me_name := StrongLabel{ draw_text +: { text_style: theme.font_bold { font_size: 14 } } }
                                                SmallLabel{ text: "в сети", draw_text +: { color: (C_ACCENT_TEXT) } }
                                            }
                                            me_rows := View{
                                                width: Fill, height: Fit, flow: Down, spacing: 12
                                                View{
                                                    width: Fill, height: Fit, flow: Down, spacing: 2, padding: Inset{ left: 8 }
                                                    me_phone := StrongLabel{ width: Fill, flow: Right{ wrap: true } }
                                                    SmallLabel{ text: "Телефон" }
                                                }
                                                View{
                                                    width: Fill, height: Fit, flow: Down, spacing: 2, padding: Inset{ left: 8 }
                                                    me_username := StrongLabel{ width: Fill, flow: Right{ wrap: true } }
                                                    SmallLabel{ text: "Имя пользователя" }
                                                }
                                                View{
                                                    width: Fill, height: Fit, flow: Down, spacing: 2, padding: Inset{ left: 8 }
                                                    me_birthday := StrongLabel{ width: Fill, flow: Right{ wrap: true } }
                                                    SmallLabel{ text: "День рождения" }
                                                }
                                                View{
                                                    width: Fill, height: Fit, flow: Down, spacing: 2, padding: Inset{ left: 8 }
                                                    me_about := StrongLabel{ width: Fill, flow: Right{ wrap: true } }
                                                    SmallLabel{ text: "О себе" }
                                                }
                                                View{
                                                    width: Fill, height: Fit, flow: Down, spacing: 2, padding: Inset{ left: 8 }
                                                    me_id := StrongLabel{ width: Fill, flow: Right{ wrap: true } }
                                                    SmallLabel{ text: "ID" }
                                                }
                                            }
                                            me_status := SmallLabel{ width: Fill, visible: false, flow: Right{ wrap: true } }
                                            me_edit := MessageMenuItem{ text: "Изменить профиль", draw_icon +: { svg: crate_resource("self:resources/icons/pencil.svg") } }
                                            me_saved := MessageMenuItem{ text: "Избранное", draw_icon +: { svg: crate_resource("self:resources/icons/star.svg") } }
                                            me_settings := MessageMenuItem{ text: "Настройки", draw_icon +: { svg: crate_resource("self:resources/icons/sliders-horizontal.svg") } }
                                        }
                                        link_page := View{
                                            width: Fill, height: Fit, flow: Down, spacing: 10, visible: false
                                            link_report := SmallLabel{ width: Fill, flow: Right{ wrap: true } }
                                            View{
                                                width: Fill, height: Fit, flow: Right{ wrap: true }, spacing: 8
                                                link_unwind := SegmentButton{ width: Fit, height: 34, text: "Раскрутить" }
                                                link_open_clean := SegmentButton{ width: Fit, height: 34, text: "Открыть без трекеров" }
                                                link_board := SegmentButton{ width: Fit, height: 34, text: "На доску" }
                                                link_copy := SegmentButton{ width: Fit, height: 34, text: "Копировать" }
                                                link_open := SegmentButton{ width: Fit, height: 34, text: "Открыть как есть" }
                                            }
                                        }
                                        poll_page := View{
                                            width: Fill, height: Fit, flow: Down, spacing: 8, visible: false
                                            poll_question := SearchInput{ width: Fill, empty_text: "Вопрос" }
                                            poll_hint := SmallLabel{ width: Fill, visible: false, text: "Отметьте правильный ответ." }
                                            poll_row_0 := PollRow{}
                                            poll_row_1 := PollRow{}
                                            poll_row_2 := PollRow{}
                                            poll_row_3 := PollRow{}
                                            poll_row_4 := PollRow{}
                                            poll_row_5 := PollRow{}
                                            poll_row_6 := PollRow{}
                                            poll_row_7 := PollRow{}
                                            poll_row_8 := PollRow{}
                                            poll_row_9 := PollRow{}
                                            poll_add := SegmentButton{ width: Fit, height: 34, text: "Добавить вариант" }
                                            poll_anonymous := CheckBox{ text: "Анонимный" }
                                            poll_multiple := CheckBox{ text: "Несколько ответов" }
                                            poll_quiz := CheckBox{ text: "Викторина" }
                                            poll_error := SmallLabel{ width: Fill, flow: Right{ wrap: true }, draw_text +: { color: (C_DANGER) } }
                                            poll_send := SegmentButton{ width: Fit, height: 34, text: "Отправить" }
                                        }
                                        location_page := View{
                                            width: Fill, height: Fit, flow: Down, spacing: 8, visible: false
                                            location_map_box := View{
                                                visible: false, width: Fill, height: Rel{ base: Base.Vh, factor: 0.65 }, flow: Overlay
                                                location_map := LocationMap{}
                                                View{
                                                    width: Fill, height: Fill, align: Align{ x: 1.0, y: 0.0 }, padding: 8
                                                    // On a surface of their own: the map is light in every skin.
                                                    RoundedView{
                                                        width: Fit, height: Fit, flow: Down, spacing: 4, padding: 4
                                                        draw_bg +: { color: (C_SURFACE), border_radius: 5.0 }
                                                        Tip{ text: "Приблизить", place: Left, map_zoom_in := RoundAction{ text: "Приблизить", draw_icon +: { svg: crate_resource("self:resources/icons/zoom-in.svg") } } }
                                                        Tip{ text: "Отдалить", place: Left, map_zoom_out := RoundAction{ text: "Отдалить", draw_icon +: { svg: crate_resource("self:resources/icons/zoom-out.svg") } } }
                                                    }
                                                }
                                                View{
                                                    width: Fill, height: Fill, align: Align{ x: 1.0, y: 1.0 }, padding: 4
                                                    RoundedView{
                                                        width: Fit, height: Fit
                                                        draw_bg +: { color: (C_SURFACE), border_radius: 3.0 }
                                                        map_credit := ChatAction{ text: "© OpenStreetMap contributors", height: 24 }
                                                    }
                                                }
                                            }
                                            View{
                                                width: Fill, height: Fit, flow: Right, spacing: 8, align: Align{ y: 0.5 }
                                                location_lat := SearchInput{ width: Fill, empty_text: "Широта" }
                                                location_lon := SearchInput{ width: Fill, empty_text: "Долгота" }
                                                location_send := SegmentButton{ width: 120, height: 34, text: "Отправить" }
                                            }
                                            location_error := SmallLabel{ width: Fill, flow: Right{ wrap: true }, draw_text +: { color: (C_DANGER) } }
                                        }
                                        contact_page := View{
                                            width: Fill, height: Fit, flow: Down, spacing: 8, visible: false
                                            contact_search := SearchInput{ width: Fill, empty_text: "Найти в контактах" }
                                            share_contacts := PortalList{
                                                width: Fill, height: Rel{ base: Base.Vh, factor: 0.45 }
                                                clip_x: true, clip_y: true, reuse_items: true
                                                ShareContactRow := View{
                                                    width: Fill, height: 54, flow: Overlay
                                                    share_pick := MessageMenuItem{ height: Fill, text: "" }
                                                    View{
                                                        width: Fill, height: Fill, flow: Right, spacing: 12, align: Align{ y: 0.5 }, padding: Inset{ left: 8, right: 8 }
                                                        contact_avatar := Avatar{ width: 40, height: 40 }
                                                        View{
                                                            width: Fill, height: Fit, flow: Down, spacing: 3
                                                            contact_name := StrongLabel{ width: Fill }
                                                            contact_presence := SmallLabel{ width: Fill }
                                                        }
                                                    }
                                                }
                                            }
                                            contact_note := SmallLabel{ width: Fill, flow: Right{ wrap: true } }
                                            View{
                                                width: Fill, height: Fit, flow: Right, spacing: 8
                                                contact_first := SearchInput{ width: Fill, empty_text: "Имя" }
                                                contact_last := SearchInput{ width: Fill, empty_text: "Фамилия" }
                                            }
                                            View{
                                                width: Fill, height: Fit, flow: Right, spacing: 8, align: Align{ y: 0.5 }
                                                contact_phone := SearchInput{ width: Fill, empty_text: "Телефон" }
                                                contact_send := SegmentButton{ width: 120, height: 34, text: "Отправить" }
                                            }
                                            contact_own := ChatAction{ visible: false, text: "Поделиться своим контактом" }
                                        }
                                        forward_page := View{
                                            width: Fill, height: Fit, flow: Down, spacing: 8, visible: false
                                            forward_quote := SmallLabel{ width: Fill, height: Fit, max_lines: 2, text_overflow: Ellipsis }
                                            forward_search := SearchInput{ width: Fill, empty_text: "Поиск чата" }
                                            forward_dialogs := PortalList{
                                                width: Fill, height: 300
                                                clip_x: true, clip_y: true, reuse_items: true
                                                ForwardDialog := View{
                                                    width: Fill, height: Fit, flow: Right, spacing: 4, align: Align{ y: 0.5 }
                                                    forward_to := MessageMenuItem{ height: 40 }
                                                    forward_mark := View{
                                                        width: Fit, height: Fit, visible: false, padding: Inset{ right: 8 }
                                                        Icon{ icon_walk: Walk{ width: 16, height: 16 }, draw_icon +: { color: (C_ACCENT_TEXT), svg: crate_resource("self:resources/icons/check.svg") } }
                                                    }
                                                }
                                            }
                                            forward_comment := SearchInput{ width: Fill, empty_text: "Комментарий (необязательно)" }
                                            View{
                                                width: Fill, height: Fit, flow: Right, align: Align{ y: 0.5 }
                                                forward_drop_author := ToggleFlat{ text: "Без автора", draw_bg +: { color_active: (C_PRIMARY) } }
                                                View{ width: Fill, height: 1 }
                                                forward_send := SegmentButton{ width: 140, height: 34, text: "Отправить" }
                                            }
                                        }
                                        new_chat_page := View{
                                            width: Fill, height: Fit, flow: Down, spacing: 8, visible: false
                                            View{
                                                width: Fill, height: 32, flow: Right, spacing: 4
                                                new_chat_write_tab := SegmentButton{ width: Fill, height: Fill, text: "Написать" }
                                                new_chat_group_tab := SegmentButton{ width: Fill, height: Fill, text: "Группа" }
                                                new_chat_channel_tab := SegmentButton{ width: Fill, height: Fill, text: "Канал" }
                                            }
                                            new_chat_write := View{
                                                width: Fill, height: Fit, flow: Right, spacing: 8, align: Align{ y: 0.5 }
                                                new_chat_username := SearchInput{ width: Fill, empty_text: "@имя пользователя" }
                                                new_chat_open := SegmentButton{ width: Fit, height: 32, text: "Открыть" }
                                            }
                                            new_chat_title := SearchInput{ width: Fill, empty_text: "Название" }
                                            new_chat_channel := View{
                                                width: Fill, height: Fit, flow: Down, spacing: 8
                                                new_chat_about := SearchInput{ width: Fill, empty_text: "Описание (необязательно)" }
                                                new_chat_supergroup := CheckBox{ text: "Супергруппа: писать могут все" }
                                            }
                                            new_chat_people := View{
                                                width: Fill, height: Fit, flow: Down
                                                new_chat_contacts := PortalList{
                                                    width: Fill, height: 280
                                                    clip_x: true, clip_y: true, reuse_items: true
                                                    NewChatRow := View{
                                                        width: Fill, height: Fit, flow: Right, spacing: 4, align: Align{ y: 0.5 }
                                                        new_chat_pick := MessageMenuItem{ height: 40 }
                                                        new_chat_mark := View{
                                                            width: Fit, height: Fit, visible: false, padding: Inset{ right: 8 }
                                                            Icon{ icon_walk: Walk{ width: 16, height: 16 }, draw_icon +: { color: (C_ACCENT_TEXT), svg: crate_resource("self:resources/icons/check.svg") } }
                                                        }
                                                    }
                                                }
                                            }
                                            new_chat_error := SmallLabel{ width: Fill, flow: Right{ wrap: true }, draw_text +: { color: (C_DANGER) } }
                                            new_chat_create := SegmentButton{ width: Fit, height: 34, text: "Создать" }
                                        }
                                        moderation_page := View{
                                            width: Fill, height: Fit, flow: Down, spacing: 4, visible: false
                                            menu_mute := MessageMenuItem{ text: "Запретить писать", draw_icon +: { svg: crate_resource("self:resources/icons/mic-off.svg") } }
                                            menu_unrestrict := MessageMenuItem{ text: "Снять ограничения", draw_icon +: { svg: crate_resource("self:resources/icons/user-check.svg") } }
                                            menu_promote := MessageMenuItem{ text: "Назначить админом", draw_icon +: { svg: crate_resource("self:resources/icons/user-plus.svg") } }
                                            menu_kick := MessageMenuItem{
                                                text: "Исключить из группы"
                                                draw_text +: { color: (C_DANGER), color_hover: (C_DANGER_HOVER), color_focus: (C_DANGER_HOVER), color_down: (C_DANGER_HOVER) }
                                                draw_icon +: { color: (C_DANGER), svg: crate_resource("self:resources/icons/user-x.svg") }
                                            }
                                        }
                                    }
                                }
                            }
                            lightbox := View{
                                visible: false, width: Fill, height: Fill, flow: Down
                                padding: Inset{ top: 16, left: 20, right: 20, bottom: 20 }, spacing: 12
                                show_bg: true
                                draw_bg +: { pixel: fn() { return #090f19f2; } }
                                lightbox_toolbar := GlassIsland{
                                    width: Fill, height: 42, flow: Right, spacing: 8
                                    padding: Inset{ left: 12, right: 8 }, align: Align{ y: 0.5 }, spacing: 4
                                    View{ width: 3, height: 28, show_bg: true, draw_bg +: {color: (C_PRIMARY)} }
                                    draw_bg +: { corner: 33.0, tint: (C_SURFACE_RAISED), transmission: 0.38, surface_alpha: 0.87 }
                                    lightbox_status := SmallLabel{ width: Fill, flow: Right }
                                    lightbox_save := ChatAction{ text: "Сохранить как…", height: 32 }
                                    lightbox_close := ChatAction{ text: "Закрыть", height: 32 }
                                }
                                View{
                                    width: Fill, height: Fill, flow: Overlay, align: Align{ x: 0.5, y: 0.5 }
                                    event_order: EventOrder.Up
                                    lightbox_image := Image{ width: Fill, height: Fill, fit: Smallest }
                                    lightbox_video_frame := View{
                                        visible: false, width: Fill, height: Fill
                                        lightbox_video := TurnVideo{ fit: VideoFit.Contain }
                                    }
                                    lightbox_round := View{
                                        visible: false, width: 360, height: 360, flow: Overlay
                                        lightbox_round_video := TurnVideo{ fit: VideoFit.Cover }
                                        // Covers the square corners with the Lightbox backdrop.
                                        View{
                                            width: Fill, height: Fill, show_bg: true
                                            draw_bg +: {
                                                pixel: fn() {
                                                    let d = length(self.pos - vec2(0.5, 0.5));
                                                    return mix(#00000000, #0a1019ff, smoothstep(0.494, 0.5, d));
                                                }
                                            }
                                        }
                                    }
                                    lightbox_toggle := ChatAction{ visible: false, width: Fill, height: Fill, text: "" }
                                    // Arrows at the screen edges, above the image and the video toggle.
                                    View{
                                        width: Fill, height: Fill, flow: Right, align: Align{ y: 0.5 }
                                        lightbox_prev := ChatAction{ visible: false, text: "‹", width: 48, height: 64, draw_text +: { text_style +: { font_size: 22 } } }
                                        View{ width: Fill, height: 1 }
                                        lightbox_next := ChatAction{ visible: false, text: "›", width: 48, height: 64, draw_text +: { text_style +: { font_size: 22 } } }
                                    }
                                }
                                video_panel := View{
                                    visible: false, width: Fill, height: 72, flow: Right, spacing: 12, align: Align{ y: 0.5 }
                                    // Down to the window's edge, over the Lightbox's own padding.
                                    margin: Inset{ bottom: -20 }
                                    video_about := View{
                                        width: Fill, height: Fit, flow: Down, spacing: 4
                                        video_title := StrongLabel{ width: Fill, flow: Right }
                                        video_from := SmallLabel{ width: Fill, flow: Right }
                                    }
                                    GlassIsland{
                                        width: 480, height: Fill, flow: Down, spacing: 2
                                        padding: Inset{ left: 14, right: 14, top: 6, bottom: 6 }
                                        draw_bg +: { corner: 24.0, tint: (C_SURFACE_RAISED), transmission: 0.2, surface_alpha: 0.94 }
                                        View{
                                            width: Fill, height: 34, flow: Overlay
                                            View{
                                                width: Fill, height: Fill, flow: Right, spacing: 8, align: Align{ y: 0.5 }
                                                Tip{ text: "Звук", video_mute := IconAction{ text: "Звук", draw_icon +: { svg: crate_resource("self:resources/icons/volume-2.svg") } } }
                                                volume_track := View{
                                                    width: 76, height: Fill, align: Align{ y: 0.5 }
                                                    volume_level := IslandProgress{ height: 3 }
                                                }
                                                View{ width: Fill, height: 1 }
                                                Tip{ text: "Скорость", video_speed := ChatAction{ text: "1×", height: 30 } }
                                                Tip{ text: "Повернуть", video_turn := IconAction{ text: "Повернуть", draw_icon +: { svg: crate_resource("self:resources/icons/rotate-cw.svg") } } }
                                                Tip{ text: "На весь экран", video_full := IconAction{ text: "На весь экран", draw_icon +: { svg: crate_resource("self:resources/icons/maximize.svg") } } }
                                            }
                                            View{
                                                width: Fill, height: Fill, align: Align{ x: 0.5, y: 0.5 }
                                                video_play := IconAction{ text: "Воспроизвести", icon_walk: Walk{ width: 20, height: 20 }, draw_icon +: { svg: crate_resource("self:resources/icons/play.svg") } }
                                            }
                                        }
                                        lightbox_seek := View{
                                            visible: false, width: Fill, height: Fill, flow: Right, spacing: 10, align: Align{ y: 0.5 }
                                            video_time := SmallLabel{ text: "0:00" }
                                            video_track := View{
                                                width: Fill, height: Fill, align: Align{ y: 0.5 }
                                                video_progress := IslandProgress{ height: 3 }
                                            }
                                            video_left := SmallLabel{ text: "−0:00" }
                                        }
                                    }
                                    View{
                                        width: Fill, height: Fit, flow: Right, spacing: 8, align: Align{ x: 1.0, y: 0.5 }
                                        video_save := ChatAction{ text: "Сохранить как…", height: 32 }
                                        video_close := ChatAction{ text: "Закрыть", height: 32 }
                                    }
                                }
                            }
                            // Command palette (Ctrl+P, Ctrl+K outside the composer): chats, Personas, actions.
                            palette := SolidView{
                                visible: false, width: Fill, height: Fill, flow: Overlay, align: Align{ x: 0.5, y: 0.2 }
                                draw_bg +: { color: #04070da0 }
                                palette_card := View{
                                    width: 520, height: Fit
                                    FrostedSurface{
                                        height: Fit, flow: Down, padding: 12, spacing: 4
                                        draw_bg +: { tint_alpha: 0.82 }
                                        palette_query := SearchInput{ margin: Inset{ bottom: 6 }, empty_text: "Чаты, Персоны, действия" }
                                        palette_empty := SmallLabel{ visible: false, padding: Inset{ left: 12 }, text: "Ничего не найдено" }
                                        palette_0 := MessageMenuItem{ visible: false }
                                        palette_1 := MessageMenuItem{ visible: false }
                                        palette_2 := MessageMenuItem{ visible: false }
                                        palette_3 := MessageMenuItem{ visible: false }
                                        palette_4 := MessageMenuItem{ visible: false }
                                        palette_5 := MessageMenuItem{ visible: false }
                                        palette_6 := MessageMenuItem{ visible: false }
                                        palette_7 := MessageMenuItem{ visible: false }
                                        palette_8 := MessageMenuItem{ visible: false }
                                        palette_9 := MessageMenuItem{ visible: false }
                                        palette_10 := MessageMenuItem{ visible: false }
                                        palette_11 := MessageMenuItem{ visible: false }
                                    }
                                }
                            }
                            // Shortcuts (Ctrl+/).
                            keys_help := SolidView{
                                visible: false, width: Fill, height: Fill, flow: Overlay, align: Align{ x: 0.5, y: 0.5 }
                                draw_bg +: { color: #04070da0 }
                                keys_card := View{
                                    width: 760, height: Fit
                                    FrostedSurface{
                                        height: Fit, flow: Right, padding: 20, spacing: 24
                                        draw_bg +: { tint_alpha: 0.82 }
                                        View{
                                            width: Fill, height: Fit, flow: Down, spacing: 6
                                            HomeHead{ text: "ВЕЗДЕ" }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+P", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Палитра команд" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+K", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Палитра, если курсор не в поле ввода" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+,", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Настройки" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+/", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Этот список" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Esc", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Закрыть окно или меню" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+Shift+L", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Заблокировать Napas" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+Alt+Shift+L", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Экстренный выход из любого окна" } }
                                            HomeHead{ text: "ПОЛЕ СООБЩЕНИЯ" }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Enter", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Отправить" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Shift+Enter", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Новая строка" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+V", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Вставить текст или картинку" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+B", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Жирный" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+I", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Курсив" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+U", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Подчёркнутый" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+K", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Ссылка" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+Shift+X", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Зачёркнутый" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+Shift+P", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Скрытый текст" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+Shift+M", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Моноширинный" } }
                                        }
                                        View{
                                            width: Fill, height: Fit, flow: Down, spacing: 6
                                            HomeHead{ text: "ДОСКА" }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+F", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Найти карточку" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+A", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Выбрать всё" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+C", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Копировать" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+V", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Вставить" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+D", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Дублировать" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+Z", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Отменить" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Ctrl+Y", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Вернуть" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Delete", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Удалить выбранное" } }
                                            HomeHead{ text: "ПРОСМОТР ФОТО" }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "← →", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Предыдущее и следующее" } }
                                            KeyRow{ key := StrongLabel{ width: 140, text: "Esc", draw_text +: { text_style +: { font_size: 10.5 } } } SmallLabel{ width: Fill, text: "Закрыть" } }
                                        }
                                    }
                                }
                            }
                            // Persona switcher, time zone and sleep menus.
                            persona_menu := View{
                                width: 290, height: Fit, visible: false
                                FrostedSurface{
                                    height: Fit, flow: Down, padding: 8
                                    persona_menu_box := View{
                                        width: Fill, height: 300
                                        persona_menu_list := PortalList{
                                            width: Fill, height: Fill, clip_x: true, clip_y: true
                                            MenuHead := View{
                                                width: Fill, height: 26, align: Align{ y: 0.5 }, padding: Inset{ left: 12 }
                                                head := SmallLabel{ draw_text +: { color: (C_TEXT_2), text_style: theme.font_bold { font_size: 9.5 } } }
                                            }
                                            MenuRow := View{
                                                width: Fill, height: 34, flow: Overlay, align: Align{ x: 1.0, y: 0.5 }
                                                pick := SelectorButton{ width: Fill, height: 32, align: Align{ x: 0.0, y: 0.5 }, padding: Inset{ left: 12, right: 12 } }
                                                detail := SmallLabel{ margin: Inset{ right: 12 } }
                                            }
                                        }
                                    }
                                }
                            }
                            sleep_menu := View{
                                width: 340, height: Fit, visible: false
                                FrostedSurface{
                                    height: Fit, flow: Down, padding: 12, spacing: 10
                                    View{
                                        width: Fill, height: Fit, flow: Right, spacing: 6
                                        sleep_early := SelectorButton{ width: Fill, height: 32, text: "22:00–06:00" }
                                        sleep_usual := SelectorButton{ width: Fill, height: 32, text: "23:00–07:00" }
                                        sleep_late := SelectorButton{ width: Fill, height: 32, text: "00:00–08:00" }
                                    }
                                    View{
                                        width: Fill, height: Fit, flow: Right, spacing: 8
                                        StrongLabel{ width: Fill, text: "Засыпает" }
                                        StrongLabel{ width: Fill, text: "Просыпается" }
                                    }
                                    View{
                                        width: Fill, height: 190, flow: Right, spacing: 8
                                        sleep_from := PortalList{
                                            width: Fill, height: Fill, clip_x: true, clip_y: true
                                            TimeRow := View{ width: Fill, height: 34, pick := SelectorButton{ width: Fill, height: 32 } }
                                        }
                                        sleep_to := PortalList{
                                            width: Fill, height: Fill, clip_x: true, clip_y: true
                                            TimeRow := View{ width: Fill, height: 34, pick := SelectorButton{ width: Fill, height: 32 } }
                                        }
                                    }
                                    View{
                                        width: Fill, height: Fit, flow: Right, spacing: 8, align: Align{ y: 0.5 }
                                        sleep_note := SmallLabel{ width: Fill }
                                        sleep_none := SegmentButton{ width: 90, height: 34, text: "Не спит" }
                                        sleep_done := SegmentButton{ width: 90, height: 34, text: "Готово" }
                                    }
                                }
                            }
                            // Calendar of a scheduled message, above the composer.
                            schedule_menu := View{
                                width: 430, height: Fit, visible: false
                                FrostedSurface{
                                    height: Fit, flow: Down, padding: 12, spacing: 10
                                    View{
                                        width: Fill, height: 262, flow: Right, spacing: 12
                                        View{
                                            width: Fill, height: Fill, flow: Down, spacing: 4
                                            View{
                                                width: Fill, height: 32, flow: Right, spacing: 4, align: Align{ y: 0.5 }
                                                schedule_month := StrongLabel{ width: Fill }
                                                Tip{ text: "Предыдущий месяц", schedule_prev := RoundAction{ text: "", draw_icon +: { svg: crate_resource("self:resources/icons/chevron-left.svg") } } }
                                                Tip{ text: "Следующий месяц", schedule_next := RoundAction{ text: "", draw_icon +: { svg: crate_resource("self:resources/icons/chevron-right.svg") } } }
                                            }
                                            View{
                                                width: Fill, height: Fit, flow: Right, spacing: 2
                                                WeekDay{ SmallLabel{ text: "Пн" } } WeekDay{ SmallLabel{ text: "Вт" } } WeekDay{ SmallLabel{ text: "Ср" } } WeekDay{ SmallLabel{ text: "Чт" } }
                                                WeekDay{ SmallLabel{ text: "Пт" } } WeekDay{ SmallLabel{ text: "Сб" } } WeekDay{ SmallLabel{ text: "Вс" } }
                                            }
                                            week_0 := CalendarWeek{} week_1 := CalendarWeek{} week_2 := CalendarWeek{}
                                            week_3 := CalendarWeek{} week_4 := CalendarWeek{} week_5 := CalendarWeek{}
                                        }
                                        View{
                                            width: 96, height: Fill, flow: Down, spacing: 6
                                            schedule_time := PillInput{ width: Fill, height: 34, empty_text: "ЧЧ:ММ" }
                                            schedule_times := PortalList{
                                                width: Fill, height: Fill, clip_x: true, clip_y: true
                                                TimeRow := View{ width: Fill, height: 34, pick := SelectorButton{ width: Fill, height: 32 } }
                                            }
                                        }
                                    }
                                    View{
                                        width: Fill, height: Fit, flow: Right, spacing: 8, align: Align{ y: 0.5 }
                                        schedule_note := SmallLabel{ width: Fill }
                                        schedule_submit := SegmentButton{ width: 130, height: 34, text: "Запланировать" }
                                    }
                                }
                            }
                        }
                    }
                    // Last, so the hints of icon buttons (`Tip`) draw over everything. Inside `workspace`,
                    // which stacks its layers: beside it the layer would take half of the window.
                    tips := TipLayer{ draw_bg +: { color: (C_SURFACE_RAISED) }, draw_text +: { color: (C_TEXT) } }
                    }
                }
            }
            // Island over every window of the desktop while Napas is in the background.
            // Made off screen; `island_window.rs` turns it into a topmost tool window.
            island_window := Window{
                show_caption_bar: false
                // The island's own colour; a window region rounds it (`island_window.rs`).
                pass +: { clear_color: (C_PANEL) }
                window +: { title: "Napas Island", position: vec2(-20000, -20000), inner_size: vec2(210, 38) }
                body +: { island_notice := IslandFace{} }
            }


        }
    }
}

#[derive(Script, Widget)]
struct ReactionStrip {
    #[uid]
    uid: WidgetUid,
    #[source]
    source: ScriptObjectRef,
    #[walk]
    walk: Walk,
    #[layout]
    layout: Layout,
    #[rust]
    #[redraw]
    #[area]
    area: Area,
    #[rust]
    #[visible]
    visible: bool,
    #[live]
    chip: ScriptObjectRef,
    #[live]
    custom_chip: ScriptObjectRef,
    #[live]
    picture: ScriptObjectRef,
    #[rust]
    buttons: Vec<WidgetRef>,
    /// One for all premium reactions: each is drawn with its own texture.
    #[rust]
    image: Option<WidgetRef>,
    #[rust]
    reactions: Vec<MessageReaction>,
    #[rust]
    interactive: bool,
}

impl ScriptHook for ReactionStrip {
    /// A style reload changes `chip`, not the buttons made from it: the next `update` makes new ones.
    fn on_after_apply(&mut self, _vm: &mut ScriptVm, _apply: &Apply, _scope: &mut Scope, _value: ScriptValue) {
        self.buttons.clear();
        self.image = None;
        self.reactions.clear();
    }
}

impl ReactionStrip {
    fn update(&mut self, cx: &mut Cx, reactions: &[MessageReaction], interactive: bool) {
        if self.reactions == reactions && self.interactive == interactive {
            return;
        }
        let custom = |reaction: &MessageReaction| MessageReaction::document(&reaction.emoji).is_some();
        // Reactions change places as they are counted, and a chip fits only its own kind.
        let same = self.reactions.iter().zip(reactions).take_while(|(old, new)| custom(old) == custom(new)).count();
        self.buttons.truncate(same);
        for reaction in &reactions[self.buttons.len()..] {
            let chip = if custom(reaction) { &self.custom_chip } else { &self.chip };
            self.buttons.push(cx.with_vm(|vm| WidgetRef::script_from_value(vm, chip.as_object().into())));
        }
        self.reactions = reactions.to_vec();
        self.interactive = interactive;
        self.visible = !reactions.is_empty();
        for (button, reaction) in self.buttons.iter().zip(reactions) {
            let text = if custom(reaction) {
                reaction.count.to_string()
            } else {
                format!("{} {}", reaction.emoji, reaction.count)
            };
            button.set_text(cx, &text);
            let button = button.as_button();
            button.set_enabled(cx, interactive);
            chat_ui::set_selected(cx, button, reaction.chosen, Animate::No);
        }
    }

    #[cfg(feature = "telegram")]
    fn clicked(&self, actions: &Actions) -> Option<&str> {
        self.interactive.then_some(())?;
        self.buttons
            .iter()
            .zip(&self.reactions)
            .find(|(button, _)| button.as_button().clicked(actions))
            .map(|(_, reaction)| reaction.emoji.as_str())
    }
}

impl Widget for ReactionStrip {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if self.interactive {
            for button in &self.buttons {
                button.handle_event(cx, event, scope);
            }
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        cx.begin_turtle(walk, self.layout);
        for (button, reaction) in self.buttons.iter().zip(&self.reactions) {
            let Some(document) = MessageReaction::document(&reaction.emoji) else {
                button.draw_all(cx, scope);
                continue;
            };
            let image = self.image.get_or_insert_with(|| {
                cx.with_vm(|vm| WidgetRef::script_from_value(vm, self.picture.as_object().into()))
            });
            cx.begin_turtle(Walk::fit(), Layout { align: Align { x: 0.0, y: 0.5 }, ..Layout::flow_overlay() });
            button.draw_all(cx, scope);
            chat_ui::custom_emoji::draw_picture(cx, scope, image, document);
            cx.end_turtle();
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

#[derive(Script, ScriptHook, Widget)]
struct MessageMenuOverlay {
    #[uid]
    uid: WidgetUid,
    #[source]
    source: ScriptObjectRef,
    #[live]
    #[find]
    #[area]
    content: View,
    #[redraw]
    #[live]
    draw_list: DrawList2d,
    #[walk]
    walk: Walk,
    /// Between the draw steps of the lists inside.
    #[rust]
    drawing: bool,
}

impl Widget for MessageMenuOverlay {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.content.handle_event(cx, event, scope);
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, _walk: Walk) -> DrawStep {
        // This list is composited above the window and never advances the workspace turtle.
        if !self.drawing {
            self.draw_list.begin_overlay_reuse(cx);
            cx.begin_root_turtle_for_pass(Layout::flow_overlay());
            self.drawing = true;
        }
        // A list inside hands its rows to the app one step at a time: keep the layer open for them.
        let walk = self.content.walk(cx);
        let step = self.content.draw_walk(cx, scope, walk);
        if !step.is_done() {
            return step;
        }
        self.drawing = false;
        cx.end_pass_sized_turtle();
        self.draw_list.end(cx);
        DrawStep::done()
    }
}

app_main!(App);

// Makepad 2 reserves the OS main thread for its platform event loop.
#[cfg(not(target_os = "android"))]
pub fn run() {
    log_panics();
    #[cfg(feature = "telegram")]
    std::thread::spawn(round::sweep_leftovers);
    #[cfg(all(windows, feature = "telegram"))]
    tray::register_notifications();
    #[cfg(all(windows, feature = "telegram"))]
    let _paste_hook = telegram_media::windows_paste::Hook::install();
    #[cfg(windows)]
    let _guard = guard::Guard::install();
    main();
}

/// For `examples/stage.rs`: no process guard (it blocks Makepad's remote control), panic hotkey or
/// other system-wide hooks, which belong to the real Napas.
#[doc(hidden)]
#[cfg(not(target_os = "android"))]
pub fn run_stage() {
    // Its vault is made up, and the idle time is the user's, who is not at the stage.
    vault_ui::KEEP_OPEN.store(true, std::sync::atomic::Ordering::Relaxed);
    main();
}

/// Appends each panic to `crashes.log` in the profile: time, thread, code place and version in
/// the clear, the panic text sealed by the vault (it may quote messages or names). With the vault
/// closed the text is left out, never written in the clear. Read it with [`read_crash_log`].
fn log_panics() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let text = info
            .payload()
            .downcast_ref::<&str>()
            .map(|text| text.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        let path = chat_worker::profile().join("crashes.log");
        let sealed = napas_core::vault::seal(&path, text.as_bytes()).ok();
        let line = crash_line(napas_discord::local::unix_millis(), info.location(), sealed.as_deref());
        // Kept short: a file over 64 KiB starts over.
        let append = std::fs::metadata(&path).is_ok_and(|meta| meta.len() < 64 * 1024);
        let file = std::fs::OpenOptions::new().create(true).write(true).append(append).truncate(!append).open(&path);
        if let Ok(mut file) = file {
            use std::io::Write;
            let _ = writeln!(file, "{line}");
        }
        previous(info);
    }));
}

/// One line of `crashes.log`; the sealed panic text, if any, is the hex after ` | `.
fn crash_line(unix_ms: i64, location: Option<&std::panic::Location<'_>>, sealed: Option<&[u8]>) -> String {
    let thread = std::thread::current();
    let place = location.map_or_else(|| "?".into(), |at| format!("{}:{}", at.file(), at.line()));
    let mut line = format!("{unix_ms} panic in thread {} at {place} (v{})", thread.name().unwrap_or("?"), env!("CARGO_PKG_VERSION"));
    if let Some(sealed) = sealed {
        line.push_str(" | ");
        line.extend(sealed.iter().map(|byte| format!("{byte:02x}")));
    }
    line
}

/// `crashes.log` with each sealed panic text opened by the active vault key.
#[allow(dead_code)] // For debugging from a test or a debug build.
pub(crate) fn read_crash_log(text: &str) -> String {
    text.lines()
        .map(|line| match line.split_once(" | ") {
            Some((head, hex)) => {
                let bytes: Option<Vec<u8>> = (0..hex.len())
                    .step_by(2)
                    .map(|i| hex.get(i..i + 2).and_then(|pair| u8::from_str_radix(pair, 16).ok()))
                    .collect();
                let plain = bytes.and_then(|bytes| napas_core::vault::unseal(&chat_worker::profile().join("crashes.log"), bytes).ok());
                let plain = plain.map_or_else(|| "<не открыть: другой сейф или повреждено>".into(), |plain| String::from_utf8_lossy(&plain).into_owned());
                format!("{head}: {plain}")
            }
            None => line.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Script, ScriptHook)]
pub struct App {
    #[live]
    ui: WidgetRef,
    #[rust]
    chat: ChatUi,
    #[rust]
    main_focused: bool,
    #[rust]
    login: LoginUi,
    #[rust]
    vault: Option<napas_core::vault::Key>,
    /// Workers run since the first unlock; a later lock only hides the window's content.
    #[rust]
    session: bool,
    #[rust]
    guard_timer: Timer,
    #[rust]
    personas: napas_core::personas::Registry,
    #[rust]
    personas_loaded: bool,
    #[rust]
    persona_ui: chat_ui::personas::PersonaUi,
    #[rust]
    persona_error: Option<String>,
    #[rust]
    /// `personas.json` exists but could not be read: no network (its proxy is unknown), no saves.
    personas_broken: bool,
    #[cfg(windows)]
    #[rust]
    /// A slow vault settings job (TPM key, Argon2id password change): the status label and the
    /// text to show when it ends.
    pin_job: Option<(LiveId, std::thread::JoinHandle<String>)>,
    #[rust]
    /// Argon2id / TPM unlock running off the UI thread.
    unlock_job: Option<std::thread::JoinHandle<Result<napas_core::vault::Key, String>>>,
}

#[cfg(test)]
fn test_app(cx: &mut Cx) -> App {
    cx.with_vm(|vm| {
        let value = App::script_mod(vm);
        App::script_from_value(vm, value)
    })
}

#[cfg(windows)]
fn initial_window(cx: &mut Cx, ui: &WidgetRef) {
    use windows_sys::Win32::{
        Foundation::RECT,
        UI::{
            HiDpi::GetDpiForSystem,
            WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW},
        },
    };
    let mut work = RECT::default();
    // SPI_GETWORKAREA writes one RECT in physical screen coordinates.
    if unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) } == 0
    {
        return;
    }
    let scale = unsafe { GetDpiForSystem() }.max(96) as f32 / 96.0;
    let width = (work.right - work.left) as f32;
    let height = (work.bottom - work.top) as f32;
    let size = vec2(
        (width / scale * 0.9).min(1240.0),
        (height / scale * 0.89).min(820.0),
    );
    let position = vec2(
        work.left as f32 + (width - size.x * scale) * 0.5,
        work.top as f32 + (height - size.y * scale) * 0.5,
    );
    let mut window = ui.widget(cx, ids!(main_window));
    script_apply_eval!(cx,window,{window +: {position: #(position),inner_size: #(size)}});
}

impl AppMain for App {
    fn script_mod(vm: &mut ScriptVm) -> ScriptValue {
        skin::load(vm.cx_mut());
        makepad_widgets::script_mod(vm);
        skin::install_font(vm);
        self::script_mod(vm)
    }
    fn handle_event(&mut self, cx: &mut Cx, event: &Event) {
        #[cfg(feature = "telegram")]
        if let Event::NextFrame(_) = event {
            let ids = chat_ui::custom_emoji::take_wanted();
            if !ids.is_empty() {
                // Small batches: each has one deadline for all of its pictures.
                for chunk in ids.chunks(20) {
                    let _ = self.chat.send(chat_worker::Request::CustomEmoji(chunk.to_vec()));
                }
            }
        }
        if let Event::WindowGotFocus(id) | Event::WindowLostFocus(id) = event
            && Some(*id) == self.ui.window(cx, ids!(main_window)).window_id()
        {
            self.main_focused = matches!(event, Event::WindowGotFocus(_));
            self.show_weather(cx);
            #[cfg(feature = "telegram")]
            if self.main_focused && self.chat.pending_read.is_some() {
                self.ui.redraw(cx);
            }
        }
        #[cfg(windows)]
        if matches!(event, Event::Startup) {
            initial_window(cx, &self.ui);
        }
        // The stage's hidden window never gets focus events; without this it shows no weather and reads nothing.
        if matches!(event, Event::Startup) && cfg!(debug_assertions) && std::env::var_os("NAPAS_STAGE_FOCUSED").is_some() {
            self.main_focused = true;
        }
        if let Event::Draw(event) = event {
            let mut draw = CxDraw::new(cx, event);
            self.draw_chat(&mut Cx2d::new(&mut draw));
            return;
        }
        #[cfg(windows)]
        if self.tray_event(cx, event) {
            return;
        }
        if self.vault_event(cx, event) {
            return;
        }
        if matches!(event, Event::KeyDown(_)) {
            // Windows opened from the keyboard take the events that would hide the hint.
            self.ui.widget(cx, ids!(tips)).handle_event(cx, &Event::ClearHover, &mut Scope::empty());
        }
        if self.keys_help_event(cx, event) {
            return;
        }
        if self.format_key_event(cx, event) {
            return;
        }
        if self.palette_event(cx, event) {
            return;
        }
        #[cfg(feature = "telegram")]
        if self.telegram_media_event(cx, event) {
            return;
        }
        #[cfg(feature = "telegram")]
        if self.overlay_event(cx, event) {
            return;
        }
        if self.persona_menu_event(cx, event) {
            return;
        }
        if self.message_menu_event(cx, event) {
            return;
        }
        if self.settings_key_event(cx, event) {
            return;
        }
        self.login_event(cx, event);
        self.chat_event(cx, event);
        self.ui.handle_event(cx, event, &mut Scope::empty());
        #[cfg(all(windows, feature = "telegram"))]
        telegram_media::windows_paste::set_draft_focused(self.attachment_target(cx));
    }
}

#[cfg(all(test, windows, feature = "fixture-preview"))]
mod tests {
    use std::time::{Duration, Instant};

    use makepad_widgets::{button::ButtonAction, text_input::TextInputAction};
    use napas_core::{model::ServiceId, storage::StorageEngine};

    use super::*;

    #[test]
    #[track_caller]
    fn a_crash_line_keeps_the_panic_text_only_sealed() {
        let line = crash_line(42, Some(std::panic::Location::caller()), None);
        assert!(line.starts_with("42 panic in thread "), "{line}");
        assert!(line.contains("lib.rs:"), "{line}");
        assert!(!line.contains(" | "), "a closed vault writes no text");
        let line = crash_line(1, None, Some(&[0xab, 0x01]));
        assert!(line.contains(" at ? ") && line.ends_with(" | ab01"), "{line}");
        assert!(read_crash_log("1 panic | zz").contains("<не открыть"), "broken hex stays closed");
        assert_eq!(read_crash_log("1 panic at x"), "1 panic at x");
    }

    fn wait_for(app: &mut App, cx: &mut Cx, ready: impl Fn(&App, &Cx) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready(app, cx) {
            assert!(
                Instant::now() < deadline,
                "UI worker timed out: {}",
                app.ui.label(cx, ids!(status)).text()
            );
            app.handle_event(cx, &Event::Signal);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn makepad_first_frame() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.with_vm(|vm| vm.capture_errors());
        let mut app = crate::test_app(&mut cx);
        assert_draws(&mut app, &mut cx);
    }

    pub(crate) fn assert_draws(app: &mut App, cx: &mut Cx) {
        app.handle_event(
            cx,
            &Event::Draw(DrawEvent {
                redraw_all: true,
                ..Default::default()
            }),
        );
        let errors = cx.with_vm(|vm| vm.take_errors());
        assert!(errors.is_empty(), "{errors:#?}");
    }

    #[test]
    fn chat_signal_yields_before_draining_a_burst() {
        use crate::chat_worker::Response;

        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        let sender = app.chat.incoming.sender();
        for index in 0..128 {
            assert!(
                sender
                    .send(Response::ModuleStatus(index.to_string()))
                    .is_ok()
            );
        }

        app.handle_event(&mut cx, &Event::Signal);
        let status = app.ui.label(&cx, ids!(home_status)).text();
        assert!(status.parse::<usize>().is_ok_and(|value| value < 127));
        wait_for(&mut app, &mut cx, |app, _cx| {
            app.ui.label(_cx, ids!(home_status)).text() == "127"
        });
    }

    pub(crate) fn click(app: &mut App, cx: &mut Cx, widget: WidgetRef, group: Option<(WidgetUid, WidgetUid)>) {
        assert!(!widget.is_empty());
        let actions = cx.capture_actions(|cx| {
            let emit = |cx: &mut Cx| {
                cx.widget_action(
                    widget.widget_uid(),
                    ButtonAction::Clicked(KeyModifiers::default()),
                )
            };
            if let Some((list, row)) = group {
                cx.group_widget_actions(list, row, emit);
            } else {
                emit(cx);
            }
        });
        app.handle_event(cx, &Event::Actions(actions));
    }

    pub(crate) fn change_input(app: &mut App, cx: &mut Cx, input: &[LiveId], text: &str) {
        let input = app.ui.text_input(cx, input);
        input.set_text(cx, text);
        let actions = cx.capture_actions(|cx| {
            cx.widget_action(input.widget_uid(), TextInputAction::Changed(text.into()));
        });
        app.handle_event(cx, &Event::Actions(actions));
    }

    #[test]
    fn home_tab_shows_settings_and_hides_disabled_module() {
        use crate::chat_worker::{Request, Service};
        use makepad_widgets::check_box::CheckBoxAction;

        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        let (sender, requests) = std::sync::mpsc::sync_channel(8);
        app.chat.outgoing = Some(sender);
        let home = app.ui.widget(&cx, ids!(home_service));
        click(&mut app, &mut cx, home, None);
        assert!(app.ui.view(&cx, ids!(home_screen)).visible());
        assert!(!app.ui.view(&cx, ids!(chat_root)).visible());
        assert!(matches!(requests.try_recv(), Ok(Request::Cache(false))));

        let toggle = app.ui.check_box(&cx, ids!(discord_enabled));
        assert!(toggle.active(&cx));
        let actions = cx.capture_actions(|cx| {
            cx.widget_action(toggle.widget_uid(), CheckBoxAction::Change(false));
        });
        app.handle_event(&mut cx, &Event::Actions(actions));
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::SetModule(Service::Discord, false))
        ));
        assert!(!app.ui.button(&cx, ids!(discord_service)).visible());
        assert!(app.ui.view(&cx, ids!(home_screen)).visible());
    }

    #[cfg(feature = "telegram")]
    #[test]
    fn telegram_switches_service_and_reconciles_the_server_message_id() {
        telegram_chat_scenario(false);
    }

    #[cfg(feature = "telegram")]
    #[test]
    fn telegram_photo_frame() {
        telegram_chat_scenario(true);
    }

    #[cfg(feature = "telegram")]
    fn telegram_chat_scenario(draw_photo: bool) {
        use std::sync::mpsc;

        use ::image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
        use napas_core::model::{
            ChannelKind, ChatMessage, EntityId, ReadState, StateSnapshot, UnifiedChannel,
            UnifiedMessage, UnifiedUser,
        };

        use crate::chat_worker::{
            Request, Response, Service, TelegramCommand, TelegramLogin, TelegramStep,
        };

        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        let (send, requests) = mpsc::sync_channel(16);
        let output = app.chat.incoming.sender();
        let deliver = |app: &mut App, cx: &mut Cx, response| {
            output
                .send(Response::Telegram(Box::new(response)))
                .ok()
                .unwrap();
            app.handle_event(cx, &Event::Signal);
        };
        app.chat.outgoing = Some(send);
        let tg = app.ui.widget(&cx, ids!(telegram_service));
        click(&mut app, &mut cx, tg, None);
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::Select(Service::Telegram))
        ));
        assert!(app.ui.view(&cx, ids!(telegram_screen)).visible());
        let fields = [
            (TelegramStep::Credentials, ids!(telegram_api)),
            (TelegramStep::Phone, ids!(telegram_phone_row)),
            (TelegramStep::Code, ids!(telegram_code_row)),
            (TelegramStep::Password, ids!(telegram_password_row)),
            (TelegramStep::Qr, ids!(telegram_qr_row)),
        ];
        for (step, _) in fields {
            deliver(
                &mut app,
                &mut cx,
                Response::TelegramLogin(TelegramLogin {
                    step,
                    text: "".into(),
                    qr: None,
                }),
            );
            for (field_step, field) in fields {
                assert_eq!(app.ui.view(&cx, field).visible(), step == field_step);
            }
        }

        let id = |remote: &str| EntityId {
            service: ServiceId("telegram".into()),
            remote: remote.into(),
        };
        let account = UnifiedUser {
            id: id("1"),
            display_name: "Мира".into(),
            avatar_url: None,
        };
        let peer = UnifiedUser {
            id: id("2"),
            display_name: "Илья".into(),
            avatar_url: None,
        };
        let channel = UnifiedChannel {
            id: peer.id.clone(),
            guild: None,
            parent: None,
            name: peer.display_name.clone(),
            kind: ChannelKind::Direct,
            participants: vec![account.id.clone(), peer.id.clone()],
            position: None,
            topic: None,
        };
        let channel_id = channel.id.clone();
        let broadcast = UnifiedChannel {
            id: id("-1000000000123"),
            name: "Новости".into(),
            kind: ChannelKind::Announcement,
            ..channel.clone()
        };
        let broadcast_id = broadcast.id.clone();
        let saved = UnifiedChannel {
            id: account.id.clone(),
            name: "Избранное".into(),
            ..channel.clone()
        };
        deliver(
            &mut app,
            &mut cx,
            Response::Ready(Box::new(StateSnapshot {
                users: vec![account, peer.clone()],
                channels: vec![broadcast, channel, saved],
                ..StateSnapshot::default()
            })),
        );
        assert!(!app.ui.view(&cx, ids!(telegram_screen)).visible());
        assert!(!app.ui.view(&cx, ids!(discord_tabs)).visible());
        assert_eq!(
            app.ui.button(&cx, ids!(telegram_service)).text(),
            "Telegram"
        );
        assert_eq!(app.ui.label(&cx, ids!(service_title)).text(), "Чаты");
        assert_eq!(app.ui.label(&cx, ids!(channel_title)).text(), "Илья");
        deliver(&mut app, &mut cx, Response::TelegramConnecting(true));
        assert_eq!(app.ui.label(&cx, ids!(channel_context)).text(), "Соединение…");
        deliver(&mut app, &mut cx, Response::TelegramConnecting(false));
        assert_ne!(app.ui.label(&cx, ids!(channel_context)).text(), "Соединение…");
        let Ok(Request::Open(revision, selected, None, _)) = requests.try_recv() else {
            panic!("opens a Telegram chat")
        };
        assert_eq!(selected, channel_id);
        deliver(
            &mut app,
            &mut cx,
            Response::TelegramPresence(
                channel_id.clone(),
                napas_telegram::UserPresence::OnlineUntil(i32::MAX),
            ),
        );
        assert_eq!(app.ui.label(&cx, ids!(channel_context)).text(), "Онлайн");
        deliver(
            &mut app,
            &mut cx,
            Response::Typing(channel_id.clone(), peer.id.clone(), true),
        );
        assert_eq!(app.ui.label(&cx, ids!(typing)).text(), "Илья печатает…");
        deliver(
            &mut app,
            &mut cx,
            Response::Typing(channel_id.clone(), peer.id.clone(), false),
        );
        assert!(!app.ui.view(&cx, ids!(typing_indicator)).visible());

        let schedule = app.ui.widget(&cx, ids!(schedule_toggle));
        click(&mut app, &mut cx, schedule, None);
        assert!(app.ui.view(&cx, ids!(schedule_menu)).visible());
        let submit = app.ui.widget(&cx, ids!(schedule_submit));
        app.ui
            .text_input(&cx, ids!(draft))
            .set_text(&mut cx, "Позже");
        let date = app.ui.text_input(&cx, ids!(schedule_time));
        let future = date.text();
        date.set_text(&mut cx, "25:00");
        click(&mut app, &mut cx, submit.clone(), None);
        assert!(requests.try_recv().is_err());
        date.set_text(&mut cx, &future);
        click(&mut app, &mut cx, submit.clone(), None);
        let Ok(Request::Schedule(row, None, _)) = requests.try_recv() else {
            panic!("scheduled text")
        };
        assert_eq!(row.message.body, "Позже");
        deliver(
            &mut app,
            &mut cx,
            Response::Saved(row.message.id, channel_id.clone(), Err("offline".into())),
        );
        assert_eq!(app.ui.text_input(&cx, ids!(draft)).text(), "Позже");
        click(&mut app, &mut cx, submit, None);
        let Ok(Request::Schedule(row, None, _)) = requests.try_recv() else {
            panic!("retry")
        };
        app.ui
            .text_input(&cx, ids!(draft))
            .set_text(&mut cx, "Новый текст");
        deliver(
            &mut app,
            &mut cx,
            Response::Saved(row.message.id, channel_id.clone(), Ok(None)),
        );
        assert_eq!(app.ui.text_input(&cx, ids!(draft)).text(), "Новый текст");
        app.ui.text_input(&cx, ids!(draft)).set_text(&mut cx, "");
        assert!(!app.ui.view(&cx, ids!(schedule_menu)).visible());
        // The quick times need no calendar, and an empty message schedules nothing.
        let hour = app.ui.widget(&cx, ids!(send_hour));
        click(&mut app, &mut cx, hour.clone(), None);
        assert!(requests.try_recv().is_err());
        app.ui.text_input(&cx, ids!(draft)).set_text(&mut cx, "Через час");
        let now = napas_discord::local::unix_millis() / 1000;
        click(&mut app, &mut cx, hour, None);
        let Ok(Request::Schedule(row, None, at)) = requests.try_recv() else {
            panic!("in an hour")
        };
        assert!((now + 3540..=now + 3660).contains(&at));
        assert!(!app.ui.view(&cx, ids!(schedule_menu)).visible());
        deliver(&mut app, &mut cx, Response::Saved(row.message.id, channel_id.clone(), Ok(None)));
        assert_eq!(app.ui.text_input(&cx, ids!(draft)).text(), "");
        // The header search reads this chat's messages; the list search looks for chats.
        let focus = app.ui.widget(&cx, ids!(focus_search));
        click(&mut app, &mut cx, focus, None);
        assert!(app.ui.widget(&cx, ids!(chat_search)).visible());
        change_input(&mut app, &mut cx, ids!(chat_search), "текст");
        app.queue_search(&mut cx);
        let Ok(Request::Search(local, query, Some(target))) = requests.try_recv() else {
            panic!("scoped search")
        };
        assert_eq!(target, channel_id);
        assert_eq!(query, "текст");
        change_input(&mut app, &mut cx, ids!(search), "текст");
        app.queue_search(&mut cx);
        assert!(
            matches!(requests.try_recv(), Ok(Request::SearchGlobal(global, query)) if global > local && query == "текст")
        );
        assert!(!app.ui.widget(&cx, ids!(chat_search)).visible());
        change_input(&mut app, &mut cx, ids!(search), "");
        // Folders are created in the settings box, from the open chat.
        let settings = app.ui.widget(&cx, ids!(settings_open));
        click(&mut app, &mut cx, settings, None);
        assert!(app.ui.view(&cx, ids!(settings_screen)).visible());
        // The storage page shows the cache size.
        assert!(matches!(requests.try_recv(), Ok(Request::Cache(false))));
        let account = app.ui.widget(&cx, ids!(settings_profile));
        click(&mut app, &mut cx, account, None);
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::OwnProfile(crate::chat_worker::OwnProfileEdit::Load))
        ));
        let folders = app.ui.widget(&cx, ids!(settings_folders_open));
        click(&mut app, &mut cx, folders, None);
        assert!(app.ui.view(&cx, ids!(settings_folders)).visible());
        let create = app.ui.widget(&cx, ids!(folder_create));
        click(&mut app, &mut cx, create.clone(), None);
        assert!(requests.try_recv().is_err());
        change_input(&mut app, &mut cx, ids!(folder_new_name), "Задачи");
        click(&mut app, &mut cx, create, None);
        assert!(
            matches!(requests.try_recv(), Ok(Request::EditFolder(napas_telegram::FolderEdit::Create(name, id))) if name == "Задачи" && id == channel_id)
        );
        let close = app.ui.widget(&cx, ids!(settings_close));
        click(&mut app, &mut cx, close, None);
        assert!(!app.ui.view(&cx, ids!(settings_screen)).visible());
        assert!(app.ui.view(&cx, ids!(chat_root)).visible());
        // The chat's right-click menu in the list.
        let open_menu = |app: &mut App, cx: &mut Cx| {
            app.open_dialog_menu(cx, channel_id.clone(), DVec2::default(), false);
        };
        open_menu(&mut app, &mut cx);
        let pin_chat = app.ui.widget(&cx, ids!(pin_dialog));
        assert_eq!(pin_chat.text(), "Закрепить");
        click(&mut app, &mut cx, pin_chat.clone(), None);
        assert!(
            matches!(requests.try_recv(), Ok(Request::PinDialog(id, None, true)) if id == channel_id)
        );
        let before_pin = app.chat.snapshot.clone();
        let mut snapshot = before_pin.clone();
        snapshot
            .channels
            .iter_mut()
            .find(|c| c.id == channel_id)
            .unwrap()
            .position = Some(0);
        deliver(&mut app, &mut cx, Response::Dialogs(Box::new(snapshot)));
        open_menu(&mut app, &mut cx);
        assert_eq!(pin_chat.text(), "Открепить");
        click(&mut app, &mut cx, pin_chat, None);
        assert!(
            matches!(requests.try_recv(), Ok(Request::PinDialog(id, None, false)) if id == channel_id)
        );
        deliver(&mut app, &mut cx, Response::Dialogs(Box::new(before_pin)));
        open_menu(&mut app, &mut cx);
        let mentions = app.ui.widget(&cx, ids!(clear_mentions));
        assert!(!mentions.visible());
        let mut read_mentions = ReadState {
            channel: channel_id.clone(),
            last_read_message: None,
            unread_count: Some(5),
            mention_count: 2,
        };
        deliver(&mut app, &mut cx, Response::Read(read_mentions.clone()));
        open_menu(&mut app, &mut cx);
        assert!(mentions.visible());
        click(&mut app, &mut cx, mentions.clone(), None);
        assert!(matches!(requests.try_recv(), Ok(Request::ClearMentions(id)) if id == channel_id));
        assert_eq!(app.chat.snapshot.read_states[0].mention_count, 2);
        read_mentions.mention_count = 0;
        deliver(&mut app, &mut cx, Response::Read(read_mentions));
        open_menu(&mut app, &mut cx);
        assert!(!mentions.visible());
        assert_eq!(app.chat.snapshot.read_states[0].unread_count, Some(5));
        // Ghost mode's manual read receipt: offered only while the chat has unread messages.
        let mark_read = app.ui.widget(&cx, ids!(mark_read));
        assert!(mark_read.visible());
        click(&mut app, &mut cx, mark_read, None);
        assert!(matches!(requests.try_recv(), Ok(Request::MarkRead(id)) if id == channel_id));
        open_menu(&mut app, &mut cx);
        let mute = app.ui.widget(&cx, ids!(mute_dialog));
        click(&mut app, &mut cx, mute.clone(), None);
        // Muting first asks for how long.
        let forever = app.ui.widget(&cx, ids!(mute_forever));
        assert!(forever.visible());
        click(&mut app, &mut cx, forever, None);
        assert!(
            matches!(requests.try_recv(), Ok(Request::MuteChat(channel, i32::MAX)) if channel == channel_id)
        );
        deliver(
            &mut app,
            &mut cx,
            Response::TelegramDialogChanged(
                channel_id.clone(),
                napas_telegram::DialogState {
                    mute_until: i32::MAX,
                    ..Default::default()
                },
            ),
        );
        open_menu(&mut app, &mut cx);
        assert_eq!(mute.text(), "Включить уведомления");
        click(&mut app, &mut cx, mute, None);
        assert!(
            matches!(requests.try_recv(), Ok(Request::MuteChat(channel, 0)) if channel == channel_id)
        );
        open_menu(&mut app, &mut cx);
        let archive = app.ui.widget(&cx, ids!(archive_dialog));
        click(&mut app, &mut cx, archive.clone(), None);
        assert!(
            matches!(requests.try_recv(), Ok(Request::ArchiveChat(channel, true)) if channel == channel_id)
        );
        deliver(
            &mut app,
            &mut cx,
            Response::TelegramDialogChanged(
                channel_id.clone(),
                napas_telegram::DialogState {
                    folder_id: 1,
                    ..Default::default()
                },
            ),
        );
        open_menu(&mut app, &mut cx);
        assert_eq!(archive.text(), "Из архива");
        click(&mut app, &mut cx, archive, None);
        assert!(
            matches!(requests.try_recv(), Ok(Request::ArchiveChat(channel, false)) if channel == channel_id)
        );
        deliver(
            &mut app,
            &mut cx,
            Response::TelegramDialogChanged(channel_id.clone(), Default::default()),
        );
        let toggle = app.ui.widget(&cx, ids!(choose_sticker));
        assert!(toggle.visible());
        click(&mut app, &mut cx, toggle.clone(), None);
        assert!(app.ui.view(&cx, ids!(stickers)).visible());
        let Ok(Request::StickerPacks(rev)) = requests.try_recv() else {
            panic!("installed packs")
        };
        let packs = ["first", "second"].map(|name| napas_telegram::StickerPack {
            title: name.into(),
            short_name: name.into(),
        });
        deliver(
            &mut app,
            &mut cx,
            Response::StickerPacks(rev, Ok(packs.into())),
        );
        let Ok(Request::PackStickers(first, name)) = requests.try_recv() else {
            panic!("first pack")
        };
        assert_eq!(name, "first");
        // An empty pack should automatically advance without changing the revision.
        deliver(&mut app, &mut cx, Response::PackStickers(first, Ok(vec![])));
        let Ok(Request::PackStickers(auto_rev, name)) = requests.try_recv() else {
            panic!("automatically load the next pack")
        };
        assert_eq!(auto_rev, first);
        assert_eq!(name, "second");
        let next = app.ui.widget(&cx, ids!(pack_next));
        click(&mut app, &mut cx, next, None);
        let Ok(Request::PackStickers(second, name)) = requests.try_recv() else {
            panic!("second pack")
        };
        assert_eq!(name, "second");
        deliver(&mut app, &mut cx, Response::PackStickers(first, Ok(vec![])));
        assert_eq!(
            app.ui.label(&cx, ids!(sticker_info)).text(),
            "Загружаю набор…"
        );
        deliver(
            &mut app,
            &mut cx,
            Response::PackStickers(second, Ok(vec![])),
        );
        assert_eq!(
            app.ui.label(&cx, ids!(sticker_info)).text(),
            "Нет поддерживаемых стикеров"
        );
        click(&mut app, &mut cx, toggle, None);
        assert!(!app.ui.view(&cx, ids!(stickers)).visible());
        deliver(&mut app, &mut cx, Response::StickerPacks(rev, Ok(vec![])));
        assert!(!app.ui.view(&cx, ids!(stickers)).visible());
        assert!(
            !app.ui
                .portal_list(&cx, ids!(sticker_tiles))
                .item(&mut cx, 0, id!(StickerRow))
                .widget(&cx, ids!(sticker_a))
                .button(&cx, ids!(sticker_send))
                .is_empty()
        );

        let list = app.ui.portal_list(&cx, ids!(chat));
        for (index, template) in [id!(MessageRow), id!(LocalRow)].into_iter().enumerate() {
            let row = list.item(&mut cx, index, template);
            let lane = row.view(&cx, ids!(message_lane));
            let lane = lane.borrow().unwrap();
            assert_eq!(
                lane.layout.align.x,
                if template == id!(LocalRow) { 1.0 } else { 0.0 }
            );
            assert!(!row.widget(&cx, ids!(post_photo)).is_empty());
            assert!(!row.widget(&cx, ids!(post_link_title)).is_empty());
        }
        let initial: ChatMessage = UnifiedMessage {
            id: id("message:7"),
            channel: channel_id.clone(),
            author: peer.id,
            sent_at_unix_ms: 1,
            body: "Привет".into(),
            attachments: vec![],
        }
        .into();
        let read = ReadState {
            channel: channel_id.clone(),
            last_read_message: Some(initial.message.id.clone()),
            unread_count: Some(0),
            mention_count: 0,
        };
        deliver(
            &mut app,
            &mut cx,
            Response::Opened(revision, None, Ok((vec![initial.clone()], read.clone()))),
        );
        let mut refreshed = initial;
        refreshed.message.body = "[Фото]".into();
        deliver(
            &mut app,
            &mut cx,
            Response::Opened(revision, None, Ok((vec![refreshed], read.clone()))),
        );
        deliver(
            &mut app,
            &mut cx,
            Response::Opened(revision - 1, None, Ok((vec![], read.clone()))),
        );
        assert_eq!(app.chat.rows[0].message.body, "[Фото]");

        if draw_photo {
            // Drawing requests visible media, so keep it separate from the command sequence.
            cx.with_vm(|vm| vm.capture_errors());
            assert_draws(&mut app, &mut cx);
            return;
        }

        let mut preview = Vec::new();
        PngEncoder::new(&mut preview)
            .write_image(&[32, 64, 128, 255], 1, 1, ExtendedColorType::Rgba8)
            .unwrap();
        let original = app.chat.rows[0].message.id.clone();
        let preview_generation = app.chat.photo_generation;
        let item = list.item(&mut cx, 0, id!(MessageRow));
        app.chat.rows[0]
            .message
            .attachments
            .push(napas_core::model::UnifiedAttachment {
                id: id("spoiler:-77:photo"),
                filename: "photo.jpg".into(),
                url: String::new(),
                content_type: Some("image/jpeg".into()),
                size_bytes: 128,
            });
        let row_action = Some((list.widget_uid(), item.widget_uid()));
        let target_button = item.widget(&cx, ids!(reveal_media));
        click(&mut app, &mut cx, target_button, row_action);
        deliver(
            &mut app,
            &mut cx,
            Response::PostPreview(
                preview_generation,
                original.clone(),
                Some(-77),
                Some(crate::chat_worker::DecodedPostPreview {
                    image: telegram_media::image_buffer(&preview, 640),
                    link: None,
                    failed: None,
                }),
            ),
        );
        app.chat.rows[0].message.attachments[0].id = id("spoiler:-78:photo");
        let target_button = item.widget(&cx, ids!(post_photo_open));
        click(&mut app, &mut cx, target_button, row_action);
        assert!(!app.ui.view(&cx, ids!(lightbox)).visible());
        assert!(requests.try_recv().is_err());
        app.chat.rows[0].message.attachments[0].id = id("spoiler:-77:photo");
        let target_button = item.widget(&cx, ids!(post_photo_open));
        click(&mut app, &mut cx, target_button, row_action);
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::FullPhoto(_, _, _, Some(-77)))
        ));
        let close = app.ui.widget(&cx, ids!(lightbox_close));
        click(&mut app, &mut cx, close, None);
        app.chat.rows[0].message.attachments.clear();
        let page = app.chat.rows.clone();
        deliver(
            &mut app,
            &mut cx,
            Response::Opened(revision, None, Ok((page, read))),
        );
        // A late preview must preserve the reading position, even before
        // the next draw has refreshed PortalList's end-of-list state.
        list.set_tail_range(false);
        list.set_first_id_and_scroll(0, -78.0);
        deliver(
            &mut app,
            &mut cx,
            Response::PostPreview(
                preview_generation,
                original.clone(),
                None,
                Some(crate::chat_worker::DecodedPostPreview {
                    image: telegram_media::image_buffer(&preview, 640),
                    link: None,
                    failed: None,
                }),
            ),
        );
        assert_eq!((list.first_id(), list.scroll_position()), (0, -78.0));
        let item = list.item(&mut cx, 0, id!(MessageRow));
        // A recycled photo row must not request HD media for a sticker.
        app.chat.rows[0]
            .message
            .attachments
            .push(napas_core::model::UnifiedAttachment {
                id: id("sticker:-42"),
                filename: "sticker.webp".into(),
                url: String::new(),
                content_type: Some("image/webp".into()),
                size_bytes: 128,
            });
        let target_button = item.widget(&cx, ids!(post_photo_open));
        click(
            &mut app,
            &mut cx,
            target_button,
            Some((list.widget_uid(), item.widget_uid())),
        );
        assert!(!app.ui.view(&cx, ids!(lightbox)).visible());
        assert!(matches!(
            requests.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        app.chat.rows[0].message.attachments.clear();
        let target_button = item.widget(&cx, ids!(post_photo_open));
        click(
            &mut app,
            &mut cx,
            target_button,
            Some((list.widget_uid(), item.widget_uid())),
        );
        assert!(app.ui.view(&cx, ids!(lightbox)).visible());
        let Ok(Request::FullPhoto(photo_revision, channel, message, None)) = requests.try_recv()
        else {
            panic!("loads the full-size photo");
        };
        assert_eq!((channel, message), (channel_id.clone(), original.clone()));
        deliver(
            &mut app,
            &mut cx,
            Response::FullPhoto(
                photo_revision,
                Ok(telegram_media::image_buffer(&preview, 4096).unwrap()),
            ),
        );
        let close = app.ui.widget(&cx, ids!(lightbox_close));
        click(&mut app, &mut cx, close, None);
        assert!(!app.ui.view(&cx, ids!(lightbox)).visible());

        app.stage_attachment(
            &mut cx,
            crate::chat_worker::MediaDraft {
                extra: vec![],
                source: napas_telegram::MediaSource::Bytes([1, 2, 3].as_slice().into()),
                filename: "example.pdf".into(),
                size_bytes: 3,
                as_photo: false,
                can_send_as_photo: false,
            },
        );
        assert!(app.ui.view(&cx, ids!(attachment_draft)).visible());
        let bounds = Rect {
            pos: dvec2(0.0, 0.0),
            size: dvec2(900.0, 640.0),
        };
        app.show_message_menu(&mut cx, &original, dvec2(800.0, 500.0), bounds);
        let reply = app.ui.widget(&cx, ids!(menu_reply));
        click(&mut app, &mut cx, reply, None);
        app.ui
            .text_input(&cx, ids!(draft))
            .set_text(&mut cx, "Подпись");
        let clock = app.ui.widget(&cx, ids!(schedule_toggle));
        click(&mut app, &mut cx, clock.clone(), None);
        let later = app.ui.widget(&cx, ids!(schedule_submit));
        click(&mut app, &mut cx, later, None);
        let Ok(Request::Schedule(scheduled, Some(file), _)) = requests.try_recv() else {
            panic!("schedule file")
        };
        assert_eq!(scheduled.reply_to, Some(original.clone()));
        assert_eq!(file.filename, "example.pdf");
        deliver(
            &mut app,
            &mut cx,
            Response::Saved(
                scheduled.message.id,
                channel_id.clone(),
                Err("offline".into()),
            ),
        );
        assert!(app.ui.view(&cx, ids!(attachment_draft)).visible());
        click(&mut app, &mut cx, clock, None);
        let send_button = app.ui.widget(&cx, ids!(send));
        click(&mut app, &mut cx, send_button, None);
        let Ok(Request::SendMedia(row, draft)) = requests.try_recv() else {
            panic!("sends the attached file")
        };
        assert_eq!(row.reply_to, Some(original.clone()));
        assert_eq!(row.message.body, "Подпись");
        assert_eq!(row.message.attachments[0].size_bytes, 3);
        assert_eq!(draft.filename, "example.pdf");
        deliver(
            &mut app,
            &mut cx,
            Response::Saved(
                row.message.id,
                channel_id.clone(),
                Err("Тестовый сбой отправки".into()),
            ),
        );
        assert!(app.ui.view(&cx, ids!(attachment_draft)).visible());
        assert_eq!(app.ui.text_input(&cx, ids!(draft)).text(), "Подпись");
        let remove = app.ui.widget(&cx, ids!(attachment_remove));
        click(&mut app, &mut cx, remove, None);
        assert!(!app.ui.view(&cx, ids!(attachment_draft)).visible());

        let send_button = app.ui.widget(&cx, ids!(send));
        app.ui
            .text_input(&cx, ids!(draft))
            .set_text(&mut cx, "Ответ");
        // The legend sleeps now (UTC zone, a window around the current minute): the first
        // press only warns, the second sends anyway.
        let minute = (napas_discord::local::unix_millis() / 1000).rem_euclid(86_400) / 60;
        let at = |minute: i64| minute.rem_euclid(1440) as u16;
        let active = app.personas.active.clone();
        app.personas.set_zone(&active, Some("UTC")).unwrap();
        app.personas.set_sleep(&active, Some([at(minute - 60), at(minute + 60)])).unwrap();
        while let Ok(request) = requests.try_recv() {
            assert!(matches!(request, Request::SaveDraft(..)), "only the returned caption is stored");
        }
        click(&mut app, &mut cx, send_button.clone(), None);
        assert!(requests.try_recv().is_err(), "sending waits while the legend sleeps");
        assert!(app.chat.sleep_wake.is_some());
        click(&mut app, &mut cx, send_button, None);
        app.personas.set_zone(&active, None).unwrap();
        app.personas.set_sleep(&active, None).unwrap();
        let Ok(Request::Send(mut server)) = requests.try_recv() else {
            panic!("sends a Telegram draft")
        };
        let local = server.message.id.clone();
        assert!(local.remote.starts_with("local:"));
        server.message.id = id("message:8");
        deliver(
            &mut app,
            &mut cx,
            Response::Saved(local, channel_id.clone(), Ok(Some(server.clone()))),
        );
        deliver(
            &mut app,
            &mut cx,
            Response::Saved(
                server.message.id.clone(),
                channel_id.clone(),
                Ok(Some(server.clone())),
            ),
        );
        assert_eq!(app.chat.rows.len(), 2);
        assert_eq!(app.chat.rows[1], server);
        assert!(app.chat.pending.is_empty());
        let bounds = Rect {
            pos: dvec2(0.0, 0.0),
            size: dvec2(900.0, 640.0),
        };
        let cursor = dvec2(800.0, 500.0);
        while let Ok(request) = requests.try_recv() {
            assert!(matches!(request, Request::SaveDraft(..)), "the sent text leaves the stored draft");
        }
        app.show_message_menu(&mut cx, &server.message.id, cursor, bounds);
        let translate = app.ui.widget(&cx, ids!(menu_translate));
        assert!(translate.visible());
        click(&mut app, &mut cx, translate, None);
        let Ok(Request::Translate(rev, channel, message)) = requests.try_recv() else {
            panic!("translate")
        };
        assert_eq!(channel, channel_id);
        assert_eq!(message, server.message.id);
        deliver(
            &mut app,
            &mut cx,
            Response::Translation(rev, Ok("Привет".into())),
        );
        assert_eq!(app.ui.label(&cx, ids!(edit_history_body)).text(), "Привет");
        let close = app.ui.widget(&cx, ids!(close_edit_history));
        click(&mut app, &mut cx, close, None);
        deliver(
            &mut app,
            &mut cx,
            Response::Translation(rev, Ok("Поздний ответ".into())),
        );
        assert_eq!(app.ui.label(&cx, ids!(edit_history_body)).text(), "");
        assert_eq!(app.chat.rows[1], server);
        app.show_message_menu(&mut cx, &server.message.id, cursor, bounds);
        let pin = app.ui.widget(&cx, ids!(menu_pin));
        click(&mut app, &mut cx, pin, None);
        assert!(matches!(requests.try_recv(),
            Ok(Request::Pin { channel, message, notify: false })
                if channel == channel_id && message == server.message.id
        ));
        deliver(
            &mut app,
            &mut cx,
            Response::Pinned(revision - 1, channel_id.clone(), Some(server.clone())),
        );
        assert!(!app.ui.view(&cx, ids!(pinned_bar)).visible());
        deliver(
            &mut app,
            &mut cx,
            Response::Pinned(revision, channel_id.clone(), Some(server.clone())),
        );
        assert!(app.ui.view(&cx, ids!(pinned_bar)).visible());
        assert_eq!(app.ui.label(&cx, ids!(pinned_preview)).text(), "Ответ");
        let menu = app.ui.widget(&cx, ids!(dialog_options_toggle));
        let all = app.ui.widget(&cx, ids!(unpin_all));
        for _ in 0..2 {
            click(&mut app, &mut cx, menu.clone(), None);
            assert!(all.visible());
            click(&mut app, &mut cx, all.clone(), None);
            assert!(requests.try_recv().is_err());
            assert_eq!(all.text(), "Нажмите ещё раз");
            app.close_dialog_menu(&mut cx);
        }
        click(&mut app, &mut cx, menu, None);
        click(&mut app, &mut cx, all.clone(), None);
        click(&mut app, &mut cx, all, None);
        assert!(matches!(requests.try_recv(), Ok(Request::UnpinAll(id)) if id == channel_id));
        assert!(app.ui.view(&cx, ids!(pinned_bar)).visible());
        app.show_message_menu(&mut cx, &server.message.id, cursor, bounds);
        assert_eq!(app.ui.button(&cx, ids!(menu_pin)).text(), "Открепить");
        let unpin = app.ui.widget(&cx, ids!(pinned_unpin));
        click(&mut app, &mut cx, unpin, None);
        assert!(matches!(requests.try_recv(),
            Ok(Request::Unpin { channel, message })
                if channel == channel_id && message == server.message.id
        ));
        deliver(
            &mut app,
            &mut cx,
            Response::Pinned(revision, channel_id.clone(), None),
        );
        assert!(!app.ui.view(&cx, ids!(pinned_bar)).visible());

        app.show_message_menu(&mut cx, &server.message.id, cursor, bounds);
        // A channel with posting rights is a valid forwarding destination.
        deliver(
            &mut app,
            &mut cx,
            Response::TelegramDialogChanged(
                broadcast_id.clone(),
                napas_telegram::DialogState {
                    can_post: true,
                    ..Default::default()
                },
            ),
        );
        let forward = app.ui.widget(&cx, ids!(menu_forward));
        click(&mut app, &mut cx, forward, None);
        assert!(app.ui.view(&cx, ids!(forward_page)).visible());
        let dialogs = app.ui.portal_list(&cx, ids!(forward_dialogs));
        let target = dialogs.item(&mut cx, 0, id!(ForwardDialog));
        let target_button = target.widget(&cx, ids!(forward_to));
        click(
            &mut app,
            &mut cx,
            target_button,
            Some((dialogs.widget_uid(), target.widget_uid())),
        );
        assert!(requests.try_recv().is_err(), "picking a chat must not send");
        app.ui.text_input(&cx, ids!(forward_comment)).set_text(&mut cx, " Смотри ");
        let send = app.ui.widget(&cx, ids!(forward_send));
        click(&mut app, &mut cx, send.clone(), None);
        assert!(matches!(requests.try_recv(),
            Ok(Request::Forward { from_channel, messages, to_channels, comment, drop_author: false })
                if from_channel == channel_id && messages == [server.message.id.clone()]
                    && to_channels == [broadcast_id.clone()] && comment == "Смотри"
        ));
        assert!(!app.ui.view(&cx, ids!(forward_page)).visible());

        // «Выбрать» picks the message, the bar forwards every picked one.
        app.show_message_menu(&mut cx, &server.message.id, cursor, bounds);
        let select = app.ui.widget(&cx, ids!(menu_select));
        click(&mut app, &mut cx, select, None);
        assert!(app.ui.view(&cx, ids!(selection_bar)).visible());
        assert_eq!(app.ui.label(&cx, ids!(selection_count)).text(), "Выбрано: 1");
        let forward = app.ui.widget(&cx, ids!(selection_forward));
        click(&mut app, &mut cx, forward, None);
        assert!(app.ui.view(&cx, ids!(forward_page)).visible());
        let target = dialogs.item(&mut cx, 0, id!(ForwardDialog));
        let target_button = target.widget(&cx, ids!(forward_to));
        click(&mut app, &mut cx, target_button, Some((dialogs.widget_uid(), target.widget_uid())));
        click(&mut app, &mut cx, send, None);
        assert!(matches!(requests.try_recv(),
            Ok(Request::Forward { messages, .. }) if messages == [server.message.id.clone()]
        ));
        assert!(!app.ui.view(&cx, ids!(selection_bar)).visible(), "a forward ends the selection");

        deliver(
            &mut app,
            &mut cx,
            Response::TelegramDialogChanged(
                broadcast_id.clone(),
                napas_telegram::DialogState::default(),
            ),
        );

        app.show_message_menu(&mut cx, &server.message.id, cursor, bounds);
        assert!(app.ui.view(&cx, ids!(quick_reactions)).visible());
        let like = app.ui.widget(&cx, ids!(react_like));
        click(&mut app, &mut cx, like, None);
        assert!(!app.ui.view(&cx, ids!(quick_reactions)).visible());
        assert!(matches!(requests.try_recv(),
            Ok(Request::ToggleReaction { channel, message, emoji, add: true })
                if channel == channel_id && message == server.message.id && emoji == "👍"
        ));
        deliver(
            &mut app,
            &mut cx,
            Response::ReactionToggled(
                channel_id.clone(),
                server.message.id.clone(),
                Err("Реакция недоступна".into()),
            ),
        );
        assert!(app.chat.rows[1].reactions.is_empty());
        assert!(
            app.ui
                .label(&cx, ids!(status))
                .text()
                .contains("Реакция недоступна")
        );

        let reactions = vec![MessageReaction {
            emoji: "👍".into(),
            count: 3,
            chosen: true,
        }];
        deliver(
            &mut app,
            &mut cx,
            Response::ReactionsChanged(
                channel_id.clone(),
                server.message.id.clone(),
                reactions.clone(),
            ),
        );
        assert_eq!(app.chat.rows[1].reactions, reactions);
        let item = list.item(&mut cx, 1, id!(LocalRow));
        let strip = item.widget(&cx, ids!(reactions));
        let chip = {
            let mut strip = strip.borrow_mut::<ReactionStrip>().unwrap();
            strip.update(&mut cx, &reactions, true);
            strip.buttons[0].clone()
        };
        assert_eq!(chip.text(), "👍 3");
        {
            let mut strip = strip.borrow_mut::<ReactionStrip>().unwrap();
            let custom = MessageReaction { emoji: "custom:7".into(), count: 2, chosen: false };
            strip.update(&mut cx, &[custom, reactions[0].clone()], true);
            assert_eq!([0, 1].map(|n| strip.buttons[n].text()), ["2", "👍 3"], "a premium emoji is a picture, not text");
            strip.update(&mut cx, &reactions, true);
        }
        let chip = strip.borrow::<ReactionStrip>().unwrap().buttons[0].clone();
        click(
            &mut app,
            &mut cx,
            chip,
            Some((list.widget_uid(), item.widget_uid())),
        );
        assert!(matches!(requests.try_recv(),
            Ok(Request::ToggleReaction { channel, message, emoji, add: false })
                if channel == channel_id && message == server.message.id && emoji == "👍"
        ));
        deliver(
            &mut app,
            &mut cx,
            Response::ReactionToggled(
                channel_id.clone(),
                server.message.id.clone(),
                Ok(Vec::new()),
            ),
        );
        assert!(app.chat.rows[1].reactions.is_empty());

        server.deleted_at_ms = Some(20);
        deliver(
            &mut app,
            &mut cx,
            Response::Saved(
                server.message.id.clone(),
                channel_id.clone(),
                Ok(Some(server.clone())),
            ),
        );
        assert_eq!(app.chat.rows[1], server);
        assert!(app.chat.snapshot.recent_messages.contains(&server.message));
        for action in [
            ids!(menu_reply),
            ids!(menu_translate),
            ids!(menu_edit),
            ids!(menu_pin),
            ids!(menu_forward),
            ids!(react_like),
        ] {
            app.show_message_menu(&mut cx, &server.message.id, cursor, bounds);
            assert!(!app.ui.view(&cx, ids!(quick_reactions)).visible());
            let button = app.ui.widget(&cx, action);
            click(&mut app, &mut cx, button, None);
            assert!(!app.ui.view(&cx, ids!(compose_context)).visible());
            assert!(!app.ui.view(&cx, ids!(forward_page)).visible());
            assert!(requests.try_recv().is_err());
        }
        deliver(
            &mut app,
            &mut cx,
            Response::Saved(server.message.id, channel_id, Ok(None)),
        );
        assert_eq!(app.chat.rows.len(), 1);

        app.ui
            .text_input(&cx, ids!(draft))
            .set_text(&mut cx, "Черновик");
        let refreshed = Box::new(app.chat.snapshot.clone());
        deliver(&mut app, &mut cx, Response::Dialogs(refreshed));
        assert_eq!(app.ui.text_input(&cx, ids!(draft)).text(), "Черновик");
        assert_eq!(app.ui.label(&cx, ids!(channel_title)).text(), "Илья");
        assert_eq!(app.chat.rows.len(), 1);

        let list = app.ui.portal_list(&cx, ids!(chat));
        let scroll = |app: &mut App, cx: &mut Cx| {
            let actions = cx.capture_actions(|cx| {
                cx.widget_action(
                    list.widget_uid(),
                    makepad_widgets::portal_list::PortalListAction::Scroll,
                );
            });
            app.handle_event(cx, &Event::Actions(actions));
        };
        // Reaching the edge before the first network page finishes must not
        // require an extra wheel event after HistorySynced.
        list.set_first_id_and_scroll(0, 13.0);
        let edge = cx.capture_actions(|cx| {
            cx.widget_action(
                list.widget_uid(),
                makepad_widgets::portal_list::PortalListAction::ReachedStart,
            );
        });
        app.handle_event(&mut cx, &Event::Actions(edge));
        assert!(requests.try_recv().is_err());
        deliver(&mut app, &mut cx, Response::HistorySynced(revision));
        let Ok(Request::OlderHistory(page, peer, before)) = requests.try_recv() else {
            panic!("requests Telegram history before the first message");
        };
        assert_eq!(page, revision);
        assert_eq!(peer, app.chat.rows[0].message.channel);
        assert_eq!(before, app.chat.rows[0].message.id);
        scroll(&mut app, &mut cx);
        assert!(matches!(
            requests.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));

        let existing = app.chat.rows[0].clone();
        let mut older = existing.clone();
        older.message.id = id("message:6");
        older.message.sent_at_unix_ms -= 1;
        deliver(
            &mut app,
            &mut cx,
            Response::OlderHistory(
                revision - 1,
                before.clone(),
                Ok((vec![older.clone()], false)),
            ),
        );
        assert_eq!(app.chat.rows, vec![existing.clone()]);
        deliver(
            &mut app,
            &mut cx,
            Response::OlderHistory(
                revision,
                before,
                Ok((vec![older.clone(), older.clone(), existing.clone()], false)),
            ),
        );
        assert_eq!(app.chat.rows, vec![older, existing]);
        assert_eq!(list.first_id(), 1);
        // The first row loses its 8 px edge inset and 3 px group gap.
        assert_eq!(list.scroll_position(), 24.0);
        deliver(
            &mut app,
            &mut cx,
            Response::PostPreview(
                preview_generation,
                original.clone(),
                None,
                Some(crate::chat_worker::DecodedPostPreview {
                    image: telegram_media::image_buffer(&preview, 640),
                    link: None,
                    failed: None,
                }),
            ),
        );
        assert_eq!((list.first_id(), list.scroll_position()), (1, 24.0));
        scroll(&mut app, &mut cx);
        assert!(matches!(
            requests.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));

        let update = UnifiedMessage {
            id: id("message:9"),
            channel: broadcast_id.clone(),
            author: broadcast_id.clone(),
            sent_at_unix_ms: 2,
            body: "Последняя новость".into(),
            attachments: vec![],
        };
        deliver(
            &mut app,
            &mut cx,
            Response::DialogPreview(broadcast_id.clone(), Some(update.clone())),
        );
        assert!(app.chat.snapshot.recent_messages.contains(&update));
        let nav = app.ui.portal_list(&cx, ids!(nav_list));
        let first = nav.item(&mut cx, 0, id!(DialogRow));
        let target_button = first.widget(&cx, ids!(nav_pick));
        click(
            &mut app,
            &mut cx,
            target_button,
            Some((nav.widget_uid(), first.widget_uid())),
        );
        let Ok(Request::Open(revision, selected, None, _)) = requests.try_recv() else {
            panic!("opens the destination chat");
        };
        assert_eq!(selected, broadcast_id);
        // The chat left behind keeps its unsent text in the cloud.
        assert!(matches!(requests.try_recv(),
            Ok(Request::SaveDraft(channel, text)) if channel.remote == "2" && text == "Черновик"));
        assert_eq!(app.ui.label(&cx, ids!(channel_title)).text(), "Новости");
        assert!(!app.ui.view(&cx, ids!(composer)).visible());
        assert!(app.ui.view(&cx, ids!(read_only_bar)).visible());
        deliver(
            &mut app,
            &mut cx,
            Response::TelegramDialogChanged(
                broadcast_id.clone(),
                napas_telegram::DialogState {
                    can_post: true,
                    ..Default::default()
                },
            ),
        );
        assert!(app.ui.view(&cx, ids!(composer)).visible());
        deliver(
            &mut app,
            &mut cx,
            Response::Pinned(revision, broadcast_id.clone(), Some(update.clone().into())),
        );
        let jump = app.ui.widget(&cx, ids!(pinned_jump));
        click(&mut app, &mut cx, jump, None);
        assert!(matches!(requests.try_recv(),
            Ok(Request::Open(page, channel, Some(message), _))
                if page > revision && channel == broadcast_id && message == update.id
        ));
        let thread = id("-1000000000042:topic:17");
        app.chat.snapshot.channels.push(UnifiedChannel {
            id: thread.clone(),
            parent: Some(broadcast_id.clone()),
            guild: None,
            name: "Комментарии".into(),
            kind: ChannelKind::Thread,
            participants: vec![],
            position: None,
            topic: None,
        });
        app.chat.rows.push(update.clone().into());
        deliver(&mut app, &mut cx, Response::CommentsOpened(thread.clone(), update.id.clone()));
        assert!(matches!(requests.try_recv(), Ok(Request::Open(_, peer, None, _)) if peer == thread));
        let post = app.ui.widget(&cx, ids!(comment_post));
        assert!(post.visible());
        assert!(post.text().contains("Последняя новость"), "{}", post.text());
        click(&mut app, &mut cx, post.clone(), None);
        assert!(matches!(requests.try_recv(), Ok(Request::Open(_, peer, Some(target), _))
            if peer == broadcast_id && target == update.id));
        assert!(!post.visible());
        let options = app.ui.widget(&cx, ids!(dialog_options_toggle));
        click(&mut app, &mut cx, options.clone(), None);
        let remove = app.ui.widget(&cx, ids!(remove_dialog));
        assert_eq!(remove.text(), "Покинуть канал");
        click(&mut app, &mut cx, remove.clone(), None);
        assert_eq!(remove.text(), "Нажмите ещё раз");
        assert!(requests.try_recv().is_err());
        // Closing the menu forgets the first click.
        app.close_dialog_menu(&mut cx);
        click(&mut app, &mut cx, options.clone(), None);
        click(&mut app, &mut cx, remove.clone(), None);
        assert!(requests.try_recv().is_err());
        click(&mut app, &mut cx, remove.clone(), None);
        assert!(
            matches!(requests.try_recv(), Ok(Request::DeleteDialog(channel)) if channel == broadcast_id)
        );
        assert_eq!(app.ui.label(&cx, ids!(channel_title)).text(), "Новости");
        let saved = app.ui.widget(&cx, ids!(saved_messages));
        click(&mut app, &mut cx, saved, None);
        assert!(
            matches!(requests.try_recv(), Ok(Request::Open(_, channel, None, _)) if channel == id("1"))
        );
        assert_eq!(app.ui.label(&cx, ids!(channel_title)).text(), "Избранное");
        deliver(
            &mut app,
            &mut cx,
            Response::DialogRemoved(broadcast_id.clone()),
        );
        assert_eq!(app.ui.label(&cx, ids!(channel_title)).text(), "Избранное");
        assert!(
            !app.chat
                .snapshot
                .channels
                .iter()
                .any(|item| item.id == broadcast_id)
        );
        click(&mut app, &mut cx, options, None);
        assert!(!remove.visible());
        app.close_dialog_menu(&mut cx);

        let logout = app.ui.widget(&cx, ids!(telegram_logout));
        click(&mut app, &mut cx, logout, None);
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::Telegram(TelegramCommand::Logout))
        ));
        let back = app.ui.widget(&cx, ids!(telegram_back));
        click(&mut app, &mut cx, back, None);
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::Select(Service::Discord))
        ));
        assert!(!app.ui.view(&cx, ids!(telegram_screen)).visible());
        assert_eq!(app.ui.button(&cx, ids!(discord_service)).text(), "Discord");
    }

    #[test]
    fn fixture_ui_round_trips_through_the_chat_worker() {
        let directory = tempfile::tempdir().unwrap();
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        let (sender, worker) =
            chat_worker::start_at(app.chat.incoming.sender(), directory.path().into());
        app.chat.outgoing = Some(sender);
        wait_for(&mut app, &mut cx, |app, _cx| app.chat.rows.len() == 2);
        assert_eq!(app.ui.label(&cx, ids!(channel_title)).text(), "Илья");
        cx.with_vm(|vm| vm.capture_errors());
        assert_draws(&mut app, &mut cx);
        // Shown by itself: still unread until the user opens it.
        assert_eq!(app.chat.snapshot.read_states[0].mention_count, 1);
        let channel = app.chat.channel.clone().unwrap();
        app.open_chat(&mut cx, channel, None);
        wait_for(&mut app, &mut cx, |app, _cx| app.chat.snapshot.read_states[0].mention_count == 0);
        let original = app.chat.rows[0].message.id.clone();
        assert_eq!(app.chat.snapshot.read_states[0].unread_count, Some(0));
        let chat = app.ui.portal_list(&cx, ids!(chat));
        let incoming = chat.item(&mut cx, 0, id!(MessageRow));
        assert!(incoming.widget(&cx, ids!(actions)).is_empty());
        assert!(!incoming.view(&cx, ids!(author_header)).visible());
        let bounds = Rect {
            pos: dvec2(0.0, 0.0),
            size: dvec2(900.0, 640.0),
        };
        let cursor = dvec2(880.0, 620.0);
        app.show_message_menu(&mut cx, &original, cursor, bounds);
        assert!(app.ui.view(&cx, ids!(message_menu)).visible());
        assert_eq!(
            app.ui
                .view(&cx, ids!(message_menu))
                .borrow()
                .unwrap()
                .walk
                .abs_pos,
            Some(dvec2(668.0, 460.0))
        );
        assert!(!app.ui.button(&cx, ids!(menu_edit)).visible());
        assert!(!app.ui.button(&cx, ids!(menu_delete)).visible());
        let reply = app.ui.widget(&cx, ids!(menu_reply));
        click(&mut app, &mut cx, reply, None);
        assert!(!app.ui.view(&cx, ids!(message_menu)).visible());
        assert!(app.ui.view(&cx, ids!(compose_context)).visible());

        change_input(&mut app, &mut cx, ids!(draft), "проверочное сообщение");
        // Only other people's typing is shown.
        assert!(!app.ui.view(&cx, ids!(typing_indicator)).visible());
        let send = app.ui.widget(&cx, ids!(send));
        click(&mut app, &mut cx, send.clone(), None);
        assert!(!app.ui.view(&cx, ids!(typing_indicator)).visible());
        let pending = app.chat.rows.last().unwrap();
        let id = pending.message.id.clone();
        assert_eq!(pending.message.author, app.chat.snapshot.users[0].id);
        assert_eq!(pending.reply_to.as_ref(), Some(&original));
        wait_for(&mut app, &mut cx, |app, _cx| {
            !app.chat.pending.contains_key(&id)
        });
        assert!(
            app.chat
                .rows
                .last()
                .unwrap()
                .reply_preview
                .as_deref()
                .unwrap()
                .contains("спектр")
        );

        let sent = chat.item(&mut cx, 2, id!(LocalRow));
        assert!(sent.widget(&cx, ids!(actions)).is_empty());
        assert!(sent.widget(&cx, ids!(author_header)).is_empty());
        app.show_message_menu(&mut cx, &id, cursor, bounds);
        assert!(app.ui.button(&cx, ids!(menu_edit)).visible());
        assert!(app.ui.button(&cx, ids!(menu_delete)).visible());
        let edit = app.ui.widget(&cx, ids!(menu_edit));
        click(&mut app, &mut cx, edit, None);
        app.ui
            .text_input(&cx, ids!(draft))
            .set_text(&mut cx, "обновлённый текст");
        click(&mut app, &mut cx, send, None);
        wait_for(&mut app, &mut cx, |app, _cx| {
            app.chat
                .rows
                .last()
                .is_some_and(|row| row.edited_at_ms.is_some())
        });
        assert_eq!(
            app.chat.rows.last().unwrap().message.body,
            "обновлённый текст"
        );
        app.show_message_menu(&mut cx, &id, cursor, bounds);
        assert!(app.ui.button(&cx, ids!(menu_history)).visible());
        let history = app.ui.widget(&cx, ids!(menu_history));
        click(&mut app, &mut cx, history, None);
        wait_for(&mut app, &mut cx, |app, _cx| {
            app.ui
                .label(_cx, ids!(edit_history_body))
                .text()
                .contains("проверочное сообщение")
        });
        assert!(app.ui.view(&cx, ids!(edit_history)).visible());
        let close = app.ui.widget(&cx, ids!(close_edit_history));
        click(&mut app, &mut cx, close, None);
        assert!(!app.ui.view(&cx, ids!(edit_history)).visible());

        change_input(&mut app, &mut cx, ids!(search), "обновлённый текст");
        wait_for(&mut app, &mut cx, |app, _cx| app.chat.hits.len() == 1);
        assert_eq!(app.chat.hits[0].id, id);
        let result = chat.item(&mut cx, 0, id!(SearchRow));
        let target_button = result.widget(&cx, ids!(result));
        click(
            &mut app,
            &mut cx,
            target_button,
            Some((chat.widget_uid(), result.widget_uid())),
        );
        wait_for(&mut app, &mut cx, |app, _cx| app.chat.rows.len() == 3);
        let sent = chat.item(&mut cx, 2, id!(LocalRow));
        let target_button = sent.widget(&cx, ids!(original));
        click(
            &mut app,
            &mut cx,
            target_button,
            Some((chat.widget_uid(), sent.widget_uid())),
        );
        wait_for(&mut app, &mut cx, |app, _cx| {
            app.chat
                .rows
                .last()
                .is_some_and(|row| row.message.id == original)
        });
        let channel = app.chat.channel.clone().unwrap();
        app.open_chat(&mut cx, channel, None);
        wait_for(&mut app, &mut cx, |app, _cx| app.chat.rows.len() == 3);

        app.show_message_menu(&mut cx, &id, cursor, bounds);
        let delete = app.ui.widget(&cx, ids!(menu_delete));
        click(&mut app, &mut cx, delete, None);
        wait_for(&mut app, &mut cx, |app, _cx| app.chat.rows.len() == 2);
        assert!(
            app.chat
                .snapshot
                .recent_messages
                .iter()
                .all(|message| message.id != id)
        );

        let guilds = app.ui.widget(&cx, ids!(guild_tab));
        click(&mut app, &mut cx, guilds, None);
        let nav = app.ui.portal_list(&cx, ids!(nav_list));
        let folder = nav.item(&mut cx, 0, id!(NavRow));
        for _ in 0..2 {
            let target_button = folder.widget(&cx, ids!(nav_pick));
            click(
                &mut app,
                &mut cx,
                target_button,
                Some((nav.widget_uid(), folder.widget_uid())),
            );
        }
        let guild = nav.item(&mut cx, 2, id!(NavRow));
        let target_button = guild.widget(&cx, ids!(nav_pick));
        click(
            &mut app,
            &mut cx,
            target_button,
            Some((nav.widget_uid(), guild.widget_uid())),
        );
        wait_for(&mut app, &mut cx, |app, _cx| {
            app.ui.label(_cx, ids!(channel_title)).text() == "ideas"
        });
        let groups = app.ui.widget(&cx, ids!(group_tab));
        click(&mut app, &mut cx, groups, None);
        assert_eq!(app.ui.label(&cx, ids!(channel_title)).text(), "Дизайн");
        let friends = app.ui.widget(&cx, ids!(friend_tab));
        click(&mut app, &mut cx, friends, None);
        assert_eq!(app.ui.label(&cx, ids!(channel_title)).text(), "Друзья");

        drop(app);
        worker.join().unwrap();
        let store = StorageEngine::open(directory.path(), 0).unwrap();
        assert!(store.search("обновлённый текст", 5).unwrap().is_empty());
        assert!(store.chat_message(&id).unwrap().is_none());
        assert_eq!(
            store
                .read_client_state(&ServiceId("discord".into()))
                .unwrap()
                .read_states[0]
                .unread_count,
            Some(0)
        );
        assert_eq!(
            store
                .read_snapshot(|snapshot| snapshot.recent_messages.len())
                .unwrap(),
            Some(2)
        );
    }

    #[test]
    fn message_renderer_hides_standalone_spoilers_and_preserves_discord_markup() {
        use napas_core::markdown;
        use std::collections::HashSet;

        let source = "**жирный** *курсив* ~~зачёркнутый~~ <t:60:t> [ссылка](https://example.test)\n\n||секрет||\n\n> цитата\n\n```rs\nlet x = 1;\n```";
        let hidden = markdown::render(source, &HashSet::new(), 120);
        for part in [
            "<strong>жирный</strong>",
            "<em>курсив</em>",
            "<del>зачёркнутый</del>",
            "00:01 UTC",
            "https://example.test",
            "napas-spoiler:0",
            "<blockquote>",
            "<pre>",
        ] {
            assert!(hidden.contains(part), "Missing {part}: {hidden}");
        }
        assert!(!hidden.contains("секрет"));
        let revealed = markdown::render(source, &HashSet::from([0]), 120);
        assert!(revealed.contains("секрет"));
    }
}

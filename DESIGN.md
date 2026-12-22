# Napas design tokens

The look of `crates/napas-client` in one place. The values live at the top of the
`script_mod!` in `crates/napas-client/src/lib.rs`; new widgets take them from there
instead of inventing their own.

## Skins

Four skins, switched in Настройки → Оформление and saved in `skin` next to `vault.bin`
(with an optional third word for weather: `snow` or `rain`, drawn on the wallpaper under
the glass): dark glass (default), «Обычный» (`plain`: the glass palette as flat panels with
a hairline, no wallpaper, blur or gloss), the 90s (Windows 95: grey `#c0c0c0`, navy title, bevelled
square buttons, white sunken fields, yellow tooltip bubbles) and Windows 7 (sky
wallpaper under frosted Aero panels, glossy split buttons, Explorer selection, Messenger
bubbles). The 90s and Windows 7 draw with the installed Tahoma / Segoe UI (never shipped;
Inter when missing) via `skin::install_font`. `skin.rs` holds the
choice; the script reads it through `#(skin::color(glass, retro))` / `#(skin::pick(..))`,
and shaders branch on `retro: uniform(RETRO)` / `aero: uniform(AERO)` with the `Retro` / `Aero` helpers.
Each skin has a dark and a light mode (Тёмная / Светлая, saved as `"<skin> <dark|light>"`):
palette and shader colours come from `skin::color(gd, gl, rd, rl, ad, al)` / `skin::rgba(..)`,
named `G_*` / `R_*` / `A_*` for shader art. Inside a `pixel: fn` or helper fn never use those constants: Makepad caches a shader by its code, so a baked value keeps the first mode after a live switch. Write `mix(#light, #dark, self.dark)` with `dark: uniform(DARK)` (helpers take a `dark` argument). Switching re-runs the script (`request_style_reload`), so the UI restyles in place.
A new widget with its own colour or `pixel: fn` gives the 90s and Windows 7 values too; runtime
colours in Rust use `crate::skin::color`.

## Colours

Named constants (`let C_* = #...`) in `lib.rs`. Controls and labels use only
these; shader art (background glow, glass, drawn glyphs) and translucent
overlays (hover, shadows) keep their own values.

| Token | Value | Use |
|---|---|---|
| `C_BG` | `#10131f` | window clear colour |
| `C_PANEL` | `#0e1722` | side panels, rail |
| `C_SURFACE` | `#1f2c3c` | cards, menus, popovers |
| `C_SURFACE_RAISED` | `#263c51` | raised glass, quick reactions |
| `C_SURFACE_HIGH` | `#33475c` | date chips, badges |
| `C_LINE` | `#263444` | dividers, borders |
| `C_CONTROL` / `_HOVER` / `_DOWN` | `#24364a` / `#2d4258` / `#1b2938` | neutral buttons |
| `C_SELECTED_TOP` / `_BOTTOM` | `#2f4e70` / `#263f5c` | selected tab or row |
| `C_TEXT` | `#e8eff8` | primary text |
| `C_TEXT_BRIGHT` | `#ffffff` | text on accent fills, counters |
| `C_TEXT_2` | `#9caac2` | secondary text, previews |
| `C_TEXT_3` | `#6f7f94` | disabled, hints |
| `C_ICON` | `#b8c6d8` | icons |
| `C_ACCENT` | `#85c7ff` | focus, links pressed |
| `C_ACCENT_TEXT` | `#a6d6ff` | links, quote authors |
| `C_PRIMARY` / `_HOVER` / `_DOWN` | `#2b75b8` / `#489aec` / `#235f96` | primary buttons, toggles; white text on it needs 4.5:1 |
| `C_DANGER` / `_HOVER` | `#ffb0aa` / `#ffd5d1` | delete, kick |

Sender names take one of seven stable colours, picked by hashing the author id
(`author_color` in `chat_ui/rows.rs`).

## Type

Font: IBM Plex Sans from Makepad's theme (`theme.font_regular`,
`theme.font_bold`, which is SemiBold). Hierarchy comes from weight and colour
first, size second.

| Size | Role |
|---|---|
| 9.5 | caption: time, badges, "ред.", rail labels |
| 10.5 | secondary: previews, subtitles, quotes, section captions |
| 11.5 | body: messages, chat titles in the list, sender names, menu items |
| 13 | title: open chat, card titles, the Napas wordmark |
| 17 | heading: sign-in screens |
| 26 | hero: the home page title |

Emoji (reactions, the emoji grid, stickers) keep their own sizes.

## Spacing

Multiples of 4: `4 8 12 16 20 24 32`. Only 1–2 px hairlines fall outside it.

- Messages from one sender: 4 px apart; between senders: 10 px. Bubble padding 11 × 8 (Telegram's `msgPadding`).
- Panel padding: 8–16.

## Corner radii

Drawn radius, whatever the parameter is called:

| Radius | Use |
|---|---|
| 6 | small: chips, quotes, the account badge, grouped bubble corners |
| 10 | controls: buttons, menu items, tabs, list rows, media cards |
| 14 | message bubbles (6 on the grouped corner) |
| 8 | bare photos; 4 under a caption |
| 16 | surfaces: menus, cards, dialogs |
| full | pills and circles: avatars, badges, reaction chips, the top tabs |

The parameter is not always the drawn radius. `Sdf2d.box` and `box_all` draw
twice the radius they are given, so:

| Parameter | Drawn radius | Value for 6 / 10 / 16 / full |
|---|---|---|
| `corner` on `GlassIsland`, `GlassCapsule`, `ModuleCard`, `SelectorButton` and kin | `(corner - 1) / 2` | 13 / 21 / 33 / 99 |
| `left_corner` / `right_corner` on bubbles | `2 × value` | 3 / 5 / 8 / – |
| `border_radius` on `RoundedView` | `2 × value` | 3 / 5 / 8 / 99 |
| `border_radius` on `Button`, `corner_radius` on `LensedRoundedView` | as given | 6 / 10 / 16 / 99 |

## Icons

- UI icons: Lucide SVGs in `crates/napas-client/resources/icons/` (ISC), drawn
  through `draw_icon`. 14 px in round buttons, 16 px in menus and the rail.
- Service logos: Simple Icons (CC0) `discord.svg`, `telegram.svg`.
- No Unicode symbols as icons: glyphs outside IBM Plex fall back to whatever
  font Windows has and draw misaligned.

## Glass

Liquid Glass in the iOS 26 style. `NapasMaterial.backdrop` is the wallpaper:
a sky gradient crossed by two wide soft ribbons (blue, teal) with a lit
crest. In the dark mode the sky is navy, never near black, and the ribbons
stay close to it: a black gap between bright ribbons looks dirty.
It is built from sines, so it covers any window size. `GlassIsland`
samples that wallpaper with a lens at the edges, mostly letting it through
(tint about 0.3). The rim is bright white and catches light at the top-left
and bottom-right. The sidebar and conversation are separate islands with a
10 px gap and 49 px corners; strips inside them use `C_PANEL_BG`, which is
clear in the glass skin. `FrostedSurface` (a `LensedRoundedView`) blurs
what the window really drew, with Makepad's lens, rim and glint. It is used
for popovers over content (message menu, quick reactions); tint `C_SURFACE`
at 0.5 keeps text readable.

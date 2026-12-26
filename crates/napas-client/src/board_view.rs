//! The canvas of the board: draws a [`Board`] with pan and zoom, and turns gestures into changes
//! of it. Saving, editing a note's text and opening a chat are the owner's, see [`BoardAction`].
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use makepad_widgets::{
    makepad_draw::{
        DrawVector,
        shader::draw_text::TextOverflow,
        text::{fonts::Fonts, layouter::LaidoutText},
        vector::{LineCap, LineJoin},
    },
    *,
};
use napas_core::{
    board::{Board, CARD_WIDTH, Card, Confidence, Content, Link},
    board_graph::{Place, snapped},
    entities::Kind,
};

use crate::skin;

const PADDING: f64 = 12.0;
const AVATAR: f64 = 36.0;
const HANDLE: f64 = 6.0;
const MIN_ZOOM: f64 = 0.25;
const MAX_ZOOM: f64 = 2.5;
const GRID: f64 = 28.0;
/// A press that travels less stays a click.
const DRAG_START: f64 = 4.0;

/// Kinds of [`DrawBoardCard`], as its shader reads them.
const NOTE: f32 = 0.0;
const CARD: f32 = 1.0;
const ROUND: f32 = 2.0;
const ZONE: f32 = 3.0;
const PILL: f32 = 4.0;
const DOT: f32 = 5.0;
/// The strip an area is held by, and its corner for resizing.
const ZONE_TITLE: f64 = 30.0;
const ZONE_CORNER: f64 = 18.0;
/// The widest text of a line's label, and more than the height of a label.
const LABEL_WIDTH: f64 = 200.0;
const LABEL_ROOM: f64 = 40.0;
/// The icon in the round badge of an entity or a file. Each one drawn is a draw call of its own, so
/// a canvas zoomed out further than this, with hundreds of cards in sight, goes without them.
const ICON: f64 = 20.0;
const ICON_ZOOM: f64 = 0.4;
/// The highest a picture on a card gets.
const PICTURE_HEIGHT: f64 = 320.0;
/// How far the «обновилось» badge stands out over its card.
const BADGE: f64 = 14.0;
/// How much of its colour a text or an icon of a dimmed card keeps.
const FAINT: f32 = 0.7;
/// The map of the whole board, for boards of more than so many cards.
const MAP_CARDS: usize = 15;
const MAP: Vec2d = Vec2d { x: 180.0, y: 120.0 };

/// What the colours of cards, lines and areas mean; the index is what the board keeps.
pub(crate) const COLORS: [&str; 6] = ["Без цвета", "Важное", "Гипотеза", "Проверено", "Синий", "Фиолетовый"];

fn tint(color: u8) -> Option<Vec4f> {
    Some(match color {
        1 => skin::color(0xff7a7a, 0xd63c3c, 0xff6060, 0xc00000, 0xff7a7a, 0xd63c3c),
        2 => skin::color(0xffc857, 0xb87400, 0xffd040, 0x806000, 0xffc857, 0xb87400),
        3 => skin::color(0x6fd694, 0x238a4b, 0x40e080, 0x008000, 0x6fd694, 0x238a4b),
        4 => skin::color(0x85c7ff, 0x3b7de0, 0x40c0ff, 0x000080, 0x85c7ff, 0x2f6fc4),
        5 => skin::color(0xc3a0ff, 0x7b4fd0, 0xd080ff, 0x800080, 0xc3a0ff, 0x7b4fd0),
        _ => return None,
    })
}

/// What is chosen: cards, or one line, or one area.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Selection {
    pub(crate) cards: Vec<u64>,
    pub(crate) link: Option<(u64, u64)>,
    pub(crate) zone: Option<u64>,
}

impl Selection {
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn cards(cards: Vec<u64>) -> Self {
        Self { cards, ..Self::default() }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum BoardAction {
    #[default]
    None,
    /// A finished gesture changed the board: save it.
    Changed,
    /// The canvas was clicked: a text being edited is finished.
    Pressed,
    Selected,
    Zoomed,
    /// Open the text of this note, or the description of this entity.
    Edit(u64),
    /// Write on the chosen line or area.
    Name,
    /// Go to where this card came from.
    Open(u64),
    /// A right click, at a point of the window and of the canvas.
    Menu { at: Vec2d, canvas: Vec2d, target: Target },
}

/// What a right click was on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Target {
    Canvas,
    Card(u64),
    Link(u64, u64),
    Zone(u64),
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawBoardCard {
    #[deref]
    draw_super: DrawQuad,
    #[live]
    kind: f32,
    #[live]
    selected: f32,
    #[live]
    corner: f32,
    /// 1 for a card a filter leaves out.
    #[live]
    dim: f32,
    /// The colour given to it; no alpha means none.
    #[live]
    tint: Vec4f,
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawBoardPhoto {
    #[deref]
    draw_super: DrawQuad,
    /// 1 for a whole picture, 0 for the round photo of a person.
    #[live]
    square: f32,
    #[live]
    dim: f32,
}

#[derive(Script, ScriptHook)]
#[repr(C)]
pub struct DrawBoardGrid {
    #[deref]
    draw_super: DrawQuad,
    /// The first dot's place in the canvas's own pixels, and the distance between dots.
    #[live]
    offset_x: f32,
    #[live]
    offset_y: f32,
    #[live]
    step: f32,
}

/// Where the canvas lies on the screen: `screen = origin + canvas * zoom`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct View {
    origin: Vec2d,
    zoom: f64,
}

impl View {
    fn to_screen(self, canvas: Vec2d) -> Vec2d {
        self.origin + canvas * self.zoom
    }

    fn to_canvas(self, screen: Vec2d) -> Vec2d {
        (screen - self.origin) / self.zoom
    }

    fn rect_to_screen(self, rect: Rect) -> Rect {
        Rect { pos: self.to_screen(rect.pos), size: rect.size * self.zoom }
    }

    /// Zooms with the canvas point under `screen` staying there.
    fn zoomed(self, screen: Vec2d, factor: f64) -> Self {
        let zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        Self { origin: screen - self.to_canvas(screen) * zoom, zoom }
    }

    /// The view that shows all of `bounds` in a window of `size`, never enlarged. A tall window
    /// keeps its ends free for the buttons over the canvas.
    fn fitting(bounds: Rect, size: Vec2d) -> Self {
        let (top, bottom) = if size.y > 480.0 { (150.0, 40.0) } else { (0.0, 0.0) };
        let whole = size;
        let size = dvec2(whole.x, whole.y - top - bottom);
        let room = |window: f64, content: f64| (window - 80.0).max(1.0) / content.max(1.0);
        let zoom = room(size.x, bounds.size.x).min(room(size.y, bounds.size.y)).clamp(MIN_ZOOM, 1.0);
        Self { origin: dvec2(whole.x * 0.5, top + size.y * 0.5) - (bounds.pos + bounds.size * 0.5) * zoom, zoom }
    }
}

/// The middle of the right edge, where a new line is pulled from.
fn handle(card: Rect) -> Vec2d {
    dvec2(card.pos.x + card.size.x, card.pos.y + card.size.y * 0.5)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Body,
    Handle,
    /// The right edge, which sets the width.
    Edge,
}

/// The topmost card at `point`, and the part of it that was met. `cards` are in drawing order.
fn hit(cards: &[(u64, Rect)], point: Vec2d, reach: f64, edge: f64) -> Option<(u64, Part)> {
    cards.iter().rev().find_map(|&(id, rect)| {
        let level = (rect.pos.y..=rect.pos.y + rect.size.y).contains(&point.y);
        if (handle(rect) - point).length() <= reach {
            Some((id, Part::Handle))
        } else if level && (rect.pos.x + rect.size.x - point.x).abs() <= edge {
            Some((id, Part::Edge))
        } else {
            rect.contains(point).then_some((id, Part::Body))
        }
    })
}

/// How the map shows `all` inside of `frame`. Unlike [`View::fitting`] it may be of any scale.
fn mapped(all: Rect, frame: Rect) -> View {
    let zoom = ((frame.size.x - 16.0) / all.size.x.max(1.0)).min((frame.size.y - 16.0) / all.size.y.max(1.0));
    View { origin: frame.pos + frame.size * 0.5 - (all.pos + all.size * 0.5) * zoom, zoom }
}

/// The part of `a` inside of `b`, which overlap.
fn within(a: Rect, b: Rect) -> Rect {
    let pos = dvec2(a.pos.x.max(b.pos.x), a.pos.y.max(b.pos.y));
    let end = dvec2((a.pos.x + a.size.x).min(b.pos.x + b.size.x), (a.pos.y + a.size.y).min(b.pos.y + b.size.y));
    Rect { pos, size: end - pos }
}

/// The size of a picture on a card with `width` of room, never enlarged.
fn picture_size(picture: Vec2d, width: f64) -> Vec2d {
    picture * (width / picture.x).min(PICTURE_HEIGHT / picture.y).min(1.0)
}

/// How far to move things so that the one at `from` lands on the grid.
fn snapped_by(from: Vec2d, by: Vec2d) -> Vec2d {
    dvec2(snapped(from.x + by.x) - from.x, snapped(from.y + by.y) - from.y)
}

/// Same as `chat_ui::rows::file_size`, which is private to the chat.
fn file_size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} Б"),
        1024..1_048_576 => format!("{:.1} КиБ", bytes as f64 / 1024.0),
        _ => format!("{:.1} МиБ", bytes as f64 / 1_048_576.0),
    }
}

/// The line between two cards, from the sides that face each other: control points on the screen.
fn joint(from: Rect, to: Rect, zoom: f64) -> [Vec2d; 4] {
    let side = |rect: Rect, x: f64, y: f64| rect.pos + rect.size * dvec2(x, y);
    let beside = from.pos.x + from.size.x <= to.pos.x || to.pos.x + to.size.x <= from.pos.x;
    if beside {
        let forward = from.pos.x <= to.pos.x;
        let (start, end) = if forward { (handle(from), side(to, 0.0, 0.5)) } else { (side(from, 0.0, 0.5), handle(to)) };
        curve(start, end, zoom)
    } else {
        // One under the other.
        let down = side(from, 0.5, 0.5).y <= side(to, 0.5, 0.5).y;
        let (start, end) = if down { (side(from, 0.5, 1.0), side(to, 0.5, 0.0)) } else { (side(from, 0.5, 0.0), side(to, 0.5, 1.0)) };
        let bend = dvec2(0.0, (end.y - start.y) * 0.5);
        [start, start + bend, end - bend, end]
    }
}

/// The control points of a line that leaves a card sideways.
fn curve(from: Vec2d, to: Vec2d, zoom: f64) -> [Vec2d; 4] {
    let bend = ((to.x - from.x).abs() * 0.5).max(40.0 * zoom);
    // Leaves a right side to the right and a left side to the left.
    let bend = dvec2(if from.x <= to.x { bend } else { -bend }, 0.0);
    [from, from + bend, to - bend, to]
}

fn along([a, b, c, d]: [Vec2d; 4], t: f64) -> Vec2d {
    let u = 1.0 - t;
    a * (u * u * u) + b * (3.0 * u * u * t) + c * (3.0 * u * t * t) + d * (t * t * t)
}

/// What a line stays inside of, with `pad` around it: a curve never leaves its control points.
fn hull(line: [Vec2d; 4], pad: f64) -> Rect {
    let pad = dvec2(pad, pad);
    line.into_iter().map(|at| Rect { pos: at - pad, size: pad * 2.0 }).reduce(around).unwrap_or_default()
}

/// How far `point` is from the line.
fn distance(line: [Vec2d; 4], point: Vec2d) -> f64 {
    const STEPS: usize = 24;
    (0..STEPS)
        .map(|n| {
            let (a, b) = (along(line, n as f64 / STEPS as f64), along(line, (n + 1) as f64 / STEPS as f64));
            let (side, to) = (b - a, point - a);
            let t = ((to.x * side.x + to.y * side.y) / (side.x * side.x + side.y * side.y).max(1e-9)).clamp(0.0, 1.0);
            (to - side * t).length()
        })
        .fold(f64::INFINITY, f64::min)
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.pos.x < b.pos.x + b.size.x && b.pos.x < a.pos.x + a.size.x && a.pos.y < b.pos.y + b.size.y && b.pos.y < a.pos.y + a.size.y
}

fn around(a: Rect, b: Rect) -> Rect {
    let pos = dvec2(a.pos.x.min(b.pos.x), a.pos.y.min(b.pos.y));
    let end = dvec2((a.pos.x + a.size.x).max(b.pos.x + b.size.x), (a.pos.y + a.size.y).max(b.pos.y + b.size.y));
    Rect { pos, size: end - pos }
}

fn sent_at(milliseconds: i64) -> String {
    jiff::Timestamp::from_millisecond(milliseconds)
        .map(|time| time.to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%d.%m.%y %H:%M").to_string())
        .unwrap_or_default()
}

#[derive(Clone, Copy)]
enum Style {
    Title,
    Small,
    Body,
    Mark,
    Initial,
    More,
}

/// The laid out text of a card at zoom 1, with places inside the card.
struct Face {
    lines: Vec<(Style, Vec2d, Rc<LaidoutText>)>,
    height: f64,
    /// Where the picture of a file is.
    picture: Option<Rect>,
    /// Where «Развернуть» starts, when the text does not fit.
    more: Option<f64>,
    /// A glyph was missing, and the one more layout that may find it has not been made yet.
    retry: bool,
}

enum Gesture {
    /// From where the view's origin was.
    Pan(Vec2d),
    /// The cards and their places at the press, the area they are in, whether they have moved,
    /// and the card a click without moving is for.
    Move { cards: Vec<(u64, Vec2d)>, zone: Option<(u64, Vec2d)>, moved: bool, clicked: Option<u64> },
    /// A line being pulled from a card to a screen point.
    Link(u64, Vec2d),
    /// A frame between two screen points, choosing the cards in it.
    Frame(Vec2d, Vec2d),
    /// An area and its size at the press.
    Size(u64, Vec2d, bool),
    /// A card and its width at the press.
    Width(u64, f64, bool),
    /// The map is held: the view follows the pointer.
    Map,
}

#[derive(Script, Widget)]
pub struct BoardView {
    #[uid]
    uid: WidgetUid,
    #[source]
    source: ScriptObjectRef,
    #[walk]
    walk: Walk,
    #[live(true)]
    #[visible]
    visible: bool,
    #[rust]
    #[redraw]
    #[area]
    area: Area,
    #[live]
    draw_grid: DrawBoardGrid,
    #[live]
    draw_lines: DrawVector,
    #[live]
    draw_card: DrawBoardCard,
    #[live]
    draw_title: DrawText,
    #[live]
    draw_small: DrawText,
    #[live]
    draw_body: DrawText,
    #[live]
    draw_mark: DrawText,
    #[live]
    draw_initial: DrawText,
    #[live]
    draw_more: DrawText,
    #[live]
    draw_photo: DrawBoardPhoto,
    #[live]
    icon_coin: DrawSvg,
    #[live]
    icon_wallet: DrawSvg,
    #[live]
    icon_mail: DrawSvg,
    #[live]
    icon_phone: DrawSvg,
    #[live]
    icon_link: DrawSvg,
    #[live]
    icon_globe: DrawSvg,
    #[live]
    icon_network: DrawSvg,
    #[live]
    icon_name: DrawSvg,
    #[live]
    icon_hash: DrawSvg,
    #[live]
    icon_place: DrawSvg,
    #[live]
    icon_person: DrawSvg,
    #[live]
    icon_other: DrawSvg,
    #[live]
    icon_file: DrawSvg,
    #[live]
    icon_image: DrawSvg,
    #[live]
    line_color: Vec4f,
    #[live]
    corner: f32,
    #[rust]
    board: Board,
    /// `origin` is relative to the widget.
    #[rust(View { origin: Vec2d::default(), zoom: 1.0 })]
    view: View,
    #[rust]
    rect: Rect,
    #[rust]
    faces: HashMap<u64, Face>,
    /// Only for the time of a draw, kept for their memory: where the cards are on the screen,
    /// and the cards drawn so far.
    #[rust]
    places: HashMap<u64, Rect>,
    #[rust]
    drawn: Vec<Rect>,
    #[rust]
    selected: Selection,
    /// Where the labels of lines were drawn, on the screen: `(from, to, place)`.
    #[rust]
    labels: Vec<(u64, u64, Rect)>,
    /// A card to bring to the middle at the next draw: only then its size is known.
    #[rust]
    show: Option<u64>,
    /// Photos of the people, by the remote id of their chat.
    #[rust]
    photos: HashMap<String, Texture>,
    /// Pictures of the files and their sizes, by blob.
    #[rust]
    pictures: HashMap<String, (Texture, Vec2d)>,
    /// The cards a filter leaves bright; None: all.
    #[rust]
    bright: Option<HashSet<u64>>,
    #[rust]
    no_guesses: bool,
    /// The text being drawn belongs to a dimmed card.
    #[rust]
    faint: bool,
    #[rust]
    gesture: Option<Gesture>,
    #[rust]
    fit: bool,
}

impl ScriptHook for BoardView {
    /// A style reload changes the fonts the faces were laid out with.
    fn on_after_apply(&mut self, _vm: &mut ScriptVm, _apply: &Apply, _scope: &mut Scope, _value: ScriptValue) {
        self.faces.clear();
    }
}

impl BoardView {
    fn on_screen(&self) -> View {
        View { origin: self.rect.pos + self.view.origin, zoom: self.view.zoom }
    }

    fn bounds(&self, card: &Card) -> Rect {
        let height = self.faces.get(&card.id).map_or(60.0, |face| face.height);
        Rect { pos: dvec2(card.x, card.y), size: dvec2(card.width(), height) }
    }

    fn all_bounds(&self) -> Vec<(u64, Rect)> {
        self.board.cards.iter().map(|card| (card.id, self.bounds(card))).collect()
    }

    /// Everything on the board, and the window of the map with how it shows that. None: no map.
    fn map(&self) -> Option<(Rect, View)> {
        if self.board.cards.len() <= MAP_CARDS || self.rect.size.x < 480.0 || self.rect.size.y < 320.0 {
            return None;
        }
        // Above the zoom buttons in the corner.
        let pos = self.rect.pos + dvec2(16.0, self.rect.size.y - 64.0 - MAP.y);
        let frame = Rect { pos, size: MAP };
        Some((frame, mapped(self.everything(), frame)))
    }

    /// The bounds of all cards and areas.
    fn everything(&self) -> Rect {
        let zones = self.board.zones.iter().map(|zone| Rect { pos: dvec2(zone.x, zone.y), size: dvec2(zone.width, zone.height) });
        self.board.cards.iter().map(|card| self.bounds(card)).chain(zones).reduce(around).unwrap_or_default()
    }

    fn on_map(&self, screen: Vec2d) -> bool {
        self.map().is_some_and(|(frame, _)| frame.contains(screen))
    }

    fn dimmed(&self, id: u64) -> bool {
        self.bright.as_ref().is_some_and(|bright| !bright.contains(&id))
    }

    fn hidden(&self, link: &Link) -> bool {
        self.no_guesses && link.confidence == Confidence::Guess
    }

    fn hit(&self, screen: Vec2d) -> Option<(u64, Part)> {
        let view = self.on_screen();
        // The handle stays easy to grab when zoomed out.
        hit(&self.all_bounds(), view.to_canvas(screen), (HANDLE + 4.0).max(9.0 / view.zoom), 5.0 / view.zoom)
    }

    fn text(&mut self, style: Style) -> &mut DrawText {
        match style {
            Style::Title => &mut self.draw_title,
            Style::Small => &mut self.draw_small,
            Style::Body => &mut self.draw_body,
            Style::Mark => &mut self.draw_mark,
            Style::Initial => &mut self.draw_initial,
            Style::More => &mut self.draw_more,
        }
    }

    /// The icon of an entity or a file; other cards have none.
    fn icon(&mut self, content: &Content) -> Option<&mut DrawSvg> {
        Some(match content {
            Content::Entity { kind, .. } => match kind {
                Kind::Btc => &mut self.icon_coin,
                Kind::Eth | Kind::Sol | Kind::Ton | Kind::Trc20 | Kind::Ltc | Kind::Doge | Kind::Dash | Kind::Zec
                | Kind::Bch | Kind::Xmr | Kind::Xrp | Kind::Ada => &mut self.icon_wallet,
                Kind::Person => &mut self.icon_person,
                Kind::Other => &mut self.icon_other,
                Kind::Email => &mut self.icon_mail,
                Kind::Phone => &mut self.icon_phone,
                Kind::Url | Kind::Invite => &mut self.icon_link,
                Kind::Domain => &mut self.icon_globe,
                Kind::Ip => &mut self.icon_network,
                Kind::Username => &mut self.icon_name,
                Kind::Hash => &mut self.icon_hash,
                Kind::Coordinates | Kind::Place => &mut self.icon_place,
            },
            Content::File { image: true, .. } => &mut self.icon_image,
            Content::File { .. } => &mut self.icon_file,
            _ => return None,
        })
    }

    /// The line under a screen point: on the line itself, not on a card.
    fn hit_link(&self, screen: Vec2d) -> Option<(u64, u64)> {
        let view = self.on_screen();
        let places: HashMap<_, _> = self.all_bounds().into_iter().collect();
        self.board.links.iter().rev().filter(|link| !self.hidden(link)).find_map(|link| {
            let line = joint(view.rect_to_screen(*places.get(&link.from)?), view.rect_to_screen(*places.get(&link.to)?), view.zoom);
            let near = distance(line, screen) <= 7.0 || self.labels.iter().any(|(a, b, label)| link.joins(*a, *b) && label.contains(screen));
            near.then_some((link.from, link.to))
        })
    }

    /// The area held at a screen point, and whether by its corner. Its inside is only canvas.
    fn hit_zone(&self, screen: Vec2d) -> Option<(u64, bool)> {
        let point = self.on_screen().to_canvas(screen);
        self.board.zones.iter().rev().find_map(|zone| {
            let (x, y) = (point.x - zone.x, point.y - zone.y);
            if !(0.0..=zone.width).contains(&x) || !(0.0..=zone.height).contains(&y) {
                return None;
            }
            let corner = x >= zone.width - ZONE_CORNER && y >= zone.height - ZONE_CORNER;
            (corner || y <= ZONE_TITLE).then_some((zone.id, corner))
        })
    }

    fn face(&mut self, cx: &mut Cx2d, card: &Card) -> Face {
        let open = card.open;
        let mut rows = Vec::new();
        // In words too: a colour alone says nothing to those who do not see it.
        if (1..=3).contains(&card.color) {
            rows.push((Style::Small, COLORS[card.color as usize].to_owned()));
        }
        if let Some(role) = card.role {
            rows.push((Style::Small, role.title().to_owned()));
        }
        let room = card.width() - 2.0 * PADDING;
        let mut picture = None;
        let mut indent = 0.0;
        let mut folded = false;
        match &card.content {
            Content::Note { text } if text.trim().is_empty() => rows.push((Style::Small, "Пустая заметка".to_owned())),
            Content::Note { text } => rows.push((Style::Body, text.clone())),
            Content::Message { chat, author, text, sent_at_ms, deleted, context, snapshot, .. } => {
                rows.extend([(Style::Title, author.clone()), (Style::Small, format!("{chat} · {}", sent_at(*sent_at_ms)))]);
                rows.push((Style::Small, context.forwarded.clone()));
                if !context.reply.is_empty() {
                    rows.push((Style::Small, format!("Ответ на: {}", context.reply)));
                }
                let shown = if open { 0 } else { context.edits.len().saturating_sub(1) };
                folded = shown > 0;
                for (at, old) in &context.edits[shown..] {
                    rows.push((Style::Small, format!("Было до {}: {old}", sent_at(*at))));
                }
                if !context.edits.is_empty() {
                    rows.push((Style::Small, "Стало:".to_owned()));
                }
                rows.push((Style::Body, text.clone()));
                if *deleted {
                    rows.push((Style::Mark, "Удалено".to_owned()));
                }
                match (snapshot, card.intact()) {
                    (_, Some(false)) => rows.push((Style::Mark, "Отпечаток не совпадает".to_owned())),
                    (Some(snapshot), _) if open => {
                        let at = jiff::Timestamp::from_millisecond(snapshot.at_ms)
                            .map(|time| time.strftime("%d.%m.%y %H:%M:%S UTC").to_string())
                            .unwrap_or_default();
                        let hash: String = snapshot.hash[..4].iter().map(|byte| format!("{byte:02x}")).collect();
                        rows.push((Style::Small, format!("Снимок {at}")));
                        rows.push((Style::Small, format!("Отпечаток совпадает · {hash}…")));
                    }
                    (None, _) if open => rows.push((Style::Small, "Без отпечатка".to_owned())),
                    _ => {}
                }
            }
            Content::Person { name, about, .. } => {
                rows.extend([(Style::Title, name.clone()), (Style::Small, about.clone())]);
                indent = AVATAR + 10.0;
            }
            Content::Entity { kind, value, about } => {
                rows.extend([(Style::Title, kind.title().to_owned()), (Style::Body, value.clone()), (Style::Small, about.clone())]);
                indent = AVATAR + 10.0;
            }
            Content::File { name, size, image, blob, .. } => {
                let kind = if *image { "Картинка" } else { "Файл" };
                rows.extend([(Style::Title, name.clone()), (Style::Small, format!("{kind} · {}", file_size(*size)))]);
                match self.pictures.get(blob) {
                    Some((_, size)) => {
                        let size = picture_size(*size, room);
                        picture = Some(Rect { pos: dvec2(PADDING + (room - size.x) * 0.5, PADDING), size });
                    }
                    None => indent = AVATAR + 10.0,
                }
            }
        }
        let width = room - indent;
        let mut lines = Vec::new();
        let mut y = PADDING + picture.map_or(0.0, |picture| picture.size.y + 8.0);
        for (style, text) in rows {
            if text.trim().is_empty() {
                continue;
            }
            let draw = self.text(style);
            draw.max_lines = match style {
                Style::Title | Style::Mark | Style::Initial | Style::More => 1,
                _ if open => 0,
                Style::Small => 3,
                Style::Body => 8,
            };
            draw.text_overflow = TextOverflow::Ellipsis;
            let text = draw.layout(cx, 0.0, 0.0, Some(width as f32), true, Align::default(), &text);
            folded |= text.is_truncated && matches!(style, Style::Small | Style::Body);
            let height = f64::from(text.size_in_lpxs.height);
            lines.push((style, dvec2(PADDING + indent, y), text));
            y += height + 4.0;
        }
        let more = (open || folded).then_some(y);
        if more.is_some() {
            let text = self.draw_more.layout(cx, 0.0, 0.0, None, false, Align::default(), if open { "Свернуть" } else { "Развернуть" });
            let height = f64::from(text.size_in_lpxs.height);
            lines.push((Style::More, dvec2(PADDING + indent, y), text));
            y += height + 4.0;
        }
        let least = if indent > 0.0 { AVATAR + 2.0 * PADDING } else { 0.0 };
        let retry = lines.iter().any(|(_, _, text)| text.has_missing_glyph);
        Face { lines, height: (y - 4.0 + PADDING).max(least), picture, more, retry }
    }

    /// Cards out of sight too: fitting, lines, areas and hits need their heights. Each only once,
    /// and once more after the fonts have loaded if a glyph was missing.
    fn lay_out(&mut self, cx: &mut Cx2d) {
        let cards = std::mem::take(&mut self.board.cards);
        for card in &cards {
            let again = match self.faces.get(&card.id).map(|face| face.retry) {
                None => false,
                Some(true) if !self.fonts_loading(cx) => true,
                Some(_) => continue,
            };
            let mut face = self.face(cx, card);
            face.retry &= !again;
            self.faces.insert(card.id, face);
        }
        self.board.cards = cards;
    }

    /// Whether a font of the cards' texts, such as the emoji one, is still on its way.
    fn fonts_loading(&mut self, cx: &mut Cx2d) -> bool {
        [Style::Title, Style::Small, Style::Body].into_iter().any(|style| {
            let style = &self.text(style).text_style;
            // Makepad notices an arrived font only when its family is used.
            style.ensure_fonts_loaded(cx);
            let id = style.font_family_id();
            cx.get_global::<Rc<RefCell<Fonts>>>().borrow().is_font_family_loading(id)
        })
    }

    fn line(&mut self, line: [Vec2d; 4], width: f64, sure: Confidence) {
        let at = |t| {
            let point = along(line, t);
            (point.x as f32, point.y as f32)
        };
        // The length of a dash with its gap, and the dash's share of it.
        let dash = match sure {
            Confidence::Fact => None,
            Confidence::Likely => Some((28.0, 0.75)),
            Confidence::Guess => Some((13.0, 0.55)),
        };
        if let Some((period, share)) = dash {
            let length: f64 = (0..16).map(|n| (along(line, f64::from(n + 1) / 16.0) - along(line, f64::from(n) / 16.0)).length()).sum();
            // Capped: a line across a whole huge board needs no thousands of dashes.
            let dashes = (length / (period * self.view.zoom).max(period * 0.54)).clamp(1.0, 200.0).ceil();
            for n in 0..dashes as usize {
                let (from, to) = (at(n as f64 / dashes), at((n as f64 + share) / dashes));
                self.draw_lines.move_to(from.0, from.1);
                self.draw_lines.line_to(to.0, to.1);
            }
        } else {
            let [a, b, c, d] = line.map(|point| (point.x as f32, point.y as f32));
            self.draw_lines.move_to(a.0, a.1);
            self.draw_lines.bezier_to(b.0, b.1, c.0, c.1, d.0, d.1);
        }
        self.draw_lines.stroke_opts(width as f32, LineCap::Round, LineJoin::Round, 4.0, 1.0);
    }

    fn draw_links(&mut self, cx: &mut Cx2d, places: &HashMap<u64, Rect>) {
        let zoom = self.view.zoom;
        let width = (2.0 * zoom).max(1.0);
        let arrow = (11.0 * zoom).max(6.0);
        let window = self.rect;
        // Room for the arrow, bigger on a chosen line, and for the thickness.
        let seen = |line| overlap(hull(line, arrow * 1.4 + width * 2.0), window);
        let links = std::mem::take(&mut self.board.links);
        let mut labels = Vec::new();
        self.labels.clear();
        self.draw_lines.begin();
        for link in &links {
            if self.hidden(link) {
                continue;
            }
            let (Some(&from), Some(&to)) = (places.get(&link.from), places.get(&link.to)) else { continue };
            let line = joint(from, to, zoom);
            let chosen = self.selected.link.is_some_and(|(a, b)| link.joins(a, b));
            // A label may reach into the window from a line outside it.
            let middle = along(line, 0.5);
            let room = dvec2(LABEL_WIDTH + 12.0, LABEL_ROOM) * zoom;
            if !link.label.trim().is_empty() && overlap(Rect { pos: middle - room * 0.5, size: room }, window) {
                labels.push((middle, link, chosen));
            }
            if !seen(line) {
                continue;
            }
            let color = tint(link.color).unwrap_or(self.line_color);
            let faint = if self.dimmed(link.from) || self.dimmed(link.to) { 0.35 } else { 1.0 };
            self.draw_lines.set_color(color.x, color.y, color.z, color.w * faint);
            let width = if link.bold { width * 2.0 } else { width };
            self.line(line, if chosen { width * 2.0 } else { width }, link.confidence);
            if link.arrow {
                let size = arrow * if chosen { 1.4 } else { 1.0 };
                // A line enters a card level or upright, so the arrow is that too.
                let (end, way) = (line[3], line[3] - line[2]);
                let back = if way.x.abs() > way.y.abs() { dvec2(-size * way.x.signum(), 0.0) } else { dvec2(0.0, -size * way.y.signum()) };
                let wing = dvec2(back.y, back.x) * 0.5;
                let (a, b) = (end + back + wing, end + back - wing);
                self.draw_lines.move_to(end.x as f32, end.y as f32);
                self.draw_lines.line_to(a.x as f32, a.y as f32);
                self.draw_lines.line_to(b.x as f32, b.y as f32);
                self.draw_lines.close();
                self.draw_lines.fill();
            }
        }
        if let Some(Gesture::Link(from, to)) = self.gesture
            && let Some(&from) = places.get(&from)
        {
            let line = curve(handle(from), to, zoom);
            if seen(line) {
                let color = self.line_color;
                self.draw_lines.set_color(color.x, color.y, color.z, color.w);
                self.line(line, width, Confidence::Fact);
            }
        }
        self.draw_lines.end(cx);
        if !labels.is_empty() {
            self.new_layer(cx);
        }
        for (middle, link, chosen) in labels {
            self.draw_label(cx, middle, link, chosen);
        }
        self.board.links = links;
    }

    fn draw_label(&mut self, cx: &mut Cx2d, middle: Vec2d, link: &Link, chosen: bool) {
        let zoom = self.view.zoom;
        self.draw_small.max_lines = 1;
        self.draw_small.text_overflow = TextOverflow::Ellipsis;
        let text = self.draw_small.layout(cx, 0.0, 0.0, Some(LABEL_WIDTH as f32), false, Align::default(), &link.label);
        let used = dvec2(f64::from(text.size_in_lpxs.width), f64::from(text.size_in_lpxs.height));
        let size = (used + dvec2(12.0, 6.0)) * zoom;
        let rect = Rect { pos: middle - size * 0.5, size };
        if !overlap(rect, self.rect) {
            return;
        }
        self.labels.push((link.from, link.to, rect));
        self.faint = self.dimmed(link.from) || self.dimmed(link.to);
        self.draw_card.dim = f32::from(u8::from(self.faint));
        self.draw_card.kind = CARD;
        self.draw_card.corner = self.corner * zoom as f32;
        self.draw_card.selected = f32::from(u8::from(chosen));
        self.draw_card.tint = tint(link.color).unwrap_or_default();
        self.draw_card.draw_abs(cx, rect);
        self.put(cx, Style::Small, middle - used * zoom * 0.5, &text);
        self.faint = false;
        self.draw_card.dim = 0.0;
    }

    fn draw_zones(&mut self, cx: &mut Cx2d) {
        let view = self.on_screen();
        let zones = std::mem::take(&mut self.board.zones);
        for zone in &zones {
            let rect = view.rect_to_screen(Rect { pos: dvec2(zone.x, zone.y), size: dvec2(zone.width, zone.height) });
            if !overlap(rect, self.rect) {
                continue;
            }
            self.draw_card.kind = ZONE;
            self.draw_card.corner = self.corner * 2.0 * view.zoom as f32;
            self.draw_card.selected = f32::from(u8::from(self.selected.zone == Some(zone.id)));
            self.draw_card.tint = tint(zone.color).unwrap_or(self.line_color);
            self.draw_card.draw_abs(cx, rect);
            // The title and some room under it.
            if !overlap(Rect { pos: rect.pos, size: dvec2(rect.size.x, (ZONE_TITLE + PADDING) * view.zoom) }, self.rect) {
                continue;
            }
            let title = if zone.title.is_empty() { "Без названия" } else { &zone.title };
            self.draw_title.max_lines = 1;
            self.draw_title.text_overflow = TextOverflow::Ellipsis;
            let text = self.draw_title.layout(cx, 0.0, 0.0, Some((zone.width - 2.0 * PADDING) as f32), false, Align::default(), title);
            self.put(cx, Style::Title, rect.pos + dvec2(PADDING, 8.0) * view.zoom, &text);
        }
        self.board.zones = zones;
    }

    /// Makepad gathers quads and texts into two calls: what covers something else needs its own
    /// pair, or the text below shows through it.
    fn new_layer(&mut self, cx: &mut Cx2d) {
        self.draw_card.new_draw_call(cx);
        self.draw_photo.new_draw_call(cx);
        self.draw_title.new_draw_call(cx);
        self.draw_initial.new_draw_call(cx);
    }

    fn draw_card(&mut self, cx: &mut Cx2d, card: &Card, rect: Rect, above: bool) {
        let id = card.id;
        let kind = if matches!(card.content, Content::Note { .. }) { NOTE } else { CARD };
        let color = tint(card.color).unwrap_or_default();
        if above {
            self.new_layer(cx);
        }
        let zoom = self.view.zoom;
        let target = match self.gesture {
            Some(Gesture::Link(from, to)) => id != from && rect.contains(to),
            _ => false,
        };
        let faint = self.dimmed(id);
        let dim = f32::from(u8::from(faint));
        self.faint = faint;
        self.draw_card.dim = dim;
        self.draw_photo.dim = dim;
        self.draw_card.kind = kind;
        self.draw_card.corner = self.corner * zoom as f32;
        self.draw_card.selected = if target || self.selected.cards.contains(&id) { 1.0 } else { 0.0 };
        self.draw_card.tint = color;
        self.draw_card.draw_abs(cx, rect);
        self.draw_card.kind = ROUND;
        let radius = HANDLE * zoom;
        self.draw_card.draw_abs(cx, Rect { pos: handle(rect) - dvec2(radius, radius), size: dvec2(radius, radius) * 2.0 });
        let size = AVATAR * zoom;
        let pos = rect.pos + dvec2(PADDING, PADDING) * zoom;
        if let Content::Person { name, source, .. } = &card.content {
            if let Some(photo) = self.photos.get(&source.chat) {
                self.draw_photo.square = 0.0;
                self.draw_photo.draw_vars.set_texture(0, photo);
                self.draw_photo.draw_abs(cx, Rect { pos, size: dvec2(size, size) });
            } else {
                let initial = name.trim().chars().next().map_or("?".into(), |first| first.to_uppercase().to_string());
                self.draw_card.draw_abs(cx, Rect { pos, size: dvec2(size, size) });
                let text = self.draw_initial.layout(cx, 0.0, 0.0, None, false, Align::default(), &initial);
                let used = dvec2(f64::from(text.size_in_lpxs.width), f64::from(text.size_in_lpxs.height)) * zoom;
                self.put(cx, Style::Initial, pos + (dvec2(size, size) - used) * 0.5, &text);
            }
        }
        if let Some(face) = self.faces.remove(&id) {
            if let Content::File { blob, .. } = &card.content
                && let Some(place) = face.picture
                && let Some((picture, _)) = self.pictures.get(blob)
            {
                self.draw_photo.square = 1.0;
                self.draw_photo.draw_vars.set_texture(0, picture);
                self.draw_photo.draw_abs(cx, Rect { pos: rect.pos + place.pos * zoom, size: place.size * zoom });
            } else if matches!(card.content, Content::Entity { .. } | Content::File { .. }) {
                self.draw_card.draw_abs(cx, Rect { pos, size: dvec2(size, size) });
                let inset = (AVATAR - ICON) * 0.5 * zoom;
                if zoom >= ICON_ZOOM
                    && let Some(icon) = self.icon(&card.content)
                {
                    icon.opacity = if faint { FAINT } else { 1.0 };
                    icon.draw_abs(cx, Rect { pos: pos + dvec2(inset, inset), size: dvec2(ICON, ICON) * zoom });
                }
            }
            for (style, at, text) in &face.lines {
                self.put(cx, *style, rect.pos + *at * zoom, text);
            }
            self.faces.insert(id, face);
        }
        if card.changed {
            let text = self.draw_initial.layout(cx, 0.0, 0.0, None, false, Align::default(), "обновилось");
            let used = dvec2(f64::from(text.size_in_lpxs.width), f64::from(text.size_in_lpxs.height)) * zoom;
            let size = dvec2(used.x + 16.0 * zoom, 20.0 * zoom);
            let pos = dvec2(rect.pos.x + rect.size.x - size.x - 8.0 * zoom, rect.pos.y - BADGE * zoom);
            self.draw_card.kind = PILL;
            self.draw_card.draw_abs(cx, Rect { pos, size });
            self.put(cx, Style::Initial, pos + (size - used) * 0.5, &text);
        }
        self.faint = false;
        self.draw_card.dim = 0.0;
    }

    /// Small cards and areas, and a frame around what the window shows.
    fn draw_map(&mut self, cx: &mut Cx2d) {
        let Some((frame, map)) = self.map() else { return };
        self.new_layer(cx);
        self.draw_card.selected = 0.0;
        self.draw_card.tint = Vec4f::default();
        self.draw_card.corner = self.corner;
        self.draw_card.kind = CARD;
        self.draw_card.draw_abs(cx, frame);
        for zone in &self.board.zones {
            self.draw_card.kind = ZONE;
            self.draw_card.corner = 1.0;
            self.draw_card.tint = tint(zone.color).unwrap_or(self.line_color);
            self.draw_card.draw_abs(cx, map.rect_to_screen(Rect { pos: dvec2(zone.x, zone.y), size: dvec2(zone.width, zone.height) }));
        }
        self.draw_card.kind = DOT;
        for card in &self.board.cards {
            let rect = map.rect_to_screen(self.bounds(card));
            self.draw_card.dim = f32::from(u8::from(self.dimmed(card.id)));
            self.draw_card.tint = tint(card.color).unwrap_or(self.line_color);
            self.draw_card.draw_abs(cx, Rect { pos: rect.pos, size: dvec2(rect.size.x.max(3.0), rect.size.y.max(3.0)) });
        }
        self.draw_card.dim = 0.0;
        let view = self.on_screen();
        let window = Rect { pos: view.to_canvas(self.rect.pos), size: self.rect.size / view.zoom };
        let window = map.rect_to_screen(window);
        if overlap(window, frame) {
            self.draw_card.kind = ZONE;
            self.draw_card.corner = 1.0;
            self.draw_card.selected = 1.0;
            self.draw_card.tint = self.line_color;
            self.draw_card.draw_abs(cx, within(window, frame));
        }
    }

    fn put(&mut self, cx: &mut Cx2d, style: Style, pos: Vec2d, text: &LaidoutText) {
        let zoom = self.view.zoom as f32;
        let faint = self.faint;
        let draw = self.text(style);
        draw.font_scale = zoom;
        let color = draw.color;
        if faint {
            draw.color.w *= FAINT;
        }
        draw.draw_walk_laidout(cx, Walk { abs_pos: Some(pos), width: Size::fit(), height: Size::fit(), ..Walk::default() }, text);
        draw.font_scale = 1.0;
        draw.color = color;
    }

    fn choose(&mut self, cx: &mut Cx, selection: Selection) {
        if self.selected != selection {
            self.selected = selection;
            cx.widget_action(self.uid, BoardAction::Selected);
        }
    }

    fn place(&self, id: u64) -> Option<(u64, Vec2d)> {
        self.board.card(id).map(|card| (id, dvec2(card.x, card.y)))
    }

    fn press(&mut self, cx: &mut Cx, at: Vec2d, shift: bool) {
        cx.widget_action(self.uid, BoardAction::Pressed);
        self.gesture = None;
        if self.on_map(at) {
            self.gesture = Some(Gesture::Map);
            self.drag(cx, at, at, false);
        } else if let Some((id, part)) = self.hit(at) {
            if part == Part::Handle {
                self.choose(cx, Selection::cards(vec![id]));
                self.gesture = Some(Gesture::Link(id, at));
            } else if part == Part::Edge && !shift {
                self.choose(cx, Selection::cards(vec![id]));
                self.gesture = self.board.card(id).map(|card| Gesture::Width(id, card.width(), false));
            } else {
                let mut cards = self.selected.cards.clone();
                if shift && cards.contains(&id) {
                    cards.retain(|card| *card != id);
                } else if !cards.contains(&id) {
                    if !shift {
                        cards.clear();
                    }
                    cards.push(id);
                }
                // In drawing order, so that the moved ones keep it.
                let moving = self.board.cards.iter().filter(|card| cards.contains(&card.id)).map(|card| (card.id, dvec2(card.x, card.y))).collect();
                self.choose(cx, Selection::cards(cards));
                if !shift {
                    self.gesture = Some(Gesture::Move { cards: moving, zone: None, moved: false, clicked: Some(id) });
                }
            }
        } else if let Some(link) = self.hit_link(at) {
            self.choose(cx, Selection { link: Some(link), ..Selection::default() });
        } else if let Some((id, corner)) = self.hit_zone(at) {
            self.choose(cx, Selection { zone: Some(id), ..Selection::default() });
            if let Some(zone) = self.board.zones.iter().find(|zone| zone.id == id) {
                let area = Rect { pos: dvec2(zone.x, zone.y), size: dvec2(zone.width, zone.height) };
                self.gesture = Some(if corner {
                    Gesture::Size(id, area.size, false)
                } else {
                    let inside = self.all_bounds().into_iter().filter(|(_, rect)| area.contains(rect.pos + rect.size * 0.5));
                    let cards = inside.filter_map(|(id, _)| self.place(id)).collect();
                    Gesture::Move { cards, zone: Some((id, area.pos)), moved: false, clicked: None }
                });
            }
        } else if shift {
            self.gesture = Some(Gesture::Frame(at, at));
        } else {
            self.choose(cx, Selection::default());
            self.gesture = Some(Gesture::Pan(self.view.origin));
        }
        self.area.redraw(cx);
    }

    /// A right click chooses what is under it and asks for its menu. Of several chosen cards all
    /// stay chosen.
    fn menu(&mut self, cx: &mut Cx, at: Vec2d) {
        cx.widget_action(self.uid, BoardAction::Pressed);
        let (target, chosen) = if let Some((id, _)) = self.hit(at) {
            let kept = self.selected.cards.contains(&id);
            (Target::Card(id), if kept { self.selected.clone() } else { Selection::cards(vec![id]) })
        } else if let Some((from, to)) = self.hit_link(at) {
            (Target::Link(from, to), Selection { link: Some((from, to)), ..Selection::default() })
        } else if let Some((id, _)) = self.hit_zone(at) {
            (Target::Zone(id), Selection { zone: Some(id), ..Selection::default() })
        } else {
            (Target::Canvas, Selection::default())
        };
        self.choose(cx, chosen);
        cx.widget_action(self.uid, BoardAction::Menu { at, canvas: self.on_screen().to_canvas(at), target });
        self.area.redraw(cx);
    }

    /// `free` leaves the grid out for now.
    fn drag(&mut self, cx: &mut Cx, start: Vec2d, at: Vec2d, free: bool) {
        let snap = self.board.snap && !free;
        let map = self.map();
        let by = (at - start) / self.view.zoom;
        let far = (at - start).length() >= DRAG_START;
        match &mut self.gesture {
            Some(Gesture::Pan(origin)) => self.view.origin = *origin + (at - start),
            Some(Gesture::Map) => {
                // Not `set_view`: that tells the owner about a new zoom.
                let Some((_, map)) = map else { return };
                self.view.origin = self.rect.size * 0.5 - map.to_canvas(at) * self.view.zoom;
            }
            Some(Gesture::Move { cards, zone, moved, clicked }) => {
                *moved |= far;
                if *moved {
                    // One of them goes to the grid and the rest keep their places around it.
                    let lead = zone.or_else(|| cards.iter().copied().find(|(id, _)| Some(*id) == *clicked));
                    let by = match lead {
                        Some((_, place)) if snap => snapped_by(place, by),
                        _ => by,
                    };
                    for (id, place) in cards {
                        self.board.place(*id, place.x + by.x, place.y + by.y);
                    }
                    if let Some((id, place)) = zone
                        && let Some((width, height)) = self.board.zone_mut(*id).map(|zone| (zone.width, zone.height))
                    {
                        self.board.place_zone(*id, place.x + by.x, place.y + by.y, width, height);
                    }
                }
            }
            Some(Gesture::Size(id, size, moved)) => {
                *moved |= far;
                if *moved && let Some((x, y)) = self.board.zone_mut(*id).map(|zone| (zone.x, zone.y)) {
                    let size = *size + by;
                    let size = if snap { dvec2(snapped(size.x), snapped(size.y)) } else { size };
                    self.board.place_zone(*id, x, y, size.x, size.y);
                }
            }
            Some(Gesture::Width(id, width, moved)) => {
                *moved |= far;
                if *moved {
                    let width = *width + by.x;
                    self.board.resize(*id, if snap { snapped(width) } else { width });
                    self.faces.remove(&*id);
                }
            }
            Some(Gesture::Link(_, to) | Gesture::Frame(_, to)) => *to = at,
            None => return,
        }
        self.area.redraw(cx);
    }

    fn release(&mut self, cx: &mut Cx, up: &FingerUpEvent) {
        let twice = up.was_tap() && up.tap_count == 2;
        // A change from elsewhere may have put the held cards back since the last move.
        self.drag(cx, up.abs_start, up.abs, up.modifiers.alt);
        match self.gesture.take() {
            Some(Gesture::Move { moved: true, .. } | Gesture::Size(_, _, true) | Gesture::Width(_, _, true)) => cx.widget_action(self.uid, BoardAction::Changed),
            Some(Gesture::Move { clicked: Some(id), .. }) if up.was_tap() => {
                self.choose(cx, Selection::cards(vec![id]));
                let point = self.on_screen().to_canvas(up.abs);
                let more = self.faces.get(&id).and_then(|face| face.more);
                if let Some(card) = self.board.card_mut(id) {
                    if more.is_some_and(|more| point.y - card.y >= more) {
                        card.open = !card.open;
                        self.faces.remove(&id);
                        cx.widget_action(self.uid, BoardAction::Changed);
                    } else if twice {
                        let written = matches!(card.content, Content::Note { .. } | Content::Entity { .. });
                        cx.widget_action(self.uid, if written { BoardAction::Edit(id) } else { BoardAction::Open(id) });
                    }
                }
            }
            Some(Gesture::Move { zone: Some(_), .. }) if twice => cx.widget_action(self.uid, BoardAction::Name),
            Some(Gesture::Link(from, _)) if !up.cancelled => {
                if let Some((to, _)) = self.hit(up.abs)
                    && self.board.link(Link { from, to, ..Link::default() })
                {
                    self.choose(cx, Selection { link: Some((from, to)), ..Selection::default() });
                    cx.widget_action(self.uid, BoardAction::Changed);
                }
            }
            Some(Gesture::Frame(from, to)) if !up.cancelled => {
                let view = self.on_screen();
                let point = |at: Vec2d| Rect { pos: at, size: Vec2d::default() };
                let frame = around(point(from), point(to));
                let mut cards = self.selected.cards.clone();
                for (id, rect) in self.all_bounds() {
                    if overlap(view.rect_to_screen(rect), frame) && !cards.contains(&id) {
                        cards.push(id);
                    }
                }
                self.choose(cx, Selection::cards(cards));
            }
            None if twice && self.selected.link.is_some() => cx.widget_action(self.uid, BoardAction::Name),
            _ => {}
        }
        self.area.redraw(cx);
    }

    fn remove_selected(&mut self, cx: &mut Cx) {
        if self.gesture.is_some() || self.selected.is_empty() {
            return;
        }
        let gone = std::mem::take(&mut self.selected);
        gone.cards.iter().for_each(|id| self.board.remove(*id));
        self.board.links.retain(|link| gone.link.is_none_or(|(a, b)| !link.joins(a, b)));
        self.board.zones.retain(|zone| gone.zone != Some(zone.id));
        cx.widget_action(self.uid, BoardAction::Selected);
        cx.widget_action(self.uid, BoardAction::Changed);
        self.area.redraw(cx);
    }

    fn set_view(&mut self, cx: &mut Cx, view: View) {
        self.view = view;
        cx.widget_action(self.uid, BoardAction::Zoomed);
        self.area.redraw(cx);
    }
}

impl Widget for BoardView {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        if !self.visible {
            // Its release will not be seen.
            self.gesture = None;
            return;
        }
        match event.hits(cx, self.area) {
            Hit::FingerDown(down) if down.is_primary_hit() => {
                cx.set_key_focus(self.area);
                self.press(cx, down.abs, down.modifiers.shift);
            }
            Hit::FingerDown(down) if self.gesture.is_none() && down.mouse_button().is_some_and(|button| button.is_secondary()) => {
                cx.set_key_focus(self.area);
                if !self.on_map(down.abs) {
                    self.menu(cx, down.abs);
                }
            }
            Hit::FingerMove(finger) => self.drag(cx, finger.abs_start, finger.abs, finger.modifiers.alt),
            Hit::FingerUp(up) if up.is_primary_hit() => self.release(cx, &up),
            Hit::FingerHoverIn(over) | Hit::FingerHoverOver(over) if self.on_map(over.abs) => cx.set_cursor(MouseCursor::Default),
            Hit::FingerHoverIn(over) | Hit::FingerHoverOver(over) => cx.set_cursor(match self.hit(over.abs) {
                Some((_, Part::Handle)) => MouseCursor::Crosshair,
                Some((_, Part::Edge)) => MouseCursor::EwResize,
                Some((_, Part::Body)) => MouseCursor::Hand,
                None if self.hit_link(over.abs).is_some() => MouseCursor::Hand,
                None => match self.hit_zone(over.abs) {
                    Some((_, true)) => MouseCursor::NwseResize,
                    Some((_, false)) => MouseCursor::Move,
                    None => MouseCursor::Default,
                },
            }),
            // Zooming moves the canvas under a held card or line, so not during a gesture.
            Hit::FingerScroll(wheel) if self.gesture.is_none() && !self.on_map(wheel.abs) => {
                self.set_view(cx, self.view.zoomed(wheel.abs - self.rect.pos, (-wheel.scroll.y * 0.0015).exp()));
            }
            Hit::KeyDown(key) if matches!(key.key_code, KeyCode::Delete | KeyCode::Backspace) => {
                self.remove_selected(cx);
            }
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        if !self.visible {
            return DrawStep::done();
        }
        cx.begin_turtle(walk, Layout { clip_x: true, clip_y: true, ..Layout::default() });
        self.rect = cx.turtle().rect();
        self.lay_out(cx);
        if std::mem::take(&mut self.fit) {
            self.view = View::fitting(self.everything(), self.rect.size);
            cx.widget_action(self.uid, BoardAction::Zoomed);
        }
        if let Some(rect) = self.show.take().and_then(|id| self.board.card(id)).map(|card| self.bounds(card)) {
            let zoom = self.view.zoom.max(0.8);
            self.view = View { origin: self.rect.size * 0.5 - (rect.pos + rect.size * 0.5) * zoom, zoom };
            cx.widget_action(self.uid, BoardAction::Zoomed);
        }

        let mut step = GRID * self.view.zoom;
        while step < 14.0 {
            step *= 2.0;
        }
        self.draw_grid.step = step as f32;
        self.draw_grid.offset_x = self.view.origin.x.rem_euclid(step) as f32;
        self.draw_grid.offset_y = self.view.origin.y.rem_euclid(step) as f32;
        self.draw_grid.draw_abs(cx, self.rect);

        let view = self.on_screen();
        let mut places = std::mem::take(&mut self.places);
        places.clear();
        places.extend(self.board.cards.iter().map(|card| (card.id, view.rect_to_screen(self.bounds(card)))));
        self.new_layer(cx);
        self.draw_zones(cx);
        self.draw_links(cx, &places);
        let cards = std::mem::take(&mut self.board.cards);
        let mut drawn = std::mem::take(&mut self.drawn);
        drawn.clear();
        for card in &cards {
            let mut rect = places[&card.id];
            // The handle sticks out on the right.
            rect.size.x += HANDLE * view.zoom;
            if card.changed {
                rect.pos.y -= BADGE * view.zoom;
                rect.size.y += BADGE * view.zoom;
            }
            if !overlap(rect, self.rect) {
                continue;
            }
            // The first card too: its text must not join a call made before the canvas.
            let above = drawn.is_empty() || drawn.iter().any(|below| overlap(*below, rect));
            drawn.push(rect);
            self.draw_card(cx, card, places[&card.id], above);
        }
        self.board.cards = cards;
        self.places = places;
        self.drawn = drawn;
        if let Some(Gesture::Frame(from, to)) = self.gesture {
            let point = |at: Vec2d| Rect { pos: at, size: Vec2d::default() };
            self.new_layer(cx);
            self.draw_card.kind = ZONE;
            self.draw_card.corner = 1.0;
            self.draw_card.selected = 0.0;
            self.draw_card.tint = self.line_color;
            self.draw_card.draw_abs(cx, around(point(from), point(to)));
        }
        self.draw_map(cx);
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

impl BoardViewRef {
    /// Shows another state of the board. What is still there stays chosen and held, and only the
    /// cards that changed are laid out again.
    pub(crate) fn set_board(&self, cx: &mut Cx, board: Board) {
        if let Some(mut inner) = self.borrow_mut() {
            let inner = &mut *inner;
            let old = std::mem::replace(&mut inner.board, board);
            let old: HashMap<_, _> = old.cards.iter().map(|card| (card.id, card)).collect();
            let new: HashMap<_, _> = inner.board.cards.iter().map(|card| (card.id, card)).collect();
            inner.faces.retain(|id, _| match (old.get(id), new.get(id)) {
                (Some(old), Some(new)) => {
                    (old.open, old.color, old.role, old.width) == (new.open, new.color, new.role, new.width) && old.content == new.content
                }
                _ => false,
            });
            let mut chosen = inner.selected.clone();
            chosen.cards.retain(|id| new.contains_key(id));
            chosen.link = chosen.link.filter(|&(a, b)| inner.board.links.iter().any(|link| link.joins(a, b)));
            chosen.zone = chosen.zone.filter(|id| inner.board.zones.iter().any(|zone| zone.id == *id));
            inner.choose(cx, chosen);
            inner.area.redraw(cx);
        }
    }

    /// Another board, with nothing of the last one left.
    pub(crate) fn open_board(&self, cx: &mut Cx, board: Board) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.faces.clear();
            inner.gesture = None;
            inner.bright = None;
            inner.no_guesses = false;
            inner.board = Board::default();
            inner.choose(cx, Selection::default());
        }
        self.set_board(cx, board);
        self.fit(cx);
    }

    /// Photos of the people on the board, by the remote id of their chat.
    #[cfg(feature = "telegram")]
    pub(crate) fn set_photos(&self, cx: &mut Cx, photos: HashMap<String, Texture>) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.photos = photos;
            inner.area.redraw(cx);
        }
    }

    /// Pictures of the files on the board, by blob.
    #[cfg(feature = "telegram")]
    pub(crate) fn set_pictures(&self, cx: &mut Cx, pictures: HashMap<String, Texture>) {
        if let Some(mut inner) = self.borrow_mut() {
            let inner = &mut *inner;
            inner.pictures = pictures
                .into_iter()
                .filter_map(|(blob, picture)| {
                    let (width, height) = picture.get_format(cx).vec_width_height()?;
                    (width > 0 && height > 0).then(|| (blob, (picture, dvec2(width as f64, height as f64))))
                })
                .collect();
            for card in inner.board.cards.iter().filter(|card| matches!(card.content, Content::File { .. })) {
                inner.faces.remove(&card.id);
            }
            inner.area.redraw(cx);
        }
    }

    /// Leaves only these cards bright, None: all; and can hide the lines that are only guesses.
    pub(crate) fn set_dimmed(&self, cx: &mut Cx, bright: Option<HashSet<u64>>, no_guesses: bool) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.bright = bright;
            inner.no_guesses = no_guesses;
            inner.area.redraw(cx);
        }
    }

    pub(crate) fn select_all(&self, cx: &mut Cx) {
        if let Some(mut inner) = self.borrow_mut() {
            let all = inner.board.cards.iter().map(|card| card.id).collect();
            inner.choose(cx, Selection::cards(all));
            inner.area.redraw(cx);
        }
    }

    /// Where these cards are, None: all, in drawing order.
    pub(crate) fn places(&self, ids: Option<&[u64]>) -> Vec<Place> {
        let Some(inner) = self.borrow() else { return Vec::new() };
        let cards = inner.board.cards.iter().filter(|card| ids.is_none_or(|ids| ids.contains(&card.id)));
        cards
            .map(|card| {
                let Rect { pos, size } = inner.bounds(card);
                (card.id, pos.x, pos.y, size.x, size.y)
            })
            .collect()
    }

    pub(crate) fn board(&self) -> Option<Board> {
        self.borrow().map(|inner| inner.board.clone())
    }

    pub(crate) fn selected(&self) -> Selection {
        self.borrow().map(|inner| inner.selected.clone()).unwrap_or_default()
    }

    pub(crate) fn choose(&self, cx: &mut Cx, selection: Selection) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.choose(cx, selection);
            inner.area.redraw(cx);
        }
    }

    /// Chooses a card and brings it to the middle.
    pub(crate) fn show_card(&self, cx: &mut Cx, id: u64) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.show = Some(id);
            inner.choose(cx, Selection::cards(vec![id]));
            inner.area.redraw(cx);
        }
    }

    pub(crate) fn remove_selected(&self, cx: &mut Cx) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.remove_selected(cx);
        }
    }

    /// The area around the chosen cards, with room for a title.
    pub(crate) fn around_selected(&self) -> Option<(f64, f64, f64, f64)> {
        let inner = self.borrow()?;
        let chosen = inner.board.cards.iter().filter(|card| inner.selected.cards.contains(&card.id));
        let all = chosen.map(|card| inner.bounds(card)).reduce(around)?;
        Some((all.pos.x - 16.0, all.pos.y - 16.0 - ZONE_TITLE, all.size.x + 32.0, all.size.y + 32.0 + ZONE_TITLE))
    }

    pub(crate) fn zoom(&self) -> f64 {
        self.borrow().map_or(1.0, |inner| inner.view.zoom)
    }

    /// Zooms around the middle of the window.
    pub(crate) fn set_zoom(&self, cx: &mut Cx, zoom: f64) {
        if let Some(mut inner) = self.borrow_mut() {
            let view = inner.view.zoomed(inner.rect.size * 0.5, zoom / inner.view.zoom);
            inner.set_view(cx, view);
        }
    }

    /// The canvas point in the middle of the window, for the top left corner of a new card.
    pub(crate) fn center(&self) -> (f64, f64) {
        self.borrow().map_or((0.0, 0.0), |inner| {
            let middle = inner.view.to_canvas(inner.rect.size * 0.5);
            (middle.x - CARD_WIDTH * 0.5, middle.y - 40.0)
        })
    }

    /// Shows all cards from the next draw on.
    pub(crate) fn fit(&self, cx: &mut Cx) {
        if let Some(mut inner) = self.borrow_mut() {
            inner.fit = true;
            inner.area.redraw(cx);
        }
    }

    pub(crate) fn action(&self, actions: &Actions) -> Vec<BoardAction> {
        actions.filter_widget_actions_cast(self.widget_uid()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64) -> Rect {
        Rect { pos: dvec2(x, y), size: dvec2(100.0, 50.0) }
    }

    #[test]
    fn zoom_keeps_the_point_under_the_cursor() {
        let view = View { origin: dvec2(30.0, -20.0), zoom: 1.0 };
        let cursor = dvec2(200.0, 90.0);
        let zoomed = view.zoomed(cursor, 1.7);
        assert!((zoomed.to_canvas(cursor) - view.to_canvas(cursor)).length() < 1e-9);
        assert!((zoomed.to_screen(zoomed.to_canvas(cursor)) - cursor).length() < 1e-9);
        assert_eq!((view.zoomed(cursor, 99.0).zoom, view.zoomed(cursor, 0.0).zoom), (MAX_ZOOM, MIN_ZOOM));
    }

    #[test]
    fn fitting_centres_everything_and_never_enlarges() {
        let size = dvec2(800.0, 600.0);
        let middle = |bounds: Rect| View::fitting(bounds, size).to_screen(bounds.pos + bounds.size * 0.5);
        assert!((middle(rect(500.0, 900.0)) - dvec2(400.0, 355.0)).length() < 1e-9, "below the buttons");
        assert_eq!(View::fitting(rect(0.0, 0.0), size).zoom, 1.0);
        let wide = Rect { pos: dvec2(-10.0, 0.0), size: dvec2(1440.0, 10.0) };
        assert_eq!(View::fitting(wide, size).zoom, 0.5);
    }

    #[test]
    fn the_top_card_and_its_handle_are_met_first() {
        let cards = [(1, rect(0.0, 0.0)), (2, rect(50.0, 0.0))];
        assert_eq!(hit(&cards, dvec2(70.0, 10.0), 8.0, 4.0), Some((2, Part::Body)));
        assert_eq!(hit(&cards, dvec2(10.0, 10.0), 8.0, 4.0), Some((1, Part::Body)));
        assert_eq!(hit(&cards, dvec2(155.0, 25.0), 8.0, 4.0), Some((2, Part::Handle)), "the handle sticks out of the card");
        assert_eq!(hit(&cards, dvec2(100.0, 25.0), 8.0, 4.0), Some((2, Part::Body)), "a covered handle is not met");
        assert_eq!(hit(&cards, dvec2(148.0, 5.0), 8.0, 4.0), Some((2, Part::Edge)));
        assert_eq!(hit(&cards, dvec2(300.0, 10.0), 8.0, 4.0), None);
    }

    #[test]
    fn the_map_shows_everything_and_a_point_of_it_leads_back() {
        let all = Rect { pos: dvec2(-5000.0, 200.0), size: dvec2(20_000.0, 900.0) };
        let frame = Rect { pos: dvec2(16.0, 500.0), size: MAP };
        let map = mapped(all, frame);
        let shown = map.rect_to_screen(all);
        assert!(frame.contains(shown.pos) && frame.contains(shown.pos + shown.size));
        let point = dvec2(1234.0, 567.0);
        assert!((map.to_canvas(map.to_screen(point)) - point).length() < 1e-6);
    }

    #[test]
    fn a_picture_keeps_its_shape_and_is_never_enlarged() {
        assert_eq!(picture_size(dvec2(400.0, 200.0), 200.0), dvec2(200.0, 100.0));
        assert_eq!(picture_size(dvec2(100.0, 640.0), 200.0), dvec2(50.0, 320.0));
        assert_eq!(picture_size(dvec2(20.0, 10.0), 200.0), dvec2(20.0, 10.0));
    }

    #[test]
    fn a_moved_thing_lands_on_the_grid() {
        let from = dvec2(5.0, -40.0);
        assert_eq!(from + snapped_by(from, dvec2(30.0, 1.0)), dvec2(28.0, -28.0));
    }

    #[test]
    fn a_line_is_met_along_its_curve() {
        let line = curve(dvec2(0.0, 0.0), dvec2(200.0, 100.0), 1.0);
        assert_eq!((along(line, 0.0), along(line, 0.5), along(line, 1.0)), (line[0], dvec2(100.0, 50.0), line[3]));
        assert!(distance(line, dvec2(101.0, 52.0)) < 3.0);
        assert!(distance(line, dvec2(20.0, 90.0)) > 30.0);
    }

    #[test]
    fn a_line_stays_inside_its_hull() {
        // The ends are close and one over the other: the curve bulges out on both sides of them.
        let line = curve(dvec2(0.0, 0.0), dvec2(10.0, 100.0), 1.0);
        let hull = hull(line, 2.0);
        assert_eq!((hull.pos, hull.size), (dvec2(-32.0, -2.0), dvec2(74.0, 104.0)));
        assert!((0..=50).all(|n| hull.contains(along(line, f64::from(n) / 50.0))));
        assert!(along(line, 0.2).x > 10.0, "the ends alone do not bound it");
    }

    #[test]
    fn lines_join_the_sides_that_face_each_other() {
        let (left, right) = (rect(0.0, 0.0), rect(300.0, 0.0));
        let ends = |a, b| {
            let line = joint(a, b, 1.0);
            (line[0], line[3])
        };
        assert_eq!(ends(left, right), (dvec2(100.0, 25.0), dvec2(300.0, 25.0)));
        assert_eq!(ends(right, left), (dvec2(300.0, 25.0), dvec2(100.0, 25.0)));
        let below = rect(20.0, 200.0);
        assert_eq!(ends(left, below), (dvec2(50.0, 50.0), dvec2(70.0, 200.0)));
        assert_eq!(ends(below, left), (dvec2(70.0, 200.0), dvec2(50.0, 50.0)));
        assert!(!overlap(left, right) && overlap(around(left, right), rect(150.0, 10.0)));
    }
}

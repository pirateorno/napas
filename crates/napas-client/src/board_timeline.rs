//! The Board's timeline: a row for every person or chat, what happened to them along local time.

use std::cmp::Reverse;

use jiff::{Timestamp, ToSpan, civil::Date, tz::TimeZone};
use makepad_widgets::{makepad_draw::shader::draw_text::TextOverflow, *};
use napas_core::model::EntityId;

use crate::skin::color;

const MINUTE: i64 = 60_000;
const DAY: i64 = 1440 * MINUTE;
const HEAD: f64 = 44.0;
const ROW: f64 = 28.0;
const LEGEND: f64 = 24.0;
/// The online band lies under the marks of its row.
const BAND: f64 = 20.0;
/// Room for one label of the scale.
const LABEL: f64 = 64.0;
const REACH: f64 = 5.0;
const DRAG_START: f64 = 4.0;
/// Events of a row read out one by one; the rest are only counted.
const SPOKEN: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PointKind {
    Message,
    Edit,
    Deleted,
    Profile,
    /// Until this time, in unix milliseconds.
    Online(i64),
}

const TITLES: [&str; 5] = ["Сообщение", "Правка", "Удалено", "Профиль", "В сети"];
const ONLINE: usize = 4;

impl PointKind {
    /// Index in [`TITLES`]; the rarer of two marks at one place has the greater one.
    fn shape(self) -> usize {
        match self {
            Self::Message => 0,
            Self::Edit => 1,
            Self::Deleted => 2,
            Self::Profile => 3,
            Self::Online(_) => ONLINE,
        }
    }
}

pub(crate) struct Point {
    pub(crate) at_ms: i64,
    pub(crate) kind: PointKind,
    pub(crate) text: String,
    /// Its chat and itself.
    pub(crate) message: Option<(EntityId, EntityId)>,
}

impl Point {
    fn end(&self) -> i64 {
        if let PointKind::Online(end) = self.kind { end.max(self.at_ms) } else { self.at_ms }
    }

    fn describe(&self, zone: &TimeZone) -> String {
        let mut text = format!("{} · {}", local(self.at_ms, zone, "%d.%m.%y %H:%M:%S"), TITLES[self.kind.shape()]);
        if let PointKind::Online(_) = self.kind {
            text.push_str(&format!(" до {}", local(self.end(), zone, "%d.%m.%y %H:%M:%S")));
        }
        if !self.text.is_empty() {
            // No pane is wide enough for more, and a message can be thousands of characters.
            text.push_str(": ");
            text.extend(self.text.chars().take(300).map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c }));
        }
        text
    }
}

pub(crate) struct Row {
    pub(crate) name: String,
    pub(crate) points: Vec<Point>,
}

fn local(at_ms: i64, zone: &TimeZone, format: &str) -> String {
    Timestamp::from_millisecond(at_ms).map(|at| at.to_zoned_datetime(zone.clone()).strftime(format).to_string()).unwrap_or_default()
}

/// The visible stretch of time, in unix milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Window {
    start: f64,
    span: f64,
}

impl Window {
    /// Everything there is, with a little air at both sides.
    fn all(rows: &[Row]) -> Option<Self> {
        let points = || rows.iter().flat_map(|row| &row.points);
        let from = points().map(|point| point.at_ms).min()? as f64;
        let to = points().map(Point::end).max()? as f64;
        let span = ((to - from) * 1.04).max((60 * MINUTE) as f64);
        Some(Self { start: (from + to - span) / 2.0, span })
    }

    /// Keeps the time at `part` of the width where it is.
    fn zoomed(self, part: f64, factor: f64, all: Self) -> Self {
        let span = (self.span / factor).clamp(MINUTE as f64, all.span);
        Self { start: self.start + part * (self.span - span), span }.within(all)
    }

    /// At least half of the width stays over the data.
    fn within(self, all: Self) -> Self {
        let span = self.span.min(all.span);
        Self { start: self.start.clamp(all.start - span / 2.0, all.start + all.span - span / 2.0), span }
    }

    fn x(self, at_ms: i64, width: f64) -> f64 {
        (at_ms as f64 - self.start) / self.span * width
    }
}

/// Points of one kind that fall on the same pixel.
#[derive(Debug, PartialEq)]
struct Mark {
    x: f64,
    end: f64,
    shape: usize,
    /// The point to describe and to open: the first with a message, else the first.
    point: usize,
    count: usize,
}

/// `points` are sorted by time.
fn merge(points: &[Point], window: Window, width: f64) -> Vec<Mark> {
    let mut marks: Vec<Mark> = Vec::new();
    let mut last = [None::<usize>; TITLES.len()];
    for (i, point) in points.iter().enumerate() {
        let (x, end) = (window.x(point.at_ms, width), window.x(point.end(), width));
        if x > width {
            break;
        }
        if end < 0.0 {
            continue;
        }
        let (x, end, shape) = (x.max(0.0).floor(), end.min(width).floor(), point.kind.shape());
        if let Some(at) = last[shape]
            && x <= marks[at].end
        {
            let mark = &mut marks[at];
            mark.end = mark.end.max(end);
            mark.count += 1;
            if points[mark.point].message.is_none() && point.message.is_some() {
                mark.point = i;
            }
        } else {
            last[shape] = Some(marks.len());
            marks.push(Mark { x, end, shape, point: i, count: 1 });
        }
    }
    marks
}

/// The mark under a point of the row; `at` is measured from the row's corner of the plot.
fn met(marks: &[Mark], at: Vec2d) -> Option<&Mark> {
    let band = || marks.iter().find(|mark| mark.shape == ONLINE && mark.x - 1.0 <= at.x && at.x <= mark.end + 2.0);
    let near = || {
        let away = |mark: &Mark| (mark.x - at.x).abs();
        let marks = marks.iter().filter(|mark| mark.shape != ONLINE && away(mark) <= REACH);
        marks.min_by(|a, b| away(a).total_cmp(&away(b)).then(Reverse(a.shape).cmp(&Reverse(b.shape))))
    };
    if at.y >= BAND { band().or_else(near) } else { near().or_else(band) }
}

/// Lines of the scale: time, label, and whether a day starts there.
fn scale(window: Window, width: f64, zone: &TimeZone) -> Vec<(i64, String, bool)> {
    let (from, to) = (window.start as i64, (window.start + window.span) as i64);
    let need = window.span * LABEL / width;
    let date = |at: i64| Timestamp::from_millisecond(at).ok().map(|at| at.to_zoned_datetime(zone.clone()).date());
    // Near the ends of the calendar there is nothing to label.
    let Some(mut day) = date(from) else {
        return Vec::new();
    };
    let minutes = [1, 5, 15, 30, 60, 180, 360, 720].into_iter().find(|step| (step * MINUTE) as f64 >= need);
    let days = [1, 2, 7, 14, 30, 91, 365].into_iter().find(|step| (step * DAY) as f64 >= need);
    let days = if minutes.is_some() { 1 } else { days.unwrap_or_else(|| (need / (365 * DAY) as f64).ceil() as i64 * 365) };
    // Counted from a fixed day, or the lines would jump while the pane is dragged.
    let passed = i64::from((day - Date::constant(1970, 1, 1)).get_days());
    day = day.saturating_sub(passed.rem_euclid(days).days());
    let mut lines: Vec<(i64, String, bool)> = Vec::new();
    loop {
        for minute in (0..1440).step_by(minutes.unwrap_or(1440) as usize) {
            let time = day.at((minute / 60) as i8, (minute % 60) as i8, 0, 0);
            let Ok(at) = zone.to_ambiguous_timestamp(time).compatible().map(Timestamp::as_millisecond) else {
                return lines;
            };
            if at > to {
                return lines;
            }
            // An hour skipped by the clock lands on the next one.
            if at < from || lines.last().is_some_and(|line| line.0 >= at) {
                continue;
            }
            let format = if minute > 0 { "%H:%M" } else if days >= 30 { "%d.%m.%y" } else { "%d.%m" };
            lines.push((at, local(at, zone, format), minute == 0));
        }
        match day.checked_add(days.days()) {
            Ok(next) => day = next,
            Err(_) => return lines,
        }
    }
}

/// What a screen reader says: counts, then the newest events.
fn spoken(rows: &[Row], zone: &TimeZone) -> String {
    let mut text = "Хронология".to_owned();
    for row in rows {
        text.push_str(&format!(". {}", row.name));
        if row.points.is_empty() {
            text.push_str(": нет событий");
        }
        for (shape, title) in TITLES.iter().enumerate() {
            let count = row.points.iter().filter(|point| point.kind.shape() == shape).count();
            if count > 0 {
                text.push_str(&format!(", {title}: {count}"));
            }
        }
        for point in row.points.iter().rev().take(SPOKEN) {
            text.push_str(&format!(". {}", point.describe(zone)));
        }
    }
    text
}

fn draw_label(draw: &mut DrawText, cx: &mut Cx2d, pos: Vec2d, width: f64, text: &str) {
    if width <= 0.0 {
        return;
    }
    draw.max_lines = 1;
    draw.text_overflow = TextOverflow::Ellipsis;
    let text = draw.layout(cx, 0.0, 0.0, Some(width as f32), false, Align::default(), text);
    // Makepad keeps the ellipsis even when it alone is wider than the slot.
    if text.size_in_lpxs.width <= width as f32 {
        draw.draw_walk_laidout(cx, Walk { abs_pos: Some(pos), width: Size::fit(), height: Size::fit(), ..Walk::default() }, &text);
    }
}

/// Every kind has its own outline, so colour is never the only difference.
fn draw_shape(draw: &mut DrawColor, cx: &mut Cx2d, at: Vec2d, shape: usize, length: f64) {
    let mut part = |x: f64, y: f64, w: f64, h: f64| draw.draw_abs(cx, rect(x, y, w, h).translate(at));
    match shape {
        // A tall line.
        0 => part(-1.0, 4.0, 2.0, 14.0),
        // A line broken in the middle.
        1 => {
            part(-1.0, 4.0, 3.0, 5.0);
            part(-1.0, 13.0, 3.0, 5.0);
        }
        // An empty box.
        2 => {
            part(-4.0, 7.0, 9.0, 2.0);
            part(-4.0, 14.0, 9.0, 2.0);
            part(-4.0, 9.0, 2.0, 5.0);
            part(3.0, 9.0, 2.0, 5.0);
        }
        // A full box.
        3 => part(-4.0, 7.0, 9.0, 9.0),
        // A band.
        _ => part(0.0, BAND + 1.0, length.max(2.0), 4.0),
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) enum BoardTimelineAction {
    #[default]
    None,
    /// Go to this message: its chat and itself.
    Open(EntityId, EntityId),
}

#[derive(Script, ScriptHook, Widget)]
pub struct BoardTimeline {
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
    draw_bar: DrawColor,
    #[live]
    draw_text: DrawText,
    #[rust]
    rows: Vec<Row>,
    #[rust]
    spoken: String,
    /// None: there is nothing to show.
    #[rust]
    all: Option<Window>,
    #[rust]
    window: Window,
    /// The first visible row.
    #[rust]
    top: usize,
    #[rust]
    pane: Rect,
    /// The window and the first row when the pane was pressed, and whether it was dragged since.
    #[rust]
    held: Option<(Window, usize, bool)>,
    #[rust]
    hovered: Option<String>,
}

impl BoardTimeline {
    fn left(&self) -> f64 {
        (self.pane.size.x * 0.3).min(140.0)
    }

    fn plot_width(&self) -> f64 {
        (self.pane.size.x - self.left() - 12.0).max(2.0)
    }

    fn fits(&self) -> usize {
        (((self.pane.size.y - HEAD - LEGEND) / ROW) as usize).max(1)
    }

    fn scroll_to(&mut self, top: f64) {
        self.top = (top.max(0.0) as usize).min(self.rows.len().saturating_sub(self.fits()));
    }

    /// The text for what is under the pointer, and the message a click opens.
    fn under(&self, abs: Vec2d) -> Option<(String, Option<&(EntityId, EntityId)>)> {
        self.all?;
        let at = abs - self.pane.pos - dvec2(self.left(), HEAD);
        if at.y < 0.0 || at.y >= self.fits() as f64 * ROW {
            return None;
        }
        let row = self.rows.get(self.top + (at.y / ROW) as usize)?;
        if at.x < -REACH {
            return Some((row.name.clone(), None));
        }
        let marks = merge(&row.points, self.window, self.plot_width());
        let mark = met(&marks, dvec2(at.x, at.y % ROW))?;
        let point = &row.points[mark.point];
        let more = if mark.count > 1 { format!(" (и ещё {} рядом)", mark.count - 1) } else { String::new() };
        // The count goes before the text, which may be cut.
        Some((format!("{}{more} · {}", row.name, point.describe(&TimeZone::system())), point.message.as_ref()))
    }

    fn hover(&mut self, cx: &mut Cx, abs: Vec2d) {
        let (text, opens) = self.under(abs).map_or((None, false), |(text, message)| (Some(text), message.is_some()));
        cx.set_cursor(if opens { MouseCursor::Hand } else { MouseCursor::Default });
        if self.hovered != text {
            self.hovered = text;
            self.area.redraw(cx);
        }
    }

    fn drag(&mut self, cx: &mut Cx, by: Vec2d) {
        let (Some(all), Some((window, top, moved))) = (self.all, self.held) else {
            return;
        };
        if !moved && by.length() < DRAG_START {
            return;
        }
        self.held = Some((window, top, true));
        self.window = Window { start: window.start - by.x / self.plot_width() * window.span, ..window }.within(all);
        self.scroll_to((top as f64 - by.y / ROW).round());
        self.hovered = None;
        self.area.redraw(cx);
    }
}

impl BoardTimelineRef {
    /// The same rows again keep the zoom and the place.
    pub(crate) fn set_data(&self, cx: &mut Cx, mut rows: Vec<Row>) {
        if let Some(mut timeline) = self.borrow_mut() {
            for row in &mut rows {
                // A time outside the calendar cannot be drawn and would stretch the scale.
                row.points.retain(|point| Timestamp::from_millisecond(point.at_ms).and(Timestamp::from_millisecond(point.end())).is_ok());
                row.points.sort_by_key(|point| point.at_ms);
            }
            let all = Window::all(&rows);
            let same = timeline.all.is_some() && timeline.rows.iter().map(|row| &row.name).eq(rows.iter().map(|row| &row.name));
            timeline.window = match all {
                // Messages and online spans come one after the other: only a zoomed view stays put.
                Some(all) if same && timeline.all != Some(timeline.window) => timeline.window.within(all),
                all => all.unwrap_or_default(),
            };
            if !same {
                timeline.top = 0;
            }
            timeline.all = all;
            timeline.spoken = spoken(&rows, &TimeZone::system());
            timeline.rows = rows;
            timeline.held = None;
            timeline.hovered = None;
            timeline.area.redraw(cx);
        }
    }
}

impl Widget for BoardTimeline {
    fn semantics(&self, _cx: &Cx, node: &mut a11y_tree::Node) {
        node.role = a11y_tree::Role::Canvas;
        makepad_platform::a11y::set_string(&mut node.name, &self.spoken);
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        match event.hits(cx, self.area) {
            Hit::FingerDown(down) if down.is_primary_hit() => {
                cx.set_key_focus(self.area);
                self.held = Some((self.window, self.top, false));
            }
            Hit::FingerMove(finger) => self.drag(cx, finger.abs - finger.abs_start),
            Hit::FingerUp(up) => {
                self.drag(cx, up.abs - up.abs_start);
                if let Some((_, _, false)) = self.held.take()
                    && !up.cancelled
                    && let Some((chat, message)) = self.under(up.abs).and_then(|(_, message)| message.cloned())
                {
                    cx.widget_action(self.uid, BoardTimelineAction::Open(chat, message));
                }
            }
            Hit::FingerHoverIn(over) | Hit::FingerHoverOver(over) => self.hover(cx, over.abs),
            Hit::FingerHoverOut(_) => {
                self.hovered = None;
                self.area.redraw(cx);
            }
            Hit::FingerScroll(wheel) if self.held.is_none() => {
                let x = wheel.abs.x - self.pane.pos.x - self.left();
                if x < 0.0 || wheel.modifiers.shift {
                    // Over the names, or with Shift (which some systems turn sideways), the wheel moves the rows.
                    let by = if wheel.scroll.y != 0.0 { wheel.scroll.y } else { wheel.scroll.x };
                    self.scroll_to(self.top as f64 + by.signum() * (by.abs() / ROW).ceil());
                } else if let Some(all) = self.all {
                    let part = (x / self.plot_width()).min(1.0);
                    self.window = self.window.zoomed(part, (-wheel.scroll.y * 0.0015).exp(), all);
                }
                self.hover(cx, wheel.abs);
                self.area.redraw(cx);
            }
            Hit::KeyDown(key) => {
                let Some(all) = self.all else {
                    return;
                };
                let zoom = key.modifiers.control;
                let step = self.window.span / 8.0;
                match key.key_code {
                    KeyCode::ArrowUp if zoom => self.window = self.window.zoomed(0.5, 1.25, all),
                    KeyCode::ArrowDown if zoom => self.window = self.window.zoomed(0.5, 0.8, all),
                    KeyCode::ArrowUp => self.scroll_to(self.top as f64 - 1.0),
                    KeyCode::ArrowDown => self.scroll_to(self.top as f64 + 1.0),
                    KeyCode::ArrowLeft => self.window = Window { start: self.window.start - step, ..self.window }.within(all),
                    KeyCode::ArrowRight => self.window = Window { start: self.window.start + step, ..self.window }.within(all),
                    _ => return,
                }
                self.hovered = None;
                self.area.redraw(cx);
            }
            _ => {}
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, walk: Walk) -> DrawStep {
        cx.begin_turtle(walk, Layout::default());
        self.pane = cx.turtle().rect();
        // The pane may have grown since the rows were scrolled.
        self.scroll_to(self.top as f64);
        let (pane, left, width, fits, window) = (self.pane, self.left(), self.plot_width(), self.fits(), self.window);
        let text = color(0xe8eff8, 0x1b2230, 0xe0e0e0, 0x000000, 0xe6eef8, 0x1e1e1e);
        let muted = color(0x9caac2, 0x5b6577, 0xb0b0b0, 0x404040, 0xa6b6cc, 0x5a6779);
        let accent = color(0xa6d6ff, 0x2563c9, 0x40e0ff, 0x000080, 0x8cc4ff, 0x0066cc);
        let track = color(0x24364a, 0xe6eaf2, 0x404040, 0xd4d4d4, 0x26354a, 0xececec);
        let grid = color(0x33475c, 0xd5dbe7, 0x707070, 0x808080, 0x2f4566, 0xb9d1ea);
        let orange = color(0xffb45e, 0xc25e00, 0xffb040, 0xa04000, 0xffb45e, 0xc25e00);
        let green = color(0x6fd694, 0x238a4b, 0x40e080, 0x008000, 0x6fd694, 0x238a4b);
        let red = color(0xffb0aa, 0xc62828, 0xff6060, 0xc00000, 0xff8a80, 0xc42b1c);
        let violet = color(0xc3a0ff, 0x7b4fd0, 0xd080ff, 0x800080, 0xc3a0ff, 0x7b4fd0);
        let colors = [accent, orange, red, violet, green];
        self.draw_text.color = text;
        if self.all.is_none() {
            draw_label(&mut self.draw_text, cx, pane.pos, pane.size.x, "Событий нет");
            cx.end_turtle_with_area(&mut self.area);
            return DrawStep::done();
        }
        let zone = TimeZone::system();
        let heading = self.hovered.clone().unwrap_or_else(|| {
            let edge = |at: f64| local(at as i64, &zone, "%d.%m.%y %H:%M");
            format!("{} — {}", edge(window.start), edge(window.start + window.span))
        });
        draw_label(&mut self.draw_text, cx, pane.pos, pane.size.x, &heading);

        let shown = fits.min(self.rows.len() - self.top);
        for n in 0..shown {
            self.draw_bar.color = track;
            self.draw_bar.draw_abs(cx, rect(left, HEAD + n as f64 * ROW + 2.0, width, ROW - 3.0).translate(pane.pos));
        }
        for (at, label, midnight) in scale(window, width, &zone) {
            let x = left + window.x(at, width);
            self.draw_bar.color = if midnight { muted } else { grid };
            self.draw_bar.draw_abs(cx, rect(x, HEAD, 1.0, shown as f64 * ROW).translate(pane.pos));
            self.draw_text.color = if midnight { text } else { muted };
            // The last label may not fit before the edge.
            draw_label(&mut self.draw_text, cx, pane.pos + dvec2(x, 24.0), (pane.size.x - x).min(LABEL), &label);
        }
        for (n, row) in self.rows.iter().skip(self.top).take(shown).enumerate() {
            let origin = pane.pos + dvec2(0.0, HEAD + n as f64 * ROW);
            self.draw_text.color = text;
            draw_label(&mut self.draw_text, cx, origin + dvec2(0.0, 6.0), left - 10.0, &row.name);
            let mut marks = merge(&row.points, window, width);
            // The rarer ones on top.
            marks.sort_by_key(|mark| mark.shape);
            for mark in marks {
                self.draw_bar.color = colors[mark.shape];
                draw_shape(&mut self.draw_bar, cx, origin + dvec2(left + mark.x, 0.0), mark.shape, mark.end - mark.x);
            }
        }
        if shown < self.rows.len() {
            let (count, height) = (self.rows.len() as f64, shown as f64 * ROW);
            self.draw_bar.color = muted;
            let thumb = rect(pane.size.x - 5.0, HEAD + self.top as f64 / count * height, 3.0, (shown as f64 / count * height).max(8.0));
            self.draw_bar.draw_abs(cx, thumb.translate(pane.pos));
        }
        let each = pane.size.x / TITLES.len() as f64;
        for (shape, title) in TITLES.iter().enumerate() {
            let at = pane.pos + dvec2(shape as f64 * each, HEAD + shown as f64 * ROW + 2.0);
            self.draw_bar.color = colors[shape];
            // The band is drawn low in a row; here it stands beside its name.
            let place = if shape == ONLINE { dvec2(0.0, 11.0 - BAND - 3.0) } else { dvec2(6.0, 0.0) };
            draw_shape(&mut self.draw_bar, cx, at + place, shape, 12.0);
            self.draw_text.color = muted;
            draw_label(&mut self.draw_text, cx, at + dvec2(18.0, 4.0), each - 22.0, title);
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use napas_core::model::ServiceId;

    fn point(at_ms: i64, kind: PointKind) -> Point {
        Point { at_ms, kind, text: String::new(), message: None }
    }

    fn id(id: &str) -> EntityId {
        EntityId { service: ServiceId("telegram".into()), remote: id.into() }
    }

    #[test]
    fn points_of_a_kind_on_one_pixel_become_one_mark() {
        let mut points: Vec<_> = (0..10_000).map(|i| point(i * 10, PointKind::Message)).collect();
        points[3].message = Some((id("chat"), id("message")));
        points.insert(1, point(5, PointKind::Deleted));
        // 100 pixels for 100 seconds.
        let marks = merge(&points, Window { start: 0.0, span: 100_000.0 }, 100.0);
        assert_eq!(marks.len(), 101);
        assert_eq!(marks.iter().map(|mark| mark.count).sum::<usize>(), points.len());
        // The mark opens the one message that can be opened, now one place further.
        assert_eq!((marks[0].point, marks[0].count), (4, 100));
        // The rarer mark wins at the same place, the nearer one elsewhere.
        assert_eq!(met(&marks, dvec2(0.0, 10.0)).unwrap().shape, 2);
        assert_eq!(met(&marks, dvec2(3.0, 10.0)).unwrap().x, 3.0);
        assert!(met(&marks, dvec2(120.0, 10.0)).is_none());
    }

    #[test]
    fn online_is_cut_to_the_window_and_met_under_the_marks() {
        let points = [
            point(-50, PointKind::Online(-10)),
            point(-5, PointKind::Online(20)),
            point(10, PointKind::Message),
            point(20, PointKind::Online(30)),
            point(90, PointKind::Online(500)),
            point(400, PointKind::Message),
        ];
        let marks = merge(&points, Window { start: 0.0, span: 100.0 }, 100.0);
        let places: Vec<_> = marks.iter().map(|mark| (mark.shape, mark.x, mark.end, mark.count)).collect();
        assert_eq!(places, [(ONLINE, 0.0, 30.0, 2), (0, 10.0, 10.0, 1), (ONLINE, 90.0, 100.0, 1)]);
        assert_eq!(met(&marks, dvec2(10.0, 8.0)).unwrap().shape, 0);
        assert_eq!(met(&marks, dvec2(10.0, BAND + 2.0)).unwrap().shape, ONLINE);
        assert_eq!(met(&marks, dvec2(25.0, 8.0)).unwrap().shape, ONLINE);
    }

    #[test]
    fn zoom_keeps_the_time_under_the_pointer_and_stays_near_the_data() {
        let row = |points| Row { name: String::new(), points };
        assert_eq!(Window::all(&[row(vec![])]), None);
        let one = Window::all(&[row(vec![point(DAY, PointKind::Message)])]).unwrap();
        assert_eq!((one.span, one.x(DAY, 100.0)), ((60 * MINUTE) as f64, 50.0));
        let all = Window { start: 0.0, span: DAY as f64 };
        let near = all.zoomed(0.25, 4.0, all);
        assert_eq!(near, Window { start: DAY as f64 * 0.1875, span: DAY as f64 / 4.0 });
        assert_eq!(near.zoomed(0.5, 0.0001, all).span, all.span);
        assert_eq!(all.zoomed(0.5, 1e9, all).span, MINUTE as f64);
        assert_eq!(Window { start: 1e15, ..all }.within(all).start, all.span / 2.0);
    }

    #[test]
    fn the_scale_follows_the_local_clock() {
        // Explicit rules keep the test independent of the machine's zone database.
        let zone = TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").unwrap();
        let start = "2024-03-10T04:30:00Z".parse::<Timestamp>().unwrap().as_millisecond() as f64;
        let labels = |span: i64, width: f64| scale(Window { start, span: span as f64 }, width, &zone).into_iter().map(|line| line.1).collect::<Vec<_>>();
        // 02:00 does not exist on that day.
        assert_eq!(labels(5 * 60 * MINUTE, 400.0), ["10.03", "01:00", "03:00", "04:00", "05:00"]);
        assert_eq!(labels(3 * DAY, 300.0), ["10.03", "11.03", "12.03", "13.03"]);
        assert!(labels(20_000 * DAY, 640.0).len() <= 11);
    }

    #[test]
    fn events_are_read_out_on_one_line_and_not_without_end() {
        let mut points: Vec<_> = (0..100).map(|i| point(i, PointKind::Message)).collect();
        points.push(Point { text: "до\nпосле".into(), ..point(DAY, PointKind::Edit) });
        let text = spoken(&[Row { name: "Оля".into(), points }, Row { name: "Макс".into(), points: vec![] }], &TimeZone::UTC);
        assert!(text.starts_with("Хронология. Оля, Сообщение: 100, Правка: 1. 02.01.70 00:00:00 · Правка: до после. "));
        assert!(text.ends_with(". Макс: нет событий"));
        assert_eq!(text.matches("01.01.70").count(), SPOKEN - 1);
    }
}

//! Presence on the Board. All rows use the same local clock, even on a 23- or 25-hour day.

use std::borrow::Cow;

use jiff::{Timestamp, ToSpan, ZonedDateTime, civil::Date, tz::Offset};
use makepad_widgets::{makepad_draw::shader::draw_text::TextOverflow, *};
use napas_core::storage::OnlineSpan;

use crate::skin::color;

const DAYS: usize = 14;
const DAY: i64 = 86_400;
const WEEK: [&str; 7] = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"];

/// Lower bound for presence_log. At a midnight fold include both occurrences.
pub(crate) fn since(now: &ZonedDateTime) -> i64 {
    let first = now.date().saturating_sub((DAYS as i64 - 1).days());
    let midnight = now.time_zone().to_ambiguous_timestamp(first.at(0, 0, 0, 0));
    midnight.earlier().unwrap_or(Timestamp::MIN).as_second()
}

#[derive(Debug, PartialEq)]
struct Bar {
    // Wall seconds, including 86400 for a right endpoint at midnight.
    from: i64,
    to: i64,
    offset: Offset,
    open: bool,
}

impl Bar {
    fn times(&self) -> String {
        let clock = |s: i64| format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
        let mut times = clock(self.from);
        if self.to != self.from {
            times.push_str(&format!("–{}", clock(self.to)));
        }
        if self.open {
            times.push_str(" сейчас");
        }
        format!("{times} UTC{}", self.offset)
    }
}

struct Day {
    label: String,
    bars: Vec<Bar>,
}

fn prepare(spans: &[OnlineSpan], now: &ZonedDateTime) -> Vec<Day> {
    let mut days: Vec<_> = (0..DAYS)
        .map(|i| {
            let date = now.date().saturating_sub((i as i64).days());
            let weekday = WEEK[date.weekday().to_monday_zero_offset() as usize];
            let label = if i == 0 {
                "Сегодня".into()
            } else {
                format!("{weekday} {:02}.{:02}", date.day(), date.month())
            };
            Day { label, bars: Vec::new() }
        })
        .collect();

    let start = since(now);
    let zone = now.time_zone();
    let end = now.timestamp().as_second();
    let today = (end + i64::from(now.offset().seconds())).div_euclid(DAY);
    // Merge in absolute time. Identical wall times in a repeated hour can be separate visits.
    let mut visits: Vec<_> = spans
        .iter()
        .filter_map(|span| {
            let to = span.to.unwrap_or(end).min(end);
            (span.from <= to && (to > start || span.from == start)).then_some((
                span.from.max(start),
                to,
                span.to.is_none(),
            ))
        })
        .collect();
    visits.sort_unstable();
    let mut visits = visits.into_iter().peekable();
    while let Some((mut from, mut to, mut open)) = visits.next() {
        while let Some((_, next, ongoing)) = visits.next_if(|v| v.0 < to || v.0 == from) {
            to = to.max(next);
            open |= ongoing;
        }
        // Also keep a zero-length sighting (e.g. Napas stopped before the end was known).
        while let Ok(at) = Timestamp::from_second(from) {
            let offset = zone.to_offset(at);
            let local = from + i64::from(offset.seconds());
            let second = local.rem_euclid(DAY);
            let mut boundary = from + DAY - second;
            if let Some(change) = zone.following(at).next() {
                boundary = boundary.min(change.timestamp().as_second());
            }
            let until = to.min(boundary);
            let finished = to < boundary || (to == boundary && !open);
            if let Some(day) = days.get_mut((today - local.div_euclid(DAY)) as usize) {
                day.bars.push(Bar { from: second, to: second + (until - from), offset, open: open && finished });
            }
            if finished {
                break;
            }
            from = until;
        }
    }
    days
}

/// Longest run on a clock, so 22–07 is one window. A flat profile has no preferred window.
fn longest(hours: &[usize; 24], matches: impl Fn(usize) -> bool) -> Option<(usize, usize)> {
    let yes = |i: usize| matches(hours[i % 24]);
    (0..24)
        .filter(|&i| yes(i) && !yes(i + 23))
        .map(|i| (i, (i..i + 24).take_while(|&h| yes(h)).count()))
        .max_by_key(|&(_, length)| length)
        .map(|(i, length)| (i, (i + length) % 24))
}

/// The hours of a day touched by its bars.
fn hours(day: &Day) -> [bool; 24] {
    let mut touched = [false; 24];
    for bar in &day.bars {
        let last = (bar.to - 1).max(bar.from);
        touched[bar.from as usize / 3600..=last as usize / 3600].fill(true);
    }
    touched
}

/// The hours when all of `people` are usually online, and when none of them ever was. None: too
/// few days, or no habit to speak of. Hours when Napas itself was away or that are yet to come
/// today say nothing.
fn hint(people: &[Person], away: &[Day], now_hour: usize) -> Option<String> {
    let mut observed = 0;
    // Of those days: how many Napas watched in each hour, and on how many everyone was online.
    let (mut watched, mut together) = ([0; 24], [0; 24]);
    let mut quiet = [true; 24];
    for (row, away) in away.iter().enumerate() {
        let seen: Vec<_> = people.iter().map(|person| hours(&person.days[row])).collect();
        let away = hours(away);
        // A person with an empty row may not have been watched at all that day.
        let counts = people.iter().all(|person| !person.days[row].bars.is_empty());
        observed += usize::from(counts);
        for hour in 0..24 {
            let all = seen.iter().all(|seen| seen[hour]);
            quiet[hour] &= !seen.iter().any(|seen| seen[hour]);
            watched[hour] += usize::from(counts && (all || !away[hour] && (row > 0 || hour <= now_hour)));
            together[hour] += usize::from(counts && all);
        }
    }
    if observed < 5 {
        return None;
    }
    let known = |hour: usize| watched[hour] * 2 >= observed;
    let window = |matches: &dyn Fn(usize) -> bool| longest(&std::array::from_fn(|hour| usize::from(known(hour) && matches(hour))), |flag| flag == 1);
    let online = window(&|hour| together[hour] * 2 >= watched[hour]);
    let quiet = window(&|hour| quiet[hour]);
    let mut text = match (online, people.len()) {
        (Some((a, b)), 1) => format!("Похоже, в сети {a:02}–{b:02} ч"),
        (Some((a, b)), _) => format!("Похоже, вместе в сети {a:02}–{b:02} ч"),
        (None, 1) => return None,
        (None, _) => "Общих часов в сети не видно".to_owned(),
    };
    if let Some((c, d)) = quiet {
        let what = if people.len() == 1 { "тише всего" } else { "все молчат" };
        text.push_str(&format!(", {what} {c:02}–{d:02} ч"));
    }
    Some(text)
}

const HOUR: i64 = 3600;
/// Fewer days than this prove nothing, whatever they look like.
const ENOUGH: usize = 21;
const SHUFFLES: usize = 2000;
/// Times are known to a minute or so: a poll asks for all watched people at once.
const BLUR: i64 = 120;

/// Sorted spans without overlaps. Those of no length are dropped: their end is unknown.
fn merged(spans: &[OnlineSpan], now: i64) -> Vec<(i64, i64)> {
    let mut spans: Vec<_> = spans.iter().map(|span| (span.from, span.to.unwrap_or(now).min(now))).filter(|(from, to)| from < to).collect();
    spans.sort_unstable();
    let mut whole: Vec<(i64, i64)> = Vec::new();
    for (from, to) in spans {
        match whole.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => whole.push((from, to)),
        }
    }
    whole
}

/// One person from a local noon to the next, in seconds since the first.
struct Night {
    /// The longest silence, if it is at least 4 hours.
    quiet: Option<(i64, i64)>,
    left: Vec<i64>,
    came: Vec<i64>,
}

/// None: the person was not seen, or Napas was away too much or too near to the silence.
fn night(visits: &[(i64, i64)], away: &[(i64, i64)], from: i64, to: i64) -> Option<Night> {
    let near = |a: i64, b: i64| away.iter().any(|gap| gap.0 - 600 <= b && a <= gap.1 + 600);
    let inside: Vec<_> = visits.iter().filter(|visit| visit.0 < to && visit.1 > from).map(|visit| (visit.0.max(from), visit.1.min(to))).collect();
    let seen = inside.iter().any(|visit| !away.iter().any(|gap| gap.0 <= visit.0 && visit.1 <= gap.1));
    let missed: i64 = away.iter().map(|gap| (gap.1.min(to) - gap.0.max(from)).max(0)).sum();
    if !seen || missed >= HOUR {
        return None;
    }
    let (mut at, mut quiet) = (from, (from, from));
    for (start, end) in inside.into_iter().chain([(to, to)]) {
        if start - at > quiet.1 - quiet.0 {
            quiet = (at, start);
        }
        at = end;
    }
    let long = quiet.1 - quiet.0 >= 4 * HOUR;
    if long && near(quiet.0, quiet.1) {
        return None;
    }
    // Everyone seems to leave or come when Napas does.
    let edges = |edge: fn(&(i64, i64)) -> i64| visits.iter().map(edge).filter(|&at| from <= at && at < to && !near(at, at)).map(|at| at - from).collect();
    Some(Night { quiet: long.then_some((quiet.0 - from, quiet.1 - from)), left: edges(|visit| visit.1), came: edges(|visit| visit.0) })
}

/// How far apart two silences begin and end together, at most 4 hours.
fn apart(a: &Night, b: &Night) -> i64 {
    let (Some(a), Some(b)) = (a.quiet, b.quiet) else { return 4 * HOUR };
    let differ = |a: i64, b: i64| Some((a - b).abs()).filter(|&by| by > BLUR).unwrap_or(0);
    (differ(a.0, b.0) + differ(a.1, b.1)).min(4 * HOUR)
}

/// The moments when one left and the other came right after.
fn switches(left: &Night, came: &Night) -> Vec<(i64, i64)> {
    let mut came = came.came.iter().copied().peekable();
    let after = |&left: &i64| {
        while came.next_if(|&at| at < left).is_some() {}
        came.next_if(|&at| at - left <= BLUR).map(|at| (left, at))
    };
    left.left.iter().filter_map(after).collect()
}

/// How often shuffled days fit as well as the real ones. Workdays and weekends are shuffled
/// apart, so equal habits alone do not count. `fit` is by day of one and day of the other.
fn chance(weekend: &[bool], fit: impl Fn(usize, usize) -> i64) -> f64 {
    let count = weekend.len();
    let fits: Vec<i64> = (0..count * count).map(|i| fit(i / count, i % count)).collect();
    let total = |order: &[usize]| order.iter().enumerate().map(|(a, &b)| fits[a * count + b]).sum::<i64>();
    let mut order: Vec<_> = (0..count).collect();
    let real = total(&order);
    let groups = [false, true].map(|kind| (0..count).filter(|&day| weekend[day] == kind).collect::<Vec<_>>());
    // SplitMix64 with a fixed seed: the same data always gets the same answer.
    let mut state = 1_u64;
    let mut below = |limit: usize| {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (state ^ (state >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % limit as u64) as usize
    };
    let mut as_good = 1;
    for _ in 1..SHUFFLES {
        for group in &groups {
            for i in (1..group.len()).rev() {
                order.swap(group[i], group[below(i + 1)]);
            }
        }
        as_good += usize::from(total(&order) >= real);
    }
    as_good as f64 / SHUFFLES as f64
}

/// What to say of the matches and what to highlight, which is empty unless a match passed.
#[derive(Default)]
struct Matches {
    text: String,
    quiet: Vec<OnlineSpan>,
    switches: Vec<OnlineSpan>,
}

/// Looks for same-date matches in each pair of `people`.
// shortcut: runs on the UI thread, move it to the worker if the log gets much longer than 90 days.
fn matches(people: &[(&str, &[OnlineSpan])], away: &[OnlineSpan], now: &ZonedDateTime) -> Matches {
    let end = now.timestamp().as_second();
    let away = merged(away, end);
    let visits: Vec<_> = people.iter().map(|person| merged(person.1, end)).collect();
    let noon = |date: Date| Some(now.time_zone().to_ambiguous_timestamp(date.at(12, 0, 0, 0)).earlier().ok()?.as_second());
    let mut found = Matches::default();
    let mut claims = Vec::new();
    let mut refusal = None;
    for (a, b) in (0..people.len()).flat_map(|a| (a + 1..people.len()).map(move |b| (a, b))) {
        let pair = format!("{} и {}", people[a].0, people[b].0);
        let (Some(first_a), Some(first_b)) = (visits[a].first(), visits[b].first()) else {
            refusal.get_or_insert(format!("Совпадения: {pair} — нельзя сравнить, нет данных о выходах в сеть"));
            continue;
        };
        // Before the first visit nobody may have been watching.
        let first = first_a.0.max(first_b.0);
        let mut days = Vec::new();
        let mut weekend = Vec::new();
        for back in 1..=90_i64 {
            let date = now.date().saturating_sub(back.days());
            let (Some(from), Some(to)) = (noon(date), noon(now.date().saturating_sub((back - 1).days()))) else { continue };
            if from < first {
                break;
            }
            if to <= end && let (Some(a), Some(b)) = (night(&visits[a], &away, from, to), night(&visits[b], &away, from, to)) {
                days.push((from, a, b));
                weekend.push(date.weekday().to_monday_zero_offset() >= 5);
            }
        }
        let count = days.len();
        if count < ENOUGH {
            refusal.get_or_insert(format!("Совпадения: {pair} — данных мало, {count} из {ENOUGH} дня"));
            continue;
        }
        // Up to 3 pairs by 2 measures are 6 tries to be lucky.
        let passes = |chance: f64| chance * 6.0 <= 0.05;
        let mut claim = |what: String, chance: f64| {
            let percent = format!("{:.2}", chance * 100.0).replace('.', ",");
            claims.push(format!(
                "Слабая гипотеза: {pair} — {what}. Если перемешать дни, так же или сильнее совпадает в {percent} % случаев. Так бывает и у людей, которые переписываются или живут вместе."
            ));
        };
        let same: Vec<_> = days
            .iter()
            .filter(|(_, a, b)| apart(a, b) <= HOUR)
            .filter_map(|(from, a, b)| {
                let (a, b) = (a.quiet?, b.quiet?);
                Some(OnlineSpan { from: from + a.0.max(b.0), to: Some(from + a.1.min(b.1)) })
            })
            .collect();
        let by_chance = chance(&weekend, |i, j| -apart(&days[i].1, &days[j].2));
        if passes(by_chance) && !same.is_empty() {
            claim(format!("тихие часы совпали с точностью до часа в {} из {count} дней", same.len()), by_chance);
            found.quiet.extend(same);
        }
        let turns = |a: &Night, b: &Night| [switches(a, b), switches(b, a)].concat();
        let by_chance = chance(&weekend, |i, j| turns(&days[i].1, &days[j].2).len() as i64);
        if passes(by_chance) {
            let all: Vec<_> = days
                .iter()
                .flat_map(|(from, a, b)| turns(a, b).into_iter().map(move |(left, came)| OnlineSpan { from: from + left, to: Some(from + came) }))
                .collect();
            claim(format!("один выходит, и в течение 2 минут появляется другой (случаев: {} за {count} дней)", all.len()), by_chance);
            found.switches.extend(all);
        }
    }
    found.text = if !claims.is_empty() {
        claims.join("\n")
    } else if let Some(refusal) = refusal {
        refusal
    } else if people.len() > 1 {
        "Совпадения тихих часов и быстрых смен не сильнее случайных".into()
    } else {
        String::new()
    };
    found
}

/// Something seen at one moment: a profile change, or typing.
struct Mark {
    row: usize,
    second: i64,
    text: String,
    typing: bool,
}

struct Person {
    name: String,
    days: Vec<Day>,
    marks: Vec<Mark>,
}

/// One person's part of the chart, times in unix seconds.
pub(crate) struct Watched {
    pub(crate) name: String,
    pub(crate) spans: Vec<OnlineSpan>,
    /// `(time, what happened, was it only typing)`
    pub(crate) marks: Vec<(i64, String, bool)>,
}

fn place_marks(marks: Vec<(i64, String, bool)>, now: &ZonedDateTime) -> Vec<Mark> {
    let place = |(at, text, typing)| {
        let time = Timestamp::from_second(at).ok()?.to_zoned_datetime(now.time_zone().clone());
        let row = usize::try_from((now.date() - time.date()).get_days()).ok().filter(|row| *row < DAYS)?;
        let second = i64::from(time.hour()) * 3600 + i64::from(time.minute()) * 60 + i64::from(time.second());
        Some(Mark { row, second, text, typing })
    };
    marks.into_iter().filter_map(place).collect()
}

/// More would leave each one a hairline.
pub(crate) const MAX_PEOPLE: usize = 3;

/// The place of a bar in the row when `count` people share it.
fn lane(bar: Rect, index: usize, count: usize) -> Rect {
    let count = count as f64;
    rect(bar.pos.x, 4.0 + (bar.pos.y - 4.0 + 12.0 * index as f64) / count, bar.size.x, (bar.size.y / count).max(2.0))
}

const LEFT: f64 = 72.0;
const TOP: f64 = 44.0;
const ROW: f64 = 20.0;

fn plot_width(width: f64) -> f64 {
    (width - LEFT - 12.0).max(2.0)
}

fn single_line(text: &str) -> Cow<'_, str> {
    const BREAKS: [char; 7] = ['\r', '\n', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'];
    if text.contains(BREAKS) {
        Cow::Owned(text.replace("\r\n", " ").replace(BREAKS, " "))
    } else {
        Cow::Borrowed(text)
    }
}

fn draw_label(draw: &mut DrawText, cx: &mut Cx2d, pos: Vec2d, width: f64, text: &str) {
    if width <= 0.0 {
        return;
    }
    draw.max_lines = 1;
    draw.text_overflow = TextOverflow::Ellipsis;
    let text = draw.layout(cx, 0.0, 0.0, Some(width as f32), false, Align::default(), &single_line(text));
    // Makepad keeps the ellipsis even when it alone is wider than the slot.
    if text.size_in_lpxs.width <= width as f32 {
        draw.draw_walk_laidout(cx, Walk { abs_pos: Some(pos), width: Size::fit(), height: Size::fit(), ..Walk::default() }, &text);
    }
}

impl Day {
    /// Use two lanes on a clock rollback so both occurrences remain reachable.
    fn bounds(&self, bar: &Bar, width: f64) -> Rect {
        let first = self.bars[0].offset;
        let split = self.bars.last().is_some_and(|last| last.offset < first);
        let y = if split && bar.offset != first { 11.0 } else { 4.0 };
        let scale = width / DAY as f64;
        let x = (bar.from as f64 * scale).min(width - 2.0);
        rect(LEFT + x, y, (bar.to as f64 * scale - x).max(2.0), if split { 5.0 } else { 12.0 })
    }
}

fn hover(days: &[Day], width: f64, point: Vec2d) -> Option<(usize, Option<usize>)> {
    if point.y < TOP {
        return None;
    }
    let row = ((point.y - TOP) / ROW) as usize;
    let day = days.get(row)?;
    if day.bars.is_empty() {
        return Some((row, None));
    }
    let p = dvec2(point.x, (point.y - TOP) % ROW);
    let i = day.bars.iter().rposition(|bar| day.bounds(bar, plot_width(width)).contains(p))?;
    Some((row, Some(i)))
}

/// What is under the mouse: the row, the bar of a person, and its words.
struct Hovered {
    row: usize,
    bar: Option<(usize, usize)>,
    text: String,
}

fn describe(people: &[Person], away: &[Day], width: f64, point: Vec2d) -> Option<Hovered> {
    if point.y < TOP || people.is_empty() {
        return None;
    }
    let row = ((point.y - TOP) / ROW) as usize;
    let label = &people[0].days.get(row)?.label;
    let named = |person: &Person| if people.len() > 1 { format!("{} · ", person.name) } else { String::new() };
    let scale = plot_width(width) / DAY as f64;
    let near = |mark: &Mark| (LEFT + mark.second as f64 * scale - point.x).abs();
    // A profile change is rarer than typing and wins over it.
    let mark = people
        .iter()
        .flat_map(|person| person.marks.iter().map(move |mark| (person, mark)))
        .filter(|(_, mark)| mark.row == row && near(mark) <= 4.0)
        .min_by(|(_, a), (_, b)| (a.typing, near(a)).partial_cmp(&(b.typing, near(b))).unwrap_or(std::cmp::Ordering::Equal));
    if let Some((person, mark)) = mark {
        let text = format!("{label} {:02}:{:02} · {}{}", mark.second / 3600, mark.second / 60 % 60, named(person), mark.text);
        return Some(Hovered { row, bar: None, text });
    }
    let inside = (point.y - TOP) % ROW;
    for (n, person) in people.iter().enumerate() {
        // The point as it would be if this person had the row alone.
        let y = 4.0 + (inside - 4.0) * people.len() as f64 - 12.0 * n as f64;
        if (0.0..ROW).contains(&y)
            && let Some((_, Some(bar))) = hover(&person.days, width, dvec2(point.x, TOP + row as f64 * ROW + y))
        {
            let text = format!("{label} · {}{}", named(person), person.days[row].bars[bar].times());
            return Some(Hovered { row, bar: Some((n, bar)), text });
        }
    }
    if let Some((_, Some(bar))) = hover(away, width, point) {
        return Some(Hovered { row, bar: None, text: format!("{label} · Napas не работал {}", away[row].bars[bar].times()) });
    }
    let unknown = people.iter().all(|person| person.days[row].bars.is_empty());
    unknown.then(|| Hovered { row, bar: None, text: format!("{label} · нет данных") })
}

#[derive(Script, ScriptHook, Widget)]
pub struct OnlineChart {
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
    people: Vec<Person>,
    /// When Napas was closed or offline: nobody was watching then.
    #[rust]
    away: Vec<Day>,
    /// Shared quiet windows and quick switches that passed the test, and the words for them.
    #[rust]
    quiet: Vec<Day>,
    #[rust]
    switches: Vec<Day>,
    #[rust]
    note: String,
    #[rust]
    heading: String,
    #[rust]
    hovered: Option<Hovered>,
}

impl OnlineChartRef {
    /// Pass the same local clock reading used for the worker's query.
    pub(crate) fn set_data(&self, cx: &mut Cx, people: Vec<Watched>, away: &[OnlineSpan], now: &ZonedDateTime) {
        if let Some(mut chart) = self.borrow_mut() {
            let compared: Vec<_> = people.iter().take(MAX_PEOPLE).map(|one| (one.name.as_str(), one.spans.as_slice())).collect();
            let found = matches(&compared, away, now);
            chart.quiet = prepare(&found.quiet, now);
            chart.switches = prepare(&found.switches, now);
            chart.note = found.text;
            let person = |one: Watched| Person { name: one.name, days: prepare(&one.spans, now), marks: place_marks(one.marks, now) };
            let people: Vec<_> = people.into_iter().take(MAX_PEOPLE).map(person).collect();
            let away = prepare(away, now);
            let hint = hint(&people, &away, now.hour() as usize);
            chart.heading = hint.unwrap_or_else(|| {
                if people.iter().flat_map(|person| &person.days).all(|day| day.bars.is_empty()) {
                    "За 14 дней нет данных о выходах в сеть".into()
                } else {
                    "В сети за 14 дней".into()
                }
            });
            chart.people = people;
            chart.away = away;
            chart.hovered = None;
            chart.area.redraw(cx);
        }
    }
}

impl Widget for OnlineChart {
    fn semantics(&self, _cx: &Cx, node: &mut a11y_tree::Node) {
        node.role = a11y_tree::Role::Canvas;
        let mut text = self.heading.clone();
        if !self.note.is_empty() {
            text.push_str(&format!(". {}", self.note));
        }
        for person in &self.people {
            text.push_str(&format!(". {}", person.name));
            for (row, day) in person.days.iter().enumerate() {
                text.push_str(&format!(". {}", day.label));
                if day.bars.is_empty() {
                    text.push_str(" нет данных");
                }
                for bar in &day.bars {
                    text.push_str(&format!(", {}", bar.times()));
                }
                for mark in person.marks.iter().filter(|mark| mark.row == row && !mark.typing) {
                    text.push_str(&format!(", {}", mark.text));
                }
            }
        }
        makepad_platform::a11y::set_string(&mut node.name, &text);
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, _scope: &mut Scope) {
        let hovered = match event.hits(cx, self.area) {
            Hit::FingerHoverIn(e) | Hit::FingerHoverOver(e) => {
                // The event rect may be clipped by a scrolling parent.
                let pane = self.area.rect(cx);
                describe(&self.people, &self.away, pane.size.x, e.abs - pane.pos)
            }
            Hit::FingerHoverOut(_) => None,
            _ => return,
        };
        if self.hovered.as_ref().map(|h| &h.text) != hovered.as_ref().map(|h| &h.text) {
            self.hovered = hovered;
            self.area.redraw(cx);
        }
    }

    fn draw_walk(&mut self, cx: &mut Cx2d, _scope: &mut Scope, mut walk: Walk) -> DrawStep {
        // The note goes under the names and makes the chart taller.
        let note = (!self.note.is_empty()).then(|| {
            self.draw_text.max_lines = 0;
            self.draw_text.text_overflow = TextOverflow::Clip;
            let width = cx.peek_walk_turtle(walk).size.x.max(1.0) as f32;
            self.draw_text.layout(cx, 0.0, 0.0, Some(width), true, Align::default(), &self.note)
        });
        let mut note_top = 0.0;
        if let (Some(note), Size::Fixed(height)) = (&note, &mut walk.height) {
            note_top = *height + 4.0;
            *height = note_top + f64::from(note.size_in_lpxs.height);
        }
        cx.begin_turtle(walk, Layout::default());
        let pane = cx.turtle().rect();
        let width = plot_width(pane.size.x);
        let text = color(0xe8eff8, 0x1b2230, 0xe0e0e0, 0x000000, 0xe6eef8, 0x1e1e1e);
        let muted = color(0x9caac2, 0x5b6577, 0xb0b0b0, 0x404040, 0xa6b6cc, 0x5a6779);
        let accent = color(0xa6d6ff, 0x2563c9, 0x40e0ff, 0x000080, 0x8cc4ff, 0x0066cc);
        let track = color(0x24364a, 0xe6eaf2, 0x404040, 0xd4d4d4, 0x26354a, 0xececec);
        let grid = color(0x33475c, 0xd5dbe7, 0x707070, 0x808080, 0x2f4566, 0xb9d1ea);
        let orange = color(0xffb45e, 0xc25e00, 0xffb040, 0xa04000, 0xffb45e, 0xc25e00);
        let green = color(0x6fd694, 0x238a4b, 0x40e080, 0x008000, 0x6fd694, 0x238a4b);
        let closed = color(0x57657a, 0xb3bccb, 0x808080, 0xa8a8a8, 0x56688a, 0xb9c3cf);
        // Not the orange of the marks.
        let violet = color(0xc3a0ff, 0x7b4fd0, 0xd080ff, 0x800080, 0xc3a0ff, 0x7b4fd0);
        let shared = color(0x5c4a2c, 0xf3d9ae, 0x6b5010, 0xe0c080, 0x5a4a34, 0xf3d9ae);
        let colors = [accent, violet, green];
        let count = self.people.len();
        self.draw_text.color = text;
        let heading = self.hovered.as_ref().map_or(&self.heading, |hovered| &hovered.text);
        draw_label(&mut self.draw_text, cx, pane.pos, pane.size.x, heading);
        self.draw_text.color = muted;
        let step = if width >= 720.0 {
            1
        } else if width >= 280.0 {
            3
        } else {
            6
        };
        for hour in (0..=24).step_by(step) {
            let x = LEFT + width * hour as f64 / 24.0;
            self.draw_text.draw_abs(cx, pane.pos + dvec2(x - 8.0, 24.0), &format!("{hour:02}"));
        }
        for i in 0..self.people.first().map_or(0, |person| person.days.len()) {
            let origin = pane.pos + dvec2(0.0, TOP + i as f64 * ROW);
            let hovered = self.hovered.as_ref().filter(|hovered| hovered.row == i);
            self.draw_text.color = if i == 0 {
                accent
            } else if hovered.is_some() {
                text
            } else {
                muted
            };
            self.draw_text.draw_abs(cx, origin + dvec2(0.0, 2.0), &self.people[0].days[i].label);
            let unknown = self.people.iter().all(|person| person.days[i].bars.is_empty());
            if !unknown {
                self.draw_bar.color = track;
                self.draw_bar.draw_abs(cx, rect(LEFT, 4.0, width, 12.0).translate(origin));
            }
            self.draw_bar.color = closed;
            if let Some(day) = self.away.get(i) {
                for bar in &day.bars {
                    self.draw_bar.draw_abs(cx, day.bounds(bar, width).translate(origin));
                }
            }
            self.draw_bar.color = shared;
            if let Some(day) = self.quiet.get(i) {
                for bar in &day.bars {
                    self.draw_bar.draw_abs(cx, day.bounds(bar, width).translate(origin));
                }
            }
            self.draw_bar.color = grid;
            if unknown {
                for h in 0..24 {
                    let x = LEFT + (h as f64 + 0.5) * width / 24.0;
                    self.draw_bar.draw_abs(cx, rect(x - 2.0, 9.0, 4.0, 2.0).translate(origin));
                }
            } else {
                for h in (step..24).step_by(step) {
                    let x = LEFT + h as f64 * width / 24.0;
                    self.draw_bar.draw_abs(cx, rect(x, 4.0, 1.0, 12.0).translate(origin));
                }
            }
            for (n, person) in self.people.iter().enumerate() {
                let day = &person.days[i];
                for (j, bar) in day.bars.iter().enumerate() {
                    self.draw_bar.color = if hovered.is_some_and(|hovered| hovered.bar == Some((n, j))) { text } else { colors[n] };
                    self.draw_bar.draw_abs(cx, lane(day.bounds(bar, width), n, count).translate(origin));
                }
            }
            self.draw_bar.color = text;
            if let Some(day) = self.switches.get(i) {
                for bar in &day.bars {
                    let x = day.bounds(bar, width).pos.x;
                    self.draw_bar.draw_abs(cx, rect(x, 1.0, 2.0, 18.0).translate(origin));
                }
            }
            for mark in self.people.iter().flat_map(|person| &person.marks).filter(|mark| mark.row == i) {
                let x = LEFT + mark.second as f64 * width / DAY as f64;
                // Typing is a thin line under the row, a change of the profile a block over it.
                self.draw_bar.color = if mark.typing { muted } else { orange };
                let place = if mark.typing { rect(x, 16.0, 2.0, 3.0) } else { rect(x - 2.0, 1.0, 5.0, 5.0) };
                self.draw_bar.draw_abs(cx, place.translate(origin));
            }
        }
        if count > 1 {
            let each = (pane.size.x / count as f64).max(1.0);
            for (n, person) in self.people.iter().enumerate() {
                let at = pane.pos + dvec2(n as f64 * each, TOP + DAYS as f64 * ROW + 6.0);
                self.draw_bar.color = colors[n];
                self.draw_bar.draw_abs(cx, rect(0.0, 3.0, 8.0, 8.0).translate(at));
                self.draw_text.color = text;
                draw_label(&mut self.draw_text, cx, at + dvec2(14.0, 0.0), each - 14.0, &person.name);
            }
        }
        if let Some(note) = note {
            self.draw_text.color = muted;
            let at = Walk { abs_pos: Some(pane.pos + dvec2(0.0, note_top)), width: Size::fit(), height: Size::fit(), ..Walk::default() };
            self.draw_text.draw_walk_laidout(cx, at, &note);
        }
        cx.end_turtle_with_area(&mut self.area);
        DrawStep::done()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::tz::TimeZone;

    fn closed(from: i64, to: i64) -> OnlineSpan {
        OnlineSpan { from, to: Some(to) }
    }

    fn utc(second: i64) -> ZonedDateTime {
        Timestamp::from_second(second).unwrap().to_zoned_datetime(TimeZone::UTC)
    }

    fn alone(days: Vec<Day>, away: &[OnlineSpan], now: &ZonedDateTime) -> Option<String> {
        hint(&[Person { name: String::new(), days, marks: Vec::new() }], &prepare(away, now), now.hour() as usize)
    }

    #[test]
    fn hours_without_napas_are_not_called_quiet() {
        let now = utc(13 * DAY + 23 * 3600);
        let each = |from: i64, to: i64, days: i64| (0..days).map(|i| closed((13 - i) * DAY + from * 3600, (13 - i) * DAY + to * 3600)).collect::<Vec<_>>();
        let days = || prepare(&each(18, 22, 8), &now);
        assert_eq!(alone(days(), &each(0, 9, 14), &now).as_deref(), Some("Похоже, в сети 18–22 ч, тише всего 09–18 ч"));
        assert_eq!(alone(days(), &[], &now).as_deref(), Some("Похоже, в сети 18–22 ч, тише всего 22–18 ч"));
    }

    #[test]
    fn the_same_hour_on_different_days_is_not_together() {
        let now = utc(13 * DAY + 23 * 3600);
        // Both seen at 9 every day, at 20 only in turns.
        let person = |turn: i64| {
            let at = |day: i64, hour: i64| closed(day * DAY + hour * 3600, day * DAY + (hour + 1) * 3600);
            let spans: Vec<_> = (0..12).flat_map(|day| [Some(at(day, 9)), (day % 2 == turn).then(|| at(day, 20))]).flatten().collect();
            Person { name: String::new(), days: prepare(&spans, &now), marks: Vec::new() }
        };
        let text = hint(&[person(0), person(1)], &prepare(&[], &now), 23);
        assert_eq!(text.as_deref(), Some("Похоже, вместе в сети 09–10 ч, все молчат 21–09 ч"));
    }

    #[test]
    fn chart_labels_flatten_line_breaks_without_shortening_names() {
        assert_eq!(single_line("О себе: до\r\nправки → после\nправки\rещё\u{2028}строка"), "О себе: до правки → после правки ещё строка");
        let name = "Александра  Константинова";
        assert_eq!(single_line(name), name);
    }

    #[test]
    fn empty_days_are_unknown_and_the_window_starts_at_local_midnight() {
        let now = utc(123);
        let days = prepare(&[], &now);
        assert_eq!(days.len(), 14);
        assert_eq!(days[0].label, "Сегодня");
        assert_eq!(days[1].label, "Ср 31.12");
        assert!(days.iter().all(|day| day.bars.is_empty()));
        assert_eq!(hover(&days, 420.0, dvec2(100.0, TOP + 4.0)), Some((0, None)));

        let start = -13 * DAY;
        assert_eq!(since(&now), start);
        let days = prepare(&[closed(i64::MIN, start), closed(start - 1, start + 5)], &now);
        assert_eq!(days[13].bars.len(), 1);
        assert_eq!(days[13].bars[0].times(), "00:00:00–00:00:05 UTC+00");
    }

    #[test]
    fn merge_before_splitting_and_clip_to_now() {
        let spans = [
            OnlineSpan { from: 15, to: None },
            closed(200, 300),
            closed(-10, 20),
            closed(-30, -30),
            closed(2, 1),
            closed(-20, 5),
        ];
        let days = prepare(&spans, &utc(90));
        assert_eq!(days[1].bars.len(), 2);
        assert_eq!(days[1].bars[0].times(), "23:59:30 UTC+00");
        assert_eq!(days[1].bars[1].times(), "23:59:40–24:00:00 UTC+00");
        assert_eq!(days[0].bars.len(), 1);
        assert_eq!(days[0].bars[0].times(), "00:00:00–00:01:30 сейчас UTC+00");
        assert!(prepare(&[closed(-20, 0)], &utc(0))[0].bars.is_empty());
        assert!(prepare(&[OnlineSpan { from: -20, to: None }], &utc(0))[0].bars[0].open);
    }

    fn transition_day(from: &str, to: &str) -> Vec<Day> {
        // Explicit rules keep these tests independent of the machine's zone database.
        let zone = TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").unwrap();
        let from = from.parse::<Timestamp>().unwrap().as_second();
        let end = to.parse::<Timestamp>().unwrap();
        prepare(&[closed(from, end.as_second())], &end.to_zoned_datetime(zone))
    }

    #[test]
    fn spring_gap_stays_empty() {
        let days = transition_day("2024-03-10T06:30:00Z", "2024-03-10T07:30:00Z");
        assert_eq!(days[0].bars.len(), 2);
        assert_eq!(days[0].bars[0].times(), "01:30:00–02:00:00 UTC-05");
        assert_eq!(days[0].bars[1].times(), "03:00:00–03:30:00 UTC-04");
        assert_eq!(hover(&days, 804.0, dvec2(LEFT + 75.0, TOP + 8.0)), None);
    }

    #[test]
    fn local_days_stay_aligned_after_a_short_day() {
        let days = transition_day("2024-03-10T04:55:00Z", "2024-03-11T04:05:00Z");
        assert_eq!(days[2].bars[0].times(), "23:55:00–24:00:00 UTC-05");
        assert_eq!(days[1].label, "Вс 10.03");
        assert_eq!(days[1].bars.iter().map(|b| b.to - b.from).sum::<i64>(), 23 * 3600);
        assert_eq!(days[0].bars[0].times(), "00:00:00–00:05:00 UTC-04");
    }

    #[test]
    fn both_copies_of_a_repeated_hour_can_be_hovered() {
        let days = transition_day("2024-11-03T05:15:00Z", "2024-11-03T06:45:00Z");
        assert_eq!(days[0].bars.len(), 2);
        assert_eq!(days[0].bars[0].times(), "01:15:00–02:00:00 UTC-04");
        assert_eq!(days[0].bars[1].times(), "01:00:00–01:45:00 UTC-05");
        let at = |y| hover(&days, 804.0, dvec2(LEFT + 45.0, TOP + y));
        assert_eq!(at(6.0), Some((0, Some(0))));
        assert_eq!(at(13.0), Some((0, Some(1))));
    }

    #[test]
    fn hint_needs_recurring_hours_on_distinct_days_and_wraps_at_midnight() {
        let now = utc(12 * 3600);
        let mut spans: Vec<_> = (0..5).map(|i| closed(9 * 3600 - i * DAY, 11 * 3600 - i * DAY)).collect();
        assert_eq!(alone(prepare(&spans[..4], &now), &[], &now), None);
        assert_eq!(alone(prepare(&spans, &now), &[], &now).as_deref(), Some("Похоже, в сети 09–11 ч, тише всего 11–09 ч"));
        for i in 0..8 {
            spans.push(closed(8 * 3600 + i * 60, 8 * 3600 + i * 60 + 5));
        }
        assert_eq!(alone(prepare(&spans, &now), &[], &now).as_deref(), Some("Похоже, в сети 09–11 ч, тише всего 11–08 ч"));
        assert_eq!(alone(prepare(&[closed(-8 * DAY, 0)], &now), &[], &now), None);
    }

    #[test]
    fn several_people_marks_and_napas_away_are_told_apart() {
        let now = utc(13 * DAY + 12 * 3600);
        let evenings = |from: i64, to: i64| (0..6).map(|i| closed((12 - i) * DAY + from * 3600, (12 - i) * DAY + to * 3600)).collect::<Vec<_>>();
        let person = |name: &str, spans: &[OnlineSpan], marks| Person {
            name: name.into(), days: prepare(spans, &now), marks: place_marks(marks, &now),
        };
        let change = (12 * DAY + 3 * 3600, "Имя: Оля → Ольга".to_owned(), false);
        let people = [person("Оля", &evenings(18, 22), vec![change, (-DAY, "старое".into(), false)]), person("Макс", &evenings(20, 23), vec![])];
        assert_eq!(hint(&people, &prepare(&[], &now), 12).as_deref(), Some("Похоже, вместе в сети 20–22 ч, все молчат 23–18 ч"));
        assert_eq!(people[0].marks.len(), 1);
        let away = prepare(&[closed(12 * DAY, 12 * DAY + 2 * 3600)], &now);
        // The plot is 720 wide: 30 pixels an hour. Row 1 is yesterday.
        let at = |hour: f64, y: f64| describe(&people, &away, 804.0, dvec2(LEFT + hour * 30.0, TOP + ROW + y)).map(|hovered| hovered.text);
        let label = &people[0].days[1].label;
        assert_eq!(at(21.0, 6.0), Some(format!("{label} · Оля · 18:00:00–22:00:00 UTC+00")));
        assert_eq!(at(21.0, 13.0), Some(format!("{label} · Макс · 20:00:00–23:00:00 UTC+00")));
        assert_eq!(at(3.0, 6.0), Some(format!("{label} 03:00 · Оля · Имя: Оля → Ольга")));
        assert_eq!(at(1.0, 6.0), Some(format!("{label} · Napas не работал 00:00:00–02:00:00 UTC+00")));
        assert_eq!(at(10.0, 6.0), None);
    }

    /// Sleep of 40 nights, each begun and ended at a random time of its own.
    fn sleep(mut seed: u64) -> Vec<(i64, i64)> {
        let mut upto = |limit: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 33) % limit) as i64
        };
        (0..40).map(|day| (day * DAY + 22 * HOUR + upto(14_400), (day + 1) * DAY + 6 * HOUR + upto(14_400))).collect()
    }

    /// Online all the time but for the given pauses.
    fn except(mut pauses: Vec<(i64, i64)>) -> Vec<OnlineSpan> {
        pauses.sort_unstable();
        pauses.windows(2).map(|two| closed(two[0].1, two[1].0)).collect()
    }

    fn compare(a: &[OnlineSpan], b: &[OnlineSpan], away: &[OnlineSpan], day: i64) -> Matches {
        matches(&[("Оля", a), ("Макс", b)], away, &utc(day * DAY + 23 * HOUR))
    }

    const CHANCE: &str = "Совпадения тихих часов и быстрых смен не сильнее случайных";

    #[test]
    fn independent_people_do_not_match() {
        let found = compare(&except(sleep(1)), &except(sleep(2)), &[], 39);
        assert_eq!(found.text, CHANCE);
        assert!(found.quiet.is_empty() && found.switches.is_empty());
    }

    #[test]
    fn shared_nights_are_a_weak_guess_only_with_enough_days_watched_by_napas() {
        let nights = sleep(1);
        let (a, b) = (except(nights.clone()), except(nights.iter().map(|night| (night.0 + 300, night.1 - 300)).collect()));
        let found = compare(&a, &b, &[], 39);
        assert!(found.text.starts_with("Слабая гипотеза: Оля и Макс — тихие часы совпали с точностью до часа в 38 из 38 дней."), "{}", found.text);
        assert!(found.text.contains("в 0,05 % случаев"), "{}", found.text);
        assert_eq!((found.quiet.len(), found.switches.len()), (38, 0));

        let few = compare(&a[..13], &b[..13], &[], 13);
        assert_eq!(few.text, "Совпадения: Оля и Макс — данных мало, 12 из 21 дня");
        assert!(few.quiet.is_empty());
        // The same silence says nothing when Napas slept too.
        let away: Vec<_> = nights.iter().map(|night| closed(night.0 - 60, night.1 + 60)).collect();
        let slept = compare(&a, &b, &away, 39);
        assert_eq!(slept.text, "Совпадения: Оля и Макс — данных мало, 0 из 21 дня");
        assert!(slept.quiet.is_empty());
        assert!(compare(&a, &[], &[], 39).text.contains("нельзя сравнить"));
    }

    #[test]
    fn quick_switches_match_unless_napas_was_away_at_that_moment() {
        // Each day at a random hour one leaves for half an hour and the other is back a minute later.
        let at: Vec<_> = sleep(7).iter().map(|night| night.0 - 8 * HOUR).collect();
        let with = |seed, pause: fn(&i64) -> (i64, i64)| except(sleep(seed).into_iter().chain(at.iter().map(pause)).collect());
        let (a, b) = (with(1, |at| (*at, at + 1800)), with(2, |at| (at - 1800, at + 60)));
        let found = compare(&a, &b, &[], 39);
        assert!(found.text.starts_with("Слабая гипотеза: Оля и Макс — один выходит"), "{}", found.text);
        assert!(found.quiet.is_empty() && found.switches.len() >= 38);
        let away: Vec<_> = at.iter().map(|at| closed(*at, at + 60)).collect();
        let found = compare(&a, &b, &away, 39);
        assert_eq!(found.text, CHANCE);
        assert!(found.switches.is_empty());
    }
}

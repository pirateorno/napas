//! What can be done with a board besides drawing it: the right click menu, the filter, paths,
//! arranging, the timeline, what people share, frozen copies, and files.
use std::collections::HashSet;

use makepad_widgets::*;
#[cfg(feature = "telegram")]
use napas_core::storage::{Meeting, MeetingKind, TimelineEvent, TimelineKind};
use napas_core::{
    board::{Board, Confidence, Content, Link, Role, Zone},
    board_graph::{self, Align, Filter, Place, Shape},
    entities,
};

use super::{board::Edited, local_time, menu, set_selected};
#[cfg(feature = "telegram")]
use crate::{
    board_timeline::{BoardTimelineAction, Point, PointKind, Row},
    chat_worker::{PersonLog, Request},
};
use crate::{
    App,
    board_timeline::BoardTimelineWidgetRefExt,
    board_view::{BoardViewWidgetRefExt, COLORS, Selection, Target},
    chat_worker::Response,
};
#[cfg(feature = "telegram")]
use napas_core::model::EntityId;

const MENU_WIDTH: f64 = 248.0;
#[cfg(feature = "telegram")]
const TIMELINE_DAYS: i64 = 90;
/// Each one is a query over all their messages.
#[cfg(feature = "telegram")]
const TIMELINE_PEOPLE: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Item {
    Note, Card, Area, Paste, All, Fit, Snap, Open, Edit, Expand, Copy, Double, Extract, Near, Near2, Path, Snapshot, Role,
    Row, Column, Grid, Around, Name, Arrow, Sure, Bold, Evidence, Inside, Color, Delete,
}

/// In the order of the `BoardMenu` template.
const MENU: [(Item, &[LiveId]); 30] = [
    (Item::Note, ids!(bm_note)),
    (Item::Card, ids!(bm_card)),
    (Item::Area, ids!(bm_area)),
    (Item::Paste, ids!(bm_paste)),
    (Item::All, ids!(bm_all)),
    (Item::Fit, ids!(bm_fit)),
    (Item::Snap, ids!(bm_snap)),
    (Item::Open, ids!(bm_open)),
    (Item::Edit, ids!(bm_edit)),
    (Item::Expand, ids!(bm_expand)),
    (Item::Copy, ids!(bm_copy)),
    (Item::Double, ids!(bm_double)),
    (Item::Extract, ids!(bm_extract)),
    (Item::Near, ids!(bm_near)),
    (Item::Near2, ids!(bm_near_2)),
    (Item::Path, ids!(bm_path)),
    (Item::Snapshot, ids!(bm_snapshot)),
    (Item::Role, ids!(bm_role)),
    (Item::Row, ids!(bm_row)),
    (Item::Column, ids!(bm_column)),
    (Item::Grid, ids!(bm_grid)),
    (Item::Around, ids!(bm_around)),
    (Item::Name, ids!(bm_name)),
    (Item::Arrow, ids!(bm_arrow)),
    (Item::Sure, ids!(bm_sure)),
    (Item::Bold, ids!(bm_bold)),
    (Item::Evidence, ids!(bm_evidence)),
    (Item::Inside, ids!(bm_inside)),
    (Item::Color, ids!(bm_color)),
    (Item::Delete, ids!(bm_delete)),
];

const SHAPES: [(Shape, &[LiveId]); 5] = [
    (Shape::Note, ids!(tool_notes)),
    (Shape::Message, ids!(tool_messages)),
    (Shape::Person, ids!(tool_persons)),
    (Shape::Entity, ids!(tool_entities)),
    (Shape::File, ids!(tool_attached)),
];

const ROLES: [Role; 4] = [Role::Object, Role::Fact, Role::Note, Role::Conclusion];

/// The widgets of one shown fact: the row, its text, a message of each person, «На доску».
#[cfg(feature = "telegram")]
type FactRow = (&'static [LiveId], &'static [LiveId], [&'static [LiveId]; 3], &'static [LiveId]);
#[cfg(feature = "telegram")]
const FACTS: [FactRow; 4] = [
    (
        ids!(tool_fact_0),
        ids!(tool_fact_0.fact_text),
        [ids!(tool_fact_0.fact_open_0), ids!(tool_fact_0.fact_open_1), ids!(tool_fact_0.fact_open_2)],
        ids!(tool_fact_0.fact_pin),
    ),
    (
        ids!(tool_fact_1),
        ids!(tool_fact_1.fact_text),
        [ids!(tool_fact_1.fact_open_0), ids!(tool_fact_1.fact_open_1), ids!(tool_fact_1.fact_open_2)],
        ids!(tool_fact_1.fact_pin),
    ),
    (
        ids!(tool_fact_2),
        ids!(tool_fact_2.fact_text),
        [ids!(tool_fact_2.fact_open_0), ids!(tool_fact_2.fact_open_1), ids!(tool_fact_2.fact_open_2)],
        ids!(tool_fact_2.fact_pin),
    ),
    (
        ids!(tool_fact_3),
        ids!(tool_fact_3.fact_text),
        [ids!(tool_fact_3.fact_open_0), ids!(tool_fact_3.fact_open_1), ids!(tool_fact_3.fact_open_2)],
        ids!(tool_fact_3.fact_pin),
    ),
];

#[derive(Clone, Copy, Default, PartialEq)]
enum Panel {
    #[default]
    None,
    Filter,
    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    Files,
}

/// What the next chosen card is for.
#[derive(Clone, Copy)]
enum Pick {
    PathFrom(u64),
    EvidenceOf(u64, u64),
}

#[derive(Default)]
pub(crate) struct ToolsUi {
    /// The canvas is replaced by the timeline.
    pub(super) timeline: bool,
    /// Where on the canvas and on what the menu was opened.
    menu: Option<(Vec2d, Target)>,
    panel: Panel,
    filter: Filter,
    /// Only these cards are bright, and why.
    shown: Option<(HashSet<u64>, String)>,
    pick: Option<Pick>,
    #[cfg(feature = "telegram")]
    rows: Vec<TimelineRow>,
    #[cfg(feature = "telegram")]
    people: Vec<(EntityId, String)>,
    #[cfg(feature = "telegram")]
    facts: Option<Vec<Fact>>,
    #[cfg(feature = "telegram")]
    page: usize,
    /// Answers about shared things still on their way; an answer does not say whom it is about.
    #[cfg(feature = "telegram")]
    due: usize,
    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    raw: bool,
    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    job: Option<(u64, Option<files::Task>)>,
}

#[cfg(feature = "telegram")]
struct TimelineRow {
    who: EntityId,
    name: String,
    events: Vec<TimelineEvent>,
    /// From and to, in unix milliseconds.
    online: Vec<(i64, i64)>,
}

/// Something at least two of the people share, with each one's side of it.
#[cfg(feature = "telegram")]
struct Fact {
    kind: MeetingKind,
    value: String,
    sides: Vec<Meeting>,
}

#[cfg(feature = "telegram")]
fn facts(meetings: &[Meeting]) -> Vec<Fact> {
    let mut facts: Vec<Fact> = Vec::new();
    let mut index = std::collections::HashMap::new();
    for meeting in meetings {
        let at = *index.entry((meeting.kind, meeting.value.as_str())).or_insert_with(|| {
            facts.push(Fact { kind: meeting.kind, value: meeting.value.clone(), sides: Vec::new() });
            facts.len() - 1
        });
        facts[at].sides.push(meeting.clone());
    }
    facts
}

#[cfg(feature = "telegram")]
fn day(at_ms: i64) -> String {
    local_time(at_ms).map(|at| at.strftime("%d.%m.%Y").to_string()).unwrap_or_default()
}

/// What is known of one person's side, and nothing more.
#[cfg(feature = "telegram")]
fn side_text(side: &Meeting) -> String {
    match (&side.message, side.kind) {
        (Some(_), _) => format!("сообщение от {}", day(side.at_ms)),
        (None, MeetingKind::Group) => "в списке участников, сообщения нет".into(),
        (None, MeetingKind::Forward) => "сам источник".into(),
        (None, MeetingKind::Entity(_)) => "без сообщения".into(),
    }
}

/// `title` is the name of the chat or the value itself.
#[cfg(feature = "telegram")]
fn fact_text(fact: &Fact, title: &str, people: &[(EntityId, String)]) -> String {
    let mut text = match fact.kind {
        MeetingKind::Group => format!("Общий чат: {title}"),
        MeetingKind::Forward => format!("Пересылали из одного источника: {title}"),
        MeetingKind::Entity(kind) => format!("Одно и то же в сообщениях, {}: {title}", kind.title()),
    };
    for side in &fact.sides {
        let name = people.iter().find(|(id, _)| *id == side.person).map_or("?", |(_, name)| name);
        text.push_str(&format!("\n{name}: {}", side_text(side)));
    }
    text
}

/// Puts a fact on the board: what is shared, joined by guesses with those who share it. None: no room.
#[cfg(feature = "telegram")]
fn pin_fact(board: &mut Board, fact: &Fact, title: &str, about: String) -> Option<u64> {
    let card_of = |board: &Board, who: &EntityId| {
        board.cards.iter().find(|card| matches!(&card.content, Content::Person { source, .. } if source.chat() == *who)).map(|card| card.id)
    };
    let sides: Vec<_> = fact.sides.iter().filter_map(|side| Some((card_of(board, &side.person)?, side))).collect();
    let cards: Vec<_> = sides.iter().filter_map(|(id, _)| board.card(*id)).collect();
    let first = cards.first()?;
    let x = cards.iter().map(|card| card.x).sum::<f64>() / cards.len() as f64;
    let y = cards.iter().map(|card| card.y).fold(f64::MIN, f64::max) + 220.0;
    let id = match fact.kind {
        MeetingKind::Entity(kind) => {
            let (id, new) = board.add_entity(x, y, kind, &fact.value)?;
            if new {
                board.edit(id, about);
            }
            id
        }
        MeetingKind::Group | MeetingKind::Forward => {
            let mut source = first.content.source()?.clone();
            source.chat = fact.value.clone();
            source.message = None;
            match card_of(board, &source.chat()) {
                Some(id) => id,
                None => board.add(x, y, Content::Person { name: title.into(), about, source })?,
            }
        }
    };
    for (person, side) in sides {
        let proof = side.message.as_ref().and_then(|(chat, message)| {
            let same = |content: &Content| {
                content.source().is_some_and(|source| source.chat() == *chat && source.message().as_ref() == Some(message))
            };
            board.cards.iter().find(|card| same(&card.content)).map(|card| card.id)
        });
        board.link(Link { from: person, to: id, label: side_text(side), confidence: Confidence::Guess, evidence: proof, ..Link::default() });
    }
    Some(id)
}

fn inside(zone: &Zone, place: &Place) -> bool {
    let (x, y) = (place.1 + place.3 / 2.0, place.2 + place.4 / 2.0);
    (zone.x..=zone.x + zone.width).contains(&x) && (zone.y..=zone.y + zone.height).contains(&y)
}

/// The cards an arrangement may move: an area owns cards only by their place, so they stay.
fn loose(board: &Board, places: Vec<Place>) -> Vec<Place> {
    places.into_iter().filter(|place| !board.zones.iter().any(|zone| inside(zone, place))).collect()
}

/// Puts what the text of a card holds beside it. How many were found and how many had room.
fn extract(board: &mut Board, id: u64, right: f64) -> (usize, usize) {
    let Some(card) = board.card(id) else { return (0, 0) };
    let (Content::Note { text } | Content::Message { text, .. }) = &card.content else { return (0, 0) };
    let (mut y, found) = (card.y, entities::extract(text));
    let mut seen = HashSet::new();
    let mut put = 0;
    for entity in found.iter().filter(|entity| seen.insert((entity.kind, &entity.value))) {
        let Some((to, new)) = board.add_entity(right, y, entity.kind, &entity.value) else { continue };
        put += 1;
        if new {
            y += 110.0;
        }
        let confidence = if entity.sure { Confidence::Fact } else { Confidence::Likely };
        board.link(Link { from: id, to, label: "есть в тексте".into(), confidence, evidence: Some(id), ..Link::default() });
    }
    (seen.len(), put)
}

/// Frozen copies: unchanged, changed, without a hash.
fn check_copies(board: &Board) -> (usize, HashSet<u64>, usize) {
    let (mut good, mut bad, mut unknown) = (0, HashSet::new(), 0);
    for card in board.cards.iter().filter(|card| matches!(card.content, Content::Message { .. })) {
        match card.intact() {
            Some(true) => good += 1,
            Some(false) => {
                bad.insert(card.id);
            }
            None => unknown += 1,
        }
    }
    (good, bad, unknown)
}

fn after<T: Copy + PartialEq>(all: &[T], now: Option<T>) -> Option<T> {
    match now {
        None => all.first().copied(),
        Some(now) => all.iter().position(|one| *one == now).and_then(|at| all.get(at + 1)).copied(),
    }
}

impl App {
    pub(super) fn board_tool_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        #[cfg(all(feature = "telegram", not(target_os = "android")))]
        if self.file_results(cx, actions) {
            return true;
        }
        if !(self.chat.home && self.chat.board.open) {
            return false;
        }
        if self.chat.board.tools.menu.is_some()
            && let Some((item, _)) = MENU.iter().find(|(_, id)| self.ui.button(cx, id).clicked(actions))
        {
            self.menu_item(cx, *item);
            return true;
        }
        #[cfg(feature = "telegram")]
        if self.timeline_actions(cx, actions) || self.fact_actions(cx, actions) {
            return true;
        }
        #[cfg(all(feature = "telegram", not(target_os = "android")))]
        if self.file_actions(cx, actions) {
            return true;
        }
        if let Some(text) = self.ui.text_input(cx, ids!(tool_filter_text)).changed(actions) {
            self.chat.board.tools.filter.text = text;
            self.refresh_board_tools(cx);
            return true;
        }
        let clicked = |app: &Self, cx: &mut Cx, id: &[LiveId]| app.ui.button(cx, id).clicked(actions);
        if clicked(self, cx, ids!(tool_filter)) {
            self.toggle_panel(cx, Panel::Filter);
        } else if clicked(self, cx, ids!(tool_layout)) {
            self.arrange(cx, None);
        } else if clicked(self, cx, ids!(tool_check)) {
            self.check_snapshots(cx);
        } else if clicked(self, cx, ids!(tool_snapshot_close)) {
            self.ui.view(cx, ids!(tool_snapshot_box)).set_visible(cx, false);
            self.ui.redraw(cx);
        } else if clicked(self, cx, ids!(tool_show_all)) {
            let tools = &mut self.chat.board.tools;
            (tools.filter, tools.shown, tools.pick) = (Filter::default(), None, None);
            self.ui.text_input(cx, ids!(tool_filter_text)).set_text(cx, "");
            self.refresh_board_tools(cx);
        } else if clicked(self, cx, ids!(tool_color)) {
            let filter = &mut self.chat.board.tools.filter;
            let all: Vec<u8> = (0..COLORS.len() as u8).collect();
            filter.color = after(&all, filter.color);
            self.refresh_board_tools(cx);
        } else if clicked(self, cx, ids!(tool_role)) {
            let filter = &mut self.chat.board.tools.filter;
            filter.role = after(&ROLES, filter.role);
            self.refresh_board_tools(cx);
        } else if clicked(self, cx, ids!(tool_sure)) {
            let filter = &mut self.chat.board.tools.filter;
            filter.no_guesses = !filter.no_guesses;
            self.refresh_board_tools(cx);
        } else if let Some((shape, _)) = SHAPES.iter().find(|(_, id)| clicked(self, cx, id)) {
            let hidden = &mut self.chat.board.tools.filter.hidden;
            match hidden.iter().position(|one| one == shape) {
                Some(at) => {
                    hidden.remove(at);
                }
                None => hidden.push(*shape),
            }
            self.refresh_board_tools(cx);
        } else {
            return false;
        }
        true
    }

    pub(super) fn board_tool_response(&mut self, cx: &mut Cx, response: &Response) -> bool {
        #[cfg(feature = "telegram")]
        match response {
            Response::Intersections(result) => {
                let tools = &mut self.chat.board.tools;
                tools.due = tools.due.saturating_sub(1);
                if tools.due > 0 || tools.people.is_empty() {
                    return true;
                }
                match result {
                    Ok(meetings) => {
                        tools.facts = Some(facts(meetings));
                        tools.page = 0;
                        self.show_facts(cx);
                    }
                    Err(error) => {
                        tools.people.clear();
                        self.tell_board(cx, &format!("Пересечения: {error}"), true);
                    }
                }
                return true;
            }
            Response::Timeline(result) => {
                let rows = &mut self.chat.board.tools.rows;
                match result {
                    Ok(people) if people.iter().map(|(id, _)| id).eq(rows.iter().map(|row| &row.who)) => {
                        for (row, (_, events)) in rows.iter_mut().zip(people) {
                            row.events.clone_from(events);
                        }
                        self.show_timeline(cx);
                    }
                    Err(error) if self.chat.board.tools.timeline => self.tell_board(cx, &format!("Таймлайн: {error}"), true),
                    _ => {}
                }
                return true;
            }
            _ => {}
        }
        let _ = (cx, response);
        false
    }

    /// Keeps the tools true to the board and to what is chosen on it. Also takes the card a tool waits for.
    pub(super) fn refresh_board_tools(&mut self, cx: &mut Cx) {
        let canvas = self.ui.board_view(cx, ids!(board_canvas));
        let selected = canvas.selected();
        if let (Some(pick), [card]) = (self.chat.board.tools.pick, &selected.cards[..]) {
            self.card_picked(cx, pick, *card);
        }
        let Some(board) = self.chat.board.board() else {
            self.ui.view(cx, ids!(board_tools_panel)).set_visible(cx, false);
            return;
        };
        let tools = &self.chat.board.tools;
        let total = board.cards.len();
        let plain = Filter { no_guesses: false, ..tools.filter.clone() } == Filter::default();
        let bright = (!plain || tools.shown.is_some()).then(|| {
            let seen = |id: &u64| tools.shown.as_ref().is_none_or(|(ids, _)| ids.contains(id));
            board.cards.iter().filter(|card| seen(&card.id) && (plain || tools.filter.shows(card))).map(|card| card.id).collect::<HashSet<_>>()
        });
        let shown = match (tools.pick, &bright) {
            (Some(Pick::PathFrom(_)), _) => Some("Выберите вторую карточку".to_owned()),
            (Some(Pick::EvidenceOf(..)), _) => Some("Выберите карточку-основание".to_owned()),
            (None, Some(bright)) => {
                let why = tools.shown.as_ref().map(|(_, why)| format!(" · {why}")).unwrap_or_default();
                Some(format!("Показано {} из {total}{why}", bright.len()))
            }
            (None, None) => tools.filter.no_guesses.then(|| "Гипотезы скрыты".to_owned()),
        };
        let (timeline, panel, filter, waiting) = (tools.timeline, tools.panel, tools.filter.clone(), tools.pick.is_some());
        canvas.set_dimmed(cx, bright, filter.no_guesses);

        self.ui.view(cx, ids!(board_tools_panel)).set_visible(cx, true);
        canvas.set_visible(cx, !timeline);
        self.ui.board_timeline(cx, ids!(board_timeline)).set_visible(cx, timeline);
        self.ui.view(cx, ids!(board_tools)).set_visible(cx, !timeline && !selected.is_empty());
        if timeline {
            self.ui.view(cx, ids!(board_empty)).set_visible(cx, false);
            self.ui.view(cx, ids!(board_online)).set_visible(cx, false);
        }
        for id in [ids!(tool_filter), ids!(tool_layout), ids!(tool_check)] {
            self.ui.button(cx, id).set_visible(cx, !timeline && total > 0);
        }
        self.ui.view(cx, ids!(tool_shown)).set_visible(cx, !timeline && shown.is_some());
        self.ui.label(cx, ids!(tool_shown_text)).set_text(cx, &shown.unwrap_or_default());
        self.ui.button(cx, ids!(tool_show_all)).set_text(cx, if waiting { "Отмена" } else { "Показать всё" });

        self.ui.view(cx, ids!(tool_filter_box)).set_visible(cx, !timeline && panel == Panel::Filter);
        set_selected(cx, self.ui.button(cx, ids!(tool_filter)), panel == Panel::Filter, Animate::No);
        for (shape, id) in SHAPES {
            set_selected(cx, self.ui.button(cx, id), !filter.hidden.contains(&shape), Animate::No);
        }
        let color = filter.color.and_then(|color| COLORS.get(usize::from(color)));
        self.ui.button(cx, ids!(tool_color)).set_text(cx, color.copied().unwrap_or("Любой цвет"));
        self.ui.button(cx, ids!(tool_role)).set_text(cx, filter.role.map_or("Любая роль", Role::title));
        set_selected(cx, self.ui.button(cx, ids!(tool_sure)), filter.no_guesses, Animate::No);

        set_selected(cx, self.ui.button(cx, ids!(tool_timeline)), timeline, Animate::No);
        #[cfg(not(feature = "telegram"))]
        self.ui.button(cx, ids!(tool_timeline)).set_visible(cx, false);
        #[cfg(feature = "telegram")]
        {
            let several = !timeline && self.selected_people(cx).len() > 1;
            self.ui.button(cx, ids!(tool_people)).set_visible(cx, several);
            self.ui.view(cx, ids!(tool_facts_box)).set_visible(cx, self.chat.board.tools.facts.is_some());
        }
        #[cfg(all(feature = "telegram", not(target_os = "android")))]
        {
            let files = panel == Panel::Files;
            let button = self.ui.button(cx, ids!(tool_files));
            button.set_visible(cx, !timeline);
            set_selected(cx, button, files, Animate::No);
            self.ui.view(cx, ids!(tool_files_box)).set_visible(cx, !timeline && files);
            set_selected(cx, self.ui.button(cx, ids!(tool_censor)), !self.chat.board.tools.raw, Animate::No);
        }
        self.ui.redraw(cx);
    }

    pub(super) fn reset_board_tools(&mut self, cx: &mut Cx) {
        self.close_board_menu(cx);
        let _old = std::mem::take(&mut self.chat.board.tools);
        #[cfg(feature = "telegram")]
        {
            self.chat.board.tools.due = _old.due;
            self.ui.board_timeline(cx, ids!(board_timeline)).set_data(cx, Vec::new());
            // Hidden text stays in the widgets otherwise, also after a lock.
            for (_, text, ..) in FACTS {
                self.ui.label(cx, text).set_text(cx, "");
            }
            self.ui.label(cx, ids!(tool_facts_note)).set_text(cx, "");
        }
        for id in [ids!(tool_filter_text), ids!(tool_password), ids!(tool_password_2)] {
            self.ui.text_input(cx, id).set_text(cx, "");
        }
        self.ui.label(cx, ids!(tool_snapshot_text)).set_text(cx, "");
        self.ui.view(cx, ids!(tool_snapshot_box)).set_visible(cx, false);
        self.refresh_board_tools(cx);
    }

    fn toggle_panel(&mut self, cx: &mut Cx, panel: Panel) {
        let now = &mut self.chat.board.tools.panel;
        *now = if *now == panel { Panel::None } else { panel };
        self.refresh_board_tools(cx);
    }

    pub(super) fn close_board_menu(&mut self, cx: &mut Cx) {
        if self.chat.board.tools.menu.take().is_some() {
            self.ui.view(cx, ids!(board_menu)).set_visible(cx, false);
            self.ui.redraw(cx);
        }
    }

    /// `at` is on the screen, `canvas` is the same point on the board.
    pub(super) fn open_board_menu(&mut self, cx: &mut Cx, at: Vec2d, canvas: Vec2d, target: Target) {
        self.finish_note(cx);
        let selected = self.ui.board_view(cx, ids!(board_canvas)).selected();
        let Some(board) = self.chat.board.board() else { return };
        let rows = menu_rows(board, &selected, target);
        if rows.is_empty() {
            return self.close_board_menu(cx);
        }
        for (item, id) in MENU {
            let row = rows.iter().find(|(shown, _)| *shown == item);
            let button = self.ui.button(cx, id);
            button.set_visible(cx, row.is_some());
            if let Some((_, Some(text))) = row {
                button.set_text(cx, text);
            }
        }
        let height = 16.0 + rows.len() as f64 * 32.0 - 2.0;
        let around = self.ui.widget(cx, ids!(board_canvas)).area().rect(cx);
        let bounds = menu::message_menu_bounds(around, at, dvec2(MENU_WIDTH, height));
        let view = self.ui.view(cx, ids!(board_menu));
        if let Some(mut inner) = view.borrow_mut() {
            inner.walk.abs_pos = Some(bounds.pos);
            inner.walk.height = Size::Fixed(height);
        }
        view.set_visible(cx, true);
        self.chat.board.tools.menu = Some((canvas, target));
        self.ui.redraw(cx);
    }

    fn menu_item(&mut self, cx: &mut Cx, item: Item) {
        let Some((at, target)) = self.chat.board.tools.menu else { return };
        self.close_board_menu(cx);
        let canvas = self.ui.board_view(cx, ids!(board_canvas));
        let mut selected = canvas.selected();
        match target {
            // The choice may have changed since: the menu is about what was clicked.
            Target::Card(id) if !selected.cards.contains(&id) => selected = Selection { cards: vec![id], ..Selection::default() },
            Target::Link(a, b) => selected = Selection { link: Some((a, b)), ..Selection::default() },
            Target::Zone(id) => selected = Selection { zone: Some(id), ..Selection::default() },
            _ => {}
        }
        match (item, target) {
            (Item::Note, _) => self.new_note(cx, Some(at)),
            (Item::Card, _) => self.new_card(cx, Some(at)),
            (Item::Area, _) => self.add_area(cx, (at.x, at.y, 360.0, 240.0)),
            (Item::Paste, _) => self.paste_cards(cx, Some(at)),
            (Item::All, _) => canvas.select_all(cx),
            (Item::Fit, _) => canvas.fit(cx),
            (Item::Snap, _) => {
                self.change_board(cx, |board| board.snap = !board.snap);
            }
            (Item::Open, Target::Card(id)) => self.open_card(cx, id),
            (Item::Edit, Target::Card(id)) => self.edit_text(cx, Edited::Note(id)),
            (Item::Expand, Target::Card(id)) => {
                self.change_board(cx, |board| {
                    if let Some(card) = board.card_mut(id) {
                        card.open = !card.open;
                    }
                });
            }
            (Item::Copy, _) => {
                canvas.choose(cx, selected);
                self.copy_cards(cx);
            }
            (Item::Double, _) => {
                canvas.choose(cx, selected);
                self.duplicate_cards(cx);
            }
            (Item::Extract, Target::Card(id)) => self.extract_entities(cx, id),
            (Item::Near, Target::Card(id)) => self.show_near(cx, id, 1),
            (Item::Near2, Target::Card(id)) => self.show_near(cx, id, 2),
            (Item::Path, Target::Card(id)) => {
                self.chat.board.tools.pick = Some(Pick::PathFrom(id));
                self.refresh_board_tools(cx);
            }
            (Item::Snapshot, Target::Card(id)) => self.show_snapshot(cx, id),
            (Item::Role, Target::Card(id)) => {
                let role = self.chat.board.board().and_then(|board| board.card(id)).and_then(|card| after(&ROLES, card.role));
                self.change_board(cx, |board| {
                    for id in &selected.cards {
                        if let Some(card) = board.card_mut(*id) {
                            card.role = role;
                        }
                    }
                });
            }
            (Item::Row, _) => self.arrange(cx, Some(Align::Row)),
            (Item::Column, _) => self.arrange(cx, Some(Align::Column)),
            (Item::Grid, _) => self.arrange(cx, Some(Align::Grid)),
            (Item::Around, _) => {
                if let Some(place) = canvas.around_selected() {
                    self.add_area(cx, place);
                }
            }
            (Item::Name, Target::Link(a, b)) => self.edit_text(cx, Edited::Link(a, b)),
            (Item::Name, Target::Zone(id)) => self.edit_text(cx, Edited::Zone(id)),
            (Item::Arrow, Target::Link(a, b)) => self.change_line(cx, (a, b), |link| {
                // None, there, back, none.
                if link.arrow && link.from == a.min(b) {
                    (link.from, link.to) = (link.to, link.from);
                } else if link.arrow {
                    link.arrow = false;
                } else {
                    (link.from, link.to, link.arrow) = (a.min(b), a.max(b), true);
                }
            }),
            (Item::Sure, Target::Link(a, b)) => self.change_line(cx, (a, b), |link| {
                link.confidence = match link.confidence {
                    Confidence::Fact => Confidence::Likely,
                    Confidence::Likely => Confidence::Guess,
                    Confidence::Guess => Confidence::Fact,
                };
            }),
            (Item::Bold, Target::Link(a, b)) => self.change_line(cx, (a, b), |link| link.bold = !link.bold),
            (Item::Evidence, Target::Link(a, b)) => {
                let board = self.chat.board.board();
                match board.and_then(|board| board.links.iter().find(|link| link.joins(a, b))).and_then(|link| link.evidence) {
                    Some(card) => canvas.show_card(cx, card),
                    None => {
                        self.chat.board.tools.pick = Some(Pick::EvidenceOf(a, b));
                        self.refresh_board_tools(cx);
                    }
                }
            }
            (Item::Inside, Target::Zone(id)) => {
                let zone = self.chat.board.board().and_then(|board| board.zones.iter().find(|zone| zone.id == id));
                if let Some(zone) = zone {
                    let cards = canvas.places(None).iter().filter(|place| inside(zone, place)).map(|place| place.0).collect();
                    canvas.choose(cx, Selection { cards, ..Selection::default() });
                }
            }
            (Item::Color, _) => {
                self.change_board(cx, |board| recolor(board, &selected));
            }
            (Item::Delete, _) => {
                canvas.choose(cx, selected);
                canvas.remove_selected(cx);
            }
            _ => {}
        }
    }

    fn add_area(&mut self, cx: &mut Cx, (x, y, width, height): (f64, f64, f64, f64)) {
        match self.change_board(cx, |board| board.add_zone(x, y, width, height)) {
            Some(Some(id)) => {
                self.ui.board_view(cx, ids!(board_canvas)).choose(cx, Selection { zone: Some(id), ..Selection::default() });
                self.edit_text(cx, Edited::Zone(id));
            }
            Some(None) => self.tell_board(cx, "Рамка не помещается на доску", true),
            None => {}
        }
    }

    fn change_line(&mut self, cx: &mut Cx, (a, b): (u64, u64), change: impl FnOnce(&mut Link)) {
        self.change_board(cx, |board| {
            if let Some(link) = board.link_mut(a, b) {
                change(link);
            }
        });
    }

    /// `how` lines up the chosen cards; None lays out by the lines between them.
    fn arrange(&mut self, cx: &mut Cx, how: Option<Align>) {
        self.finish_note(cx);
        let canvas = self.ui.board_view(cx, ids!(board_canvas));
        let chosen = canvas.selected().cards;
        let Some(board) = self.chat.board.board() else { return };
        let places = match (how, chosen.len()) {
            (Some(_), _) => canvas.places(Some(&chosen)),
            (None, 0 | 1) => loose(board, canvas.places(None)),
            (None, _) => loose(board, canvas.places(Some(&chosen))),
        };
        if places.len() < 2 {
            return self.tell_board(cx, "Нечего раскладывать: карточки в рамках остаются на месте", true);
        }
        let moved = match how {
            Some(how) => board_graph::align(&places, how),
            None => board_graph::layout(board, &places),
        };
        if moved.is_empty() {
            return self.tell_board(cx, "Не разложено: карточки не помещаются на доску", true);
        }
        self.change_board(cx, |board| {
            for (id, x, y) in moved {
                if let Some(card) = board.card_mut(id) {
                    (card.x, card.y) = (x, y);
                }
            }
        });
    }

    fn extract_entities(&mut self, cx: &mut Cx, id: u64) {
        let places = self.ui.board_view(cx, ids!(board_canvas)).places(Some(&[id]));
        let Some(place) = places.first() else { return };
        let right = place.1 + place.3 + 80.0;
        match self.change_board(cx, |board| extract(board, id, right)) {
            Some((0, _)) => self.tell_board(cx, "В тексте не найдено адресов, телефонов, кошельков и ссылок", true),
            Some((found, put)) if put < found => self.tell_board(cx, &format!("Доска заполнена: добавлено {put} из {found}"), true),
            _ => {}
        }
    }

    /// The board as a graph, without the lines that are hidden now.
    fn graph(&self) -> Option<Board> {
        let mut board = self.chat.board.board()?.clone();
        if self.chat.board.tools.filter.no_guesses {
            board.links.retain(|link| link.confidence != Confidence::Guess);
        }
        Some(board)
    }

    fn show_near(&mut self, cx: &mut Cx, id: u64, steps: usize) {
        let Some(board) = self.graph() else { return };
        let why = if steps == 1 { "соседи" } else { "соседи в 2 шага" };
        self.chat.board.tools.shown = Some((board_graph::around(&board, id, steps), why.into()));
        self.refresh_board_tools(cx);
    }

    fn card_picked(&mut self, cx: &mut Cx, pick: Pick, card: u64) {
        match pick {
            Pick::PathFrom(from) if from != card => {
                self.chat.board.tools.pick = None;
                match self.graph().and_then(|board| board_graph::path(&board, from, card)) {
                    Some(path) => {
                        let why = format!("путь, связей: {}", path.len().saturating_sub(1));
                        self.chat.board.tools.shown = Some((path.into_iter().collect(), why));
                    }
                    None => self.tell_board(cx, "Пути по видимым связям нет", true),
                }
            }
            Pick::PathFrom(_) => {}
            Pick::EvidenceOf(a, b) => {
                self.chat.board.tools.pick = None;
                self.change_line(cx, (a, b), |link| link.evidence = Some(card));
            }
        }
    }

    fn check_snapshots(&mut self, cx: &mut Cx) {
        let Some(board) = self.chat.board.board() else { return };
        let (good, bad, unknown) = check_copies(board);
        let text = format!(
            "Копии сообщений: без изменений {good}, повреждено {}, без отпечатка {unknown}. Проверка находит порчу данных, но не доказывает подлинность: владелец Napas мог бы пересчитать отпечаток.",
            bad.len()
        );
        if !bad.is_empty() {
            self.chat.board.tools.shown = Some((bad, "повреждённые копии".into()));
        }
        self.refresh_board_tools(cx);
        self.tell_board(cx, &text, true);
    }

    fn show_snapshot(&mut self, cx: &mut Cx, id: u64) {
        let Some(card) = self.chat.board.board().and_then(|board| board.card(id)) else { return };
        let Content::Message { text, snapshot: Some(snapshot), .. } = &card.content else { return };
        let at = local_time(snapshot.at_ms).map(|at| at.strftime("%d.%m.%Y %H:%M").to_string()).unwrap_or_default();
        let state = match card.intact() {
            Some(true) => "отпечаток совпадает, копия не повреждена",
            _ => "отпечаток не совпадает: копия повреждена",
        };
        let note = format!("Закреплено {at} (часы этого компьютера) · {state}");
        let text = snapshot.text.as_ref().unwrap_or(text).clone();
        self.ui.label(cx, ids!(tool_snapshot_note)).set_text(cx, &note);
        self.ui.label(cx, ids!(tool_snapshot_text)).set_text(cx, &text);
        self.ui.view(cx, ids!(tool_snapshot_box)).set_visible(cx, true);
        self.ui.redraw(cx);
    }
}

fn recolor(board: &mut Board, selected: &Selection) {
    let next = |color: u8| (color + 1) % COLORS.len() as u8;
    if let Some(link) = selected.link.and_then(|(a, b)| board.link_mut(a, b)) {
        link.color = next(link.color);
    }
    if let Some(zone) = selected.zone.and_then(|id| board.zone_mut(id)) {
        zone.color = next(zone.color);
    }
    let color = selected.cards.first().and_then(|id| board.card(*id)).map_or(0, |card| next(card.color));
    for id in &selected.cards {
        if let Some(card) = board.card_mut(*id) {
            card.color = color;
        }
    }
}

/// The rows of the menu and, where it is not fixed, their text.
fn menu_rows(board: &Board, selected: &Selection, target: Target) -> Vec<(Item, Option<String>)> {
    let mut rows = Vec::new();
    match target {
        Target::Canvas => {
            rows.extend([Item::Note, Item::Card, Item::Area, Item::Paste, Item::All, Item::Fit].map(|item| (item, None)));
            rows.push((Item::Snap, Some(if board.snap { "Не привязывать к сетке" } else { "Привязка к сетке" }.into())));
        }
        Target::Card(id) => {
            let Some(card) = board.card(id) else { return rows };
            let color = COLORS.get(usize::from(card.color)).unwrap_or(&COLORS[0]);
            let several = selected.cards.len() > 1 && selected.cards.contains(&id);
            if several {
                rows.extend([Item::Row, Item::Column, Item::Grid, Item::Around].map(|item| (item, None)));
            } else {
                match &card.content {
                    Content::Note { .. } | Content::Entity { .. } => rows.push((Item::Edit, None)),
                    Content::Message { .. } | Content::Person { .. } => rows.push((Item::Open, None)),
                    Content::File { .. } => {}
                }
                rows.push((Item::Expand, Some(if card.open { "Свернуть" } else { "Развернуть" }.into())));
                if matches!(card.content, Content::Note { .. } | Content::Message { .. }) {
                    rows.push((Item::Extract, None));
                }
                if matches!(card.content, Content::Message { snapshot: Some(_), .. }) {
                    rows.push((Item::Snapshot, None));
                }
                rows.extend([Item::Near, Item::Near2, Item::Path].map(|item| (item, None)));
            }
            rows.extend([Item::Copy, Item::Double].map(|item| (item, None)));
            rows.push((Item::Role, Some(format!("Роль: {}", card.role.map_or("обычная", Role::title)))));
            rows.push((Item::Color, Some(format!("Цвет: {color}"))));
            rows.push((Item::Delete, None));
        }
        Target::Link(a, b) => {
            let Some(link) = board.links.iter().find(|link| link.joins(a, b)) else { return rows };
            let color = COLORS.get(usize::from(link.color)).unwrap_or(&COLORS[0]);
            rows.push((Item::Name, Some("Подпись".into())));
            rows.push((Item::Arrow, Some(if link.arrow { "Стрелка: есть" } else { "Стрелка: нет" }.into())));
            rows.push((Item::Sure, Some(format!("Уверенность: {}", link.confidence.title()))));
            rows.push((Item::Bold, Some(if link.bold { "Обычная линия" } else { "Толстая линия" }.into())));
            rows.push((Item::Evidence, Some(if link.evidence.is_some() { "Показать основание" } else { "Указать основание…" }.into())));
            rows.push((Item::Color, Some(format!("Цвет: {color}"))));
            rows.push((Item::Delete, None));
        }
        Target::Zone(id) => {
            let Some(zone) = board.zones.iter().find(|zone| zone.id == id) else { return rows };
            let color = COLORS.get(usize::from(zone.color)).unwrap_or(&COLORS[0]);
            rows.push((Item::Name, Some("Название".into())));
            rows.push((Item::Inside, None));
            rows.push((Item::Color, Some(format!("Цвет: {color}"))));
            rows.push((Item::Delete, None));
        }
    }
    rows
}

#[cfg(feature = "telegram")]
impl App {
    fn timeline_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.ui.button(cx, ids!(tool_timeline)).clicked(actions) {
            if self.chat.board.tools.timeline {
                self.chat.board.tools.timeline = false;
                self.refresh_board_tools(cx);
            } else {
                self.open_timeline(cx);
            }
            return true;
        }
        if !self.chat.board.tools.timeline {
            return false;
        }
        let uid = self.ui.widget(cx, ids!(board_timeline)).widget_uid();
        let open = actions.filter_widget_actions_cast::<BoardTimelineAction>(uid).find_map(|action| match action {
            BoardTimelineAction::Open(chat, message) => Some((chat, message)),
            BoardTimelineAction::None => None,
        });
        if let Some((chat, message)) = open {
            self.open_in_service(cx, chat, Some(message));
            return true;
        }
        // These change the canvas: show it first.
        for id in [ids!(board_note), ids!(board_zone), ids!(board_undo), ids!(board_redo), ids!(board_fit), ids!(board_zoom_in), ids!(board_zoom_out)] {
            if self.ui.button(cx, id).clicked(actions) {
                self.chat.board.tools.timeline = false;
                self.refresh_board_tools(cx);
                break;
            }
        }
        false
    }

    /// Of the chosen people and groups, or of all on the board.
    fn open_timeline(&mut self, cx: &mut Cx) {
        self.finish_note(cx);
        self.close_board_menu(cx);
        let chosen = self.ui.board_view(cx, ids!(board_canvas)).selected().cards;
        let Some(board) = self.chat.board.board() else { return };
        let mut seen = HashSet::new();
        let mut rows = Vec::new();
        for card in &board.cards {
            if let Content::Person { name, source, .. } = &card.content
                && source.service == "telegram"
                && (chosen.is_empty() || chosen.contains(&card.id))
                && seen.insert(source.chat())
            {
                rows.push(TimelineRow { who: source.chat(), name: name.clone(), events: Vec::new(), online: Vec::new() });
            }
        }
        if rows.is_empty() {
            return self.tell_board(cx, "Для таймлайна нужны карточки людей или чатов Telegram", true);
        }
        let all = rows.len();
        rows.truncate(TIMELINE_PEOPLE);
        let people: Vec<_> = rows.iter().map(|row| row.who.clone()).collect();
        let persons: Vec<_> = people.iter().filter(|id| !id.remote.starts_with('-')).cloned().collect();
        let since = jiff::Timestamp::now().as_millisecond() - TIMELINE_DAYS * 86_400_000;
        if !self.chat.send(Request::Timeline(people, since)) {
            return self.tell_board(cx, "Таймлайн: очередь заполнена или Telegram не запущен", true);
        }
        if !persons.is_empty() {
            self.chat.send(Request::PersonLogs(persons, None));
        }
        self.chat.board.tools.rows = rows;
        self.chat.board.tools.timeline = true;
        self.show_timeline(cx);
        self.refresh_board_tools(cx);
        if all > TIMELINE_PEOPLE {
            self.tell_board(cx, &format!("Показаны первые {TIMELINE_PEOPLE} из {all}: выберите на доске нужных"), true);
        }
    }

    fn show_timeline(&mut self, cx: &mut Cx) {
        let point = |event: &TimelineEvent| Point {
            at_ms: event.at_ms,
            kind: match event.kind {
                TimelineKind::Message => PointKind::Message,
                TimelineKind::Edit => PointKind::Edit,
                TimelineKind::Deleted => PointKind::Deleted,
                TimelineKind::Profile => PointKind::Profile,
            },
            text: event.text.clone(),
            message: event.message.clone(),
        };
        let online = |(from, to): &(i64, i64)| Point { at_ms: *from, kind: PointKind::Online(*to), text: String::new(), message: None };
        let rows = self.chat.board.tools.rows.iter().map(|row| Row {
            name: row.name.clone(),
            points: row.events.iter().map(point).chain(row.online.iter().map(online)).collect(),
        });
        let rows = rows.collect();
        self.ui.board_timeline(cx, ids!(board_timeline)).set_data(cx, rows);
    }

    pub(super) fn timeline_online(&mut self, cx: &mut Cx, logs: &[PersonLog]) {
        if !self.chat.board.tools.timeline {
            return;
        }
        let now = jiff::Timestamp::now().as_second();
        for row in &mut self.chat.board.tools.rows {
            if let Some(log) = logs.iter().find(|log| log.user == row.who) {
                row.online = log.spans.iter().map(|span| (span.from * 1000, span.to.unwrap_or(now) * 1000)).collect();
            }
        }
        self.show_timeline(cx);
    }

    fn fact_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.ui.button(cx, ids!(tool_people)).clicked(actions) {
            let people = self.selected_people(cx);
            if people.len() < 2 {
                return true;
            }
            if !self.chat.send(Request::Intersections(people.iter().map(|(id, _)| id.clone()).collect())) {
                self.tell_board(cx, "Пересечения: очередь заполнена или Telegram не запущен", true);
                return true;
            }
            let tools = &mut self.chat.board.tools;
            tools.due += 1;
            (tools.people, tools.facts) = (people, None);
            self.refresh_board_tools(cx);
            self.tell_board(cx, "Ищу общее в сохранённых сообщениях…", true);
            return true;
        }
        let Some(facts) = &self.chat.board.tools.facts else { return false };
        let first = self.chat.board.tools.page * FACTS.len();
        if self.ui.button(cx, ids!(tool_facts_close)).clicked(actions) {
            self.chat.board.tools.facts = None;
            self.chat.board.tools.people.clear();
            self.refresh_board_tools(cx);
            return true;
        }
        if self.ui.button(cx, ids!(tool_facts_next)).clicked(actions) {
            let pages = facts.len().div_ceil(FACTS.len()).max(1);
            self.chat.board.tools.page = (self.chat.board.tools.page + 1) % pages;
            self.show_facts(cx);
            return true;
        }
        for (at, (_, _, opens, pin)) in FACTS.iter().enumerate() {
            let Some(fact) = facts.get(first + at) else { break };
            for (side, id) in fact.sides.iter().zip(opens) {
                if self.ui.button(cx, id).clicked(actions)
                    && let Some((chat, message)) = side.message.clone()
                {
                    self.open_in_service(cx, chat, Some(message));
                    return true;
                }
            }
            if self.ui.button(cx, pin).clicked(actions) {
                self.pin_shared(cx, first + at);
                return true;
            }
        }
        false
    }

    fn fact_title(&self, fact: &Fact) -> String {
        let id = match (fact.kind, fact.sides.first()) {
            (MeetingKind::Group | MeetingKind::Forward, Some(side)) => {
                EntityId { service: side.person.service.clone(), remote: fact.value.clone() }
            }
            _ => return fact.value.clone(),
        };
        let snapshot = &self.chat.snapshot;
        let known = self.chat.board.tools.people.iter().find(|(person, _)| *person == id).map(|(_, name)| name.clone());
        known
            .or_else(|| snapshot.channels.iter().find(|chat| chat.id == id).map(|chat| chat.name.clone()))
            .or_else(|| snapshot.users.iter().find(|user| user.id == id).map(|user| user.display_name.clone()))
            .unwrap_or_else(|| format!("чата нет в списке (id {})", id.remote))
    }

    fn show_facts(&mut self, cx: &mut Cx) {
        self.tell_board(cx, "", true);
        let tools = &self.chat.board.tools;
        let Some(facts) = &tools.facts else { return };
        let names: Vec<_> = tools.people.iter().map(|(_, name)| name.as_str()).collect();
        let note = if facts.is_empty() {
            format!("{}: общего в сохранённом Napas не найдено. Это не значит, что его нет.", names.join(", "))
        } else {
            let page = format!("{} из {}", tools.page + 1, facts.len().div_ceil(FACTS.len()));
            format!("{} · найдено {}, страница {page}. Только по сохранённому в Napas; совпадение не доказывает знакомства.", names.join(", "), facts.len())
        };
        let shown: Vec<_> = facts.iter().skip(tools.page * FACTS.len()).take(FACTS.len()).map(|fact| {
            let opens: Vec<_> = fact.sides.iter().map(|side| {
                let name = tools.people.iter().find(|(id, _)| *id == side.person).map_or("?", |(_, name)| name);
                side.message.is_some().then(|| format!("{} →", name.chars().take(14).collect::<String>()))
            }).collect();
            (fact_text(fact, &self.fact_title(fact), &tools.people), opens)
        }).collect();
        let more = facts.len() > FACTS.len();
        for (at, (row, text, opens, _)) in FACTS.iter().enumerate() {
            let fact = shown.get(at);
            self.ui.view(cx, row).set_visible(cx, fact.is_some());
            self.ui.label(cx, text).set_text(cx, fact.map_or("", |(text, _)| text));
            for (side, id) in opens.iter().enumerate() {
                let name = fact.and_then(|(_, opens)| opens.get(side)?.as_deref());
                let button = self.ui.button(cx, id);
                button.set_visible(cx, name.is_some());
                button.set_text(cx, name.unwrap_or_default());
            }
        }
        self.ui.label(cx, ids!(tool_facts_note)).set_text(cx, &note);
        self.ui.button(cx, ids!(tool_facts_next)).set_visible(cx, more);
        self.refresh_board_tools(cx);
    }

    fn pin_shared(&mut self, cx: &mut Cx, at: usize) {
        let tools = &mut self.chat.board.tools;
        let Some(facts) = tools.facts.take() else { return };
        if let Some(fact) = facts.get(at) {
            let title = self.fact_title(fact);
            let about = fact_text(fact, &title, &self.chat.board.tools.people);
            match self.change_board(cx, |board| pin_fact(board, fact, &title, about)) {
                Some(Some(id)) => self.ui.board_view(cx, ids!(board_canvas)).show_card(cx, id),
                Some(None) => self.tell_board(cx, "Не добавлено: доска заполнена или карточек этих людей на ней уже нет", true),
                None => {}
            }
        }
        self.chat.board.tools.facts = Some(facts);
        self.refresh_board_tools(cx);
    }
}

#[cfg(all(feature = "telegram", not(target_os = "android")))]
mod files {
    use std::{
        io::{Read, Write},
        path::{Path, PathBuf},
        sync::atomic::{AtomicU64, Ordering},
    };

    use makepad_widgets::*;
    use napas_core::{
        board::Board,
        board_export::{self, Format},
        vault,
    };
    use zeroize::Zeroizing;

    use super::Panel;
    use crate::App;

    /// The largest `.napas` that `board_export::open` takes.
    const MAX_ARCHIVE: u64 = 32 * 1024 * 1024;
    const MIN_PASSWORD: usize = 8;

    static NEXT: AtomicU64 = AtomicU64::new(1);

    /// What the open file dialog is for.
    pub(super) enum Task {
        Export(Format),
        Seal(Zeroizing<String>),
        Open(Zeroizing<String>),
    }

    #[derive(Debug)]
    enum Done {
        Picked(u64, Option<PathBuf>),
        Saved(u64, Result<(), String>),
        Opened(u64, Result<Vec<Board>, String>),
    }

    const FORMATS: [(Format, &str, &[LiveId]); 5] = [
        (Format::Markdown, "md", ids!(tool_markdown)),
        (Format::Html, "html", ids!(tool_html)),
        (Format::GraphMl, "graphml", ids!(tool_graphml)),
        (Format::Json, "json", ids!(tool_json)),
        (Format::Csv, "csv", ids!(tool_csv)),
    ];

    /// The whole file or none of it: an older one at `path` survives a failure.
    fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
        let folder = path.parent().ok_or("нет папки")?;
        let mut file = tempfile::NamedTempFile::new_in(folder).map_err(|error| error.to_string())?;
        file.write_all(bytes).and_then(|()| file.as_file().sync_all()).map_err(|error| error.to_string())?;
        file.persist(path).map(drop).map_err(|error| error.error.to_string())
    }

    fn read(path: &Path) -> Result<Vec<u8>, String> {
        let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
        let mut bytes = Vec::new();
        // One byte over the limit, so that a longer file is refused and not cut.
        file.take(MAX_ARCHIVE + 1).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
        Ok(bytes)
    }

    fn file_name(board: &str, extension: &str) -> String {
        let name: String = board.chars().map(|letter| if letter.is_alphanumeric() || " -_".contains(letter) { letter } else { '_' }).collect();
        let name = name.trim();
        format!("{}.{extension}", if name.is_empty() { "Доска" } else { name })
    }

    impl App {
        pub(super) fn file_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
            let clicked = |app: &Self, cx: &mut Cx, id: &[LiveId]| app.ui.button(cx, id).clicked(actions);
            if clicked(self, cx, ids!(tool_files)) {
                self.toggle_panel(cx, Panel::Files);
            } else if clicked(self, cx, ids!(tool_censor)) {
                self.chat.board.tools.raw = !self.chat.board.tools.raw;
                self.refresh_board_tools(cx);
            } else if let Some((format, extension, _)) = FORMATS.iter().find(|(.., id)| clicked(self, cx, id)) {
                self.pick_file(cx, Task::Export(*format), *extension);
            } else if clicked(self, cx, ids!(tool_seal)) {
                let (first, second) = self.take_passwords(cx);
                if first.chars().count() < MIN_PASSWORD {
                    self.tell_board(cx, &format!("Пароль архива — не короче {MIN_PASSWORD} символов"), true);
                } else if *first != *second {
                    self.tell_board(cx, "Пароли не совпали: введите ещё раз", true);
                } else {
                    self.pick_file(cx, Task::Seal(first), "napas");
                }
            } else if clicked(self, cx, ids!(tool_unseal)) {
                let (password, _) = self.take_passwords(cx);
                if password.is_empty() {
                    self.tell_board(cx, "Введите пароль архива", true);
                } else {
                    self.pick_file(cx, Task::Open(password), "napas");
                }
            } else {
                return false;
            }
            true
        }

        fn take_passwords(&mut self, cx: &mut Cx) -> (Zeroizing<String>, Zeroizing<String>) {
            let mut take = |id: &[LiveId]| {
                let input = self.ui.text_input(cx, id);
                let text = Zeroizing::new(input.text());
                input.set_text(cx, "");
                text
            };
            (take(ids!(tool_password)), take(ids!(tool_password_2)))
        }

        fn pick_file(&mut self, cx: &mut Cx, task: Task, extension: &'static str) {
            self.finish_note(cx);
            if self.chat.board.tools.job.is_some() {
                return self.tell_board(cx, "Дождитесь конца работы с прошлым файлом", true);
            }
            let Some(board) = self.chat.board.board() else { return };
            let name = file_name(&board.name, extension);
            let open = matches!(task, Task::Open(_));
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            let run = move || {
                let dialog = rfd::FileDialog::new().add_filter(extension, &[extension]);
                let path = if open { dialog.pick_file() } else { dialog.set_file_name(name).save_file() };
                Cx::post_action(Done::Picked(number, path));
            };
            match std::thread::Builder::new().spawn(run) {
                Ok(_) => self.chat.board.tools.job = Some((number, Some(task))),
                Err(error) => self.tell_board(cx, &format!("Окно выбора файла: {error}"), true),
            }
        }

        pub(super) fn file_results(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
            let mut handled = false;
            for done in actions.iter().filter_map(|action| action.downcast_ref::<Done>()) {
                handled = true;
                let (Done::Picked(number, _) | Done::Saved(number, _) | Done::Opened(number, _)) = done;
                // A lock or another board forgets the job: nothing of it may be written or added then.
                if self.chat.board.tools.job.as_ref().is_none_or(|(job, _)| job != number) || self.vault_locked() {
                    if self.chat.board.open && !self.vault_locked() && !matches!(done, Done::Picked(_, None)) {
                        self.tell_board(cx, "Доска сменилась, пока шла работа с файлом: проверьте файл или повторите", true);
                    }
                    continue;
                }
                let Some((_, task)) = self.chat.board.tools.job.take() else { continue };
                match done {
                    Done::Picked(number, Some(path)) => {
                        if let Some(task) = task {
                            self.run_file(cx, *number, task, path.clone());
                        }
                    }
                    Done::Picked(_, None) => {}
                    Done::Saved(_, Ok(())) => self.tell_board(cx, "Файл сохранён", true),
                    Done::Saved(_, Err(error)) => self.tell_board(cx, &format!("Файл не сохранён: {error}"), true),
                    Done::Opened(_, Ok(boards)) => {
                        let added = self.add_boards(cx, boards.clone());
                        let text = if added {
                            "Архив добавлен отдельной доской: с настоящими чатами её карточки не связаны"
                        } else {
                            "Архив не добавлен: для его досок нет места"
                        };
                        self.tell_board(cx, text, true);
                    }
                    Done::Opened(_, Err(error)) => self.tell_board(cx, &format!("Архив не открыт: {error}"), true),
                }
            }
            handled
        }

        fn run_file(&mut self, cx: &mut Cx, number: u64, task: Task, path: PathBuf) {
            let Some(board) = self.chat.board.board().cloned() else { return };
            let censor = !self.chat.board.tools.raw;
            let guarded = vault::is_open();
            let save = move |path: &Path, bytes: &[u8]| {
                // Making the bytes takes time: the vault may have been locked meanwhile.
                if guarded && !vault::is_open() { Err("сейф закрыт".into()) } else { write(path, bytes) }
            };
            let run = move || {
                Cx::post_action(match task {
                    Task::Export(format) => {
                        let name = if board.name.is_empty() { "Доска" } else { board.name.as_str() };
                        Done::Saved(number, save(&path, board_export::export(&board, name, format, censor).as_bytes()))
                    }
                    Task::Seal(password) => {
                        let sealed = board_export::seal(std::slice::from_ref(&board), password.as_bytes()).map_err(|error| error.to_string());
                        Done::Saved(number, sealed.and_then(|bytes| save(&path, &bytes)))
                    }
                    Task::Open(password) => {
                        let open = |bytes: Vec<u8>| board_export::open(&bytes, password.as_bytes()).map_err(|error| error.to_string());
                        Done::Opened(number, read(&path).and_then(open))
                    }
                });
            };
            match std::thread::Builder::new().spawn(run) {
                Ok(_) => {
                    self.chat.board.tools.job = Some((number, None));
                    self.tell_board(cx, "Работаю с файлом…", true);
                }
                Err(error) => self.tell_board(cx, &format!("Файл: {error}"), true),
            }
        }
    }

    #[test]
    fn a_file_is_replaced_whole_and_its_name_is_safe() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.md");
        write(&path, b"a long first text").unwrap();
        write(&path, b"second").unwrap();
        assert_eq!(read(&path).unwrap(), b"second");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
        assert_eq!(file_name("../a:b", "md"), "___a_b.md");
        assert_eq!(file_name(" ", "csv"), "Доска.csv");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(text: &str) -> Content {
        Content::Note { text: text.into() }
    }

    #[test]
    fn cards_in_areas_stay_when_the_rest_is_arranged() {
        let mut board = Board::default();
        board.add_zone(0.0, 0.0, 300.0, 300.0).unwrap();
        let places = vec![(1, 10.0, 10.0, 100.0, 50.0), (2, 290.0, 10.0, 100.0, 50.0)];
        assert_eq!(loose(&board, places).iter().map(|place| place.0).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn data_from_a_text_is_joined_with_its_card() {
        let mut board = Board::default();
        let id = board.add(0.0, 0.0, note("пишите на a@example.org или a@example.org")).unwrap();
        assert_eq!(extract(&mut board, id, 400.0), (1, 1));
        assert_eq!((board.cards.len(), board.links.len()), (2, 1));
        assert_eq!(board.links[0].evidence, Some(id));
        // Again: the same card and line.
        extract(&mut board, id, 400.0);
        assert_eq!((board.cards.len(), board.links.len()), (2, 1));
    }

    #[test]
    fn the_menu_is_about_what_was_clicked() {
        let mut board = Board::default();
        let (a, b) = (board.add(0.0, 0.0, note("a")).unwrap(), board.add(0.0, 0.0, note("b")).unwrap());
        let has = |selected: Vec<u64>, item| {
            let selected = Selection { cards: selected, ..Selection::default() };
            menu_rows(&board, &selected, Target::Card(a)).iter().any(|(row, _)| *row == item)
        };
        assert!(has(vec![a], Item::Edit) && !has(vec![a], Item::Grid) && !has(vec![a], Item::Snapshot));
        assert!(has(vec![a, b], Item::Grid) && !has(vec![a, b], Item::Edit));
        assert!(menu_rows(&board, &Selection::default(), Target::Link(a, b)).is_empty());
    }

    #[test]
    fn a_role_goes_round_and_ends_with_none() {
        let mut role = None;
        for _ in 0..ROLES.len() {
            role = after(&ROLES, role);
            assert!(role.is_some());
        }
        assert_eq!(after(&ROLES, role), None);
    }

    #[test]
    fn a_path_is_shown_after_the_second_card_is_chosen() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        let folder = tempfile::tempdir().unwrap();
        app.load_board(&mut cx, folder.path().to_owned());
        let ids = app.change_board(&mut cx, |board| {
            let ids: Vec<_> = ["a", "b", "c"].iter().map(|text| board.add(0.0, 0.0, note(text)).unwrap()).collect();
            board.link(Link { from: ids[0], to: ids[1], ..Link::default() });
            ids
        });
        let ids = ids.unwrap();
        app.card_picked(&mut cx, Pick::PathFrom(ids[0]), ids[1]);
        let shown = |app: &App| app.chat.board.tools.shown.as_ref().map(|(cards, _)| cards.clone());
        assert_eq!(shown(&app), Some(HashSet::from([ids[0], ids[1]])));
        app.reset_board_tools(&mut cx);
        app.card_picked(&mut cx, Pick::PathFrom(ids[0]), ids[2]);
        assert_eq!(shown(&app), None);
    }

    #[cfg(feature = "telegram")]
    #[test]
    fn a_shared_fact_names_its_evidence_and_is_pinned_as_a_guess() {
        let id = |remote: &str| EntityId { service: napas_core::model::ServiceId("telegram".into()), remote: remote.into() };
        let side = |who: &str, message: Option<&str>| Meeting {
            person: id(who),
            kind: MeetingKind::Group,
            value: "-100".into(),
            message: message.map(|message| (id("-100"), id(message))),
            at_ms: 1_700_000_000_000,
        };
        let found = facts(&[side("1", Some("m")), side("2", None)]);
        assert_eq!((found.len(), found[0].sides.len()), (1, 2));
        let text = fact_text(&found[0], "Чат", &[(id("1"), "Аня".into()), (id("2"), "Боря".into())]);
        assert!(text.contains("Аня: сообщение от 1") && text.contains("Боря: в списке участников, сообщения нет"), "{text}");

        let mut board = Board::default();
        assert_eq!(pin_fact(&mut board, &found[0], "Чат", String::new()), None);
        for who in ["1", "2"] {
            let source = napas_core::board::Source::new(&id(who), None);
            board.add(0.0, 0.0, Content::Person { name: who.into(), about: String::new(), source }).unwrap();
        }
        let chat = pin_fact(&mut board, &found[0], "Чат", String::new()).unwrap();
        assert_eq!(pin_fact(&mut board, &found[0], "Чат", String::new()), Some(chat));
        assert_eq!((board.cards.len(), board.links.len()), (3, 2));
        assert!(board.links.iter().all(|link| link.confidence == Confidence::Guess));
    }
}

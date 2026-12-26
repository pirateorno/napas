//! The board page: the canvas is `board_view.rs`, the data and its file are `napas_core::board`.
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use napas_core::{
    board::{self, Board, Confidence, Content, Link, MAX_BOARDS, Source},
    entities::{self, Kind},
    markdown,
};

use super::*;
#[cfg(feature = "telegram")]
use crate::{
    chat_worker::{ArchivedFile, PersonLog},
    online_chart::{self, OnlineChartWidgetRefExt},
};
#[cfg(feature = "telegram")]
use napas_core::model::ChannelKind;
use napas_core::model::EntityId;
use crate::{
    App,
    board_view::{BoardAction, BoardViewWidgetRefExt, COLORS, Selection},
};

const TABS: [&[LiveId]; MAX_BOARDS] = [
    ids!(board_tab_0), ids!(board_tab_1), ids!(board_tab_2), ids!(board_tab_3), ids!(board_tab_4), ids!(board_tab_5),
];
const MAX_UNDO: usize = 30;
/// Of all the undone and earlier states together.
const MAX_UNDO_BYTES: usize = 16 * 1024 * 1024;
/// Of a line's label, an area's title and a board's name.
const MAX_NAME: usize = 60;
/// Changes this close together, in seconds, reach the disk as one write.
const SAVE_DELAY: f64 = 0.3;
/// How far a copy lies from its original: one step of the grid.
const COPY_STEP: f64 = 28.0;
/// Pictures of one board kept in memory, and the longer side of each.
#[cfg(feature = "telegram")]
const MAX_PICTURES: usize = 60;
#[cfg(feature = "telegram")]
const PICTURE_SIDE: u32 = 800;
/// Files taken from one drop: each is a request in a bounded queue.
#[cfg(all(feature = "telegram", not(target_os = "android")))]
const MAX_DROP: usize = 10;
/// Marks a [`Request::MessageEdits`] as the board's: the history window counts from zero.
const EDITS: u64 = 1 << 63;
/// Outlives `BoardUi`: an answer from before a lock or a Persona switch matches no later request.
static NEXT_EDIT: AtomicU64 = AtomicU64::new(0);

/// What a card made by hand can be; None: what its text looks like.
const KINDS: [(Option<Kind>, &[LiveId]); 26] = [
    (None, ids!(kind_0)),
    (Some(Kind::Person), ids!(kind_1)),
    (Some(Kind::Place), ids!(kind_2)),
    (Some(Kind::Btc), ids!(kind_3)),
    (Some(Kind::Eth), ids!(kind_4)),
    (Some(Kind::Trc20), ids!(kind_5)),
    (Some(Kind::Ton), ids!(kind_6)),
    (Some(Kind::Sol), ids!(kind_7)),
    (Some(Kind::Ltc), ids!(kind_8)),
    (Some(Kind::Xmr), ids!(kind_9)),
    (Some(Kind::Doge), ids!(kind_10)),
    (Some(Kind::Bch), ids!(kind_11)),
    (Some(Kind::Dash), ids!(kind_12)),
    (Some(Kind::Zec), ids!(kind_13)),
    (Some(Kind::Xrp), ids!(kind_14)),
    (Some(Kind::Ada), ids!(kind_15)),
    (Some(Kind::Username), ids!(kind_16)),
    (Some(Kind::Phone), ids!(kind_17)),
    (Some(Kind::Email), ids!(kind_18)),
    (Some(Kind::Url), ids!(kind_19)),
    (Some(Kind::Domain), ids!(kind_20)),
    (Some(Kind::Ip), ids!(kind_21)),
    (Some(Kind::Invite), ids!(kind_22)),
    (Some(Kind::Hash), ids!(kind_23)),
    (Some(Kind::Coordinates), ids!(kind_24)),
    (Some(Kind::Other), ids!(kind_25)),
];

/// What the text field is open for.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Edited {
    /// The text of a note, or what is said about an entity.
    Note(u64),
    Link(u64, u64),
    Zone(u64),
    Board,
    /// A card made by hand, at this point.
    New(Vec2d),
}

#[derive(Default)]
pub(crate) struct BoardUi {
    /// The tab is open (`chat.home` is set too, like for the music tab).
    pub(super) open: bool,
    /// Empty: not loaded, or the file could not be read and must not be overwritten.
    boards: Vec<Board>,
    current: usize,
    folder: PathBuf,
    /// Earlier and undone states of the current board.
    undo: Vec<Board>,
    redo: Vec<Board>,
    editing: Option<Edited>,
    /// The note being edited was just made: without a text it goes away again.
    fresh: bool,
    /// Chosen for the card being made by hand.
    kind: Option<Kind>,
    focus: NextFrame,
    /// The status line holds what the next change or answer makes outdated.
    passing: bool,
    /// What the canvas has.
    #[cfg(feature = "telegram")]
    photos: HashMap<String, Texture>,
    /// «Не следить» was clicked once.
    #[cfg(feature = "telegram")]
    unwatch: bool,
    /// The profile history is open under the chart.
    #[cfg(feature = "telegram")]
    history: bool,
    /// Messages whose earlier texts were asked for.
    edits: HashMap<u64, EntityId>,
    /// The boards differ from what was sent to the disk; `save` ends the wait.
    unsaved: bool,
    save: Timer,
    /// The cards copied last and their text, as the system clipboard has it.
    clip: Option<(String, Board)>,
    /// The Telegram account that is live.
    account: Option<String>,
    /// Pictures of file cards by blob; None: it could not be read.
    #[cfg(feature = "telegram")]
    pictures: HashMap<String, Option<Texture>>,
    #[cfg(feature = "telegram")]
    pictures_asked: HashSet<String>,
    #[cfg(feature = "telegram")]
    decoded: ToUIReceiver<(String, Option<makepad_widgets::image_cache::ImageBuffer>)>,
    /// Where the files dropped last go.
    #[cfg(feature = "telegram")]
    dropped: Option<(f64, f64)>,
    pub(super) tools: super::board_tools::ToolsUi,
}

impl BoardUi {
    pub(super) fn board(&self) -> Option<&Board> {
        self.boards.get(self.current)
    }

    /// The current board in every state undo can bring back.
    fn states(&mut self) -> impl Iterator<Item = &mut Board> {
        self.boards.get_mut(self.current).into_iter().chain(&mut self.undo).chain(&mut self.redo)
    }

    /// Whether a card belongs to the live Telegram account, as far as both are known.
    #[cfg(feature = "telegram")]
    fn ours(&self, source: &Source) -> bool {
        match (&self.account, &source.account) {
            (Some(live), Some(card)) => live == card,
            _ => true,
        }
    }

    /// Every state that can still be shown, for what has to be true in all of them.
    fn all(&mut self) -> impl Iterator<Item = &mut Board> {
        self.boards.iter_mut().chain(&mut self.undo).chain(&mut self.redo)
    }

    /// Drops the states furthest from the current one, in either direction.
    fn trim(&mut self) {
        let mut left = MAX_UNDO_BYTES;
        let (mut undo, mut redo) = (0, 0);
        for step in 0..MAX_UNDO {
            for (states, kept) in [(&self.undo, &mut undo), (&self.redo, &mut redo)] {
                if *kept == step
                    && let Some(size) = states.iter().rev().nth(step).map(Board::size)
                    && size <= left
                {
                    left -= size;
                    *kept += 1;
                }
            }
        }
        self.undo.drain(..self.undo.len() - undo);
        self.redo.drain(..self.redo.len() - redo);
    }

    /// `(board, card, words)` for the search.
    pub(super) fn cards(&self) -> Vec<(usize, u64, String)> {
        let words = |content: &Content| content_text(content).split_whitespace().collect::<Vec<_>>().join(" ");
        let boards = self.boards.iter().enumerate();
        boards.flat_map(|(n, board)| board.cards.iter().map(move |card| (n, card.id, words(&card.content)))).collect()
    }
}

fn board_name(board: &Board, index: usize) -> String {
    if board.name.is_empty() { format!("Доска {}", index + 1) } else { board.name.clone() }
}

/// A card as plain text.
fn content_text(content: &Content) -> String {
    match content {
        Content::Note { text } => text.clone(),
        Content::Message { author, text, .. } => format!("{author}: {text}"),
        Content::Person { name, about, .. } => format!("{name} · {about}"),
        Content::Entity { value, about, .. } if about.is_empty() => value.clone(),
        Content::Entity { value, about, .. } => format!("{value} · {about}"),
        Content::File { name, .. } => name.clone(),
    }
}

/// A message body as plain text. Where its links really lead is added when the text does not say
/// so: on the board a hidden address matters more than the word over it.
fn body_text(body: &str) -> String {
    let mut text = markdown::plain_text(body).trim().to_owned();
    let mut hidden: Vec<String> = Vec::new();
    {
        let edge = |c: char| !c.is_alphanumeric() && c != '@';
        let words: HashSet<&str> = text.split_whitespace().map(|word| word.trim_matches(edge)).collect();
        for url in markdown::web_links(body) {
            let bare = url.trim_start_matches("https://").trim_start_matches("http://").trim_matches(edge);
            let mention = bare.strip_prefix("t.me/").map(|name| format!("@{name}"));
            let shown = words.contains(url.trim_matches(edge)) || words.contains(bare) || mention.is_some_and(|name| words.contains(name.as_str()));
            if !shown && !hidden.contains(&url) {
                hidden.push(url);
            }
        }
    }
    for url in hidden {
        text.push_str("\n→ ");
        text.push_str(&url);
    }
    text
}

/// A message as its card shows it.
fn message_text(row: &ChatMessage) -> String {
    let text = body_text(&row.message.body);
    match row.message.attachments.first() {
        Some(file) if text.is_empty() => format!("[{}]", file.filename),
        Some(file) => format!("[{}]\n{text}", file.filename),
        None => text,
    }
}

/// Says what a profile change was; None for what is no such change.
#[cfg(feature = "telegram")]
fn profile_change(event: &napas_core::storage::LoggedEvent) -> Option<String> {
    let what = match event.kind.as_str() {
        "name" => "Имя",
        "username" => "Имя пользователя",
        "bio" => "О себе",
        "photo" => return Some("Сменилось фото".into()),
        _ => return None,
    };
    let (old, new) = event.change()?;
    let shown = |text: String| if text.is_empty() { "пусто".to_owned() } else { text };
    Some(format!("{what}: {} → {}", shown(old), shown(new)))
}

#[cfg(feature = "telegram")]
impl ChatUi {
    /// Like `avatar_photo`, but also while Discord is open.
    fn person_photo(&mut self, peer: &EntityId) -> Option<Texture> {
        if self.is_telegram() {
            return self.avatar_photo(peer);
        }
        if let Some(photo) = self.photos.get(peer) {
            return photo.clone();
        }
        if self.enabled(Service::Telegram)
            && napas_telegram::split_topic(peer).is_none()
            && self.pending_photos.len() < 8
            && !self.pending_photos.contains(peer)
            && self.send(Request::DialogPhoto(self.photo_generation, peer.clone()))
        {
            self.pending_photos.insert(peer.clone());
        }
        None
    }
}

impl App {
    /// `passing`: the next change or answer clears it.
    pub(super) fn tell_board(&mut self, cx: &mut Cx, text: &str, passing: bool) {
        self.chat.board.passing = passing;
        self.ui.label(cx, ids!(board_status)).set_text(cx, text);
        self.ui.redraw(cx);
    }

    fn clear_passing(&mut self, cx: &mut Cx) {
        if self.chat.board.passing {
            self.tell_board(cx, "", false);
        }
    }

    pub(super) fn show_board(&mut self, cx: &mut Cx) {
        self.show_home(cx, true);
        self.chat.board.open = true;
        self.refresh_screen(cx);
        self.refresh_board(cx);
        // Its keys work before the first click.
        self.chat.board.focus = cx.new_next_frame();
        #[cfg(feature = "telegram")]
        {
            // A pin can choose another card while the board is closed.
            self.ask_people(cx, None);
            self.update_island(cx);
        }
    }

    /// The board of the Persona whose session starts.
    pub(super) fn load_board(&mut self, cx: &mut Cx, folder: PathBuf) {
        // A switch there and back must not read the file before its last write.
        let loaded = if super::personas::flush_registry() {
            board::load(&folder).map_err(|error| format!("Доска не открыта: {error}. Файл не тронут"))
        } else {
            Err("Доска не открыта: диск не отвечает".into())
        };
        self.chat.board.folder = folder;
        let (boards, text) = match loaded {
            Ok(boards) => (boards, String::new()),
            Err(text) => (Vec::new(), text),
        };
        self.chat.board.boards = boards;
        self.tell_board(cx, &text, false);
        self.switch_board(cx, 0);
    }

    /// Nothing of the board stays in the widgets once its session is over.
    pub(super) fn clear_board(&mut self, cx: &mut Cx) {
        self.finish_note(cx);
        self.close_board_menu(cx);
        self.reset_board_tools(cx);
        self.chat.board = BoardUi::default();
        self.ui.board_view(cx, ids!(board_canvas)).open_board(cx, Board::default());
        self.ui.text_input(cx, ids!(board_text)).set_text(cx, "");
        self.ui.label(cx, ids!(board_history_text)).set_text(cx, "");
        #[cfg(feature = "telegram")]
        {
            self.ui.board_view(cx, ids!(board_canvas)).set_photos(cx, HashMap::new());
            self.ui.board_view(cx, ids!(board_canvas)).set_pictures(cx, HashMap::new());
            self.ui.online_chart(cx, ids!(board_chart)).set_data(cx, Vec::new(), &[], &jiff::ZonedDateTime::now());
        }
        self.refresh_board(cx);
    }

    /// Puts imported boards after the present ones and shows the first of them. False, with nothing
    /// changed: no board is loaded, or there is no room for all.
    pub(super) fn add_boards(&mut self, cx: &mut Cx, boards: Vec<Board>) -> bool {
        self.close_note(cx);
        let state = &mut self.chat.board;
        let first = state.boards.len();
        if first == 0 || boards.is_empty() || first + boards.len() > MAX_BOARDS {
            return false;
        }
        state.boards.extend(boards);
        self.save_board(cx);
        self.switch_board(cx, first);
        true
    }

    fn switch_board(&mut self, cx: &mut Cx, index: usize) {
        self.close_note(cx);
        self.close_board_menu(cx);
        self.reset_board_tools(cx);
        self.clear_passing(cx);
        let state = &mut self.chat.board;
        state.current = index;
        state.undo.clear();
        state.redo.clear();
        let board = state.board().cloned().unwrap_or_default();
        // The canvas has no size before its first draw; that draw shows every card, also those
        // pinned from chats by then.
        self.ui.board_view(cx, ids!(board_canvas)).open_board(cx, board);
        self.refresh_board(cx);
    }

    /// Goes to a card found by the search.
    pub(super) fn show_board_card(&mut self, cx: &mut Cx, board: usize, card: u64) {
        self.show_board(cx);
        if self.chat.board.current != board {
            self.switch_board(cx, board);
        } else {
            // A filter or the timeline would hide it.
            self.reset_board_tools(cx);
        }
        self.ui.board_view(cx, ids!(board_canvas)).show_card(cx, card);
    }

    fn refresh_board(&mut self, cx: &mut Cx) {
        let canvas = self.ui.board_view(cx, ids!(board_canvas));
        let selected = canvas.selected();
        let state = &self.chat.board;
        let blank = Board::default();
        let board = state.board().unwrap_or(&blank);
        let empty = !state.boards.is_empty() && board.is_empty();
        self.ui.view(cx, ids!(board_empty)).set_visible(cx, empty && state.editing.is_none() && !state.tools.timeline);
        self.ui.view(cx, ids!(board_editor)).set_visible(cx, state.editing.is_some());
        for (index, tab) in TABS.iter().enumerate() {
            let button = self.ui.button(cx, tab);
            let board = state.boards.get(index);
            // One board needs no tabs.
            button.set_visible(cx, board.is_some() && state.boards.len() > 1);
            if let Some(board) = board {
                button.set_text(cx, &board_name(board, index));
                set_selected(cx, button, index == state.current, Animate::No);
            }
        }
        self.ui.button(cx, ids!(board_new)).set_visible(cx, (1..MAX_BOARDS).contains(&state.boards.len()));
        self.ui.button(cx, ids!(board_rename)).set_visible(cx, !state.boards.is_empty());
        // Only an empty one: there is no way back.
        self.ui.button(cx, ids!(board_drop)).set_visible(cx, empty && state.boards.len() > 1);
        self.ui.button(cx, ids!(board_undo)).set_visible(cx, !state.undo.is_empty());
        self.ui.button(cx, ids!(board_redo)).set_visible(cx, !state.redo.is_empty());

        let link = selected.link.and_then(|(a, b)| board.links.iter().find(|link| link.joins(a, b)));
        let zone = selected.zone.and_then(|id| board.zones.iter().find(|zone| zone.id == id));
        let card = selected.cards.first().and_then(|id| board.card(*id));
        let color = link.map(|link| link.color).or(zone.map(|zone| zone.color)).or(card.map(|card| card.color));
        self.ui.view(cx, ids!(board_tools)).set_visible(cx, !selected.is_empty() && !state.tools.timeline);
        let name = self.ui.button(cx, ids!(board_name));
        name.set_visible(cx, link.is_some() || zone.is_some());
        name.set_text(cx, if zone.is_some() { "Название" } else { "Подпись" });
        let arrow = self.ui.button(cx, ids!(board_arrow));
        arrow.set_visible(cx, link.is_some());
        arrow.set_text(cx, match link {
            Some(link) if link.arrow && Some((link.from, link.to)) == selected.link => "Стрелка →",
            Some(link) if link.arrow => "Стрелка ←",
            _ => "Без стрелки",
        });
        let guess = self.ui.button(cx, ids!(board_guess));
        guess.set_visible(cx, link.is_some());
        guess.set_text(cx, link.map_or(Confidence::Fact, |link| link.confidence).title());
        let color = COLORS.get(usize::from(color.unwrap_or(0))).unwrap_or(&COLORS[0]);
        self.ui.button(cx, ids!(board_color)).set_text(cx, color);
        if selected.cards.is_empty() {
            self.ui.view(cx, ids!(board_online)).set_visible(cx, false);
        }
        set_selected(cx, self.ui.button(cx, ids!(board_snap)), board.snap, Animate::No);
        self.ui.button(cx, ids!(board_zoom)).set_text(cx, &format!("{:.0}%", canvas.zoom() * 100.0));
        #[cfg(feature = "telegram")]
        {
            self.board_photos(cx);
            self.board_pictures(cx);
        }
        self.refresh_board_tools(cx);
        self.ui.redraw(cx);
    }

    /// Applies a change made outside the canvas, shows and saves it. None: there is no board.
    pub(super) fn change_board<T>(&mut self, cx: &mut Cx, change: impl FnOnce(&mut Board) -> T) -> Option<T> {
        let mut board = self.chat.board.board()?.clone();
        let result = change(&mut board);
        self.keep_board(cx, board);
        Some(result)
    }

    /// The current board becomes `board`, with a way back.
    fn keep_board(&mut self, cx: &mut Cx, board: Board) {
        let state = &mut self.chat.board;
        let Some(current) = state.boards.get_mut(state.current) else { return };
        if *current != board {
            state.undo.push(std::mem::replace(current, board));
            state.redo.clear();
            self.clear_passing(cx);
        }
        self.show_changed(cx);
    }

    fn step_board(&mut self, cx: &mut Cx, back: bool) {
        self.close_note(cx);
        let state = &mut self.chat.board;
        let (from, to) = if back { (&mut state.undo, &mut state.redo) } else { (&mut state.redo, &mut state.undo) };
        if let Some(current) = state.boards.get_mut(state.current)
            && let Some(board) = from.pop()
        {
            to.push(std::mem::replace(current, board));
            self.show_changed(cx);
        }
    }

    fn show_changed(&mut self, cx: &mut Cx) {
        self.chat.board.trim();
        let Some(board) = self.chat.board.board().cloned() else { return };
        self.ui.board_view(cx, ids!(board_canvas)).set_board(cx, board);
        self.save_board(cx);
        self.refresh_board(cx);
    }

    /// The boards go to the disk soon, together with the changes made until then.
    fn save_board(&mut self, cx: &mut Cx) {
        let state = &mut self.chat.board;
        if !state.boards.is_empty() && !state.unsaved {
            state.unsaved = true;
            state.save = cx.start_timeout(SAVE_DELAY);
        }
    }

    /// Queues the changes that still wait.
    fn write_board(&mut self, cx: &mut Cx) {
        let state = &mut self.chat.board;
        if !std::mem::take(&mut state.unsaved) {
            return;
        }
        cx.stop_timer(state.save);
        if let Err(error) = super::personas::save_boards(state.folder.clone(), state.boards.clone()) {
            self.tell_board(cx, &error, false);
        }
    }

    /// Puts a card near the middle of what is on screen, joined with the cards it belongs with.
    /// What is already there is shown instead. The status line says what happened.
    fn pin_to_board(&mut self, cx: &mut Cx, content: Content) -> Option<u64> {
        if let Some(source) = content.source()
            && let Some(board) = self.chat.board.board()
            && let Some(id) = board.cards.iter().find(|card| card.content.source() == Some(source)).map(|card| card.id)
        {
            self.ui.board_view(cx, ids!(board_canvas)).show_card(cx, id);
            self.tell_board(cx, "Уже на доске: карточка выбрана", true);
            self.status(cx, "Уже на доске");
            return None;
        }
        let (x, y) = self.ui.board_view(cx, ids!(board_canvas)).center();
        let added = self.change_board(cx, |board| {
            let id = board.add(x, y, content)?;
            board.suggest_links(id);
            Some(id)
        });
        self.tell_pinned(cx, added);
        added.flatten()
    }

    fn tell_pinned(&mut self, cx: &mut Cx, added: Option<Option<u64>>) {
        self.status(cx, match added {
            Some(Some(_)) => "Добавлено на доску",
            Some(None) => "Доска заполнена: удалите лишние карточки",
            None => "Доска не открыта",
        });
    }

    /// Puts a link on the board, once, with what is known of it, joined with the messages that
    /// contain it. `link` is as they have it, `target` where it leads.
    #[cfg(feature = "link-inspector")]
    pub(super) fn pin_link(&mut self, cx: &mut Cx, link: &str, target: &str, report: &str) {
        let (x, y) = self.ui.board_view(cx, ids!(board_canvas)).center();
        let added = self.change_board(cx, |board| {
            let to = match napas_core::entities::parse(target) {
                Some(entity) => {
                    let (id, _) = board.add_entity(x, y, entity.kind, &entity.value)?;
                    // What the user wrote there is not replaced.
                    if matches!(&board.card(id)?.content, Content::Entity { about, .. } if about.is_empty()) {
                        board.edit(id, report.to_owned());
                    }
                    id
                }
                None => board.add(x, y, Content::Note { text: format!("{target}\n\n{report}").trim().to_owned() })?,
            };
            let holds = |content: &Content| matches!(content, Content::Message { text, .. } if text.contains(link));
            let from: Vec<_> = board.cards.iter().filter(|card| holds(&card.content)).map(|card| card.id).collect();
            for from in from {
                board.link(Link { from, to, label: "ссылка".into(), arrow: true, ..Link::default() });
            }
            Some(to)
        });
        self.tell_pinned(cx, added);
        if let Some(Some(id)) = added {
            self.ui.board_view(cx, ids!(board_canvas)).show_card(cx, id);
        }
    }

    pub(super) fn pin_message(&mut self, cx: &mut Cx, row: &ChatMessage) {
        let channel = &row.message.channel;
        let chat = self.chat.snapshot.channels.iter().find(|item| &item.id == channel);
        let context = board::Context {
            forwarded: self.chat.forward_line(row).unwrap_or_default(),
            reply: self.chat.reply_quote(row).map(|(author, text)| format!("{author}: {text}")).unwrap_or_default(),
            edits: Vec::new(),
            author: row.message.author.remote.clone(),
            origin: row.extras.forwarded.as_ref().and_then(|origin| origin.peer.clone()),
            reply_to: row.reply_to.as_ref().map(|id| id.remote.clone()),
        };
        let content = Content::Message {
            chat: chat.map(|chat| chat.name.clone()).unwrap_or_default(),
            author: self.chat.user_name(&row.message.author).to_owned(),
            text: message_text(row),
            sent_at_ms: row.message.sent_at_unix_ms,
            deleted: row.deleted_at_ms.is_some(),
            source: self.board_source(channel, Some(&row.message.id)),
            context,
            snapshot: None,
        };
        if self.pin_to_board(cx, content).is_some() {
            self.ask_edits(cx, &row.message.id);
            #[cfg(feature = "telegram")]
            if channel.service.0 == "telegram"
                && !row.message.attachments.is_empty()
                && !self.chat.send(Request::ArchiveMedia(row.message.id.clone()))
            {
                self.tell_board(cx, "Вложение не сохранено: очередь заполнена или Telegram не запущен", true);
            }
        }
    }

    fn board_source(&self, chat: &EntityId, message: Option<&EntityId>) -> Source {
        let account = self.chat.board.account.as_deref().filter(|_| chat.service.0 == "telegram");
        Source::of(account, chat, message)
    }

    fn ask_edits(&mut self, cx: &mut Cx, message: &EntityId) {
        let number = EDITS | NEXT_EDIT.fetch_add(1, Ordering::Relaxed);
        if self.chat.send(Request::MessageEdits(number, message.clone())) {
            self.chat.board.edits.insert(number, message.clone());
        } else {
            self.tell_board(cx, "История правок не получена: очередь заполнена или сервис не запущен", true);
        }
    }

    #[cfg(feature = "telegram")]
    pub(super) fn pin_dialog(&mut self, cx: &mut Cx, channel: &EntityId) {
        let Some(chat) = self.chat.snapshot.channels.iter().find(|item| &item.id == channel) else { return };
        let about = match chat.kind {
            ChannelKind::Direct => "Личный чат",
            ChannelKind::Announcement => "Канал",
            _ => "Группа",
        };
        let content = Content::Person { name: chat.name.clone(), about: about.into(), source: self.board_source(channel, None) };
        self.pin_to_board(cx, content);
    }

    /// Copies of a message edited or deleted in any chat follow it, whether or not the chat is
    /// open. Whether the response was only for the board.
    pub(super) fn board_response(&mut self, cx: &mut Cx, response: &Response) -> bool {
        let response = match response {
            #[cfg(feature = "telegram")]
            Response::Telegram(response) => response,
            response => response,
        };
        let state = &mut self.chat.board;
        let account = state.account.clone();
        let account = account.as_deref();
        // Not `any` below: every message has to be marked in every state.
        let changed = match response {
            #[cfg(feature = "telegram")]
            Response::PersonLogs(result) => {
                match result {
                    Ok((logs, away)) => {
                        self.clear_passing(cx);
                        self.board_people(cx, logs, away);
                        self.timeline_online(cx, logs);
                    }
                    Err(error) => self.tell_board(cx, &format!("Журнал онлайна: {error}"), true),
                }
                return true;
            }
            #[cfg(feature = "telegram")]
            Response::Archived(result) => {
                match result {
                    Ok(file) => self.board_archived(cx, file),
                    Err(error) => self.tell_board(cx, &format!("Файл не сохранён: {error}"), true),
                }
                return true;
            }
            #[cfg(feature = "telegram")]
            Response::ArchiveRead(blob, result) => {
                let picture = state.pictures_asked.contains(blob);
                if picture {
                    self.decode_picture(cx, blob, result.as_ref().ok());
                }
                return self.board_tool_response(cx, response) || picture;
            }
            #[cfg(feature = "telegram")]
            Response::TelegramAccount(live) => {
                state.account = Some(live.clone());
                // Another account has another archive, and a lost worker answers nothing.
                state.pictures.retain(|_, picture| picture.is_some());
                state.pictures_asked.clear();
                self.board_pictures(cx);
                return true;
            }
            #[cfg(feature = "telegram")]
            Response::PersonChanged(person) => {
                if state.all().map(|board| usize::from(board.person_changed(person, account))).sum::<usize>() > 0 {
                    self.show_changed(cx);
                }
                return true;
            }
            #[cfg(feature = "telegram")]
            Response::Deleted(messages) => {
                state.all().map(|board| messages.iter().filter(|id| board.mark_deleted(id, account)).count()).sum::<usize>() > 0
            }
            Response::MessageEdits(number, result) if number & EDITS != 0 => {
                let Some(id) = state.edits.remove(number) else { return true };
                let edits = match result {
                    Ok(edits) => edits,
                    Err(error) => {
                        self.tell_board(cx, &format!("История правок не получена: {error}"), true);
                        return true;
                    }
                };
                let edits: Vec<_> = edits.iter().map(|(at, body)| (*at, body_text(body))).collect();
                let changed = state.all().map(|board| usize::from(board.set_edits(&id, &edits, account))).sum::<usize>() > 0;
                self.clear_passing(cx);
                changed
            }
            // `Ok(None)` also ends a scheduled send, but its local id is never on the board.
            Response::Saved(id, _, Ok(None)) => state.all().map(|board| usize::from(board.mark_deleted(id, account))).sum::<usize>() > 0,
            Response::Saved(id, _, Ok(Some(row))) if row.deleted_at_ms.is_some() => {
                state.all().map(|board| usize::from(board.mark_deleted(id, account))).sum::<usize>() > 0
            }
            Response::Saved(id, _, Ok(Some(row))) => {
                let at = row.edited_at_ms.unwrap_or_else(|| jiff::Timestamp::now().as_millisecond());
                let text = message_text(row);
                state.all().map(|board| usize::from(board.update_message(id, &text, at, account))).sum::<usize>() > 0
            }
            _ => return self.board_tool_response(cx, response),
        };
        if changed {
            self.show_changed(cx);
        }
        matches!(response, Response::MessageEdits(..))
    }

    pub(super) fn edit_text(&mut self, cx: &mut Cx, what: Edited) {
        self.close_note(cx);
        let state = &self.chat.board;
        let Some(board) = state.board() else { return };
        let (text, hint) = match what {
            Edited::Note(id) => match board.card(id).map(|card| &card.content) {
                Some(Content::Note { text }) => (text.clone(), "Текст заметки"),
                Some(Content::Entity { about, .. }) => (about.clone(), "Кому принадлежит, откуда известно"),
                _ => return,
            },
            Edited::Link(a, b) => {
                let link = board.links.iter().find(|link| link.joins(a, b));
                (link.map(|link| link.label.clone()).unwrap_or_default(), "Подпись: переслал, фейк, один владелец…")
            }
            Edited::Zone(id) => {
                let zone = board.zones.iter().find(|zone| zone.id == id);
                (zone.map(|zone| zone.title.clone()).unwrap_or_default(), "Название рамки")
            }
            Edited::Board => (board_name(board, state.current), "Название доски"),
            Edited::New(_) => (String::new(), "Имя, кошелёк, @ник, ссылка, телефон…"),
        };
        self.chat.board.editing = Some(what);
        self.chat.board.kind = None;
        self.show_kinds(cx);
        let input = self.ui.text_input(cx, ids!(board_text));
        input.set_text(cx, &text);
        input.set_cursor(cx, makepad_widgets::text::selection::Cursor { index: text.len(), prefer_next_row: false }, false);
        input.set_empty_text(cx, hint.into());
        self.refresh_board(cx);
        self.chat.board.focus = cx.new_next_frame();
    }

    pub(super) fn board_event(&mut self, cx: &mut Cx, event: &Event) {
        let editing = self.chat.board.editing.is_some();
        if self.chat.board.focus.is_event(event).is_some() && (self.chat.board.open || editing) {
            // NextFrame runs before that frame's draw: wait until the widget has been drawn.
            let widget = if editing { self.ui.widget(cx, ids!(board_text)) } else { self.ui.widget(cx, ids!(board_canvas)) };
            if widget.area().is_valid(cx) {
                widget.set_key_focus(cx);
            } else if editing || self.chat.settings.is_none() {
                self.chat.board.focus = cx.new_next_frame();
            }
        }
        if self.chat.board.save.is_event(event).is_some() {
            self.write_board(cx);
        }
        match event {
            Event::Shutdown => {
                self.finish_note(cx);
                super::personas::flush_registry();
            }
            #[cfg(feature = "telegram")]
            Event::Signal => self.take_pictures(cx),
            _ => {}
        }
        if !matches!(event, Event::KeyDown(_) | Event::TextInput(_) | Event::Drag(_) | Event::Drop(_)) {
            return;
        }
        let covered = self.chat.settings.is_some() || self.ui.view(cx, ids!(palette)).visible();
        #[cfg(feature = "telegram")]
        let covered = covered || self.chat.modal.is_some();
        if !(self.chat.home && self.chat.board.open) || covered {
            return;
        }
        if self.chat.board.tools.timeline {
            // The canvas is hidden: nothing may change on it unseen.
            if matches!(event, Event::KeyDown(key) if key.key_code == KeyCode::Escape) {
                self.close_board_menu(cx);
            }
            return;
        }
        #[cfg(all(feature = "telegram", not(target_os = "android")))]
        self.drop_files(cx, event);
        if let Event::TextInput(input) = event
            && input.was_paste
            && !editing
            && !cx.key_focus_takes_text()
        {
            return self.paste_text(cx, &input.input);
        }
        let Event::KeyDown(key) = event else { return };
        let control = key.modifiers.control;
        if let Some(editing) = self.chat.board.editing {
            // A note has many lines, a name only one.
            let done = control || !matches!(editing, Edited::Note(_));
            if key.key_code == KeyCode::Escape {
                self.cancel_note(cx);
            } else if key.key_code == KeyCode::ReturnKey && done {
                self.close_note(cx);
            }
            return;
        }
        // A field of the tools keeps its own keys.
        let canvas = control && !cx.key_focus_takes_text();
        match key.key_code {
            KeyCode::Escape => self.close_board_menu(cx),
            KeyCode::KeyA if canvas => self.ui.board_view(cx, ids!(board_canvas)).select_all(cx),
            KeyCode::KeyC if canvas => self.copy_cards(cx),
            KeyCode::KeyD if canvas => self.duplicate_cards(cx),
            KeyCode::KeyZ if canvas => self.step_board(cx, !key.modifiers.shift),
            KeyCode::KeyY if canvas => self.step_board(cx, false),
            KeyCode::KeyF if control => self.find_card(cx),
            _ => {}
        }
    }

    /// Before a lock, a Persona switch, an exit or leaving the board: neither the text in the
    /// editor nor a change that waits to be written is lost.
    pub(super) fn finish_note(&mut self, cx: &mut Cx) {
        self.close_note(cx);
        self.write_board(cx);
    }

    /// Keeps the text in the editor and closes it.
    fn close_note(&mut self, cx: &mut Cx) {
        let Some((what, fresh, text)) = self.close_editor(cx) else { return };
        if fresh && text.is_empty() {
            return self.drop_new_note(cx, what);
        }
        if let Edited::New(at) = what {
            return self.add_by_hand(cx, at, &text);
        }
        let long = matches!(what, Edited::Note(_)) && text.chars().nth(board::MAX_TEXT).is_some();
        let name: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_NAME).collect();
        self.change_board(cx, |board| match what {
            // An entity stays without its description.
            Edited::Note(id) if text.is_empty() && board.card(id).is_some_and(|card| matches!(card.content, Content::Note { .. })) => {
                board.remove(id);
            }
            Edited::Note(id) => board.edit(id, text),
            Edited::Link(a, b) => {
                if let Some(link) = board.link_mut(a, b) {
                    link.label = name;
                }
            }
            Edited::Zone(id) => {
                if let Some(zone) = board.zone_mut(id) {
                    zone.title = name;
                }
            }
            Edited::Board => board.name = name,
            Edited::New(_) => {}
        });
        if long {
            self.tell_board(cx, &format!("Заметка обрезана: помещается {} символов", board::MAX_TEXT), true);
        }
    }

    /// Closes the editor without its text; a note that was only just made goes away.
    fn cancel_note(&mut self, cx: &mut Cx) {
        match self.close_editor(cx) {
            Some((what, true, _)) => self.drop_new_note(cx, what),
            Some(_) => self.refresh_board(cx),
            None => {}
        }
    }

    /// `(what was edited, whether it is a new note, the text)`.
    fn close_editor(&mut self, cx: &mut Cx) -> Option<(Edited, bool, String)> {
        let what = self.chat.board.editing.take()?;
        let fresh = std::mem::take(&mut self.chat.board.fresh);
        let input = self.ui.text_input(cx, ids!(board_text));
        let text = input.text().trim().to_owned();
        input.set_text(cx, "");
        if self.chat.board.open {
            self.ui.widget(cx, ids!(board_canvas)).set_key_focus(cx);
        }
        Some((what, fresh, text))
    }

    /// Takes back a note that never got a text, with the undo step that made it.
    fn drop_new_note(&mut self, cx: &mut Cx, what: Edited) {
        let Edited::Note(id) = what else { return };
        let state = &mut self.chat.board;
        let Some(board) = state.boards.get_mut(state.current) else { return };
        board.remove(id);
        if state.undo.last() == Some(&*board) {
            state.undo.pop();
        }
        self.show_changed(cx);
    }

    /// `at`: a point of the canvas; None is the middle of the window.
    pub(super) fn new_note(&mut self, cx: &mut Cx, at: Option<Vec2d>) {
        self.close_note(cx);
        let (x, y) = at.map_or_else(|| self.ui.board_view(cx, ids!(board_canvas)).center(), |at| (at.x, at.y));
        match self.change_board(cx, |board| board.add(x, y, Content::Note { text: String::new() })) {
            Some(Some(id)) => {
                self.edit_text(cx, Edited::Note(id));
                self.chat.board.fresh = true;
            }
            Some(None) => self.tell_board(cx, "Доска заполнена", true),
            None => {}
        }
    }

    /// Asks for a card of any kind; `at` as in `new_note`.
    pub(super) fn new_card(&mut self, cx: &mut Cx, at: Option<Vec2d>) {
        let at = at.unwrap_or_else(|| {
            let (x, y) = self.ui.board_view(cx, ids!(board_canvas)).center();
            dvec2(x, y)
        });
        self.edit_text(cx, Edited::New(at));
    }

    fn show_kinds(&mut self, cx: &mut Cx) {
        let state = &self.chat.board;
        let shown = matches!(state.editing, Some(Edited::New(_)));
        self.ui.view(cx, ids!(board_kinds)).set_visible(cx, shown);
        for (kind, id) in KINDS.iter().filter(|_| shown) {
            let chip = self.ui.button(cx, id);
            chip.set_text(cx, kind.map_or("Определить самому", Kind::title));
            set_selected(cx, chip, *kind == state.kind, Animate::No);
        }
        self.ui.redraw(cx);
    }

    /// The owner's word is enough: a value that does not look like its kind is kept as it was typed.
    fn add_by_hand(&mut self, cx: &mut Cx, at: Vec2d, text: &str) {
        let value = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if value.is_empty() {
            return self.refresh_board(cx);
        }
        let read = entities::parse(&value);
        let (kind, value, good) = match (self.chat.board.kind, read) {
            (None, Some(read)) => (read.kind, read.value, true),
            (Some(kind), Some(read)) if kind == read.kind => (kind, read.value, true),
            (Some(kind), _) => (kind, value, kind.free()),
            (None, None) => (Kind::Other, value, true),
        };
        match self.change_board(cx, |board| board.add_entity(at.x, at.y, kind, &value)) {
            Some(Some((id, new))) => {
                // On a full board the nearest free place can be out of sight.
                self.ui.board_view(cx, ids!(board_canvas)).show_card(cx, id);
                if !new {
                    self.tell_board(cx, "Такая карточка уже есть", true);
                } else if !good {
                    self.tell_board(cx, &format!("Добавлено как есть: на «{}» не похоже", kind.title()), true);
                }
            }
            Some(None) => self.tell_board(cx, "Карточка не добавлена: доска заполнена или текст слишком длинный", true),
            None => {}
        }
    }

    /// Only text goes to the system clipboard: ids of chats and people stay in Napas.
    pub(super) fn copy_cards(&mut self, cx: &mut Cx) {
        let chosen = self.ui.board_view(cx, ids!(board_canvas)).selected().cards;
        let Some(board) = self.chat.board.board() else { return };
        let part = board.copy(&chosen);
        if part.cards.is_empty() {
            return;
        }
        let text = |card: &board::Card| {
            let text = content_text(&card.content);
            if text.is_empty() { "Пустая заметка".into() } else { text }
        };
        let text = part.cards.iter().map(text).collect::<Vec<_>>().join("\n\n").replace("\r\n", "\n");
        cx.copy_to_clipboard(&text);
        self.chat.board.clip = Some((text, part));
    }

    /// `at`: the canvas point of their top left corner; None is the middle of the window.
    pub(super) fn paste_cards(&mut self, cx: &mut Cx, at: Option<Vec2d>) {
        let Some((_, part)) = self.chat.board.clip.clone() else {
            return self.tell_board(cx, "Нет скопированных карточек", true);
        };
        let (mut x, mut y) = at.map_or_else(|| self.ui.board_view(cx, ids!(board_canvas)).center(), |at| (at.x, at.y));
        let left = part.cards.iter().map(|card| card.x).fold(f64::INFINITY, f64::min);
        let top = part.cards.iter().map(|card| card.y).fold(f64::INFINITY, f64::min);
        // Pasted twice, the second copy must not hide the first.
        if let Some(board) = self.chat.board.board() {
            let near = |x: f64, y: f64| {
                let (x, y) = (part.cards[0].x + x - left, part.cards[0].y + y - top);
                board.cards.iter().any(|card| (card.x - x).abs() < 1.0 && (card.y - y).abs() < 1.0)
            };
            while near(x, y) {
                (x, y) = (x + COPY_STEP, y + COPY_STEP);
            }
        }
        self.paste_part(cx, &part, x - left, y - top);
    }

    pub(super) fn duplicate_cards(&mut self, cx: &mut Cx) {
        let chosen = self.ui.board_view(cx, ids!(board_canvas)).selected().cards;
        let Some(part) = self.chat.board.board().map(|board| board.copy(&chosen)) else { return };
        if !part.cards.is_empty() {
            self.paste_part(cx, &part, COPY_STEP, COPY_STEP);
        }
    }

    fn paste_part(&mut self, cx: &mut Cx, part: &Board, dx: f64, dy: f64) {
        self.close_note(cx);
        match self.change_board(cx, |board| board.paste(part, dx, dy)) {
            Some(Some(cards)) => {
                self.ui.board_view(cx, ids!(board_canvas)).choose(cx, Selection { cards, ..Selection::default() });
            }
            Some(None) => self.tell_board(cx, "Доска заполнена", true),
            None => {}
        }
    }

    /// Ctrl+V: the copied cards while the clipboard still has their text, else a note.
    fn paste_text(&mut self, cx: &mut Cx, text: &str) {
        let text = text.replace("\r\n", "\n");
        if self.chat.board.clip.as_ref().is_some_and(|(copied, _)| *copied == text) {
            return self.paste_cards(cx, None);
        }
        let text = text.trim();
        if text.is_empty() || self.chat.board.board().is_none() {
            return;
        }
        let Some(id) = self.pin_to_board(cx, Content::Note { text: text.to_owned() }) else {
            return self.tell_board(cx, "Доска заполнена", true);
        };
        self.ui.board_view(cx, ids!(board_canvas)).choose(cx, Selection { cards: vec![id], ..Selection::default() });
        if text.chars().nth(board::MAX_TEXT).is_some() {
            self.tell_board(cx, &format!("Заметка обрезана: помещается {} символов", board::MAX_TEXT), true);
        }
    }

    /// Files dragged onto the canvas are copied into the archive; each card comes with its answer.
    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    fn drop_files(&mut self, cx: &mut Cx, event: &Event) {
        let files = |items: &[DragItem]| -> Vec<PathBuf> {
            let path = |item: &DragItem| match item {
                DragItem::FilePath { path, internal_id: None } => Some(PathBuf::from(path)),
                _ => None,
            };
            items.iter().filter_map(path).collect()
        };
        let (window, abs, items) = match event {
            Event::Drag(drag) => (drag.window_id, drag.abs, files(&drag.items)),
            Event::Drop(drop) => (drop.window_id, drop.abs, files(&drop.items)),
            _ => return,
        };
        let canvas = self.ui.widget(cx, ids!(board_canvas)).area().rect(cx);
        if items.is_empty()
            || self.ui.window(cx, ids!(main_window)).window_id() != Some(window)
            || !canvas.contains(abs)
            || self.chat.board.board().is_none()
        {
            return;
        }
        if let Event::Drag(drag) = event {
            *drag.response.lock().unwrap() = DragResponse::Copy;
            return;
        }
        if !self.chat.enabled(Service::Telegram) {
            return self.tell_board(cx, "Файл не сохранён: архив принадлежит аккаунту Telegram, а он выключен", true);
        }
        let view = self.ui.board_view(cx, ids!(board_canvas));
        let (x, y) = view.center();
        let from_middle = (abs - (canvas.pos + canvas.size * 0.5)) * (1.0 / view.zoom());
        self.chat.board.dropped = Some((x + from_middle.x, y + from_middle.y));
        let count = items.len();
        let sent = items.into_iter().take(MAX_DROP).take_while(|path| self.chat.send(Request::ArchiveFile(path.clone()))).count();
        if sent < count {
            self.tell_board(cx, &format!("Сохраняются файлы: {sent} из {count}. Остальные перетащите ещё раз"), true);
        } else {
            self.tell_board(cx, "Сохраняю в архив…", true);
        }
    }

    /// The card of a file that is now in the archive, joined with its message when it has one.
    #[cfg(feature = "telegram")]
    fn board_archived(&mut self, cx: &mut Cx, file: &ArchivedFile) {
        let center = self.ui.board_view(cx, ids!(board_canvas)).center();
        let state = &self.chat.board;
        let at = state.dropped.unwrap_or(center);
        let pinned = |board: &Board| {
            let id = file.message.as_ref()?;
            // Two accounts can have private messages with one id.
            let holds = |card: &&board::Card| {
                matches!(&card.content, Content::Message { source, .. }
                    if source.message().as_ref() == Some(id) && source.account.as_ref().is_none_or(|account| *account == file.account))
            };
            board.cards.iter().find(holds).map(|card| (card.id, card.x + card.width() + 60.0, card.y))
        };
        // The board can have been switched since the pin.
        let index = if file.message.is_none() || state.board().is_some_and(|board| pinned(board).is_some()) {
            state.current
        } else if let Some(index) = state.boards.iter().position(|board| pinned(board).is_some()) {
            index
        } else {
            return;
        };
        let add = |board: &mut Board| {
            let message = pinned(board);
            let (x, y) = message.map_or(at, |(_, x, y)| (x, y));
            let same = |card: &&board::Card| matches!(&card.content, Content::File { blob, .. } if *blob == file.blob);
            let known = board.cards.iter().find(same).map(|card| card.id);
            let id = match known {
                Some(id) => id,
                None => board.add(x, y, Content::File {
                    name: file.name.clone(),
                    size: file.size,
                    image: file.image,
                    blob: file.blob.clone(),
                    account: file.account.clone(),
                })?,
            };
            if let Some((from, ..)) = message {
                board.link(Link { from, to: id, label: "вложение".into(), ..Link::default() });
            }
            Some(id)
        };
        let added = if index == state.current {
            self.change_board(cx, add).flatten()
        } else {
            // Undo knows only the current board.
            let added = add(&mut self.chat.board.boards[index]);
            self.save_board(cx);
            added
        };
        if added.is_none() {
            self.tell_board(cx, "Доска заполнена: файл не добавлен", true);
        } else {
            self.clear_passing(cx);
        }
    }

    /// Asks the archive for the pictures of the current board that are not loaded yet.
    #[cfg(feature = "telegram")]
    fn board_pictures(&mut self, cx: &mut Cx) {
        if !(self.chat.home && self.chat.board.open) {
            return;
        }
        let Some(board) = self.chat.board.board() else { return };
        let picture = |card: &board::Card| match &card.content {
            Content::File { image: true, blob, .. } => Some(blob.clone()),
            _ => None,
        };
        let wanted: HashSet<_> = board.cards.iter().filter_map(picture).take(MAX_PICTURES).collect();
        let kept = self.chat.board.pictures.len();
        self.chat.board.pictures.retain(|blob, _| wanted.contains(blob));
        if self.chat.board.pictures.len() != kept {
            self.show_pictures(cx);
        }
        for blob in wanted {
            let state = &self.chat.board;
            // Few at once: each is decoded in full on its own thread.
            if state.pictures_asked.len() >= 2 {
                break;
            }
            if !state.pictures.contains_key(&blob)
                && !state.pictures_asked.contains(&blob)
                && self.chat.send(Request::ArchiveRead(blob.clone()))
            {
                self.chat.board.pictures_asked.insert(blob);
            }
        }
    }

    #[cfg(feature = "telegram")]
    fn decode_picture(&mut self, cx: &mut Cx, blob: &str, bytes: Option<&Vec<u8>>) {
        let output = self.chat.board.decoded.sender();
        let (key, bytes) = (blob.to_owned(), bytes.cloned());
        let job = move || {
            let image = bytes.and_then(|bytes| crate::telegram_media::image_buffer(&bytes, PICTURE_SIDE));
            let _ = output.send((key, image));
        };
        if std::thread::Builder::new().spawn(job).is_err() {
            self.chat.board.pictures_asked.remove(blob);
            self.tell_board(cx, "Картинка не открыта: система не дала поток", true);
        }
    }

    #[cfg(feature = "telegram")]
    fn take_pictures(&mut self, cx: &mut Cx) {
        let mut any = false;
        while let Ok((blob, image)) = self.chat.board.decoded.try_recv() {
            let texture = image.map(|image| image.into_new_texture(cx));
            self.chat.board.pictures_asked.remove(&blob);
            self.chat.board.pictures.insert(blob, texture);
            any = true;
        }
        if any {
            self.show_pictures(cx);
            self.board_pictures(cx);
        }
    }

    #[cfg(feature = "telegram")]
    fn show_pictures(&mut self, cx: &mut Cx) {
        let loaded = self.chat.board.pictures.iter().filter_map(|(blob, picture)| Some((blob.clone(), picture.clone()?)));
        let pictures = loaded.collect();
        self.ui.board_view(cx, ids!(board_canvas)).set_pictures(cx, pictures);
    }

    /// The badge of a card is seen once the card is chosen alone.
    fn see_card(&mut self, cx: &mut Cx) {
        let [id] = self.ui.board_view(cx, ids!(board_canvas)).selected().cards[..] else { return };
        let mut seen = false;
        for card in self.chat.board.states().filter_map(|board| board.card_mut(id)) {
            seen |= std::mem::take(&mut card.changed);
        }
        if seen {
            self.show_changed(cx);
        }
    }

    pub(super) fn board_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.board_tool_actions(cx, actions) {
            return true;
        }
        if self.ui.button(cx, ids!(board_service)).clicked(actions) {
            self.show_board(cx);
            return true;
        }
        if !(self.chat.home && self.chat.board.open) {
            return false;
        }
        self.board_buttons(cx, actions) || self.canvas_actions(cx, actions)
    }

    fn board_buttons(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let canvas = self.ui.board_view(cx, ids!(board_canvas));
        let clicked = |app: &Self, cx: &mut Cx, id: &[LiveId]| app.ui.button(cx, id).clicked(actions);
        if matches!(self.chat.board.editing, Some(Edited::New(_)))
            && let Some((kind, _)) = KINDS.iter().find(|(_, id)| self.ui.button(cx, id).clicked(actions))
        {
            self.chat.board.kind = *kind;
            self.show_kinds(cx);
            // The click took the focus from the text.
            self.chat.board.focus = cx.new_next_frame();
        } else if clicked(self, cx, ids!(board_card)) {
            self.new_card(cx, None);
        } else if clicked(self, cx, ids!(board_note)) {
            self.new_note(cx, None);
        } else if clicked(self, cx, ids!(board_zone)) {
            self.close_note(cx);
            let (x, y) = canvas.center();
            let (x, y, width, height) = canvas.around_selected().unwrap_or((x - 60.0, y - 80.0, 360.0, 240.0));
            if let Some(Some(id)) = self.change_board(cx, |board| board.add_zone(x, y, width, height)) {
                canvas.choose(cx, crate::board_view::Selection { zone: Some(id), ..Default::default() });
                self.edit_text(cx, Edited::Zone(id));
            }
        } else if clicked(self, cx, ids!(board_save)) {
            self.close_note(cx);
        } else if clicked(self, cx, ids!(board_fit)) {
            canvas.fit(cx);
        } else if clicked(self, cx, ids!(board_undo)) {
            self.step_board(cx, true);
        } else if clicked(self, cx, ids!(board_redo)) {
            self.step_board(cx, false);
        } else if clicked(self, cx, ids!(board_find)) {
            self.close_note(cx);
            self.find_card(cx);
        } else if clicked(self, cx, ids!(board_delete)) {
            self.close_note(cx);
            canvas.remove_selected(cx);
        } else if clicked(self, cx, ids!(board_zoom_in)) {
            canvas.set_zoom(cx, canvas.zoom() * 1.25);
        } else if clicked(self, cx, ids!(board_zoom_out)) {
            canvas.set_zoom(cx, canvas.zoom() / 1.25);
        } else if clicked(self, cx, ids!(board_zoom)) {
            canvas.set_zoom(cx, 1.0);
        } else if clicked(self, cx, ids!(board_name)) {
            self.name_selected(cx);
        } else if clicked(self, cx, ids!(board_arrow)) {
            self.change_link(cx, |link, chosen| {
                // None, then to the end the line was drawn to, then back.
                if !link.arrow {
                    link.arrow = true;
                } else if (link.from, link.to) == chosen {
                    std::mem::swap(&mut link.from, &mut link.to);
                } else {
                    link.arrow = false;
                    (link.from, link.to) = chosen;
                }
            });
        } else if clicked(self, cx, ids!(board_guess)) {
            self.change_link(cx, |link, _| {
                link.confidence = match link.confidence {
                    Confidence::Fact => Confidence::Likely,
                    Confidence::Likely => Confidence::Guess,
                    Confidence::Guess => Confidence::Fact,
                };
            });
        } else if clicked(self, cx, ids!(board_snap)) {
            // In every state: undo is not about the grid.
            if let Some(snap) = self.chat.board.board().map(|board| !board.snap) {
                self.chat.board.states().for_each(|board| board.snap = snap);
                self.show_changed(cx);
            }
        } else if clicked(self, cx, ids!(board_color)) {
            let selected = canvas.selected();
            let next = |color: u8| (color + 1) % COLORS.len() as u8;
            self.change_board(cx, |board| {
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
            });
        } else if clicked(self, cx, ids!(board_new)) {
            self.close_note(cx);
            if (1..MAX_BOARDS).contains(&self.chat.board.boards.len()) {
                self.chat.board.boards.push(Board::default());
                self.save_board(cx);
                self.switch_board(cx, self.chat.board.boards.len() - 1);
            }
        } else if clicked(self, cx, ids!(board_rename)) {
            self.edit_text(cx, Edited::Board);
        } else if clicked(self, cx, ids!(board_drop)) {
            self.close_note(cx);
            let state = &mut self.chat.board;
            if state.boards.len() > 1 && state.board().is_some_and(Board::is_empty) {
                state.boards.remove(state.current);
                let next = state.current.saturating_sub(1);
                self.save_board(cx);
                self.switch_board(cx, next);
            }
        } else if let Some(index) = TABS.iter().position(|tab| clicked(self, cx, tab)) {
            if index != self.chat.board.current {
                self.switch_board(cx, index);
            }
        } else {
            #[cfg(feature = "telegram")]
            if clicked(self, cx, ids!(board_watch)) {
                self.ask_people(cx, Some(true));
                return true;
            } else if clicked(self, cx, ids!(board_unwatch)) {
                // It also deletes what was seen so far: that takes a second click.
                if self.chat.board.unwatch {
                    self.ask_people(cx, Some(false));
                } else {
                    self.chat.board.unwatch = true;
                    self.ui.button(cx, ids!(board_unwatch)).set_text(cx, "Удалить историю онлайна и не следить?");
                    self.ui.redraw(cx);
                }
                return true;
            } else if clicked(self, cx, ids!(board_history)) {
                self.chat.board.history = !self.chat.board.history;
                self.ask_people(cx, None);
                return true;
            }
            return false;
        }
        true
    }

    fn canvas_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let canvas = self.ui.board_view(cx, ids!(board_canvas));
        let mut handled = false;
        for action in canvas.action(actions) {
            handled = true;
            match action {
                BoardAction::Changed => {
                    // A board that was not read stays unread: `keep_board` does nothing then.
                    if let Some(board) = canvas.board() {
                        self.keep_board(cx, board);
                    }
                }
                BoardAction::Pressed => {
                    self.close_note(cx);
                    self.close_board_menu(cx);
                }
                BoardAction::Menu { at, canvas, target } => self.open_board_menu(cx, at, canvas, target),
                BoardAction::Zoomed => self.refresh_board(cx),
                BoardAction::Selected => {
                    self.see_card(cx);
                    self.refresh_board(cx);
                    #[cfg(feature = "telegram")]
                    self.ask_people(cx, None);
                }
                BoardAction::Edit(id) => self.edit_text(cx, Edited::Note(id)),
                BoardAction::Name => self.name_selected(cx),
                BoardAction::Open(id) => self.open_card(cx, id),
                BoardAction::None => {}
            }
        }
        handled
    }

    fn name_selected(&mut self, cx: &mut Cx) {
        let selected = self.ui.board_view(cx, ids!(board_canvas)).selected();
        if let Some((a, b)) = selected.link {
            self.edit_text(cx, Edited::Link(a, b));
        } else if let Some(id) = selected.zone {
            self.edit_text(cx, Edited::Zone(id));
        }
    }

    fn change_link(&mut self, cx: &mut Cx, change: impl FnOnce(&mut Link, (u64, u64))) {
        if let Some((a, b)) = self.ui.board_view(cx, ids!(board_canvas)).selected().link {
            self.change_board(cx, |board| {
                if let Some(link) = board.link_mut(a, b) {
                    change(link, (a, b));
                }
            });
        }
    }

    /// The chosen people, when nothing but people is chosen and the chart has room for them.
    #[cfg(feature = "telegram")]
    pub(super) fn selected_people(&self, cx: &Cx) -> Vec<(EntityId, String)> {
        let chosen = self.ui.board_view(cx, ids!(board_canvas)).selected().cards;
        let Some(board) = self.chat.board.board() else { return Vec::new() };
        let person = |id: &u64| match &board.card(*id)?.content {
            Content::Person { name, source, .. } if source.is_person() && self.chat.board.ours(source) => Some((source.chat(), name.clone())),
            _ => None,
        };
        let people: Vec<_> = chosen.iter().filter_map(person).collect();
        if people.len() == chosen.len() && people.len() <= online_chart::MAX_PEOPLE { people } else { Vec::new() }
    }

    /// Asks for what is known of the chosen people, after `watch` starts or stops watching them;
    /// it shows with the answer.
    #[cfg(feature = "telegram")]
    fn ask_people(&mut self, cx: &mut Cx, watch: Option<bool>) {
        let people = self.selected_people(cx);
        self.chat.board.unwatch = false;
        self.ui.button(cx, ids!(board_unwatch)).set_text(cx, "Не следить");
        self.ui.button(cx, ids!(board_history)).set_visible(cx, people.len() == 1);
        self.ui.view(cx, ids!(board_online)).set_visible(cx, false);
        if !people.is_empty() {
            let people = people.into_iter().map(|(id, _)| id).collect();
            if !self.chat.enabled(Service::Telegram) {
                self.tell_board(cx, "Журнал онлайна: Telegram выключен", true);
            } else if !self.chat.send(Request::PersonLogs(people, watch)) {
                self.tell_board(cx, "Журнал онлайна: очередь заполнена или Telegram не запущен", true);
            }
        }
        self.ui.redraw(cx);
    }

    #[cfg(feature = "telegram")]
    pub(super) fn board_people(&mut self, cx: &mut Cx, logs: &[PersonLog], away: &[napas_core::storage::OnlineSpan]) {
        let people = self.selected_people(cx);
        if people.is_empty() || !people.iter().map(|(id, _)| id).eq(logs.iter().map(|log| &log.user)) {
            return;
        }
        let now = jiff::ZonedDateTime::now();
        let unwatched: Vec<_> = people.iter().zip(logs).filter(|(_, log)| !log.watched).map(|((_, name), _)| name.as_str()).collect();
        let note = if !unwatched.is_empty() {
            format!("Наблюдение выключено: {}. Napas не записывает, когда человек в сети.", unwatched.join(", "))
        } else if logs.iter().all(|log| log.spans.is_empty()) {
            "Наблюдение включено, но выходов в сеть пока не было видно.".into()
        } else {
            String::new()
        };
        self.ui.button(cx, ids!(board_watch)).set_visible(cx, !unwatched.is_empty());
        self.ui.button(cx, ids!(board_unwatch)).set_visible(cx, logs.iter().any(|log| log.watched));
        let label = self.ui.label(cx, ids!(board_watch_note));
        label.set_visible(cx, !note.is_empty());
        label.set_text(cx, &note);

        let mut watched = Vec::new();
        for ((_, name), log) in people.iter().zip(logs) {
            let mark = |event: &napas_core::storage::LoggedEvent| {
                let typing = event.kind == "typing";
                let text = if typing { "печатает".into() } else { profile_change(event)? };
                Some((event.at_ms / 1000, text, typing))
            };
            watched.push(online_chart::Watched {
                name: name.clone(),
                spans: log.spans.clone(),
                marks: log.events.iter().filter_map(mark).collect(),
            });
        }
        let since = online_chart::since(&now);
        let known = watched.iter().any(|one| !one.spans.is_empty() || one.marks.iter().any(|(at, ..)| *at >= since));
        let chart = self.ui.online_chart(cx, ids!(board_chart));
        chart.set_visible(cx, known);
        chart.set_data(cx, watched, away, &now);

        let history = self.chat.board.history && logs.len() == 1;
        self.ui.view(cx, ids!(board_history_box)).set_visible(cx, history);
        if history {
            let line = |event: &napas_core::storage::LoggedEvent| {
                let at = local_time(event.at_ms).map(|at| at.strftime("%d.%m.%Y %H:%M").to_string()).unwrap_or_default();
                Some(format!("{at} · {}", profile_change(event)?))
            };
            let mut lines: Vec<_> = logs[0].events.iter().rev().filter_map(line).collect();
            if lines.is_empty() {
                lines.push("Профиль не менялся с тех пор, как Napas его видит (до 90 дней).".into());
            }
            self.ui.label(cx, ids!(board_history_text)).set_text(cx, &lines.join("\n"));
        }
        self.ui.view(cx, ids!(board_online)).set_visible(cx, true);
        self.ui.redraw(cx);
    }

    /// Gives the canvas the photos of its people; those not loaded yet are asked for.
    #[cfg(feature = "telegram")]
    pub(super) fn board_photos(&mut self, cx: &mut Cx) {
        if !(self.chat.home && self.chat.board.open) {
            return;
        }
        let Some(board) = self.chat.board.board() else { return };
        let person = |card: &board::Card| match &card.content {
            Content::Person { source, .. } if source.service == "telegram" => Some(source.chat()),
            _ => None,
        };
        // Fewer than the photo cache holds, or they would push each other out for ever.
        let people: Vec<_> = board.cards.iter().filter_map(person).take(100).collect();
        let mut photos = HashMap::new();
        for id in people {
            if let Some(photo) = self.chat.person_photo(&id) {
                photos.insert(id.remote, photo);
            }
        }
        if self.chat.board.photos != photos {
            self.chat.board.photos = photos.clone();
            self.ui.board_view(cx, ids!(board_canvas)).set_photos(cx, photos);
        }
    }

    pub(super) fn open_card(&mut self, cx: &mut Cx, id: u64) {
        let source = match self.chat.board.board().and_then(|board| board.card(id)).map(|card| &card.content) {
            Some(Content::Message { source, .. } | Content::Person { source, .. }) => source.clone(),
            _ => return,
        };
        #[cfg(feature = "telegram")]
        if source.service == "telegram" {
            let missing = self.chat.is_telegram() && !self.chat.snapshot.channels.iter().any(|channel| channel.id == source.chat());
            if !self.chat.enabled(Service::Telegram) {
                return self.tell_board(cx, "Telegram выключен", true);
            } else if !self.chat.board.ours(&source) {
                return self.tell_board(cx, "Карточка из другого аккаунта Telegram", true);
            } else if missing {
                return self.tell_board(cx, "Чат недоступен: его нет в списке", true);
            }
            self.open_in_service(cx, source.chat(), source.message());
            return;
        }
        if self.chat.snapshot.channels.iter().any(|channel| channel.id == source.chat()) {
            self.show_home(cx, false);
            self.open_chat(cx, source.chat(), source.message());
        } else if source.service == "discord" && self.chat.is_telegram() {
            if !self.chat.enabled(Service::Discord) {
                return self.tell_board(cx, "Discord выключен", true);
            }
            #[cfg(feature = "telegram")]
            {
                self.select_service(cx, Service::Discord);
                // After the switch: it feeds an empty `Ready` itself. The real one opens the chat.
                if !self.chat.is_telegram() {
                    self.chat.reminder_target = Some((source.chat(), source.message()));
                }
            }
        } else {
            self.tell_board(cx, "Чат недоступен: его нет в списке", true);
        }
    }
}

#[cfg(test)]
#[test]
fn a_board_change_can_be_undone_and_marks_survive_it() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    let folder = tempfile::tempdir().unwrap();
    app.load_board(&mut cx, folder.path().to_owned());
    let id = |remote: &str| EntityId { service: napas_core::model::ServiceId("telegram".into()), remote: remote.into() };
    let message = Content::Message {
        chat: "c".into(),
        author: "a".into(),
        text: "t".into(),
        sent_at_ms: 1,
        deleted: false,
        source: Source::new(&id("7"), Some(&id("message:1"))),
        context: board::Context::default(),
        snapshot: None,
    };
    let first = app.pin_to_board(&mut cx, message).unwrap();
    let note = app.pin_to_board(&mut cx, Content::Note { text: "n".into() }).unwrap();
    app.change_board(&mut cx, |board| board.remove(first));
    // Deleted in Telegram while its card is gone: the mark is there when the card comes back.
    app.board_response(&mut cx, &Response::Saved(id("message:1"), id("7"), Ok(None)));
    app.step_board(&mut cx, true);
    let deleted = |app: &App| matches!(app.chat.board.board().unwrap().card(first).unwrap().content, Content::Message { deleted: true, .. });
    assert!(deleted(&app));
    app.step_board(&mut cx, false);
    assert!(app.chat.board.board().unwrap().card(first).is_none());
    app.step_board(&mut cx, true);

    // Leaving the board keeps the text that was being written.
    app.chat.board.open = true;
    app.edit_text(&mut cx, Edited::Note(note));
    app.ui.text_input(&cx, ids!(board_text)).set_text(&mut cx, "новое");
    app.show_home(&mut cx, true);
    assert!(app.chat.board.editing.is_none());
    assert_eq!(app.chat.board.board().unwrap().card(note).unwrap().content, Content::Note { text: "новое".into() });
}

#[cfg(test)]
#[test]
fn undo_is_bounded_by_bytes_and_keeps_the_nearest_steps() {
    let mut board = Board::default();
    for _ in 0..100 {
        board.add(0.0, 0.0, Content::Note { text: "🦀".repeat(board::MAX_TEXT) });
    }
    // Over 6 MB each: two fit.
    let mut state = BoardUi { undo: vec![board.clone(); 3], redo: vec![board; 3], ..Default::default() };
    state.undo[2].name = "newest".into();
    state.trim();
    assert_eq!((state.undo.len(), state.redo.len()), (1, 1));
    assert_eq!(state.undo[0].name, "newest");
    state.undo = vec![Board::default(); MAX_UNDO + 5];
    state.trim();
    assert_eq!(state.undo.len(), MAX_UNDO);
}

#[cfg(test)]
#[test]
fn escape_keeps_the_old_text_and_takes_back_a_new_empty_note() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    let folder = tempfile::tempdir().unwrap();
    app.load_board(&mut cx, folder.path().to_owned());
    let note = app.pin_to_board(&mut cx, Content::Note { text: "старое".into() }).unwrap();
    let steps = app.chat.board.undo.len();
    app.edit_text(&mut cx, Edited::Note(note));
    app.ui.text_input(&cx, ids!(board_text)).set_text(&mut cx, "новое");
    app.cancel_note(&mut cx);
    assert!(app.chat.board.editing.is_none());
    assert_eq!(app.chat.board.board().unwrap().card(note).unwrap().content, Content::Note { text: "старое".into() });

    app.new_note(&mut cx, None);
    assert_eq!(app.chat.board.board().unwrap().cards.len(), 2);
    app.ui.text_input(&cx, ids!(board_text)).set_text(&mut cx, "не нужно");
    app.cancel_note(&mut cx);
    assert_eq!(app.chat.board.board().unwrap().cards.len(), 1);
    assert_eq!(app.chat.board.undo.len(), steps);
}

#[cfg(test)]
#[test]
fn a_pin_is_not_doubled_and_every_edit_request_has_its_own_number() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    let folder = tempfile::tempdir().unwrap();
    app.load_board(&mut cx, folder.path().to_owned());
    let id = |remote: &str| EntityId { service: napas_core::model::ServiceId("telegram".into()), remote: remote.into() };
    let message = |chat: &str| Content::Message {
        chat: "c".into(),
        author: "a".into(),
        text: "см. https://example.org".into(),
        sent_at_ms: 1,
        deleted: false,
        source: Source::new(&id(chat), Some(&id("message:1"))),
        context: board::Context::default(),
        snapshot: None,
    };
    assert!(app.pin_to_board(&mut cx, message("7")).is_some());
    assert!(app.pin_to_board(&mut cx, message("7")).is_none());
    assert_eq!(app.ui.label(&cx, ids!(board_status)).text(), "Уже на доске: карточка выбрана");
    assert!(app.pin_to_board(&mut cx, message("8")).is_some());
    assert_eq!(app.chat.board.board().unwrap().cards.len(), 2);

    #[cfg(feature = "link-inspector")]
    {
        let steps = app.chat.board.undo.len();
        app.pin_link(&mut cx, "https://example.org", "https://example.org", "отчёт");
        assert_eq!(app.chat.board.board().unwrap().links.len(), 2);
        assert_eq!(app.chat.board.undo.len(), steps + 1);
        let cards = app.chat.board.board().unwrap().cards.len();
        app.pin_link(&mut cx, "https://example.org", "https://example.org", "отчёт");
        assert_eq!(app.chat.board.board().unwrap().cards.len(), cards, "one link is one card");
    }

    let (sender, requests) = std::sync::mpsc::sync_channel(8);
    app.chat.outgoing = Some(sender);
    let ask = |app: &mut App, cx: &mut Cx| {
        app.ask_edits(cx, &id("message:1"));
        let Ok(Request::MessageEdits(number, _)) = requests.try_recv() else { panic!("no request") };
        number
    };
    let (first, second) = (ask(&mut app, &mut cx), ask(&mut app, &mut cx));
    app.board_response(&mut cx, &Response::MessageEdits(first, Err("нет связи".into())));
    assert!(app.ui.label(&cx, ids!(board_status)).text().contains("нет связи"));
    let third = ask(&mut app, &mut cx);
    assert!(first != second && second != third && first != third);
    app.board_response(&mut cx, &Response::MessageEdits(second, Ok(Vec::new())));
    assert_eq!(app.ui.label(&cx, ids!(board_status)).text(), "");
    // The state starts anew with a lock, the numbers do not.
    app.clear_board(&mut cx);
    assert!(![first, second, third].contains(&ask(&mut app, &mut cx)));
}

#[cfg(test)]
#[test]
fn a_hidden_link_target_is_in_the_text() {
    assert_eq!(body_text("[Сбербанк](<https://evil.example/login>)"), "Сбербанк\n→ https://evil.example/login");
    assert_eq!(body_text("[https://bank.example/in](<https://bank.example>)"), "https://bank.example/in\n→ https://bank.example");
    assert_eq!(body_text("[@durov](<https://t.me/durov>) и [example.org](<https://example.org>)."), "@durov и example.org.");
    assert_eq!(body_text("— [тут](<https://evil.example>)"), "— тут\n→ https://evil.example");
    assert_eq!(body_text("[@durov](<https://t.me/fake>)"), "@durov\n→ https://t.me/fake");
}

#[cfg(test)]
#[test]
fn any_card_can_be_made_by_hand() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    let folder = tempfile::tempdir().unwrap();
    app.load_board(&mut cx, folder.path().to_owned());
    let mut make = |kind: Option<Kind>, text: &str| {
        app.new_card(&mut cx, Some(dvec2(10.0, 20.0)));
        app.chat.board.kind = kind;
        app.ui.text_input(&cx, ids!(board_text)).set_text(&mut cx, text);
        app.close_note(&mut cx);
        app.chat.board.board().unwrap().cards.iter().map(|card| match &card.content {
            Content::Entity { kind, value, .. } => (*kind, value.clone()),
            _ => panic!(),
        }).collect::<Vec<_>>()
    };
    assert!(make(None, "  ").is_empty(), "no text, no card");
    assert_eq!(make(None, "A@Example.org")[0], (Kind::Email, "a@example.org".into()));
    assert_eq!(make(None, "A@example.org").len(), 1, "the same thing has one card");
    assert_eq!(make(Some(Kind::Xmr), "какой-то кошелёк")[1], (Kind::Xmr, "какой-то кошелёк".into()));
    assert_eq!(make(None, "Просто слова")[2], (Kind::Other, "Просто слова".into()));
    assert_eq!(make(Some(Kind::Person), "Иван")[3], (Kind::Person, "Иван".into()));
}

#[test]
fn an_entity_outlives_its_description_and_copies_keep_their_lines() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    let folder = tempfile::tempdir().unwrap();
    app.load_board(&mut cx, folder.path().to_owned());
    let email = napas_core::entities::Kind::Email;
    let (entity, note) = app.change_board(&mut cx, |board| {
        let (entity, _) = board.add_entity(0.0, 0.0, email, "a@example.org").unwrap();
        board.edit(entity, "чей-то".into());
        let note = board.add(0.0, 0.0, Content::Note { text: "n".into() }).unwrap();
        board.link(Link { from: note, to: entity, ..Link::default() });
        (entity, note)
    }).unwrap();
    app.edit_text(&mut cx, Edited::Note(entity));
    assert_eq!(app.ui.text_input(&cx, ids!(board_text)).text(), "чей-то");
    app.ui.text_input(&cx, ids!(board_text)).set_text(&mut cx, "");
    app.close_note(&mut cx);
    assert!(matches!(&app.chat.board.board().unwrap().card(entity).unwrap().content, Content::Entity { about, .. } if about.is_empty()));

    app.ui.board_view(&cx, ids!(board_canvas)).choose(&mut cx, Selection { cards: vec![entity, note], ..Selection::default() });
    app.copy_cards(&mut cx);
    let text = app.chat.board.clip.as_ref().unwrap().0.clone();
    app.paste_text(&mut cx, &text.replace('\n', "\r\n"));
    let board = app.chat.board.board().unwrap();
    assert_eq!((board.cards.len(), board.links.len()), (3, 2), "the entity keeps its only card");
    app.paste_text(&mut cx, "другое");
    assert_eq!(app.chat.board.board().unwrap().cards.len(), 4);
}

#[cfg(test)]
#[test]
fn a_burst_of_changes_waits_for_one_write_and_leaving_does_not_lose_it() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    let folder = tempfile::tempdir().unwrap();
    app.load_board(&mut cx, folder.path().to_owned());
    for text in ["a", "b", "c"] {
        app.pin_to_board(&mut cx, Content::Note { text: text.into() }).unwrap();
    }
    // Without a vault nothing may reach the disk, so the file itself is checked in napas-core.
    assert!(app.chat.board.unsaved, "three changes wait together");
    app.finish_note(&mut cx);
    assert!(!app.chat.board.unsaved, "leaving hands them over at once");
    assert!(!app.add_boards(&mut cx, vec![Board::default(); MAX_BOARDS]), "no room");
    assert!(app.add_boards(&mut cx, vec![Board::default(); 2]));
    assert_eq!((app.chat.board.boards.len(), app.chat.board.current), (3, 1));
    app.clear_board(&mut cx);
    assert!(app.chat.board.boards.is_empty() && super::personas::flush_registry());
}

#[cfg(all(test, feature = "telegram"))]
#[test]
fn an_archived_attachment_joins_its_message_and_a_seen_badge_goes() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    let folder = tempfile::tempdir().unwrap();
    app.load_board(&mut cx, folder.path().to_owned());
    let id = |remote: &str| EntityId { service: napas_core::model::ServiceId("telegram".into()), remote: remote.into() };
    app.board_response(&mut cx, &Response::TelegramAccount("42".into()));
    let source = app.board_source(&id("7"), None);
    assert_eq!(source.account.as_deref(), Some("42"));
    let person = app.pin_to_board(&mut cx, Content::Person { name: "Оля".into(), about: String::new(), source }).unwrap();
    let source = app.board_source(&id("7"), Some(&id("message:1")));
    let content = Content::Message {
        chat: "c".into(), author: "a".into(), text: "t".into(), sent_at_ms: 1, deleted: false, source, context: board::Context::default(), snapshot: None,
    };
    let message = app.pin_to_board(&mut cx, content).unwrap();
    let file = |message: Option<EntityId>| {
        Response::Archived(Ok(ArchivedFile { message, name: "чек.pdf".into(), size: 5, image: false, blob: "b1".into(), account: "42".into() }))
    };
    assert!(app.board_response(&mut cx, &file(Some(id("message:1")))));
    app.board_response(&mut cx, &file(None));
    let board = app.chat.board.board().unwrap();
    assert_eq!(board.cards.len(), 3, "one file is one card");
    assert!(board.links.iter().any(|link| link.from == message && link.label == "вложение"));

    app.board_response(&mut cx, &Response::PersonChanged(id("7")));
    assert!(app.chat.board.board().unwrap().card(person).unwrap().changed);
    app.ui.board_view(&cx, ids!(board_canvas)).choose(&mut cx, Selection { cards: vec![person], ..Selection::default() });
    app.see_card(&mut cx);
    assert!(!app.chat.board.board().unwrap().card(person).unwrap().changed);

    // A Discord card switches the service; the chat opens once Discord has its list.
    let channel = EntityId { service: napas_core::model::ServiceId("discord".into()), remote: "9".into() };
    let content = Content::Person { name: "канал".into(), about: String::new(), source: Source::new(&channel, None) };
    let card = app.pin_to_board(&mut cx, content).unwrap();
    let (sender, requests) = std::sync::mpsc::sync_channel(8);
    app.chat.outgoing = Some(sender);
    app.chat.service = Service::Telegram;
    app.open_card(&mut cx, card);
    assert!(requests.try_iter().any(|request| matches!(request, Request::Select(Service::Discord))));
    assert_eq!(app.chat.reminder_target, Some((channel, None)));
}

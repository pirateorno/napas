//! The board of a Persona: notes, people and frozen messages placed on a canvas and joined by
//! lines. One sealed file in the Persona's folder holds all its boards, so a board never mixes
//! two Personas.
use std::{io, path::Path};

use serde::{Deserialize, Serialize};

use crate::{
    entities::Kind,
    model::{EntityId, ServiceId},
};

const FILE: &str = "board.json";
/// Raise it when an older Napas would lose something by saving the file.
const VERSION: u32 = 3;
/// The canvas is redrawn and the file rewritten whole: past this both stop being instant.
pub const MAX_CARDS: usize = 1500;
pub const MAX_BOARDS: usize = 6;
/// Earlier texts kept for one message.
const MAX_EDITS: usize = 20;
/// Well above the longest message (4096), so a copy is never cut short.
pub const MAX_TEXT: usize = 16_000;
/// Card positions stay within this distance of the origin.
const EXTENT: f64 = 100_000.0;
/// Bytes of an entity's value.
const MAX_VALUE: usize = 2048;
pub const CARD_WIDTH: f64 = 240.0;
pub const OPEN_WIDTH: f64 = 420.0;
/// The widths a card can be given by hand.
pub const MIN_WIDTH: f64 = 180.0;
pub const MAX_WIDTH: f64 = 800.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Content {
    Note { text: String },
    /// A copy made when the message was pinned: it stays when the message is edited or deleted.
    Message {
        chat: String,
        author: String,
        /// The latest text; earlier ones are in `context.edits`.
        text: String,
        sent_at_ms: i64,
        deleted: bool,
        source: Source,
        #[serde(default)]
        context: Context,
        /// Made by `Board::add`; None on cards pinned before there were any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        snapshot: Option<Snapshot>,
    },
    Person { name: String, about: String, source: Source },
    /// A wallet, address, phone and so on: one card per value.
    Entity {
        kind: Kind,
        /// The normal form, see `entities`.
        value: String,
        #[serde(default)]
        about: String,
    },
    File {
        name: String,
        size: u64,
        image: bool,
        /// Its id in the archive of `account`.
        blob: String,
        account: String,
    },
}

/// A message as it was when pinned. A matching hash shows only that the copy was not changed since.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    /// By this computer's clock.
    pub at_ms: i64,
    pub hash: [u8; 32],
    /// The text when pinned, once an edit has replaced it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role { Object, Fact, Note, Conclusion }

impl Role {
    pub fn title(self) -> &'static str {
        match self {
            Self::Object => "Объект",
            Self::Fact => "Факт",
            Self::Note => "Заметка",
            Self::Conclusion => "Вывод",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Confidence { #[default] Fact, Likely, Guess }

impl Confidence {
    pub fn title(self) -> &'static str {
        match self {
            Self::Fact => "Факт",
            Self::Likely => "Вероятно",
            Self::Guess => "Гипотеза",
        }
    }
}

/// Links used to keep `guess: bool`.
fn confidence<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Confidence, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Kept { Old(bool), New(Confidence) }
    Ok(match Kept::deserialize(from)? {
        Kept::Old(true) => Confidence::Guess,
        Kept::Old(false) => Confidence::Fact,
        Kept::New(value) => value,
    })
}

/// What surrounded a message when it was pinned.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Context {
    /// «Переслано от …», empty when it was not forwarded.
    pub forwarded: String,
    /// The author and text it answers, empty when it is no reply.
    pub reply: String,
    /// `(time, text)` before each edit, oldest first.
    pub edits: Vec<(i64, String)>,
    /// Remote ids, to find the cards this message belongs with.
    pub author: String,
    pub origin: Option<String>,
    pub reply_to: Option<String>,
}

/// Where a card came from: `(service, chat, message)`; no message for a person.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Source {
    pub service: String,
    pub chat: String,
    pub message: Option<String>,
    /// The Telegram account it was seen from; None is unknown and equals any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        self.beside(other) && self.chat == other.chat && self.message == other.message
    }
}

impl Content {
    pub fn source(&self) -> Option<&Source> {
        match self {
            Self::Note { .. } | Self::Entity { .. } | Self::File { .. } => None,
            Self::Message { source, .. } | Self::Person { source, .. } => Some(source),
        }
    }

    /// About how many bytes of text it holds.
    fn size(&self) -> usize {
        match self {
            Self::Note { text } => text.len(),
            Self::Message { chat, author, text, context, snapshot, .. } => {
                let edits: usize = context.edits.iter().map(|(_, text)| text.len() + size_of::<(i64, String)>()).sum();
                chat.len() + author.len() + text.len() + context.forwarded.len() + context.reply.len() + edits
                    + snapshot.as_ref().and_then(|snapshot| snapshot.text.as_ref()).map_or(0, String::len)
            }
            Self::Person { name, about, .. } => name.len() + about.len(),
            Self::Entity { value, about, .. } => value.len() + about.len(),
            Self::File { name, blob, account, .. } => name.len() + blob.len() + account.len(),
        }
    }

    /// The hash of a message as it was pinned at `at_ms`. None for other cards.
    fn fingerprint(&self, at_ms: i64) -> Option<[u8; 32]> {
        use blake2::{Blake2s256, Digest};
        let Self::Message { chat, author, text, sent_at_ms, source, context, snapshot, .. } = self else { return None };
        let text = snapshot.as_ref().and_then(|snapshot| snapshot.text.as_ref()).unwrap_or(text);
        let mut hash = Blake2s256::new();
        hash.update(b"NAPAS-MESSAGE-1");
        for part in [
            Some(&source.service), Some(&source.chat), source.message.as_ref(), Some(chat), Some(author), Some(&context.author),
            Some(text), Some(&context.forwarded), context.origin.as_ref(), Some(&context.reply), context.reply_to.as_ref(),
        ] {
            // With lengths, or "ab" + "c" and "a" + "bc" would give one hash.
            hash.update([u8::from(part.is_some())]);
            if let Some(part) = part {
                hash.update((part.len() as u64).to_le_bytes());
                hash.update(part.as_bytes());
            }
        }
        hash.update(sent_at_ms.to_le_bytes());
        hash.update(at_ms.to_le_bytes());
        Some(hash.finalize().into())
    }
}

impl Source {
    pub fn new(chat: &EntityId, message: Option<&EntityId>) -> Self {
        Self::of(None, chat, message)
    }

    pub fn of(account: Option<&str>, chat: &EntityId, message: Option<&EntityId>) -> Self {
        Self {
            service: chat.service.0.clone(),
            chat: chat.remote.clone(),
            message: message.map(|id| id.remote.clone()),
            account: account.map(str::to_owned),
        }
    }

    /// Whether both can be from one account: message ids mean nothing outside theirs.
    fn beside(&self, other: &Self) -> bool {
        self.service == other.service && (self.account.is_none() || other.account.is_none() || self.account == other.account)
    }

    pub fn chat(&self) -> EntityId {
        EntityId { service: ServiceId(self.service.clone()), remote: self.chat.clone() }
    }

    /// Whether it is this message, seen from `account`: ids of private messages repeat between
    /// accounts.
    fn is_message(&self, message: &EntityId, account: Option<&str>) -> bool {
        self.message().as_ref() == Some(message) && (account.is_none() || self.account.is_none() || self.account.as_deref() == account)
    }

    /// A Telegram account: groups and channels have negative ids.
    pub fn is_person(&self) -> bool {
        self.service == "telegram" && self.message.is_none() && !self.chat.starts_with('-')
    }

    pub fn message(&self) -> Option<EntityId> {
        let remote = self.message.clone()?;
        Some(EntityId { service: ServiceId(self.service.clone()), remote })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub id: u64,
    /// The top left corner on the canvas.
    pub x: f64,
    pub y: f64,
    pub content: Content,
    /// Shown in full and wider.
    #[serde(default)]
    pub open: bool,
    /// 0 is no colour; what the others mean is the canvas's.
    #[serde(default)]
    pub color: u8,
    /// Given by hand; None: see `role()`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    /// Given by hand; None: see `width()`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// What it shows was edited, deleted or renamed since the card was last looked at.
    #[serde(default)]
    pub changed: bool,
}

impl Card {
    pub fn role(&self) -> Role {
        self.role.unwrap_or(match self.content {
            Content::Person { .. } | Content::Entity { .. } => Role::Object,
            Content::Message { .. } | Content::File { .. } => Role::Fact,
            Content::Note { .. } => Role::Note,
        })
    }

    pub fn width(&self) -> f64 {
        self.width.unwrap_or(if self.open { OPEN_WIDTH } else { CARD_WIDTH })
    }

    /// Whether a pinned message still fits its hash. None without a snapshot.
    pub fn intact(&self) -> Option<bool> {
        let Content::Message { snapshot: Some(snapshot), .. } = &self.content else { return None };
        Some(self.content.fingerprint(snapshot.at_ms) == Some(snapshot.hash))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub from: u64,
    pub to: u64,
    pub label: String,
    /// Points at `to`.
    #[serde(default)]
    pub arrow: bool,
    /// How sure it is; the line's dashes show it.
    #[serde(default, alias = "guess", deserialize_with = "confidence")]
    pub confidence: Confidence,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub color: u8,
    /// The card that proves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<u64>,
}

impl Link {
    pub fn joins(&self, a: u64, b: u64) -> bool {
        (self.from, self.to) == (a, b) || (self.from, self.to) == (b, a)
    }
}

/// A coloured area behind the cards. Which cards are in it is only a matter of place.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Zone {
    pub id: u64,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub title: String,
    pub color: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Board {
    /// In drawing order: the last one is on top.
    pub cards: Vec<Card>,
    pub links: Vec<Link>,
    #[serde(default)]
    pub zones: Vec<Zone>,
    #[serde(default)]
    pub name: String,
    /// Cards are moved by the grid.
    #[serde(default)]
    pub snap: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum File {
    Many { boards: Vec<Board> },
    /// Before there were several.
    One(Board),
}

/// All boards of a Persona, never none.
pub fn load(folder: &Path) -> io::Result<Vec<Board>> {
    let path = folder.join(FILE);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => crate::vault::unseal(&path, bytes)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(vec![Board::default()]),
        Err(error) => return Err(error),
    };
    // Asked first: a newer file can hold cards this Napas cannot read at all.
    #[derive(Deserialize)]
    struct Version { #[serde(default)] version: u32 }
    if serde_json::from_slice::<Version>(&bytes).map_err(io::Error::other)?.version > VERSION {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "доска сохранена более новой версией Napas"));
    }
    let boards = match serde_json::from_slice(&bytes).map_err(io::Error::other)? {
        File::Many { boards } => boards,
        File::One(board) => vec![board],
    };
    check(&boards)?;
    Ok(boards)
}

pub fn save(boards: &[Board], folder: &Path) -> io::Result<()> {
    check(boards)?;
    let json = serde_json::to_vec(&serde_json::json!({ "version": VERSION, "boards": boards })).map_err(io::Error::other)?;
    crate::vault::save_secret(&folder.join(FILE), &json)
}

pub(crate) fn check(boards: &[Board]) -> io::Result<()> {
    if !(1..=MAX_BOARDS).contains(&boards.len()) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "доска повреждена"));
    }
    boards.iter().try_for_each(Board::check)
}

/// Why a line from card `a` to card `b` makes sense, from what is known about them.
fn relation(a: &Content, b: &Content) -> Option<&'static str> {
    let Content::Message { text, source, context, .. } = a else { return None };
    match b {
        Content::Message { source: other, .. } if other.beside(source) && context.reply_to.is_some() && context.reply_to == other.message => {
            Some("ответ")
        }
        Content::Message { source: other, context: theirs, text: original, .. }
            if other.service == source.service && context.origin.as_ref() == Some(&theirs.author) && !text.is_empty() && text == original =>
        {
            Some("переслано")
        }
        Content::Person { source: person, .. } if person.service == source.service => {
            if context.origin.as_ref() == Some(&person.chat) {
                Some("переслано от")
            } else {
                (context.author == person.chat).then_some("автор")
            }
        }
        _ => None,
    }
}

fn clip(text: &mut String) {
    if let Some((end, _)) = text.char_indices().nth(MAX_TEXT) {
        text.truncate(end);
    }
}

impl Board {
    /// What the rest of the code relies on. A file that breaks it is refused, not repaired: a
    /// repaired copy would be saved over the only original.
    fn check(&self) -> io::Result<()> {
        let mut ids: Vec<_> = self.cards.iter().map(|card| card.id).collect();
        ids.sort_unstable();
        ids.dedup();
        let known = |id: u64| ids.binary_search(&id).is_ok();
        let sound = ids.len() == self.cards.len()
            && ids.len() <= MAX_CARDS
            && ids.last() < Some(&u64::MAX)
            && self.cards.iter().all(|card| {
                card.x.abs() <= EXTENT
                    && card.y.abs() <= EXTENT
                    && card.width.is_none_or(|width| (MIN_WIDTH..=MAX_WIDTH).contains(&width))
                    && !matches!(&card.content, Content::Entity { value, .. } if !(1..=MAX_VALUE).contains(&value.len()))
            })
            && self.zones.iter().all(|zone| {
                zone.x.abs() <= EXTENT && zone.y.abs() <= EXTENT && (1.0..=EXTENT).contains(&zone.width) && (1.0..=EXTENT).contains(&zone.height)
            })
            && self.links.iter().all(|link| link.from != link.to && known(link.from) && known(link.to));
        if sound { Ok(()) } else { Err(io::Error::new(io::ErrorKind::InvalidData, "доска повреждена")) }
    }

    pub fn card(&self, id: u64) -> Option<&Card> {
        self.cards.iter().find(|card| card.id == id)
    }

    /// An id no card has. None when they have run out.
    fn next_id(&self) -> Option<u64> {
        let id = self.cards.iter().map(|card| card.id).max().unwrap_or(0).checked_add(1)?;
        (id < u64::MAX).then_some(id)
    }

    /// Adds a card on top, at the free place nearest to `x`, `y`. None when the board is full.
    pub fn add(&mut self, x: f64, y: f64, mut content: Content) -> Option<u64> {
        if self.cards.len() >= MAX_CARDS {
            return None;
        }
        let (Content::Note { text } | Content::Message { text, .. } | Content::Person { about: text, .. }
        | Content::Entity { about: text, .. } | Content::File { name: text, .. }) = &mut content;
        clip(text);
        let id = self.next_id()?;
        // After `clip`: the hash covers what is kept.
        let at_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_millis() as i64);
        let hash = content.fingerprint(at_ms);
        if let (Content::Message { snapshot: snapshot @ None, .. }, Some(hash)) = (&mut content, hash) {
            *snapshot = Some(Snapshot { at_ms, hash, text: None });
        }
        // About one card and a gap. Every card can block six places at most: three columns, two rows.
        let (wide, high) = (360.0, 150.0);
        let near = |n: usize| [0.0, 1.0, -1.0][n % 3] * wide;
        let row = |n: usize| (n / 3).div_ceil(2) as f64 * if (n / 3).is_multiple_of(2) { -high } else { high };
        let free = |&(x, y): &(f64, f64)| !self.cards.iter().any(|card| {
            x - card.x < card.width() + wide - CARD_WIDTH && card.x - x < wide && (card.y - y).abs() < high
        });
        let (x, y) = (0..=6 * MAX_CARDS).map(|n| (x + near(n), y + row(n))).find(free).unwrap_or((x, y));
        self.cards.push(Card { id, x: 0.0, y: 0.0, content, open: false, color: 0, role: None, width: None, changed: false });
        self.place(id, x, y);
        Some(id)
    }

    pub fn entity(&self, kind: Kind, value: &str) -> Option<u64> {
        let same = |card: &&Card| matches!(&card.content, Content::Entity { kind: k, value: v, .. } if *k == kind && v == value);
        self.cards.iter().find(same).map(|card| card.id)
    }

    /// The card of an entity in its normal form, and whether it is new. None: no room or a bad value.
    pub fn add_entity(&mut self, x: f64, y: f64, kind: Kind, value: &str) -> Option<(u64, bool)> {
        if let Some(id) = self.entity(kind, value) {
            return Some((id, false));
        }
        if !(1..=MAX_VALUE).contains(&value.len()) {
            return None;
        }
        self.add(x, y, Content::Entity { kind, value: value.into(), about: String::new() }).map(|id| (id, true))
    }

    /// These cards and the lines between them.
    pub fn copy(&self, ids: &[u64]) -> Board {
        Board {
            cards: self.cards.iter().filter(|card| ids.contains(&card.id)).cloned().collect(),
            links: self.links.iter().filter(|link| ids.contains(&link.from) && ids.contains(&link.to)).cloned().collect(),
            ..Board::default()
        }
    }

    /// Adds a copied part, moved by `dx`, `dy`: all of it, or nothing when there is no room. The ids
    /// are those of its cards here, in order; an entity that is here already keeps its card.
    pub fn paste(&mut self, part: &Board, dx: f64, dy: f64) -> Option<Vec<u64>> {
        let kept = self.clone();
        let mut ids = std::collections::HashMap::new();
        let mut placed = Vec::new();
        for card in &part.cards {
            let here = match &card.content {
                Content::Entity { kind, value, .. } => self.entity(*kind, value),
                _ => None,
            };
            let new = if here.is_none() && self.cards.len() < MAX_CARDS { self.next_id() } else { None };
            let Some(id) = here.or(new) else {
                *self = kept;
                return None;
            };
            if here.is_none() {
                self.cards.push(Card { id, changed: false, ..card.clone() });
                self.place(id, card.x + dx, card.y + dy);
            }
            ids.insert(card.id, id);
            if !placed.contains(&id) {
                placed.push(id);
            }
        }
        for link in &part.links {
            if let (Some(&from), Some(&to)) = (ids.get(&link.from), ids.get(&link.to)) {
                let evidence = link.evidence.and_then(|id| ids.get(&id).copied());
                self.link(Link { from, to, evidence, ..link.clone() });
            }
        }
        Some(placed)
    }

    /// Moves a card and brings it to the top.
    pub fn place(&mut self, id: u64, x: f64, y: f64) {
        let Some(index) = self.cards.iter().position(|card| card.id == id) else { return };
        let mut card = self.cards.remove(index);
        if x.is_finite() && y.is_finite() {
            (card.x, card.y) = (x.clamp(-EXTENT, EXTENT), y.clamp(-EXTENT, EXTENT));
        }
        self.cards.push(card);
    }

    /// Changes a note or what is said about an entity; frozen messages and people are not editable.
    pub fn edit(&mut self, id: u64, mut value: String) {
        clip(&mut value);
        if let Some(Card { content: Content::Note { text } | Content::Entity { about: text, .. }, .. }) = self.cards.iter_mut().find(|card| card.id == id) {
            *text = value;
        }
    }

    pub fn card_mut(&mut self, id: u64) -> Option<&mut Card> {
        self.cards.iter_mut().find(|card| card.id == id)
    }

    pub fn resize(&mut self, id: u64, width: f64) {
        if let Some(card) = self.card_mut(id)
            && width.is_finite()
        {
            card.width = Some(width.clamp(MIN_WIDTH, MAX_WIDTH));
        }
    }

    pub fn link_mut(&mut self, a: u64, b: u64) -> Option<&mut Link> {
        self.links.iter_mut().find(|link| link.joins(a, b))
    }

    pub fn zone_mut(&mut self, id: u64) -> Option<&mut Zone> {
        self.zones.iter_mut().find(|zone| zone.id == id)
    }

    /// Adds an area. None when there are too many or it does not fit.
    pub fn add_zone(&mut self, x: f64, y: f64, width: f64, height: f64) -> Option<u64> {
        let id = self.zones.iter().map(|zone| zone.id).max().unwrap_or(0).checked_add(1)?;
        self.zones.push(Zone { id, x, y, width, height, title: String::new(), color: 4 });
        if self.zones.len() > MAX_CARDS || self.check().is_err() {
            self.zones.pop();
            return None;
        }
        Some(id)
    }

    pub fn place_zone(&mut self, id: u64, x: f64, y: f64, width: f64, height: f64) {
        if let Some(zone) = self.zone_mut(id)
            && [x, y, width, height].iter().all(|value| value.is_finite())
        {
            (zone.x, zone.y) = (x.clamp(-EXTENT, EXTENT), y.clamp(-EXTENT, EXTENT));
            (zone.width, zone.height) = (width.clamp(120.0, EXTENT), height.clamp(60.0, EXTENT));
        }
    }

    pub fn remove(&mut self, id: u64) {
        self.cards.retain(|card| card.id != id);
        self.links.retain(|link| link.from != id && link.to != id);
        // The id can be given again, and the line would then point at another card.
        self.links.iter_mut().filter(|link| link.evidence == Some(id)).for_each(|link| link.evidence = None);
    }

    /// About how many bytes a copy of the board takes.
    pub fn size(&self) -> usize {
        let cards: usize = self.cards.iter().map(|card| size_of::<Card>() + card.content.size()).sum();
        let links: usize = self.links.iter().map(|link| size_of::<Link>() + link.label.len()).sum();
        let zones: usize = self.zones.iter().map(|zone| size_of::<Zone>() + zone.title.len()).sum();
        size_of::<Self>() + cards + links + zones
    }

    pub fn is_empty(&self) -> bool {
        self.cards.is_empty() && self.zones.is_empty()
    }

    /// Joins two cards that are not joined yet. Whether it did.
    pub fn link(&mut self, link: Link) -> bool {
        let (from, to) = (link.from, link.to);
        if from == to || self.card(from).is_none() || self.card(to).is_none() || self.link_mut(from, to).is_some() {
            return false;
        }
        self.links.push(link);
        true
    }

    /// Joins `id` with the cards it plainly belongs with: the message it answers, its author, the
    /// one it was forwarded from. Guesses, so dashed.
    pub fn suggest_links(&mut self, id: u64) {
        let Some(new) = self.card(id) else { return };
        let mut found = Vec::new();
        for card in self.cards.iter().filter(|card| card.id != id) {
            for (from, to) in [(new, card), (card, new)] {
                if let Some(label) = relation(&from.content, &to.content) {
                    found.push(Link { from: from.id, to: to.id, label: label.into(), arrow: true, confidence: Confidence::Guess, ..Link::default() });
                }
            }
        }
        for link in found {
            self.link(link);
        }
    }

    /// Copies of an edited message get its new text and keep the old one. Whether any changed.
    pub fn update_message(&mut self, message: &EntityId, new: &str, at_ms: i64, account: Option<&str>) -> bool {
        let mut new = new.to_owned();
        clip(&mut new);
        let mut changed = false;
        for card in &mut self.cards {
            if let Content::Message { text, source, context, snapshot, .. } = &mut card.content
                && source.is_message(message, account)
                && *text != new
            {
                let old = std::mem::replace(text, new.clone());
                if let Some(snapshot) = snapshot {
                    // `edits` drops the oldest and is replaced by `set_edits`: the pinned text would be lost.
                    snapshot.text.get_or_insert_with(|| old.clone());
                }
                context.edits.push((at_ms, old));
                let extra = context.edits.len().saturating_sub(MAX_EDITS);
                context.edits.drain(..extra);
                card.changed = true;
                changed = true;
            }
        }
        changed
    }

    /// The whole history of a message, `earlier` being what storage has from before the pin.
    pub fn set_edits(&mut self, message: &EntityId, earlier: &[(i64, String)], account: Option<&str>) -> bool {
        let mut changed = false;
        for card in &mut self.cards {
            if let Content::Message { source, context, .. } = &mut card.content
                && source.is_message(message, account)
                && earlier.len() > context.edits.len()
                && context.edits.len() < MAX_EDITS
            {
                context.edits = earlier[earlier.len().saturating_sub(MAX_EDITS)..].to_vec();
                context.edits.iter_mut().for_each(|(_, text)| clip(text));
                changed = true;
            }
        }
        changed
    }

    /// Marks copies of a deleted message. Whether any changed. The chat is not asked for: Telegram
    /// does not name it, and the id is unique without it.
    pub fn mark_deleted(&mut self, message: &EntityId, account: Option<&str>) -> bool {
        let mut changed = false;
        for card in &mut self.cards {
            if let Content::Message { deleted, source, .. } = &mut card.content
                && source.is_message(message, account)
                && !*deleted
            {
                *deleted = true;
                card.changed = true;
                changed = true;
            }
        }
        changed
    }

    /// Marks the cards of a person whose profile changed. Whether any was not marked yet.
    pub fn person_changed(&mut self, chat: &EntityId, account: Option<&str>) -> bool {
        let who = Source::of(account, chat, None);
        let mut changed = false;
        for card in &mut self.cards {
            if matches!(&card.content, Content::Person { source, .. } if *source == who) && !card.changed {
                card.changed = true;
                changed = true;
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(text: &str) -> Content {
        Content::Note { text: text.into() }
    }

    fn line(from: u64, to: u64) -> Link {
        Link { from, to, ..Link::default() }
    }

    #[test]
    fn links_are_single_and_go_with_their_card() {
        let mut board = Board::default();
        let (a, b) = (board.add(0.0, 0.0, note("a")).unwrap(), board.add(0.0, 0.0, note("b")).unwrap());
        assert!(board.link(line(a, b)));
        assert!(!board.link(line(b, a)) && !board.link(line(a, a)) && !board.link(line(a, 99)));
        board.link_mut(b, a).unwrap().label = "фейк".into();
        assert_eq!(board.links[0].label, "фейк");
        board.remove(a);
        assert!(board.links.is_empty());
    }

    #[test]
    fn an_old_single_board_file_is_read() {
        let folder = tempfile::tempdir().unwrap();
        let old = r#"{"cards":[{"id":1,"x":0.0,"y":0.0,"content":{"Note":{"text":"a"}}},{"id":2,"x":300.0,"y":0.0,"content":
            {"Message":{"chat":"c","author":"a","text":"t","sent_at_ms":1,"deleted":false,"source":{"service":"telegram","chat":"7","message":"message:1"}}}}],
            "links":[{"from":1,"to":2,"label":""}]}"#;
        std::fs::write(folder.path().join(FILE), old).unwrap();
        let mut boards = load(folder.path()).unwrap();
        assert_eq!((boards.len(), boards[0].cards.len(), boards[0].links.len()), (1, 2, 1));
        boards.push(Board { name: "Вторая".into(), ..Board::default() });
        let json = serde_json::to_vec(&serde_json::json!({ "boards": boards })).unwrap();
        std::fs::write(folder.path().join(FILE), json).unwrap();
        assert_eq!(load(folder.path()).unwrap(), boards);
        std::fs::write(folder.path().join(FILE), r#"{"boards":[]}"#).unwrap();
        assert!(load(folder.path()).is_err());
    }

    #[test]
    fn related_cards_are_joined_and_edits_are_kept() {
        let id = |remote: &str| EntityId { service: ServiceId("telegram".into()), remote: remote.into() };
        let message = |n: &str, text: &str, context| Content::Message {
            chat: "c".into(), author: "a".into(), text: text.into(), sent_at_ms: 1, deleted: false,
            source: Source::new(&id("-5"), Some(&id(n))), context, snapshot: None,
        };
        let mut board = Board::default();
        let first = board.add(0.0, 0.0, message("m1", "раз", Context { author: "7".into(), ..Context::default() })).unwrap();
        let reply = Context { author: "8".into(), reply_to: Some("m1".into()), ..Context::default() };
        let second = board.add(0.0, 0.0, message("m2", "два", reply)).unwrap();
        board.suggest_links(second);
        let person = Content::Person { name: "Оля".into(), about: String::new(), source: Source::new(&id("7"), None) };
        let person = board.add(0.0, 0.0, person).unwrap();
        board.suggest_links(person);
        let forward = Context { author: "8".into(), origin: Some("7".into()), ..Context::default() };
        let copy = board.add(0.0, 0.0, message("m3", "раз", forward)).unwrap();
        board.suggest_links(copy);
        let found: Vec<_> = board.links.iter().map(|link| (link.from, link.to, link.label.as_str(), link.confidence == Confidence::Guess)).collect();
        assert_eq!(found, [
            (second, first, "ответ", true), (first, person, "автор", true),
            (copy, first, "переслано", true), (copy, person, "переслано от", true),
        ]);

        assert!(!board.update_message(&id("m1"), "раз", 5, None));
        assert!(board.update_message(&id("m1"), "три", 5, None));
        let edits = |board: &Board| match &board.card(first).unwrap().content {
            Content::Message { text, context, .. } => (text.clone(), context.edits.clone()),
            _ => panic!(),
        };
        assert_eq!(edits(&board), ("три".into(), vec![(5, "раз".into())]));
        assert!(board.set_edits(&id("m1"), &[(2, "ноль".into()), (5, "раз".into())], None));
        assert!(!board.set_edits(&id("m1"), &[(2, "ноль".into())], None), "a shorter history is an older one");
        assert_eq!(edits(&board).1.len(), 2);
    }

    #[test]
    fn new_cards_do_not_cover_each_other() {
        let mut board = Board::default();
        for _ in 0..300 {
            board.add(5.0, 5.0, note("")).unwrap();
        }
        assert!(board.cards.iter().any(|card| (card.x, card.y) == (5.0, 5.0)));
        for (n, a) in board.cards.iter().enumerate() {
            assert!(board.cards[..n].iter().all(|b| (a.x - b.x).abs() >= 360.0 || (a.y - b.y).abs() >= 150.0));
        }
        let mut full = board.clone();
        full.cards.extend((board.cards.len()..MAX_CARDS).map(|n| Card { id: n as u64 + 1, ..board.cards[0].clone() }));
        assert!(full.check().is_ok() && full.add(5.0, 5.0, note("")).is_none(), "full");

        let mut board = Board::default();
        let wide = board.add(0.0, 0.0, note("")).unwrap();
        board.card_mut(wide).unwrap().width = Some(MAX_WIDTH);
        for _ in 0..50 {
            let id = board.add(700.0, 0.0, note("")).unwrap();
            let card = board.card(id).unwrap();
            assert!(card.x >= MAX_WIDTH || card.x <= -CARD_WIDTH || card.y.abs() >= 150.0);
        }
    }

    #[test]
    fn a_damaged_board_is_refused() {
        let mut board = Board::default();
        assert!(board.check().is_ok());
        let (a, b) = (board.add(0.0, 0.0, note("a")).unwrap(), board.add(0.0, 0.0, note("b")).unwrap());
        board.link(line(a, b));
        assert!(board.check().is_ok());
        let broken = |change: fn(&mut Board)| {
            let mut copy = board.clone();
            change(&mut copy);
            copy.check().is_err()
        };
        assert!(broken(|board| board.cards[0].id = board.cards[1].id));
        assert!(broken(|board| board.cards[0].x = f64::NAN));
        assert!(broken(|board| board.cards[0].x = 1e300));
        assert!(broken(|board| board.links[0].to = 99));
        assert!(broken(|board| board.zones.push(Zone { id: 1, x: 0.0, y: 0.0, width: f64::NAN, height: 9.0, title: String::new(), color: 0 })));
        assert!(board.clone().add_zone(f64::NAN, 0.0, 9.0, 9.0).is_none() && board.clone().add_zone(0.0, 0.0, 9.0, 9.0).is_some());
        assert!(broken(|board| { board.links.clear(); board.cards[0].id = u64::MAX }));
        assert!(broken(|board| board.cards[0].width = Some(f64::NAN)) && broken(|board| board.cards[0].width = Some(MAX_WIDTH + 1.0)));
        assert!(broken(|board| board.cards[0].content = Content::Entity { kind: Kind::Email, value: String::new(), about: String::new() }));
        for (asked, given) in [(1.0, MIN_WIDTH), (300.0, 300.0), (9999.0, MAX_WIDTH), (f64::NAN, MAX_WIDTH)] {
            board.resize(a, asked);
            assert!(board.card(a).unwrap().width() == given && board.check().is_ok());
        }
    }

    #[test]
    fn a_pinned_message_outlives_its_deletion() {
        let id = |remote: &str| EntityId { service: ServiceId("telegram".into()), remote: remote.into() };
        let (chat, message) = (id("7"), id("message:1"));
        let mut board = Board::default();
        let source = Source::new(&chat, Some(&message));
        assert_eq!((source.chat(), source.message()), (chat.clone(), Some(message.clone())));
        let content = Content::Message {
            chat: "Оля".into(), author: "Оля".into(), text: "я".repeat(MAX_TEXT + 5), sent_at_ms: 1, deleted: false, source, context: Context::default(), snapshot: None,
        };
        board.add(1.0, 2.0, content);
        assert!(!board.mark_deleted(&id("message:2"), None));
        assert!(board.clone().mark_deleted(&message, Some("5")), "the account of an old card is unknown");
        assert!(board.mark_deleted(&message, None));
        assert!(!board.mark_deleted(&message, None), "only once");
        let Content::Message { text, deleted, .. } = &board.cards[0].content else { panic!() };
        assert!(*deleted && text.chars().count() == MAX_TEXT);
        let json = serde_json::to_vec(&board).unwrap();
        assert_eq!(serde_json::from_slice::<Board>(&json).unwrap(), board);
    }

    fn id(remote: &str) -> EntityId {
        EntityId { service: ServiceId("telegram".into()), remote: remote.into() }
    }

    fn pinned(text: &str) -> Content {
        Content::Message {
            chat: "ab".into(), author: "c".into(), text: text.into(), sent_at_ms: 1, deleted: false,
            source: Source::new(&id("7"), Some(&id("m1"))), context: Context::default(), snapshot: None,
        }
    }

    #[test]
    fn a_file_with_guesses_is_read_and_a_newer_one_is_not() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(FILE);
        let card = |id: u64| format!(r#"{{"id":{id},"x":0.0,"y":0.0,"open":true,"color":1,"content":{{"Note":{{"text":"a"}}}}}}"#);
        let old = format!(
            r#"{{"boards":[{{"name":"","zones":[],"cards":[{},{},{}],"links":[
            {{"from":1,"to":2,"label":"","arrow":true,"guess":true,"color":0}},{{"from":2,"to":3,"label":"","guess":false}},{{"from":1,"to":3,"label":""}}]}}]}}"#,
            card(1), card(2), card(3),
        );
        std::fs::write(&path, &old).unwrap();
        let mut boards = load(folder.path()).unwrap();
        let sure: Vec<_> = boards[0].links.iter().map(|link| link.confidence).collect();
        assert_eq!(sure, [Confidence::Guess, Confidence::Fact, Confidence::Fact]);
        assert!(!boards[0].snap && boards[0].cards[0].role() == Role::Note && boards[0].cards[0].width() == OPEN_WIDTH);

        let board = &mut boards[0];
        board.links[1] = Link { confidence: Confidence::Likely, bold: true, evidence: Some(1), ..board.links[1].clone() };
        (board.cards[0].role, board.cards[0].width) = (Some(Role::Conclusion), Some(300.0));
        board.add(0.0, 0.0, pinned("раз"));
        board.update_message(&id("m1"), "два", 5, None);
        board.add_entity(0.0, 0.0, Kind::Email, "a@b.c");
        board.add(0.0, 0.0, Content::File { name: "f".into(), size: 1, image: true, blob: "b".into(), account: "9".into() });
        board.add(0.0, 0.0, Content::Person { name: "О".into(), about: String::new(), source: Source::of(Some("9"), &id("7"), None) });
        // `save` needs an open vault, which a unit test has not: the same bytes without it.
        check(&boards).unwrap();
        std::fs::write(&path, serde_json::json!({ "version": VERSION, "boards": boards }).to_string()).unwrap();
        let read = load(folder.path()).unwrap();
        assert_eq!(read, boards);
        // Equality of sources forgives an unknown account.
        assert_eq!(read[0].cards.last().unwrap().content.source().unwrap().account.as_deref(), Some("9"));

        std::fs::write(&path, r#"{"version":4,"boards":[{"cards":[{"Unknown":1}],"links":[]}]}"#).unwrap();
        assert!(load(folder.path()).unwrap_err().to_string().contains("более новой"));
    }

    #[test]
    fn a_snapshot_survives_edits_and_shows_tampering() {
        let mut board = Board::default();
        let card = board.add(0.0, 0.0, pinned(&"я".repeat(MAX_TEXT + 5))).unwrap();
        let plain = board.add(0.0, 0.0, note("")).unwrap();
        assert_eq!((board.card(card).unwrap().intact(), board.card(plain).unwrap().intact()), (Some(true), None));
        for n in 0..25 {
            assert!(board.update_message(&id("m1"), &n.to_string(), n, None));
            if n == 10 {
                let earlier: Vec<_> = (0..40).map(|at| (at, "до".to_owned())).collect();
                assert!(board.set_edits(&id("m1"), &earlier, None));
            }
        }
        board.mark_deleted(&id("m1"), None);
        assert_eq!(board.card(card).unwrap().intact(), Some(true));

        let forged = |change: fn(&mut Content)| {
            let mut copy = board.card(card).unwrap().clone();
            change(&mut copy.content);
            copy.intact()
        };
        assert_eq!(forged(|content| if let Content::Message { sent_at_ms, .. } = content { *sent_at_ms = 2 }), Some(false));
        assert_eq!(forged(|content| if let Content::Message { snapshot: Some(kept), .. } = content { kept.text = Some("x".into()) }), Some(false));
        assert_eq!(forged(|content| if let Content::Message { chat, author, .. } = content { (*chat, *author) = ("a".into(), "bc".into()) }), Some(false));
        assert_eq!(forged(|content| if let Content::Message { snapshot, .. } = content { *snapshot = None }), None);
    }

    #[test]
    fn changes_mark_cards_of_the_same_account() {
        let mut board = Board::default();
        let message = board.add(0.0, 0.0, pinned("раз")).unwrap();
        let person = |account| Content::Person { name: "О".into(), about: String::new(), source: Source::of(account, &id("7"), None) };
        let (known, unknown) = (board.add(0.0, 0.0, person(Some("1"))).unwrap(), board.add(0.0, 0.0, person(None)).unwrap());
        assert!(board.person_changed(&id("7"), Some("2")) && !board.person_changed(&id("7"), Some("2")));
        let marked = |board: &Board| [message, known, unknown].map(|id| board.card(id).unwrap().changed);
        assert_eq!(marked(&board), [false, false, true]);
        assert!(board.person_changed(&id("7"), Some("1")));
        board.set_edits(&id("m1"), &[(1, "ноль".into())], None);
        assert!(!marked(&board)[0], "history from before the pin is no news");
        board.update_message(&id("m1"), "два", 5, None);
        assert_eq!(marked(&board), [true, true, true]);
        board.card_mut(message).unwrap().changed = false;
        assert!(board.mark_deleted(&id("m1"), None) && marked(&board)[0]);
    }

    #[test]
    fn a_part_is_pasted_whole_and_entities_stay_single() {
        let mut board = Board::default();
        let (a, b, c) = (board.add(0.0, 0.0, note("a")).unwrap(), board.add(0.0, 0.0, note("b")).unwrap(), board.add(0.0, 0.0, note("c")).unwrap());
        let (mail, new) = board.add_entity(0.0, 0.0, Kind::Email, "a@b.c").unwrap();
        assert!(new && board.add_entity(9.0, 9.0, Kind::Email, "a@b.c") == Some((mail, false)));
        assert!(board.add_entity(0.0, 0.0, Kind::Email, "").is_none());
        board.edit(mail, "Оля".into());
        assert!(matches!(&board.card(mail).unwrap().content, Content::Entity { value, about, .. } if value == "a@b.c" && about == "Оля"));
        board.link(Link { evidence: Some(mail), ..line(a, b) });
        board.link(Link { evidence: Some(c), ..line(a, mail) });
        board.link(line(b, c));

        let part = board.copy(&[a, b, mail]);
        assert_eq!((part.cards.len(), part.links.len()), (3, 2));
        let old = board.card(a).unwrap().x;
        let ids = board.paste(&part, 28.0, 0.0).unwrap();
        assert!(ids.len() == 3 && ids[2] == mail && board.cards.len() == 6 && board.check().is_ok());
        assert_eq!(board.card(ids[0]).unwrap().x, old + 28.0);
        assert_eq!(board.link_mut(ids[0], ids[1]).unwrap().evidence, Some(mail));
        assert_eq!(board.link_mut(ids[0], mail).unwrap().evidence, None, "its proof was not copied");
        board.remove(mail);
        assert!(board.links.iter().all(|link| link.evidence.is_none()));

        while board.cards.len() < MAX_CARDS - 1 {
            let id = board.next_id().unwrap();
            board.cards.push(Card { id, ..board.cards[0].clone() });
        }
        let before = board.clone();
        assert!(board.paste(&part, 0.0, 0.0).is_none() && board == before, "all or nothing");
    }

    #[test]
    fn a_message_of_another_account_is_left_alone() {
        let id = |remote: &str| EntityId { service: ServiceId("telegram".into()), remote: remote.into() };
        let (chat, message) = (id("7"), id("message:1"));
        let mut board = Board::default();
        let content = Content::Message {
            chat: "c".into(), author: "a".into(), text: "раз".into(), sent_at_ms: 1, deleted: false,
            source: Source::of(Some("5"), &chat, Some(&message)), context: Context::default(), snapshot: None,
        };
        board.add(0.0, 0.0, content).unwrap();
        assert!(!board.mark_deleted(&message, Some("6")) && !board.update_message(&message, "два", 2, Some("6")));
        assert!(board.update_message(&message, "два", 2, Some("5")) && board.mark_deleted(&message, None));
    }
}

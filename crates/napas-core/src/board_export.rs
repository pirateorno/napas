//! A board as a file for others: readable formats, and the `.napas` archive under its own password.
//! Nothing here touches the disk or the network. All text on a board is somebody else's: every
//! format escapes it, so an opened file neither runs nor loads anything.
//!
//! `.napas` = magic | salt | Argon2 m/t/p | nonce | XChaCha20-Poly1305(JSON). The header is the
//! AEAD's associated data, as in `vault.bin`.
use std::{
    collections::{HashMap, HashSet},
    io,
};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::board::{Board, Card, Confidence, Content, Link, MAX_BOARDS, MAX_CARDS, MAX_TEXT, Zone};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format { Markdown, Html, GraphMl, Json, Csv }

const HIDDEN: &str = "[скрыто]";
/// Shorter ones would cut ordinary words.
const MIN_HIDDEN: usize = 5;
/// By `Card::color`, on white.
const COLORS: [&str; 6] = ["#c8ccd2", "#d63c3c", "#b87400", "#238a4b", "#3b7de0", "#7b4fd0"];

const MAGIC: &[u8; 12] = b"NAPAS-BOARD1";
const SALT: usize = 16;
const NONCE: usize = 24;
const HEADER: usize = MAGIC.len() + SALT + 12;
/// The same as the vault's.
pub(crate) const COST: [u32; 3] = [64 * 1024, 3, 1];
pub(crate) const MAX_ARCHIVE: usize = 32 * 1024 * 1024;
/// Characters of a name, a title or a label.
const MAX_NAME: usize = 256;
/// Bytes of an entity's value and earlier texts of a message, as the board has them.
const MAX_VALUE: usize = 2048;
const MAX_EDITS: usize = 20;
/// A service no account has. Ids of private messages repeat between accounts, so with the real one
/// an imported card would follow somebody else's message.
const IMPORTED: &str = "imported";

#[derive(Serialize, Deserialize)]
struct Archive<'a, B> {
    format: &'a str,
    version: u32,
    boards: B,
}

const JSON_FORMAT: &str = "napas-board";
const JSON_VERSION: u32 = 1;

/// The board as text in `format`, called `name`. `censor` hides the owner's ids, the folders of
/// this computer's user and proxies; names and texts of other people stay.
pub fn export(board: &Board, name: &str, format: Format, censor: bool) -> String {
    let mut board = board.clone();
    board.name = name.to_owned();
    let mut boards = vec![board];
    if censor {
        hide_owner(&mut boards, &places());
    }
    let board = &boards[0];
    match format {
        Format::Markdown => markdown(board),
        Format::Html => html(board),
        Format::GraphMl => graphml(board),
        Format::Csv => csv(board),
        Format::Json => {
            let archive = Archive { format: JSON_FORMAT, version: JSON_VERSION, boards: &boards };
            let json = serde_json::to_string_pretty(&archive).expect("a board is plain data");
            // Only strings can hold them, and there an escape means the same character.
            json.chars().fold(String::with_capacity(json.len()), |mut out, c| {
                if turns(c) { out.push_str(&format!("\\u{:04x}", c as u32)) } else { out.push(c) }
                out
            })
        }
    }
}

/// An archive of `boards`, always censored. It opens with `password` alone, on any computer.
pub fn seal(boards: &[Board], password: &[u8]) -> io::Result<Vec<u8>> {
    let mut boards = boards.to_vec();
    hide_owner(&mut boards, &places());
    // By the rules of `open`, or an archive could be made that nobody can open.
    accept(&mut boards)?;
    seal_at(COST, &boards, password)
}

fn seal_at(cost: [u32; 3], boards: &[Board], password: &[u8]) -> io::Result<Vec<u8>> {
    let archive = Archive { format: JSON_FORMAT, version: JSON_VERSION, boards };
    let plain = Zeroizing::new(serde_json::to_vec(&archive).map_err(io::Error::other)?);
    lock(MAGIC, cost, &plain, password)
}

/// A `.napas` file of the kind `magic` names.
pub(crate) fn lock(magic: &[u8; 12], cost: [u32; 3], plain: &[u8], password: &[u8]) -> io::Result<Vec<u8>> {
    if password.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "нужен пароль"));
    }
    if HEADER + NONCE + plain.len() + 16 > MAX_ARCHIVE {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "данные слишком велики для архива"));
    }
    let (mut salt, mut nonce) = ([0; SALT], [0; NONCE]);
    getrandom::fill(&mut salt).map_err(io::Error::other)?;
    getrandom::fill(&mut nonce).map_err(io::Error::other)?;
    let mut bytes = Vec::with_capacity(HEADER + NONCE + plain.len() + 16);
    bytes.extend_from_slice(magic);
    bytes.extend_from_slice(&salt);
    cost.iter().for_each(|value| bytes.extend_from_slice(&value.to_le_bytes()));
    let sealed = XChaCha20Poly1305::new(derive(password, &salt, cost)?.as_ref().into())
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: plain, aad: &bytes })
        .map_err(|_| io::Error::other("encrypt"))?;
    bytes.extend_from_slice(&nonce);
    bytes.extend_from_slice(&sealed);
    Ok(bytes)
}

/// The boards of an archive, checked and tied to no account. Slow: Argon2, and up to 1 GiB of
/// memory for a hostile file.
pub fn open(bytes: &[u8], password: &[u8]) -> io::Result<Vec<Board>> {
    let plain = unlock(MAGIC, bytes, password)?;
    let archive: Archive<Vec<Board>> = serde_json::from_slice(&plain).map_err(|_| damaged("архив повреждён или сделан более новой версией Napas"))?;
    if archive.format != JSON_FORMAT || archive.version != JSON_VERSION {
        return Err(damaged("архив сделан другой версией Napas"));
    }
    let mut boards = archive.boards;
    accept(&mut boards)?;
    Ok(boards)
}

/// What `lock` put into a file of this kind.
pub(crate) fn unlock(magic: &[u8; 12], bytes: &[u8], password: &[u8]) -> io::Result<Zeroizing<Vec<u8>>> {
    if bytes.len() > MAX_ARCHIVE {
        return Err(damaged("архив слишком большой"));
    }
    if bytes.len() < HEADER + NONCE + 16 || !bytes.starts_with(magic) {
        return Err(damaged("это не архив Napas, или он другого вида"));
    }
    let (header, rest) = bytes.split_at(HEADER);
    let (nonce, sealed) = rest.split_at(NONCE);
    let (salt, costs) = header[MAGIC.len()..].split_at(SALT);
    let mut cost = [0; 3];
    for (value, chunk) in cost.iter_mut().zip(costs.chunks_exact(4)) {
        *value = u32::from_le_bytes(chunk.try_into().unwrap());
    }
    // The vault's bounds: a hostile header must not exhaust RAM or CPU.
    if cost[0] > 1024 * 1024 || cost[1] > 16 || cost[2] > 16 {
        return Err(damaged("архив повреждён"));
    }
    let plain = XChaCha20Poly1305::new(derive(password, salt, cost)?.as_ref().into())
        .decrypt(XNonce::from_slice(nonce), Payload { msg: sealed, aad: header })
        .map_err(|_| damaged("неверный пароль, или архив повреждён"))?;
    Ok(Zeroizing::new(plain))
}

fn damaged(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

fn derive(password: &[u8], salt: &[u8], [m, t, p]: [u32; 3]) -> io::Result<Zeroizing<[u8; 32]>> {
    let params = Params::new(m, t, p, Some(32)).map_err(|_| damaged("архив повреждён"))?;
    let mut key = Zeroizing::new([0; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password, salt, &mut key[..])
        .map_err(|_| damaged("архив повреждён"))?;
    Ok(key)
}

/// Refuses boards that would harm this Napas and cuts what ties the others to real accounts.
fn accept(boards: &mut [Board]) -> io::Result<()> {
    if !(1..=MAX_BOARDS).contains(&boards.len()) {
        return Err(damaged("в архиве неверное число досок"));
    }
    for board in boards.iter_mut() {
        let mut pairs = HashSet::new();
        let mut zones = HashSet::new();
        let color = |color: u8| usize::from(color) < COLORS.len();
        let sound = board.links.len() <= 4 * MAX_CARDS
            && board.links.iter().all(|link| color(link.color) && pairs.insert((link.from.min(link.to), link.from.max(link.to))))
            && board.zones.iter().all(|zone| color(zone.color) && zones.insert(zone.id))
            && board.cards.iter().all(|card| color(card.color) && times(&card.content));
        if !sound {
            return Err(damaged("доска в архиве повреждена"));
        }
        let cards: HashSet<_> = board.cards.iter().map(|card| card.id).collect();
        for link in &mut board.links {
            link.evidence = link.evidence.filter(|id| cards.contains(id));
        }
        texts(board, clip);
        for card in &mut board.cards {
            card.changed = false;
            match &mut card.content {
                Content::Message { source, context, snapshot, .. } => {
                    // Its hash covers the ids that go away here.
                    *snapshot = None;
                    context.edits.truncate(MAX_EDITS);
                    let ids = [Some(&mut source.chat), source.message.as_mut(), Some(&mut context.author), context.origin.as_mut(), context.reply_to.as_mut()];
                    ids.into_iter().flatten().for_each(|id| clip(id, MAX_NAME));
                    (source.service, source.account) = (IMPORTED.into(), None);
                }
                Content::Person { source, .. } => {
                    clip(&mut source.chat, MAX_NAME);
                    (source.service, source.account, source.message) = (IMPORTED.into(), None, None);
                }
                // The bytes are not in the file.
                Content::File { blob, account, .. } => (*blob, *account) = Default::default(),
                Content::Entity { value, .. } => value.truncate(value.floor_char_boundary(MAX_VALUE)),
                Content::Note { .. } => {}
            }
        }
    }
    crate::board::check(boards)
}

/// Whether every time in it can be shown.
fn times(content: &Content) -> bool {
    let Content::Message { sent_at_ms, context, .. } = content else { return true };
    context.edits.iter().map(|(at, _)| at).chain([sent_at_ms]).all(|at| jiff::Timestamp::from_millisecond(*at).is_ok())
}

fn clip(text: &mut String, limit: usize) {
    if let Some((end, _)) = text.char_indices().nth(limit) {
        text.truncate(end);
    }
}

/// Every text on the board, with how many characters it may have.
fn texts(board: &mut Board, mut each: impl FnMut(&mut String, usize)) {
    each(&mut board.name, MAX_NAME);
    board.links.iter_mut().for_each(|link| each(&mut link.label, MAX_NAME));
    board.zones.iter_mut().for_each(|zone| each(&mut zone.title, MAX_NAME));
    for card in &mut board.cards {
        match &mut card.content {
            Content::Note { text } => each(text, MAX_TEXT),
            Content::Message { chat, author, text, context, .. } => {
                each(chat, MAX_NAME);
                each(author, MAX_NAME);
                each(text, MAX_TEXT);
                each(&mut context.forwarded, MAX_TEXT);
                each(&mut context.reply, MAX_TEXT);
                context.edits.iter_mut().for_each(|(_, text)| each(text, MAX_TEXT));
            }
            Content::Person { name, about, .. } => {
                each(name, MAX_NAME);
                each(about, MAX_TEXT);
            }
            Content::Entity { value, about, .. } => {
                each(value, MAX_TEXT);
                each(about, MAX_TEXT);
            }
            Content::File { name, .. } => each(name, MAX_NAME),
        }
    }
}

/// Folders that name this computer's user. The usual profile is inside them.
fn places() -> Vec<String> {
    ["NAPAS_PROFILE_DIR", "LOCALAPPDATA", "APPDATA", "USERPROFILE", "HOME"].iter().filter_map(|name| std::env::var(name).ok()).collect()
}

fn slash(c: char) -> bool {
    matches!(c, '/' | '\\')
}

/// Takes the owner out of the boards: ids become names made for this export (equal ids get equal
/// ones, so relations survive), and own ids, `places` and proxies in texts become `HIDDEN`.
/// shortcut: own @username, phone and a proxy's bare address are not known here; pass them in when the UI can.
fn hide_owner(boards: &mut [Board], places: &[String]) {
    let mut own = HashSet::new();
    let mut names = HashSet::new();
    for content in boards.iter().flat_map(|board| &board.cards).map(|card| &card.content) {
        match content {
            Content::File { account, .. } => own.extend((!account.is_empty()).then(|| account.clone())),
            content => own.extend(content.source().and_then(|source| source.account.clone())),
        }
    }
    let (mut peers, mut messages) = (HashMap::new(), HashMap::new());
    for content in boards.iter_mut().flat_map(|board| &mut board.cards).map(|card| &mut card.content) {
        match content {
            Content::Message { author, source, context, snapshot, .. } => {
                if own.contains(&context.author) {
                    names.insert(std::mem::replace(author, "Я".into()));
                }
                if context.origin.as_ref().is_some_and(|origin| own.contains(origin)) {
                    context.forwarded = "Переслано от: Я".into();
                }
                for id in [Some(&mut source.chat), Some(&mut context.author), context.origin.as_mut()].into_iter().flatten() {
                    alias(&mut peers, 'p', &source.service, id);
                }
                for id in [source.message.as_mut(), context.reply_to.as_mut()].into_iter().flatten() {
                    alias(&mut messages, 'm', &source.service, id);
                }
                source.account = None;
                // Its hash covers the real ids: they could be guessed from it.
                *snapshot = None;
            }
            Content::Person { name, source, .. } => {
                if own.contains(&source.chat) {
                    names.insert(std::mem::replace(name, "Я".into()));
                }
                alias(&mut peers, 'p', &source.service, &mut source.chat);
                source.account = None;
            }
            Content::File { blob, account, .. } => (*blob, *account) = Default::default(),
            Content::Note { .. } | Content::Entity { .. } => {}
        }
    }
    for content in boards.iter_mut().flat_map(|board| &mut board.cards).map(|card| &mut card.content) {
        if let Content::Message { context, .. } = content
            && let Some(rest) = names.iter().find_map(|name| context.reply.strip_prefix(name.as_str())?.strip_prefix(": "))
        {
            context.reply = format!("Я: {rest}");
        }
    }
    let secrets = needles(own.iter().chain(places));
    boards.iter_mut().for_each(|board| texts(board, |text, _| *text = hide(text, &secrets)));
}

fn alias(known: &mut HashMap<(String, String), String>, letter: char, service: &str, id: &mut String) {
    if !id.is_empty() {
        let new = format!("{letter}{}", known.len() + 1);
        id.clone_from(known.entry((service.to_owned(), id.clone())).or_insert(new));
    }
}

/// What to look for, longest first, with single slashes.
fn needles<'a>(secrets: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut needles: Vec<String> = secrets
        .map(|secret| {
            let mut last = ' ';
            let single = |c: &char| !(slash(std::mem::replace(&mut last, *c)) && slash(*c));
            secret.trim().trim_end_matches(slash).chars().filter(single).collect()
        })
        .filter(|secret: &String| secret.chars().count() >= MIN_HIDDEN)
        .collect();
    needles.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    needles
}

fn hide(text: &str, needles: &[String]) -> String {
    let mut clean = String::with_capacity(text.len());
    for word in text.split_inclusive(char::is_whitespace) {
        let bare = word.trim_end();
        clean.push_str(if proxy(bare) { HIDDEN } else { bare });
        clean.push_str(&word[bare.len()..]);
    }
    let mut out = String::with_capacity(clean.len());
    let mut rest = clean.as_str();
    while let Some(c) = rest.chars().next() {
        if let Some(end) = needles.iter().find_map(|needle| matched(rest, needle)) {
            out.push_str(HIDDEN);
            rest = &rest[end..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// Where `needle` ends if `text` starts with it. Case does not matter, nor which slashes and how
/// many: a path is often copied from code or a log.
fn matched(text: &str, needle: &str) -> Option<usize> {
    let mut chars = text.char_indices().peekable();
    for want in needle.chars() {
        let (_, c) = chars.next()?;
        if slash(want) && slash(c) {
            while chars.next_if(|(_, c)| slash(*c)).is_some() {}
        } else if c != want && !c.to_lowercase().eq(want.to_lowercase()) {
            return None;
        }
    }
    Some(chars.peek().map_or(text.len(), |(at, _)| *at))
}

/// Whether the word is a proxy's address or a link with a login in it.
fn proxy(word: &str) -> bool {
    let word = word.to_lowercase();
    let links = ["socks://", "socks4://", "socks4a://", "socks5://", "socks5h://", "tg://proxy", "tg://socks", "t.me/proxy?", "t.me/socks?", "telegram.me/proxy?", "telegram.me/socks?"];
    if links.iter().any(|link| word.contains(link)) {
        return true;
    }
    let (link, rest) = word.split_once("://").map_or((false, word.as_str()), |(_, rest)| (true, rest));
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let port = |text: &str| text.starts_with(|c: char| c.is_ascii_digit());
    if let Some((login, host)) = host.rsplit_once('@') {
        return link || login.contains(':') && host.rsplit_once(':').is_some_and(|(_, end)| port(end));
    }
    // host:port:login:password
    let parts: Vec<_> = host.split(':').collect();
    !link && parts.len() == 4 && parts[0].contains('.') && port(parts[1])
}

/// Characters that reorder the text after them, so that it reads as something else.
fn turns(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// UTC: the local time would tell where the owner is.
fn time(at_ms: i64) -> String {
    jiff::Timestamp::from_millisecond(at_ms).map(|at| at.strftime("%Y-%m-%d %H:%M UTC").to_string()).unwrap_or_default()
}

/// What a card says, for the formats people read.
struct Shown<'a> {
    kind: &'static str,
    title: &'a str,
    text: &'a str,
    details: Vec<(&'static str, String)>,
    edits: &'a [(i64, String)],
}

fn shown(card: &Card) -> Shown<'_> {
    let mut details = vec![("Роль", card.role().title().to_owned())];
    let mut edits: &[_] = &[];
    let (kind, title, text) = match &card.content {
        Content::Note { text } => ("Заметка", "", text.as_str()),
        Content::Message { chat, author, text, sent_at_ms, deleted, context, .. } => {
            details.extend([("Чат", chat.clone()), ("Отправлено", time(*sent_at_ms))]);
            details.extend(deleted.then(|| ("Удалено", "да".to_owned())));
            details.extend([("Пересылка", context.forwarded.clone()), ("Ответ на", context.reply.clone())]);
            edits = &context.edits;
            ("Сообщение", author.as_str(), text.as_str())
        }
        Content::Person { name, about, .. } => ("Человек или чат", name.as_str(), about.as_str()),
        Content::Entity { kind, value, about } => (kind.title(), value.as_str(), about.as_str()),
        Content::File { name, size, .. } => {
            details.push(("Размер", format!("{size} Б")));
            ("Файл", name.as_str(), "")
        }
    };
    details.retain(|(_, value)| !value.is_empty());
    Shown { kind, title, text, details, edits }
}

impl Shown<'_> {
    /// The details and earlier texts in one string, for tables.
    fn notes(&self) -> String {
        let details = self.details.iter().map(|(label, value)| format!("{label}: {value}"));
        details.chain(self.edits.iter().map(|(at, text)| format!("До правки {}: {text}", time(*at)))).collect::<Vec<_>>().join("\n")
    }
}

/// Cards from top to bottom, and the number each gets in the document.
fn reading(board: &Board) -> (Vec<&Card>, HashMap<u64, usize>) {
    let mut cards: Vec<_> = board.cards.iter().collect();
    cards.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    let numbers = cards.iter().enumerate().map(|(n, card)| (card.id, n + 1)).collect();
    (cards, numbers)
}

/// A link in words; `escape` is for its label.
fn sentence(link: &Link, numbers: &HashMap<u64, usize>, escape: fn(&str) -> String) -> String {
    let number = |id: u64| numbers.get(&id).copied().unwrap_or_default();
    let mut text = format!("{} {} {}", number(link.from), if link.arrow { "→" } else { "—" }, number(link.to));
    if !link.label.is_empty() {
        text += &format!(": {}", escape(&link.label));
    }
    if link.confidence != Confidence::Fact {
        text += &format!(" ({})", link.confidence.title().to_lowercase());
    }
    if let Some(id) = link.evidence {
        text += &format!(", основание: {}", number(id));
    }
    text
}

/// The numbers of the cards that start inside the zone.
fn inside(zone: &Zone, cards: &[&Card]) -> String {
    let within = |card: &Card| (zone.x..=zone.x + zone.width).contains(&card.x) && (zone.y..=zone.y + zone.height).contains(&card.y);
    cards.iter().enumerate().filter(|(_, card)| within(card)).map(|(n, _)| (n + 1).to_string()).collect::<Vec<_>>().join(", ")
}

/// Escaping all punctuation is valid Markdown and leaves no image, link, HTML or heading.
fn md(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.trim().chars() {
        match c {
            '\n' => out.push_str("\\\n"),
            '\t' => out.push(' '),
            c if c.is_control() || turns(c) => {}
            c => {
                if c.is_ascii_punctuation() {
                    out.push('\\');
                }
                out.push(c);
            }
        }
    }
    out
}

fn md_line(text: &str) -> String {
    md(&text.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn title(board: &Board) -> &str {
    if board.name.trim().is_empty() { "Доска" } else { &board.name }
}

fn markdown(board: &Board) -> String {
    let (cards, numbers) = reading(board);
    let mut out = format!("# {}\n", md_line(title(board)));
    for (n, card) in cards.iter().enumerate() {
        let shown = shown(card);
        out += &format!("\n## {}\\. {}", n + 1, shown.kind);
        if !shown.title.is_empty() {
            out += &format!(": {}", md_line(shown.title));
        }
        out += "\n\n";
        for (label, value) in &shown.details {
            out += &format!("- {label}: {}\n", md_line(value));
        }
        if !shown.text.trim().is_empty() {
            out += &format!("\n{}\n", md(shown.text));
        }
        for (at, text) in shown.edits {
            out += &format!("\nДо правки {}:\n\n{}\n", time(*at), md(text));
        }
    }
    if !board.links.is_empty() {
        out += "\n## Связи\n\n";
        board.links.iter().for_each(|link| out += &format!("- {}\n", sentence(link, &numbers, md_line)));
    }
    if !board.zones.is_empty() {
        out += "\n## Области\n\n";
        board.zones.iter().for_each(|zone| out += &format!("- {}: {}\n", md_line(&zone.title), inside(zone, &cards)));
    }
    out
}

/// For HTML and XML, in text and in quoted attributes. Characters XML forbids would make the file
/// unreadable, so they go.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\t' | '\n' => out.push(c),
            '\u{fffe}' | '\u{ffff}' => {}
            c if c.is_control() || turns(c) => {}
            c => out.push(c),
        }
    }
    out
}

fn html(board: &Board) -> String {
    let (cards, numbers) = reading(board);
    let name = escape(title(board));
    let mut out = format!(
        "<!DOCTYPE html>\n<html lang=\"ru\"><head>\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">\
         <meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>{name}</title>\n<style>\
         body{{font:16px/1.5 system-ui,sans-serif;max-width:760px;margin:32px auto;padding:0 16px;color:#1c1e21;background:#fff}}\
         section{{border:1px solid #dde0e4;border-left-width:4px;border-radius:8px;padding:12px 16px;margin:12px 0}}\
         h1,h2,p{{overflow-wrap:anywhere}}h2{{font-size:17px;margin:0 0 4px}}\
         p{{white-space:pre-wrap;margin:8px 0}}small{{display:block;color:#5c6370;overflow-wrap:anywhere}}\
         </style></head><body>\n<h1 dir=\"auto\">{name}</h1>\n"
    );
    for (n, card) in cards.iter().enumerate() {
        let shown = shown(card);
        let color = COLORS.get(usize::from(card.color)).unwrap_or(&COLORS[0]);
        let colon = if shown.title.is_empty() { "" } else { ": " };
        out += &format!("<section style=\"border-left-color:{color}\"><h2>{}. {}{colon}<bdi>{}</bdi></h2>", n + 1, shown.kind, escape(shown.title));
        for (label, value) in &shown.details {
            out += &format!("<small>{label}: <bdi>{}</bdi></small>", escape(value));
        }
        if !shown.text.is_empty() {
            out += &format!("<p dir=\"auto\">{}</p>", escape(shown.text));
        }
        if !shown.edits.is_empty() {
            out += &format!("<details><summary>До правок: {}</summary>", shown.edits.len());
            for (at, text) in shown.edits {
                out += &format!("<small>{}</small><p dir=\"auto\">{}</p>", time(*at), escape(text));
            }
            out += "</details>";
        }
        out += "</section>\n";
    }
    if !board.links.is_empty() {
        out += "<h2>Связи</h2><ul>";
        board.links.iter().for_each(|link| out += &format!("<li>{}</li>", sentence(link, &numbers, escape)));
        out += "</ul>\n";
    }
    if !board.zones.is_empty() {
        out += "<h2>Области</h2><ul>";
        board.zones.iter().for_each(|zone| out += &format!("<li><bdi>{}</bdi>: {}</li>", escape(&zone.title), inside(zone, &cards)));
        out += "</ul>\n";
    }
    out + "</body></html>\n"
}

/// Ids a program can join cards by: chat, message, author, origin, what it answers.
fn ids(card: &Card) -> [&str; 5] {
    let source = card.content.source();
    let context = if let Content::Message { context, .. } = &card.content { Some(context) } else { None };
    [
        source.map(|source| source.chat.as_str()),
        source.and_then(|source| source.message.as_deref()),
        context.map(|context| context.author.as_str()),
        context.and_then(|context| context.origin.as_deref()),
        context.and_then(|context| context.reply_to.as_deref()),
    ]
    .map(Option::unwrap_or_default)
}

fn graphml(board: &Board) -> String {
    const NODE: [&str; 9] = ["kind", "title", "text", "details", "chat", "message", "author", "origin", "reply_to"];
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<graphml xmlns=\"http://graphml.graphdrawing.org/xmlns\">\n");
    let nodes = NODE.iter().map(|name| ("node", *name, "string"));
    let places = ["x", "y", "color"].map(|name| ("node", name, "double"));
    let edges = ["label", "confidence", "evidence"].map(|name| ("edge", name, "string"));
    for (of, name, kind) in nodes.chain(places).chain(edges) {
        out += &format!("<key id=\"{name}\" for=\"{of}\" attr.name=\"{name}\" attr.type=\"{kind}\"/>\n");
    }
    let data = |name: &str, value: &str| if value.is_empty() { String::new() } else { format!("<data key=\"{name}\">{}</data>", escape(value)) };
    out += &format!("<graph edgedefault=\"undirected\"><desc>{}</desc>\n", escape(title(board)));
    for card in &board.cards {
        let shown = shown(card);
        out += &format!("<node id=\"n{}\">", card.id);
        let notes = shown.notes();
        for (name, value) in NODE.iter().zip([shown.kind, shown.title, shown.text, &notes].into_iter().chain(ids(card))) {
            out += &data(name, value);
        }
        out += &format!("<data key=\"x\">{}</data><data key=\"y\">{}</data><data key=\"color\">{}</data></node>\n", card.x, card.y, card.color);
    }
    for link in &board.links {
        out += &format!("<edge source=\"n{}\" target=\"n{}\" directed=\"{}\">", link.from, link.to, link.arrow);
        out += &data("label", &link.label);
        out += &data("confidence", link.confidence.title());
        out += &link.evidence.map(|id| data("evidence", &format!("n{id}"))).unwrap_or_default();
        out += "</edge>\n";
    }
    out + "</graph>\n</graphml>\n"
}

/// A quoted field. One that a spreadsheet would run as a formula starts with an apostrophe.
fn field(text: &str) -> String {
    let text: String = text.chars().filter(|c| *c != '\0' && !turns(*c)).collect();
    let blank = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '\u{200b}' | '\u{feff}');
    let formula = text.trim_start_matches(blank).starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠']);
    let guard = if formula || text.starts_with(['\t', '\r', '\n']) { "'" } else { "" };
    format!("\"{guard}{}\"", text.replace('"', "\"\""))
}

/// Cards, links and zones in one table: a second file could be overwritten unseen.
fn csv(board: &Board) -> String {
    // The mark makes Excel read UTF-8.
    let mut out = String::from("\u{feff}\"row\",\"id\",\"from\",\"to\",\"x\",\"y\",\"width\",\"height\",\"color\",\"type\",\"title\",\"text\",\"details\",\"chat\",\"message\",\"author\",\"origin\",\"reply_to\"\r\n");
    let mut row = |numbers: [String; 9], words: [&str; 9]| {
        // The numbers are ours, and may be negative: no guard.
        let numbers = numbers.iter().map(|value| format!("\"{value}\""));
        out += &numbers.chain(words.iter().map(|text| field(text))).collect::<Vec<_>>().join(",");
        out += "\r\n";
    };
    let none = String::new;
    for card in &board.cards {
        let (shown, [chat, message, author, origin, reply_to]) = (shown(card), ids(card));
        let place = ["card".into(), card.id.to_string(), none(), none(), card.x.to_string(), card.y.to_string(), card.width().to_string(), none(), card.color.to_string()];
        row(place, [shown.kind, shown.title, shown.text, &shown.notes(), chat, message, author, origin, reply_to]);
    }
    for link in &board.links {
        let ends = ["link".into(), none(), link.from.to_string(), link.to.to_string(), none(), none(), none(), none(), link.color.to_string()];
        let kind = if link.arrow { "Стрелка" } else { "Линия" };
        let evidence = link.evidence.map(|id| format!("; основание: {id}")).unwrap_or_default();
        row(ends, [kind, &link.label, "", &format!("{}{evidence}", link.confidence.title()), "", "", "", "", ""]);
    }
    for zone in &board.zones {
        let place = [zone.x, zone.y, zone.width, zone.height].map(|value| value.to_string());
        let [x, y, width, height] = place;
        row(["zone".into(), zone.id.to_string(), none(), none(), x, y, width, height, zone.color.to_string()], ["Область", &zone.title, "", "", "", "", "", "", ""]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Context, Source};

    /// The least Argon2 takes, so a test can open hundreds of files.
    const CHEAP: [u32; 3] = [8, 1, 1];
    const OWNER: &str = "777000111";

    fn source(chat: &str, message: Option<&str>) -> Source {
        Source { service: "telegram".into(), chat: chat.into(), message: message.map(Into::into), account: Some(OWNER.into()) }
    }

    fn message(author: &str, id: &str, text: &str) -> Content {
        let context = Context { author: id.into(), reply: "Владелец: да".into(), reply_to: Some("message:5".into()), ..Context::default() };
        let source = source("4242424242", Some("message:5"));
        Content::Message { chat: "Чат".into(), author: author.into(), text: text.into(), sent_at_ms: 0, deleted: false, source, context, snapshot: None }
    }

    fn board(texts: &[&str]) -> Board {
        let mut board = Board::default();
        for text in texts {
            board.add(0.0, 0.0, Content::Note { text: (*text).into() }).unwrap();
        }
        board
    }

    #[test]
    fn hostile_text_stays_text_in_every_format() {
        let evil = "<script>alert(1)</script> ![x](http://evil/a.png) \"&'\u{0}\u{202e}\n# head";
        let mut board = board(&[evil, "=1+1", " \u{200b}@SUM(1)", "\tx", "＝1"]);
        board.add(0.0, 0.0, Content::Person { name: evil.into(), about: evil.into(), source: source("1", None) }).unwrap();
        board.link(Link { from: 1, to: 2, label: evil.into(), arrow: true, ..Link::default() });
        board.add_zone(0.0, 0.0, 200.0, 200.0).unwrap();
        board.zones[0].title = evil.into();

        for format in [Format::Markdown, Format::Html, Format::GraphMl, Format::Json, Format::Csv] {
            for censor in [false, true] {
                let text = export(&board, evil, format, censor);
                assert!(!text.contains(['\0', '\u{202e}']), "{format:?}");
                if matches!(format, Format::Html | Format::GraphMl) {
                    assert!(!text.contains("<script") && !text.contains("\"&'"), "{format:?}");
                    assert!(text.contains("&lt;script&gt;") && text.contains("&quot;&amp;&#39;"));
                }
            }
        }
        let text = export(&board, evil, Format::Html, false);
        assert!(text.contains("default-src 'none'") && !text.contains("href=") && !text.contains("src="));
        let text = export(&board, evil, Format::Markdown, false);
        assert!(text.contains(r"\!\[x\]\(http\:\/\/evil\/a\.png\)") && text.contains("\\\n\\# head"));
        assert!(!text.replace("\\<", "").contains('<') && !text.contains("\n# head"));
        let text = export(&board, evil, Format::Csv, false);
        for guarded in ["\"'=1+1\"", "\"' \u{200b}@SUM(1)\"", "\"'\tx\"", "\"'＝1\""] {
            assert!(text.contains(guarded), "{guarded:?}");
        }
        let text = export(&board, evil, Format::Json, false);
        let read: Archive<Vec<Board>> = serde_json::from_str(&text).unwrap();
        assert_eq!((read.boards[0].cards.as_slice(), read.boards[0].name.as_str()), (board.cards.as_slice(), evil));
    }

    #[test]
    fn the_owner_is_hidden() {
        let needles = needles([OWNER.to_owned(), r"C:\Users\Ivan P\".to_owned(), "abc".to_owned()].iter());
        for (text, clean) in [
            (r"a c:/users/ivan p/x", "a [скрыто]/x"),
            (r"C:\\Users\\Ivan P\\x abc", r"[скрыто]\\x abc"),
            ("id=777000111.", "id=[скрыто]."),
            ("via socks5://u:p@1.2.3.4:1080, ok", "via [скрыто] ok"),
            ("u:p@host.example:1080\nx", "[скрыто]\nx"),
            ("1.2.3.4:1080:login:pass", "[скрыто]"),
            ("https://t.me/proxy?server=a&port=1&secret=b", "[скрыто]"),
            ("me@example.org 10:20:30 https://medium.com/@me/1", "me@example.org 10:20:30 https://medium.com/@me/1"),
        ] {
            assert_eq!(hide(text, &needles), clean);
        }

        let mut board = board(&[&format!("мой id {OWNER}")]);
        board.add(0.0, 0.0, message("Владелец", OWNER, "привет")).unwrap();
        board.add(0.0, 0.0, message("Анна", "5555555555", "ответ")).unwrap();
        board.add(0.0, 0.0, Content::Person { name: "Анна".into(), about: String::new(), source: source("5555555555", None) }).unwrap();
        for format in [Format::Markdown, Format::Html, Format::GraphMl, Format::Json, Format::Csv] {
            let text = export(&board, "Дело", format, true);
            for secret in [OWNER, "4242424242", "5555555555", "message:5", "Владелец"] {
                assert!(!text.contains(secret), "{secret} in {format:?}");
            }
            assert!(text.contains("Анна"));
        }
        assert!(export(&board, "Дело", Format::Json, false).contains(OWNER));

        let mut boards = [board];
        hide_owner(&mut boards, &[]);
        let ids: Vec<_> = boards[0].cards.iter().map(ids).collect();
        assert_eq!(ids[2][2], ids[3][0], "the author is still the person's card");
        assert_eq!(ids[1][1], ids[1][4], "and an answer still finds its message");
    }

    #[test]
    fn an_archive_opens_only_whole_and_with_its_password() {
        let mut board = board(&["секрет"]);
        board.add(0.0, 0.0, message("Анна", "5555555555", "текст")).unwrap();
        board.add(0.0, 0.0, Content::File { name: "a.png".into(), size: 3, image: true, blob: "b".into(), account: OWNER.into() }).unwrap();
        board.link(Link { from: 1, to: 2, evidence: Some(3), ..Link::default() });
        let bytes = seal(&[board], b"pw").unwrap();
        let boards = open(&bytes, b"pw").unwrap();
        assert_eq!((boards[0].cards.len(), boards[0].links[0].evidence), (3, Some(3)));
        let source = boards[0].cards[1].content.source().unwrap();
        assert!(source.service == IMPORTED && source.account.is_none() && source.chat != "4242424242");
        assert!(matches!(&boards[0].cards[2].content, Content::File { blob, account, .. } if blob.is_empty() && account.is_empty()));
        assert!(seal(&boards, b"").is_err() && seal(&[], b"pw").is_err());

        let bytes = seal_at(CHEAP, &boards, b"pw").unwrap();
        assert_eq!(open(&bytes, b"pw").unwrap(), boards);
        assert!(open(&bytes, b"pW").is_err() && open(&bytes, b"").is_err());
        for end in (0..bytes.len()).step_by(7).chain([bytes.len() - 1]) {
            assert!(open(&bytes[..end], b"pw").is_err(), "cut at {end}");
        }
        // Not the costs: a flipped bit there can ask for a gigabyte.
        for at in (0..HEADER - 12).chain(HEADER..bytes.len()) {
            let mut bytes = bytes.clone();
            bytes[at] ^= 1;
            assert!(open(&bytes, b"pw").is_err(), "byte {at}");
        }
        for (at, cost) in [(12, u32::MAX), (12, 0), (12, 16), (8, 0), (8, 17), (8, 2), (4, 0), (4, 17)] {
            let mut bytes = bytes.clone();
            bytes[HEADER - at..HEADER - at + 4].copy_from_slice(&cost.to_le_bytes());
            assert!(open(&bytes, b"pw").is_err(), "cost {cost} at -{at}");
        }
        assert!(open(&vec![0; MAX_ARCHIVE + 1], b"pw").is_err());
    }

    #[test]
    fn a_hostile_board_with_the_right_password_is_refused() {
        let good = || {
            let mut board = board(&["a", "b"]);
            board.link(Link { from: 1, to: 2, ..Link::default() });
            board
        };
        let breaks: [fn(&mut Board); 7] = [
            |board| board.cards[1].id = 1,
            |board| board.cards[0].x = 1e9,
            |board| board.cards[0].color = 200,
            |board| board.links[0].to = 99,
            |board| board.links.push(Link { from: 2, to: 1, ..Link::default() }),
            |board| board.cards[0].width = Some(1e9),
            |board| {
                let Content::Message { sent_at_ms, .. } = &mut board.cards[2].content else { unreachable!() };
                *sent_at_ms = i64::MAX;
            },
        ];
        for (n, spoil) in breaks.iter().enumerate() {
            let mut board = good();
            board.add(0.0, 0.0, message("Анна", "5", "c")).unwrap();
            assert!(open(&seal_at(CHEAP, &[board.clone()], b"pw").unwrap(), b"pw").is_ok());
            spoil(&mut board);
            assert!(open(&seal_at(CHEAP, &[board], b"pw").unwrap(), b"pw").is_err(), "{n}");
        }
        let many = vec![good(); MAX_BOARDS + 1];
        assert!(open(&seal_at(CHEAP, &many, b"pw").unwrap(), b"pw").is_err());

        let mut long = good();
        long.links[0].label = "я".repeat(100_000);
        long.links[0].evidence = Some(77);
        let long = open(&seal_at(CHEAP, &[long], b"pw").unwrap(), b"pw").unwrap();
        assert_eq!((long[0].links[0].label.chars().count(), long[0].links[0].evidence), (MAX_NAME, None));
    }
}

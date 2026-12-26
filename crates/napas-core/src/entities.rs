//! Finds wallets, contacts, links, hashes and coordinates in plain text. Values never go to logs:
//! a 64-digit hash may be a private key.

use crate::links;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::ops::Range;
use url::{Host, Url};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Kind {
    Btc, Eth, Sol, Ton, Trc20, Email, Phone, Url, Domain, Ip, Username, Invite, Hash, Coordinates,
    Ltc, Doge, Dash, Zec, Bch, Xmr, Xrp, Ada,
    /// Only made by hand, never found in a text.
    Person, Place, Other,
}

impl Kind {
    pub fn title(self) -> &'static str {
        match self {
            Kind::Btc => "Bitcoin",
            Kind::Eth => "Ethereum",
            Kind::Sol => "Solana",
            Kind::Ton => "TON",
            Kind::Trc20 => "TRON (TRC20)",
            Kind::Email => "Почта",
            Kind::Phone => "Телефон",
            Kind::Url => "Ссылка",
            Kind::Domain => "Домен",
            Kind::Ip => "IP-адрес",
            Kind::Username => "Имя пользователя",
            Kind::Invite => "Приглашение",
            Kind::Hash => "Хэш",
            Kind::Coordinates => "Координаты",
            Kind::Ltc => "Litecoin",
            Kind::Doge => "Dogecoin",
            Kind::Dash => "Dash",
            Kind::Zec => "Zcash",
            Kind::Bch => "Bitcoin Cash",
            Kind::Xmr => "Monero",
            Kind::Xrp => "XRP",
            Kind::Ada => "Cardano",
            Kind::Person => "Человек",
            Kind::Place => "Место",
            Kind::Other => "Другое",
        }
    }

    /// Any text will do: there is nothing to check it against.
    pub fn free(self) -> bool {
        matches!(self, Kind::Person | Kind::Place | Kind::Other)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entity {
    pub kind: Kind,
    /// Normal form: equal for every spelling of the same thing.
    pub value: String,
    /// Bytes of the input it was read from; always on char boundaries.
    pub range: Range<usize>,
    /// A checksum passed or the syntax is unmistakable. `false`: it only looks like one.
    pub sure: bool,
}

/// Longest text read: 16 000 characters (`board::MAX_TEXT`) of up to 4 bytes.
const MAX_BYTES: usize = 64_000;
const MAX_FOUND: usize = 500;
const MAX_URL: usize = 2048;
const SPACES: [char; 2] = [' ', '\u{a0}'];

/// Everything found, by position. Repeats stay. Only a link overlaps others: its host and the
/// addresses inside it are given too.
pub fn extract(text: &str) -> Vec<Entity> {
    let cut = text.floor_char_boundary(MAX_BYTES);
    let forced = cut < text.len();
    let text = &text[..cut];
    let mut found = Vec::new();
    let mut at = 0;
    while at < text.len() && found.len() < MAX_FOUND {
        let (before, rest) = text.split_at(at);
        let run = rest.find(|c: char| !word(c)).unwrap_or(rest.len());
        let step = run.max(rest.chars().next().map_or(1, char::len_utf8));
        if before.ends_with(word) {
            at += step;
            continue;
        }
        let len = if let Some(len) = link(rest, at, &mut found) {
            len
        } else if let Some((len, kind, value, sure)) = single(before, rest) {
            found.push(Entity { kind, value, range: at..at + len, sure });
            len
        } else {
            domain(before, rest, &mut found).unwrap_or(step)
        };
        at += len;
    }
    // What touches a forced cut may be half of something else.
    found.retain(|entity| !forced || entity.range.end < cut);
    found.truncate(MAX_FOUND);
    found
}

/// The whole trimmed text as one entity.
pub fn parse(text: &str) -> Option<Entity> {
    let whole = text.trim();
    if whole.len() > MAX_URL {
        return None;
    }
    let mut entity = extract(whole).into_iter().find(|entity| entity.range == (0..whole.len()))?;
    let start = text.len() - text.trim_start().len();
    entity.range = start..start + whole.len();
    Some(entity)
}

/// Length in bytes, kind, normal form, sure.
type Hit = (usize, Kind, String, bool);

fn single(before: &str, rest: &str) -> Option<Hit> {
    email(before, rest)
        .or_else(|| username(rest))
        .or_else(|| wallet(before, rest))
        .or_else(|| ip(before, rest))
        .or_else(|| coordinates(before, rest))
        .or_else(|| phone(before, rest))
}

// ---- Characters ----

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn ends(tail: &str) -> bool {
    !tail.starts_with(word)
}

fn digits(text: &str) -> usize {
    text.bytes().take_while(u8::is_ascii_digit).count()
}

fn starts_with_digit(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_digit())
}

/// The last character and the one before it.
fn back(before: &str) -> (Option<char>, Option<char>) {
    let mut chars = before.chars().rev();
    (chars.next(), chars.next())
}

/// The text goes on from a word through one of `marks`: this is the tail of something longer.
fn glued(before: &str, marks: &str) -> bool {
    matches!(back(before), (Some(mark), Some(prior)) if marks.contains(mark) && word(prior))
}

fn is_hex(text: &str) -> bool {
    text.bytes().all(|b| b.is_ascii_hexdigit())
}

// ---- Links ----

const TELEGRAM_HOSTS: [&str; 5] = ["t.me", "telegram.me", "telegram.dog", "www.t.me", "www.telegram.me"];

/// t.me paths that are not usernames; the same list as in napas-telegram `client/links.rs`.
const RESERVED: [&str; 20] = [
    "addemoji", "addlist", "addstickers", "addtheme", "auth", "bg", "boost", "confirmphone", "contact", "giftcode",
    "invoice", "iv", "login", "m", "nft", "proxy", "setlanguage", "share", "socks", "stars_topup",
];

/// shortcut: a fixed TLD list, extend it when a real domain is missed.
const ZONES: [&str; 41] = [
    "com", "net", "org", "ph", "edu", "gov", "info", "biz", "io", "dev", "app", "gg", "xyz", "online", "site", "store", "shop",
    "tech", "club", "ru", "ua", "su", "by", "kz", "uk", "eu", "de", "fr", "cz", "lt", "lv", "ee", "nl", "ch", "ca", "jp",
    "cn", "tv", "рф", "укр", "dog",
];
/// Also words or file extensions: only with `www.` or a path.
const WORD_ZONES: [&str; 16] =
    ["me", "to", "it", "is", "in", "so", "rs", "md", "sh", "py", "zip", "mov", "pl", "cc", "ps", "ai"];

fn starts(text: &str, prefix: &str) -> bool {
    text.as_bytes().get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
}

/// End of a link, before its trailing punctuation is trimmed.
fn token(text: &str) -> usize {
    text.find(|c: char| c.is_whitespace() || "<>\"«»|`".contains(c)).unwrap_or(text.len())
}

fn trimmed(mut raw: &str) -> &str {
    let pairs = [('(', ')'), ('[', ']'), ('{', '}')];
    let mut extra = pairs.map(|(open, close)| raw.matches(close).count().saturating_sub(raw.matches(open).count()));
    while let Some(last) = raw.chars().next_back() {
        if let Some(pair) = pairs.iter().position(|(_, close)| *close == last) {
            if extra[pair] == 0 {
                break;
            }
            extra[pair] -= 1;
        } else if !".,;:!?…'”’*".contains(last) {
            break;
        }
        raw = &raw[..raw.len() - last.len_utf8()];
    }
    raw
}

/// A bad or endless link is consumed whole, or `http://http://…` would be read again from every part.
fn link(rest: &str, at: usize, found: &mut Vec<Entity>) -> Option<usize> {
    let scheme = ["http://", "https://", "tg://", "geo:"].into_iter().find(|scheme| starts(rest, scheme))?;
    let end = token(rest);
    if end > MAX_URL {
        return Some(end);
    }
    let raw = trimmed(&rest[..end]);
    let good = if scheme == "geo:" {
        let value = geo(raw.get(scheme.len()..).unwrap_or(""));
        let good = value.is_some();
        found.extend(value.map(|value| Entity { kind: Kind::Coordinates, value, range: at..at + raw.len(), sure: true }));
        good
    } else {
        from_url(raw, at, raw, found)
    };
    Some(if good { raw.len() } else { end })
}

fn geo(text: &str) -> Option<String> {
    let mut parts = text.split([',', ';', '?']).map(|part| {
        // `f64` would also read "inf" and "1e5".
        part.parse::<f64>().ok().filter(|_| part.bytes().all(|b| b.is_ascii_digit() || b == b'.' || b == b'-'))
    });
    point(parts.next()??, parts.next()??)
}

/// `full` is `raw` with a scheme in front if it had none.
fn from_url(raw: &str, at: usize, full: &str, found: &mut Vec<Entity>) -> bool {
    let Ok(url) = Url::parse(full) else { return false };
    let range = at..at + raw.len();
    let entity = |kind, value: String| Entity { kind, value, range: range.clone(), sure: true };
    if url.scheme() == "tg" {
        let query = |name: &str| url.query_pairs().find(|(key, _)| key == name).map(|(_, value)| value.into_owned());
        found.extend(match url.host_str() {
            Some("resolve") => query("domain")
                .filter(|name| valid_username(name))
                .map(|name| entity(Kind::Username, name.to_ascii_lowercase())),
            Some("join") => query("invite").filter(|hash| valid_invite(hash)).map(|hash| entity(Kind::Invite, hash)),
            _ => None,
        });
        return true;
    }
    let host = match url.host() {
        Some(Host::Domain(name)) => name.contains('.').then(|| entity(Kind::Domain, bare(name))),
        Some(Host::Ipv4(ip)) => Some(entity(Kind::Ip, ip.to_string())),
        Some(Host::Ipv6(ip)) => Some(entity(Kind::Ip, ipv6(ip))),
        None => return false,
    };
    // A password must not become an entity.
    if !url.username().is_empty() || url.password().is_some() {
        found.extend(host);
        return true;
    }
    let link = || entity(Kind::Url, links::clean(full));
    let segments: Vec<&str> = url.path().split('/').filter(|part| !part.is_empty()).collect();
    if let Some(first) = segments.first()
        && url.host_str().is_some_and(|host| TELEGRAM_HOSTS.contains(&host))
    {
        let invite = first.strip_prefix('+').or_else(|| segments.get(1).copied().filter(|_| *first == "joinchat"));
        if let Some(hash) = invite {
            found.push(if first.starts_with('+') && (8..=15).contains(&hash.len()) && digits(hash) == hash.len() {
                entity(Kind::Phone, format!("+{hash}"))
            } else if valid_invite(hash) {
                entity(Kind::Invite, hash.to_owned())
            } else {
                link()
            });
            return true;
        }
        let name = usize::from(*first == "s" && segments.len() > 1);
        let lower = segments[name].to_ascii_lowercase();
        if RESERVED.contains(&lower.as_str()) || !valid_username(&lower) {
            found.push(link());
        } else {
            found.push(entity(Kind::Username, lower));
            if segments.len() > name + 1 {
                found.push(link());
            }
        }
        return true;
    }
    if !segments.is_empty() || url.query().is_some() || url.fragment().is_some() {
        found.push(link());
    }
    found.extend(host);

    // Addresses and points inside the link: whole parts of its path and query only.
    let solana = matches!(url.host_str(), Some("solscan.io" | "explorer.solana.com" | "solana.fm"));
    let added = full.len() - raw.len();
    let after_scheme = full.find("://").map_or(0, |at| at + 3);
    let Some(path) = full[after_scheme..].find(['/', '?', '#']) else { return true };
    let mut next = after_scheme + path;
    for part in full[next..].split(['/', '?', '&', '=', '#']) {
        let start = next;
        next += part.len() + 1;
        let body = part.strip_prefix('@').unwrap_or(part);
        let start = at + start + (part.len() - body.len()) - added;
        // Maps add the zoom: `50.4501,30.5234,17z`.
        let body = body.match_indices(',').nth(1).map_or(body, |(second, _)| &body[..second]);
        let hit = wallet("", body).or_else(|| coordinates("", body)).filter(|hit| hit.0 == body.len());
        if let Some((len, kind, value, sure)) = hit {
            found.push(Entity { kind, value, range: start..start + len, sure: sure || (kind == Kind::Sol && solana) });
        }
    }
    true
}

fn valid_username(name: &str) -> bool {
    (4..=32).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn valid_invite(hash: &str) -> bool {
    (10..=64).contains(&hash.len()) && hash.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A host without `www.` and the final dot.
fn bare(host: &str) -> String {
    let host = host.strip_suffix('.').unwrap_or(host);
    host.strip_prefix("www.").filter(|name| name.contains('.')).unwrap_or(host).to_owned()
}

/// A dotted name at the start of `rest`, without final dots.
fn host_name(rest: &str) -> Option<&str> {
    let mut end = 0;
    for (at, c) in rest.char_indices() {
        if at > 253 {
            return None;
        }
        if !(c.is_alphanumeric() || c == '-' || c == '.') {
            break;
        }
        end = at + c.len_utf8();
    }
    let name = rest[..end].trim_end_matches(['.', '-']);
    let good = |label: &str| {
        !label.is_empty() && label.chars().count() <= 63 && !label.starts_with('-') && !label.ends_with('-')
    };
    (ends(&rest[end..]) && name.contains('.') && name.split('.').all(good)).then_some(name)
}

/// Lowercase and punycode.
fn normal_host(name: &str) -> Option<String> {
    links::host(&format!("https://{name}/"))
}

fn domain(before: &str, rest: &str, found: &mut Vec<Entity>) -> Option<usize> {
    if glued(before, ".-@/\\") {
        return None;
    }
    let name = host_name(rest)?;
    let labels: Vec<&str> = name.split('.').collect();
    let zone = *labels.last()?;
    let after = &rest[name.len()..];
    let port = after.strip_prefix(':').map(digits).filter(|len| (1..=5).contains(len)).map_or(0, |len| len + 1);
    let path = after[port..]
        .strip_prefix('/')
        .is_some_and(|path| path.starts_with(|c: char| c.is_alphanumeric() || "+@_?#%~-".contains(c)));
    let www = labels.len() > 2 && labels[0].eq_ignore_ascii_case("www");
    let known = ZONES.contains(&zone) || ((www || path) && WORD_ZONES.contains(&zone));
    // `com.example.app` is a package name.
    let package = labels.len() > 2 && ["com", "org", "net", "io"].contains(&labels[0]);
    if !known || package || after.starts_with('@') {
        return None;
    }
    if path {
        let end = token(rest);
        if end > MAX_URL {
            return Some(end);
        }
        let raw = trimmed(&rest[..end]);
        return from_url(raw, before.len(), &format!("https://{raw}"), found).then_some(raw.len());
    }
    let range = before.len()..before.len() + name.len();
    found.push(Entity { kind: Kind::Domain, value: bare(&normal_host(name)?), range, sure: www });
    Some(name.len())
}

// ---- Contacts ----

fn email(before: &str, rest: &str) -> Option<Hit> {
    if glued(before, ".%+-") {
        return None;
    }
    let len = rest.bytes().take(65).take_while(|b| b.is_ascii_alphanumeric() || b"._%+-".contains(b)).count();
    let local = &rest[..len];
    if !(1..=64).contains(&len) || local.starts_with('.') || local.ends_with('.') || local.contains("..") {
        return None;
    }
    let name = host_name(rest[len..].strip_prefix('@')?)?;
    let zone = name.rsplit('.').next()?.to_lowercase();
    let end = len + 1 + name.len();
    // `git@github.com:user/repo`
    let remote = rest[end..].strip_prefix(':').is_some_and(|tail| tail.starts_with(|c: char| !c.is_whitespace()));
    if remote
        || !(zone.starts_with("xn--") || (zone.chars().count() > 1 && zone.chars().all(char::is_alphabetic)))
        || ["png", "jpg", "jpeg", "webp", "gif", "svg"].contains(&zone.as_str())
    {
        return None;
    }
    Some((end, Kind::Email, format!("{}@{}", local.to_ascii_lowercase(), normal_host(name)?), true))
}

fn username(rest: &str) -> Option<Hit> {
    let body = rest.strip_prefix('@')?;
    let len = body.bytes().take(33).take_while(|b| b.is_ascii_alphanumeric() || *b == b'_').count();
    let (name, tail) = body.split_at(len);
    let name = name.to_ascii_lowercase();
    // `@angular.core`
    let dotted = tail.strip_prefix('.').is_some_and(|tail| tail.starts_with(|c: char| c.is_ascii_alphabetic()));
    if !valid_username(&name) || !ends(tail) || dotted || ["everyone", "here", "channel"].contains(&name.as_str()) {
        return None;
    }
    Some((len + 1, Kind::Username, name, false))
}

fn phone(before: &str, rest: &str) -> Option<Hit> {
    struct Group<'a> {
        text: &'a str,
        end: usize,
        total: usize,
        closed: bool,
    }
    const MOBILE: [&str; 15] =
        ["39", "50", "63", "66", "67", "68", "73", "77", "91", "92", "93", "94", "95", "96", "97"];
    const UNITS: [&str; 10] = ["грн", "руб", "usd", "usdt", "шт", "кг", "км", "uah", "rub", "eur"];

    let plus = usize::from(rest.starts_with('+'));
    if plus == 0 && !rest.starts_with(['(', '0', '3', '7', '8']) {
        return None;
    }
    let (last, prior) = back(before);
    let after_digit = prior.is_some_and(|c| c.is_ascii_digit());
    if plus == 0
        && match last {
            Some('.' | ',' | '/' | ':') => after_digit,
            Some('-') => prior.is_some_and(|c| c.is_ascii_alphanumeric()),
            _ => false,
        }
    {
        return None;
    }
    let body = &rest[plus..];
    let mut groups: Vec<Group> = Vec::new();
    let mut number = String::new();
    let (mut at, mut open, mut used) = (0, false, false);
    while number.len() < 20 {
        let gap: usize = body[at..].chars().take(3).take_while(|c| " \u{a0}-.()".contains(*c)).map(char::len_utf8).sum();
        let gap_text = body[at..at + gap].replace('\u{a0}', " ");
        let allowed = if groups.is_empty() {
            matches!(gap_text.as_str(), "" | "(")
        } else {
            matches!(gap_text.as_str(), " " | "-" | "." | "(" | " (" | ")" | ") " | ")-")
        };
        let (opens, closes) = (gap_text.contains('('), gap_text.contains(')'));
        let len = digits(&body[at + gap..]);
        if !allowed || (opens && used) || (closes && !open) || !(1..=15).contains(&len) {
            break;
        }
        open = opens || (open && !closes);
        used |= opens;
        let text = &body[at + gap..at + gap + len];
        number.push_str(text);
        at += gap + len;
        groups.push(Group { text, end: at, total: number.len(), closed: !open });
    }

    let second = number.as_bytes().get(1).copied().unwrap_or(b'0');
    let need = if number.starts_with("380") {
        Some(12)
    } else if plus == 1 {
        match number.as_bytes().first()? {
            b'0' => return None,
            b'1' if second < b'2' => return None,
            b'1' | b'7' => Some(11),
            _ => None,
        }
    } else if number.starts_with("89") || number.starts_with("79") {
        Some(11)
    } else if number.starts_with('0') && number.get(1..3).is_some_and(|code| MOBILE.contains(&code) || code == "98" || code == "99") {
        Some(10)
    } else {
        return None;
    };
    let pick = match need {
        Some(need) => groups.iter().position(|group| group.closed && group.total == need)?,
        None => groups.iter().rposition(|group| group.closed && (8..=15).contains(&group.total))?,
    };
    let end = groups[pick].end;
    let tail = &body[end..];
    if plus == 0 {
        // Several groups must be the whole run, or the tail of a card number would match.
        let part = pick + 1 != groups.len() || (last.is_some_and(|c| SPACES.contains(&c)) && after_digit);
        if (pick > 0 && part) || tail.strip_prefix(['-', '.']).is_some_and(starts_with_digit) {
            return None;
        }
    }
    let next = tail.strip_prefix(SPACES).unwrap_or(tail);
    let unit: String = next.chars().take(8).take_while(|c| word(*c)).flat_map(char::to_lowercase).collect();
    let money = next.starts_with(['₴', '₽', '$', '€']) || UNITS.contains(&unit.as_str());
    let round = pick > 0 && groups[1..=pick].iter().all(|group| group.text == "000");
    if !ends(tail) || money || round {
        return None;
    }
    let number = &number[..groups[pick].total];
    let value = match number.as_bytes()[0] {
        b'0' => format!("+38{number}"),
        b'8' if plus == 0 => format!("+7{}", &number[1..]),
        _ => format!("+{number}"),
    };
    Some((plus + end, Kind::Phone, value, plus == 1))
}

// ---- Wallets and hashes ----

fn wallet(before: &str, rest: &str) -> Option<Hit> {
    for chain in ["0:", "-1:"] {
        if let Some(body) = rest.strip_prefix(chain)
            && let Some(account) = body.get(..64)
            && is_hex(account)
            && ends(&body[64..])
        {
            return Some((chain.len() + 64, Kind::Ton, format!("{chain}{}", account.to_ascii_lowercase()), true));
        }
    }
    if let Some(value) = rest.get(..48).and_then(ton)
        && ends(&rest[48..])
    {
        return Some((48, Kind::Ton, value, true));
    }
    const CASH: &str = "bitcoincash:";
    let named = if starts(rest, CASH) { CASH.len() } else { 0 };
    if let Some(body) = rest.get(named..named + 42)
        && ends(&rest[named + 42..])
        && cash(body)
    {
        return Some((named + 42, Kind::Bch, format!("{CASH}{}", body.to_ascii_lowercase()), true));
    }
    let len = rest.find(|c: char| !word(c)).unwrap_or(rest.len());
    let (text, tail) = rest.split_at(len);
    if !(25..=110).contains(&len) || !text.is_ascii() {
        return None;
    }
    // shortcut: EIP-55 is not checked, add keccak when a mistyped address must be flagged.
    let hex = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"));
    if hex.is_some_and(|hex| hex.len() == 40 && is_hex(hex)) {
        return Some((len, Kind::Eth, text.to_ascii_lowercase(), true));
    }
    for (prefix, kind) in [("bc", Kind::Btc), ("ltc", Kind::Ltc)] {
        if segwit(text, prefix) {
            return Some((len, kind, text.to_ascii_lowercase(), true));
        }
    }
    if ["addr", "stake"].iter().any(|prefix| bech32(text, prefix).is_some_and(|(sum, _)| sum == 1)) {
        return Some((len, Kind::Ada, text.to_ascii_lowercase(), true));
    }
    // shortcut: Monero's own checksum is not checked, add keccak when a mistyped address must be flagged.
    if matches!((len, text.as_bytes()[0]), (95, b'4' | b'8') | (106, b'4'))
        && matches!(text.as_bytes()[1], b'0'..=b'9' | b'A' | b'B')
        && text.chars().all(|c| BASE58.contains(c))
    {
        return Some((len, Kind::Xmr, text.to_owned(), false));
    }
    if text.starts_with('r')
        && len <= 35
        && let Some(bytes) = base58(text, "rpshnaf39wBUDNEGHJKLM4PQRST7VWXYZ2bcdeCg65jkm8oFqi1tuvAxyz")
        && bytes.len() == 25
        && bytes[0] == 0
        && checked(&bytes)
    {
        return Some((len, Kind::Xrp, text.to_owned(), true));
    }
    if len <= 44
        && let Some(bytes) = base58(text, BASE58)
    {
        if checked(&bytes) {
            // An old Litecoin address that starts with 3 cannot be told from a Bitcoin one.
            let kind = match (bytes.len(), bytes[0], bytes[1]) {
                (25, 0x00 | 0x05, _) => Some(Kind::Btc),
                (25, 0x41, _) => Some(Kind::Trc20),
                (25, 0x30 | 0x32, _) => Some(Kind::Ltc),
                (25, 0x1e | 0x16, _) => Some(Kind::Doge),
                (25, 0x4c | 0x10, _) => Some(Kind::Dash),
                (26, 0x1c, 0xb8 | 0xbd) => Some(Kind::Zec),
                _ => None,
            };
            if let Some(kind) = kind {
                return Some((len, kind, text.to_owned(), true));
            }
        }
        // No checksum here: a transaction or a token looks the same, and parts of JWTs come close.
        let mixed = text.contains(|c: char| c.is_ascii_digit())
            && text.contains(|c: char| c.is_ascii_lowercase())
            && text.contains(|c: char| c.is_ascii_uppercase());
        if bytes.len() == 32 && mixed && !glued(before, ".-+/=") && !tail.starts_with(['-', '+', '=']) {
            return Some((len, Kind::Sol, text.to_owned(), false));
        }
    }
    let hash = hex.filter(|hex| hex.len() == 64).unwrap_or(text);
    let good = matches!(hash.len(), 32 | 64)
        && is_hex(hash)
        && hash.contains(|c: char| c.is_ascii_digit())
        && hash.contains(|c: char| c.is_ascii_alphabetic())
        && !before.ends_with('-')
        && !tail.starts_with('-');
    good.then(|| (len, Kind::Hash, hash.to_ascii_lowercase(), false))
}

const BASE58: &str = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

/// Ends with the start of its own double SHA-256.
fn checked(bytes: &[u8]) -> bool {
    bytes.len() > 4 && {
        let (body, sum) = bytes.split_at(bytes.len() - 4);
        Sha256::digest(Sha256::digest(body)).starts_with(sum)
    }
}

/// At most 44 characters come here, so the quadratic loop is bounded.
fn base58(text: &str, alphabet: &str) -> Option<Vec<u8>> {
    let mut bytes: Vec<u8> = Vec::new(); // little-endian
    for ch in text.chars() {
        let mut carry = alphabet.find(ch)?;
        for byte in &mut bytes {
            carry += usize::from(*byte) * 58;
            *byte = carry as u8;
            carry >>= 8;
        }
        while carry > 0 {
            bytes.push(carry as u8);
            carry >>= 8;
        }
    }
    bytes.extend(text.chars().take_while(|ch| alphabet.starts_with(*ch)).map(|_| 0));
    bytes.reverse();
    Some(bytes)
}

/// Five bits a character; None for a foreign character or mixed case.
fn five_bits(text: &str) -> Option<Vec<u8>> {
    if text.contains(|c: char| c.is_ascii_uppercase()) && text.contains(|c: char| c.is_ascii_lowercase()) {
        return None;
    }
    text.chars().map(|c| "qpzry9x8gf2tvdw0s3jn54khce6mua7l".find(c.to_ascii_lowercase()).map(|value| value as u8)).collect()
}

/// The checksum (1 is right for bech32) and the data of `prefix1data`.
fn bech32(text: &str, prefix: &str) -> Option<(u32, Vec<u8>)> {
    if !starts(text, prefix) || text.as_bytes().get(prefix.len()) != Some(&b'1') {
        return None;
    }
    let upper = text.contains(|c: char| c.is_ascii_uppercase());
    let lower = text.contains(|c: char| c.is_ascii_lowercase());
    let data = five_bits(&text[prefix.len() + 1..]).filter(|data| data.len() > 7 && upper != lower)?;
    let head = prefix.bytes().map(|b| b >> 5).chain([0]).chain(prefix.bytes().map(|b| b & 31));
    Some((polymod(head.chain(data.iter().copied())), data))
}

/// A Bitcoin Cash address without its prefix.
fn cash(text: &str) -> bool {
    const GENERATOR: [u64; 5] = [0x98_f2bc_8e61, 0x79_b76d_99e2, 0xf3_3e5f_b3c4, 0xae_2eab_e2a8, 0x1e_4f43_e470];
    let Some(data) = five_bits(text).filter(|_| text.starts_with(['q', 'p', 'Q', 'P'])) else { return false };
    let sum = b"bitcoincash".iter().map(|b| b & 31).chain([0]).chain(data).fold(1_u64, |sum, value| {
        let next = ((sum & 0x07_ffff_ffff) << 5) ^ u64::from(value);
        GENERATOR.iter().enumerate().fold(next, |next, (bit, part)| if (sum >> (35 + bit)) & 1 == 1 { next ^ part } else { next })
    });
    sum == 1
}

fn segwit(text: &str, prefix: &str) -> bool {
    let Some((sum, data)) = bech32(text, prefix) else { return false };
    let program = &data[1..data.len() - 6];
    let (size, spare) = (program.len() * 5 / 8, program.len() * 5 % 8);
    let padding = program[program.len() - 1] & ((1 << spare.min(5)) - 1);
    let good = match data[0] {
        0 => sum == 1 && matches!(size, 20 | 32),
        1..=16 => sum == 0x2bc8_30a3 && (2..=40).contains(&size),
        _ => false,
    };
    good && spare < 5 && padding == 0
}

fn polymod(values: impl Iterator<Item = u8>) -> u32 {
    const GENERATOR: [u32; 5] = [0x3b6a_57b2, 0x2650_8e6d, 0x1ea1_19fa, 0x3d42_33dd, 0x2a14_62b3];
    values.fold(1, |sum, value| {
        let next = ((sum & 0x01ff_ffff) << 5) ^ u32::from(value);
        GENERATOR.iter().enumerate().fold(next, |next, (bit, part)| if (sum >> (25 + bit)) & 1 == 1 { next ^ *part } else { next })
    })
}

/// The raw form of a friendly TON address (48 characters of either base64).
fn ton(text: &str) -> Option<String> {
    if !text.starts_with(['E', 'U']) {
        return None;
    }
    let mut bytes = Vec::with_capacity(36);
    for four in text.as_bytes().chunks(4) {
        let mut bits = 0_u32;
        for byte in four {
            let value = match *byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' | b'-' => 62,
                b'/' | b'_' => 63,
                _ => return None,
            };
            bits = (bits << 6) | u32::from(value);
        }
        bytes.extend_from_slice(&bits.to_be_bytes()[1..]);
    }
    let chain = match (bytes[0], bytes[1]) {
        (0x11 | 0x51, 0x00) => "0:",
        (0x11 | 0x51, 0xff) => "-1:",
        _ => return None,
    };
    let account: String = bytes[2..34].iter().map(|byte| format!("{byte:02x}")).collect();
    (crc16(&bytes[..34]).to_be_bytes() == bytes[34..]).then(|| format!("{chain}{account}"))
}

fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |crc: u16, byte| {
        (0..8).fold(crc ^ (u16::from(*byte) << 8), |crc, _| if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 })
    })
}

// ---- Network ----

fn ipv6(ip: Ipv6Addr) -> String {
    ip.to_ipv4_mapped().map_or_else(|| ip.to_string(), |ip| ip.to_string())
}

fn ip(before: &str, rest: &str) -> Option<Hit> {
    let (last, prior) = back(before);
    // The longest IPv6 is 45 characters.
    let len = rest.bytes().take(46).take_while(|b| b.is_ascii_hexdigit() || matches!(b, b':' | b'.')).count();
    let raw = &rest[..len];
    if len < 46 && ends(&rest[len..]) && raw.matches(':').count() > 1 {
        let raw = raw.trim_end_matches('.');
        let raw = raw.strip_suffix(':').filter(|short| !short.ends_with(':')).unwrap_or(raw);
        let tail = last == Some(':') && prior.is_some_and(|c| c.is_ascii_hexdigit());
        if !tail
            && raw.contains(|c: char| c.is_ascii_digit())
            && let Ok(ip) = raw.parse::<Ipv6Addr>()
        {
            return Some((raw.len(), Kind::Ip, ipv6(ip), true));
        }
    }

    let len = rest.bytes().take(17).take_while(|b| b.is_ascii_digit() || *b == b'.').count();
    let raw = rest[..len].trim_end_matches('.');
    if !ends(&rest[len..]) || (last == Some('.') && prior.is_some_and(|c| c.is_ascii_digit())) {
        return None;
    }
    let ip: Ipv4Addr = raw.parse().ok()?;
    let near: String = before.chars().rev().take(16).skip_while(|c| matches!(c, ' ' | '\u{a0}' | ':')).take_while(|c| word(*c)).collect();
    let near: String = near.chars().rev().flat_map(char::to_lowercase).collect();
    if ["v", "ver", "version", "build", "версия", "версии", "версія", "сборка", "збірка"].contains(&near.as_str()) {
        return None;
    }
    let sure = ip.octets().iter().any(|part| *part >= 32);
    Some((raw.len(), Kind::Ip, ip.to_string(), sure))
}

// ---- Coordinates ----

struct Number {
    value: f64,
    len: usize,
    decimals: usize,
    comma: bool,
}

/// Up to three digits and a fraction after a dot or a comma.
fn number(text: &str) -> Option<Number> {
    let sign = usize::from(text.starts_with(['-', '+']));
    let whole = digits(&text[sign..]);
    let mut len = sign + whole;
    let decimals = text[len..].strip_prefix(['.', ',']).map_or(0, digits);
    if !(1..=3).contains(&whole) || decimals > 15 {
        return None;
    }
    let comma = decimals > 0 && text[len..].starts_with(',');
    if decimals > 0 {
        len += 1 + decimals;
    }
    Some(Number { value: text[..len].replace(',', ".").parse().ok()?, len, decimals, comma })
}

fn point(lat: f64, lon: f64) -> Option<String> {
    let text = |value: f64| {
        let text = format!("{value:.5}");
        if text == "-0.00000" { "0.00000".to_owned() } else { text }
    };
    (lat.abs() <= 90.0 && lon.abs() <= 180.0).then(|| format!("{},{}", text(lat), text(lon)))
}

/// Spaces with at most one `,` or `;` among them: its length and that mark.
fn gap(text: &str) -> (usize, Option<char>) {
    let rest = text.trim_start_matches(SPACES);
    let mark = rest.chars().next().filter(|c| matches!(c, ',' | ';'));
    let rest = if mark.is_some() { rest[1..].trim_start_matches(SPACES) } else { rest };
    (text.len() - rest.len(), mark)
}

fn coordinates(before: &str, rest: &str) -> Option<Hit> {
    if glued(before, ".,-") {
        return None;
    }
    let lat = number(rest)?;
    if rest[lat.len..].starts_with('°') {
        let (lat, north, first) = angle(rest)?;
        let start = first + gap(&rest[first..]).0;
        let (lon, second_north, second) = angle(&rest[start..])?;
        let value = point(lat, lon).filter(|_| north && !second_north)?;
        return Some((start + second, Kind::Coordinates, value, true));
    }
    let (space, mark) = gap(&rest[lat.len..]);
    let start = lat.len + space;
    let lon = number(&rest[start..])?;
    if space == 0 || lat.decimals < 4 || lon.decimals < 4 || lat.comma != lon.comma || (lat.comma && mark == Some(',')) {
        return None;
    }
    let len = start + lon.len;
    let tail = &rest[len..];
    // A third number makes it a list of rates or sizes, whichever pair of it is read.
    let (more, next_mark) = gap(tail);
    let follows = more > 0
        && (next_mark.is_some() || mark.is_none())
        && starts_with_digit(tail[more..].trim_start_matches(['-', '+']));
    let head = before.trim_end_matches(SPACES);
    let head = head.strip_suffix([',', ';']).unwrap_or(head).trim_end_matches(SPACES);
    let stem = head.trim_end_matches(|c: char| c.is_ascii_digit());
    let precedes = head.len() - stem.len() >= 4 && stem.ends_with(['.', ',']);
    if !ends(tail) || follows || precedes || tail.strip_prefix('.').is_some_and(starts_with_digit) {
        return None;
    }
    Some((len, Kind::Coordinates, point(lat.value, lon.value)?, lat.decimals > 4 && lon.decimals > 4))
}

/// `50°27′00″N`: degrees, whether it is a latitude, length.
fn angle(text: &str) -> Option<(f64, bool, usize)> {
    const SIDES: [(&str, bool, f64); 12] = [
        ("N", true, 1.0), ("S", true, -1.0), ("E", false, 1.0), ("W", false, -1.0),
        ("с.ш", true, 1.0), ("ю.ш", true, -1.0), ("в.д", false, 1.0), ("з.д", false, -1.0),
        ("пн.ш", true, 1.0), ("пд.ш", true, -1.0), ("сх.д", false, 1.0), ("зх.д", false, -1.0),
    ];
    let degrees = number(text).filter(|_| starts_with_digit(text))?;
    let mut value = degrees.value;
    let mut rest = text[degrees.len..].strip_prefix('°')?.trim_start_matches(SPACES);
    let marks: [(f64, &[&str]); 2] = [(60.0, &["′", "'", "’"]), (3600.0, &["″", "\"", "”", "''"])];
    for (scale, marks) in marks {
        if starts_with_digit(rest) {
            let part = number(rest).filter(|part| part.value < 60.0)?;
            let tail = &rest[part.len..];
            rest = marks.iter().find_map(|mark| tail.strip_prefix(*mark))?.trim_start_matches(SPACES);
            value += part.value / scale;
        }
    }
    let (tail, latitude, sign) =
        SIDES.iter().find_map(|(side, latitude, sign)| Some((rest.strip_prefix(*side)?, *latitude, *sign)))?;
    // The final dot of «с.ш.» belongs to it, a dot after `N` ends the sentence.
    let tail = if rest.starts_with(['N', 'S', 'E', 'W']) { tail } else { tail.strip_prefix('.').unwrap_or(tail) };
    ends(tail).then(|| (value * sign, latitude, text.len() - tail.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TON: &str = "0:ca6e321c7cce9ecedf0a8ca2492ec8592494aa5fb5ce0387dff96ef6af982a3e";

    fn found(text: &str) -> Vec<(Kind, String, bool)> {
        extract(text)
            .into_iter()
            .map(|entity| {
                assert!(text.get(entity.range.clone()).is_some_and(|part| !part.is_empty()), "{text}");
                (entity.kind, entity.value, entity.sure)
            })
            .collect()
    }

    fn one(text: &str, kind: Kind, value: &str, sure: bool) {
        assert_eq!(found(text), [(kind, value.to_owned(), sure)], "{text}");
        // The same inside a sentence, next to Cyrillic, an emoji and quotes.
        assert_eq!(found(&format!("Вот 🙂 «{text}», да")), [(kind, value.to_owned(), sure)], "{text}");
    }

    #[test]
    fn wallets_pass_their_checksums() {
        for address in ["1BvBMSEYstWetqTFn5Au4m4GFg7xJaNVN2", "3J98t1WpEZ73CNmQviecrnyiWrnqRhWNLy"] {
            one(address, Kind::Btc, address, true);
        }
        for address in [
            "BC1QW508D6QEJXTDG4Y5R3ZARVARY0C5XW7KV8F3T4",
            "bc1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3qccfmv3",
            "bc1p0xlxvlhemja6c4dqv22uapctqupfhlxm9h8z3k2e72q4k9hcz7vqzk5jj0",
        ] {
            one(address, Kind::Btc, &address.to_lowercase(), true);
        }
        for address in ["0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed", "0xfB6916095ca1df60bB79Ce92cE3Ea74c37c5d359"] {
            one(address, Kind::Eth, &address.to_lowercase(), true);
        }
        let tron = "TR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t";
        one(tron, Kind::Trc20, tron, true);
        for address in [
            "EQDKbjIcfM6ezt8KjKJJLshZJJSqX7XOA4ff-W72r5gqPrHF",
            "UQDKbjIcfM6ezt8KjKJJLshZJJSqX7XOA4ff-W72r5gqPuwA",
            TON,
        ] {
            one(address, Kind::Ton, TON, true);
        }
        let sol = "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB";
        one(sol, Kind::Sol, sol, false);
        assert!(found(&format!("https://explorer.solana.com/address/{sol}")).contains(&(Kind::Sol, sol.into(), true)));
    }

    #[test]
    fn other_coins_are_told_apart() {
        for (kind, address) in [
            (Kind::Ltc, "ltc1qw508d6qejxtdg4y5r3zarvary0c5xw7kgmn4n9"),
            (Kind::Doge, "DH5yaieqoZN36fDVciNyRueRGvGLR3mr7L"),
            (Kind::Dash, "XpESxaUmonkq8RaLLp46Brx2K39ggQe226"),
            (Kind::Xrp, "rHb9CJAWyB4rj91VRWn96DkukG4bwdtyTh"),
            (Kind::Bch, "bitcoincash:qpm2qsznhks23z7629mms6s4cwef74vcwvy22gdx6a"),
            (Kind::Ada, "addr1vx2fxv2umyhttkxyxp8x0dlpdt3k6cwng5pxj3jhsydzers66hrl8"),
        ] {
            one(address, kind, address, true);
            // One wrong character, and it is nobody's address.
            let last = if address.ends_with('9') { '8' } else { '9' };
            let bad = format!("{}{last}", &address[..address.len() - 1]);
            assert!(extract(&bad).iter().all(|entity| entity.kind != kind), "{bad}");
        }
        let monero = "44AFFq5kSiGBoZ4NMDwYtN18obc8AemS33DBLWs3H7otXft3XjrpDtQGv7SqSsaBYBb98uNbr2VBBEt7f2wfn3RVGQBEP3A";
        one(monero, Kind::Xmr, monero, false);
        // Built here, as the checksum is the only thing that tells these apart.
        for (kind, head) in [(Kind::Ltc, vec![0x30]), (Kind::Zec, vec![0x1c, 0xb8])] {
            let mut bytes = head;
            bytes.extend([7; 20]);
            bytes.extend_from_slice(&Sha256::digest(Sha256::digest(&bytes))[..4]);
            let mut digits = vec![0_u32];
            for byte in bytes {
                let mut carry = u32::from(byte);
                for digit in &mut digits {
                    carry += *digit << 8;
                    *digit = carry % 58;
                    carry /= 58;
                }
                while carry > 0 {
                    digits.push(carry % 58);
                    carry /= 58;
                }
            }
            let address: String = digits.iter().rev().map(|digit| char::from(BASE58.as_bytes()[*digit as usize])).collect();
            one(&address, kind, &address, true);
        }
    }

    #[test]
    fn altered_addresses_give_nothing() {
        for text in [
            "1BvBMSEYstWetqTFn5Au4m4GFg7xJaNVN3",
            "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t5",
            "bc1p0xlxvlhemja6c4dqv22uapctqupfhlxm9h8z3k2e72q4k9hcz7vqh2y7hd",
            "0xfB6916095ca1df60bB79Ce92cE3Ea74c37c5d35",
            "UQDKbjIcfM6ezt8KjKJJLshZJJSqX7XOA4ff-W72r5gqPuwB",
            // Glued to a word, and with a Cyrillic look-alike letter.
            "словоTR7NHqjeKQxGTCi8q8ZY4pL8otSzgjLj6t",
            "TR7NHqjeKQxGTCi8q8ZY4pL8оtSzgjLj6t",
        ] {
            assert!(found(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn contacts_have_one_normal_form() {
        assert_eq!(found("Пиши: Ivan@Example.org."), [(Kind::Email, "ivan@example.org".into(), true)]);
        one("+380 (50) 123-45-67", Kind::Phone, "+380501234567", true);
        one("0501234567", Kind::Phone, "+380501234567", false);
        one("(050) 123-45-67", Kind::Phone, "+380501234567", false);
        one("8 (912) 345-67-89", Kind::Phone, "+79123456789", false);
        one("+999 1234 5678", Kind::Phone, "+99912345678", true);
        assert_eq!(found("+380501234567 100 грн"), [(Kind::Phone, "+380501234567".into(), true)]);
        one("t.me/+380501234567", Kind::Phone, "+380501234567", true);
        one("t.me/Durov", Kind::Username, "durov", true);
        one("tg://resolve?domain=Durov", Kind::Username, "durov", true);
        one("@durov", Kind::Username, "durov", false);
        for link in ["https://t.me/+AbCdEfGhIjKlMnOp", "t.me/joinchat/AbCdEfGhIjKlMnOp"] {
            one(link, Kind::Invite, "AbCdEfGhIjKlMnOp", true);
        }
        assert_eq!(
            found("https://t.me/durov/12"),
            [(Kind::Username, "durov".into(), true), (Kind::Url, "https://t.me/durov/12".into(), true)]
        );
    }

    #[test]
    fn links_give_the_host_and_what_is_inside() {
        assert_eq!(
            found("(HTTPS://Example.com/a?utm_source=x&q=1)."),
            [(Kind::Url, "https://example.com/a?q=1".into(), true), (Kind::Domain, "example.com".into(), true)]
        );
        one("https://www.example.com/", Kind::Domain, "example.com", true);
        one("https://user:secret@example.com/a", Kind::Domain, "example.com", true);
        one("example.com", Kind::Domain, "example.com", false);
        one("пример.рф", Kind::Domain, "xn--e1afmkfd.xn--p1ai", false);
        let map = "https://google.com/maps/@50.4501,30.5234,17z";
        let point = extract(map).pop().unwrap();
        assert_eq!((point.kind, point.value.as_str()), (Kind::Coordinates, "50.45010,30.52340"));
        assert_eq!(&map[point.range], "50.4501,30.5234");
        let bare = "etherscan.io/address/0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed";
        let address = extract(bare).pop().unwrap();
        assert_eq!((address.kind, &bare[address.range]), (Kind::Eth, &bare[21..]));
        one("2001:DB8:0:0:0:0:0:1", Kind::Ip, "2001:db8::1", true);
        assert_eq!(found("сервер 192.168.1.10:8080"), [(Kind::Ip, "192.168.1.10".into(), true)]);
    }

    #[test]
    fn hashes_and_coordinates() {
        one("d41d8cd98f00b204e9800998ecf8427e", Kind::Hash, "d41d8cd98f00b204e9800998ecf8427e", false);
        one(&format!("0x{}", "AB12".repeat(16)), Kind::Hash, &"ab12".repeat(16), false);
        one("geo:48.2010,16.3695,183", Kind::Coordinates, "48.20100,16.36950", true);
        one("50.45010 30.52340", Kind::Coordinates, "50.45010,30.52340", true);
        one("-33.8688, 151.2093", Kind::Coordinates, "-33.86880,151.20930", false);
        one("50,45010; 30,52340", Kind::Coordinates, "50.45010,30.52340", true);
        one("50°27′00″N 30°31′24″E", Kind::Coordinates, "50.45000,30.52333", true);
        one("50°27'00\" с.ш., 30°31'24\" в.д.", Kind::Coordinates, "50.45000,30.52333", true);
        assert!(found("41.25341, 44.10231, 12.12341").is_empty());
    }

    #[test]
    fn everyday_text_gives_nothing() {
        for text in [
            "24.12.2026", "12:30:45", "1 000 000 грн", "+100 000 000 грн", "12.50, 30.20", "версия 1.2.3.4", "v0.3.1",
            "main.rs", "отчёт.zip", "logo@2x.png", "и т.д.", "заказ 4829103345", "1766534400000", "4111 1111 1111 1111",
            "123e4567-e89b-12d3-a456-426614174000", "message:-1001234567890:42", "com.example.app", "@angular.core", "",
        ] {
            assert!(found(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn parse_wants_the_whole_text() {
        let entity = parse(" @Durov\n").unwrap();
        assert_eq!((entity.kind, entity.value.as_str(), entity.range), (Kind::Username, "durov", 1..7));
        assert_eq!(parse("https://example.com/a").unwrap().kind, Kind::Url);
        assert_eq!(parse("пиши @durov"), None);
        assert_eq!(parse("  "), None);
    }

    #[test]
    fn any_text_is_read_quickly_and_without_a_panic() {
        // The limit falls inside a two-byte letter.
        assert!(found(&format!("a{}", "я".repeat(32_000))).is_empty());
        // An address on the forced cut is dropped.
        assert!(found(&format!("{}@durov_and_more", " ".repeat(MAX_BYTES - 6))).is_empty());
        let started = std::time::Instant::now();
        for part in [
            "a.a.a.", "0:0:0:", "http://", "http://%", "geo:", "1 1 1", "0 0 0 ", "7", "я", "🙂", "a@", "@", "+7(", "-1:", "::",
            "50.4501, ", "50°", "a.com/", "x.", "bc1", "1", "E", ")", "é°″", "0x", "\u{a0}",
        ] {
            let text = part.repeat(64_000 / part.len());
            found(&text);
            // Every cut of a mixed text, so that each reader meets the end of the text.
            let mixed = format!("{part}я{part}🙂{part} 50°27′00″N +380 (50) 1 https://a.com/я) a@b.com");
            for (at, _) in mixed.char_indices() {
                found(&mixed[..at]);
                found(&mixed[at..]);
            }
        }
        // Generous for a loaded machine; a quadratic reader takes minutes.
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
        assert_eq!(extract(&"@durov ".repeat(1000)).len(), MAX_FOUND);
    }
}

use std::ops::Range;

use grammers_client::tl::enums::MessageEntity;
use napas_core::markdown::is_web_link;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style<'a> {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
    Pre(&'a str),
    Url(Option<&'a str>),
    /// `@username`, opened as its t.me link.
    Mention,
    Spoiler,
    /// Premium custom emoji: its document id; the text is the fallback emoji.
    Emoji(i64),
}

struct Span<'a> {
    range: Range<usize>,
    style: Style<'a>,
}

impl Style<'_> {
    /// Styles written as paired delimiters around Markdown text.
    fn inline(self) -> bool {
        matches!(self, Self::Bold | Self::Italic | Self::Underline | Self::Strike)
    }

    fn order(self) -> u8 {
        match self {
            Self::Spoiler | Self::Pre(_) | Self::Code => 0,
            Self::Url(_) | Self::Mention | Self::Emoji(_) => 1,
            Self::Bold => 2,
            Self::Italic => 3,
            Self::Underline => 4,
            Self::Strike => 5,
        }
    }
}

/// Converts Telegram entities to the Markdown dialect accepted by `napas_core::markdown::render`.
/// Unsupported entities and ranges that split a UTF-16 surrogate pair leave the text intact.
pub fn entities_to_markdown(text: &str, entities: &[MessageEntity]) -> String {
    let mut boundaries = Vec::new();
    for (byte, ch) in text.char_indices() {
        boundaries.push(Some(byte));
        if ch.len_utf16() == 2 {
            boundaries.push(None);
        }
    }
    boundaries.push(Some(text.len()));

    let mut spans: Vec<_> = entities
        .iter()
        .filter_map(|entity| span(text, &boundaries, entity))
        .collect();
    spans.sort_by_key(|span| span.range.start);
    let mut spoilers: Vec<Range<usize>> = Vec::new();
    for span in spans.iter().filter(|span| span.style == Style::Spoiler) {
        if let Some(last) = spoilers
            .last_mut()
            .filter(|last| span.range.start <= last.end)
        {
            last.end = last.end.max(span.range.end);
        } else {
            spoilers.push(span.range.clone());
        }
    }
    // Napas looks for spoilers outside of links and code. Crossing ranges cannot be nested.
    spans.retain(|span| {
        if span.style == Style::Spoiler {
            return false;
        }
        let first = spoilers.partition_point(|spoiler| spoiler.end <= span.range.start);
        spoilers[first..]
            .iter()
            .take_while(|spoiler| spoiler.start < span.range.end)
            .all(|spoiler| {
                span.style.inline()
                    && span.range.start <= spoiler.start
                    && span.range.end >= spoiler.end
            })
    });
    spans.extend(spoilers.into_iter().map(|range| Span {
        range,
        style: Style::Spoiler,
    }));
    spans.sort_by_key(|span| {
        (
            span.range.start,
            std::cmp::Reverse(span.range.end),
            span.style.order(),
        )
    });

    let mut result = String::new();
    let mut cursor = 0;
    let mut open: Vec<(usize, Style<'_>, String)> = Vec::new();
    for Span { range, style } in spans {
        while open.last().is_some_and(|(end, _, _)| *end <= range.start) {
            let (end, _, close) = open.pop().unwrap();
            escape(&mut result, &text[cursor..end]);
            result.push_str(&close);
            cursor = end;
        }
        if range.start < cursor
            || open.last().is_some_and(|(end, _, _)| range.end > *end)
            || open
                .iter()
                .any(|(_, active, _)| active.order() == style.order())
        {
            continue;
        }

        let content = &text[range.clone()];
        escape(&mut result, &text[cursor..range.start]);
        cursor = range.start;
        match style {
            // Napas finds `++` outside of links only.
            Style::Underline
                if open
                    .iter()
                    .any(|(_, active, _)| matches!(active, Style::Url(_) | Style::Mention)) => {}
            Style::Bold | Style::Italic | Style::Underline | Style::Strike => {
                let marker = match style {
                    Style::Bold => "**",
                    Style::Italic => "*",
                    Style::Underline => "++",
                    _ => "~~",
                };
                result.push_str(marker);
                open.push((range.end, style, marker.into()));
            }
            Style::Url(_) | Style::Mention => {
                let url = match style {
                    Style::Mention => format!("https://t.me/{}", content.trim_start_matches('@')),
                    // tg:// links become their t.me form, which Napas opens itself.
                    Style::Url(Some(target)) if target.starts_with("tg:") => {
                        crate::client::web_link(target).unwrap_or_default()
                    }
                    Style::Url(None) if !content.contains(':') => format!("https://{content}"),
                    Style::Url(target) => target.unwrap_or(content).to_owned(),
                    _ => String::new(),
                };
                if is_web_link(&url) {
                    let url = url
                        .replace('&', "&amp;")
                        .replace('<', "%3C")
                        .replace('>', "%3E")
                        .replace('\\', "%5C")
                        .replace(' ', "%20")
                        .replace('\n', "%0A")
                        .replace('\r', "%0D")
                        .replace('\t', "%09");
                    result.push('[');
                    open.push((range.end, style, format!("](<{url}>)")));
                }
            }
            // Markdown has no nested links: inside one the fallback emoji stays.
            Style::Emoji(id)
                if !open
                    .iter()
                    .any(|(_, active, _)| matches!(active, Style::Url(_) | Style::Mention | Style::Emoji(_))) =>
            {
                result.push('[');
                open.push((range.end, style, format!("](tg-emoji:{id})")));
            }
            Style::Emoji(_) => {}
            Style::Code => {
                code(&mut result, content, None);
                cursor = range.end;
            }
            Style::Pre(language) => {
                code(&mut result, content, Some(language));
                cursor = range.end;
            }
            Style::Spoiler => {
                spoiler(&mut result, content);
                cursor = range.end;
            }
        }
    }
    while let Some((end, _, close)) = open.pop() {
        escape(&mut result, &text[cursor..end]);
        result.push_str(&close);
        cursor = end;
    }
    escape(&mut result, &text[cursor..]);
    result
}

/// Paired composer markers, as in Telegram Desktop. `++` is Napas's own: Telegram Desktop has none.
const MARKERS: [(&str, Style<'static>); 5] = [
    ("**", Style::Bold),
    ("__", Style::Italic),
    ("++", Style::Underline),
    ("~~", Style::Strike),
    ("||", Style::Spoiler),
];

/// Splits composer text into the plain text and the entities Telegram sends. Understands
/// `**bold**`, `__italic__`, `++underline++`, `~~strike~~`, `||spoiler||`, `` `code` `` and
/// `[text](https://link)`. Unpaired markers stay as typed.
// shortcut: no backslash escapes or ``` blocks, add them if users need literal markers.
pub fn parse_composer(source: &str) -> (String, Vec<MessageEntity>) {
    // Matched opening and closing delimiters, in byte ranges of `source`.
    let mut pairs: Vec<(Range<usize>, Range<usize>, Style<'static>)> = Vec::new();
    let mut open: Vec<(Range<usize>, Style<'static>)> = Vec::new();
    let mut at = 0;
    while let Some(ch) = source[at..].chars().next() {
        let rest = &source[at..];
        let after_text = source[..at].chars().next_back().is_some_and(|ch| !ch.is_whitespace());
        if !after_text && (rest.starts_with("https://") || rest.starts_with("http://")) {
            // `__` and `**` inside a bare link are part of it.
            at += rest.find(char::is_whitespace).unwrap_or(rest.len());
            continue;
        }
        if ch == '`' {
            if let Some(length) = rest[1..].find('`').filter(|length| *length != 0) {
                pairs.push((at..at + 1, at + 1 + length..at + 2 + length, Style::Code));
                at += length + 2;
                continue;
            }
        } else if let Some((marker, style)) = MARKERS.iter().find(|(marker, _)| rest.starts_with(marker)) {
            let end = at + marker.len();
            let next = source[end..].chars().next();
            // `C++` stays literal: `++` never touches a word from outside.
            let word = |ch: Option<char>| *style == Style::Underline && ch.is_some_and(char::is_alphanumeric);
            if let Some(index) = open
                .iter()
                .rposition(|(_, active)| active == style)
                .filter(|_| after_text && !word(next))
            {
                // Markers opened inside and never closed stay literal.
                let (start, _) = open.drain(index..).next().unwrap();
                if start.end < at {
                    pairs.push((start, at..end, *style));
                }
                at = end;
                continue;
            }
            if next.is_some_and(|ch| !ch.is_whitespace()) && !word(source[..at].chars().next_back()) {
                open.push((at..end, *style));
                at = end;
                continue;
            }
        } else if ch == '[' {
            open.push((at..at + 1, Style::Url(None)));
        } else if rest.starts_with("](")
            && let Some(index) = open.iter().rposition(|(_, active)| *active == Style::Url(None))
            && let Some(length) = rest[2..].find(')')
            && is_web_link(&rest[2..2 + length])
            && open[index].0.end < at
        {
            let (start, _) = open.drain(index..).next().unwrap();
            pairs.push((start, at..at + length + 3, Style::Url(None)));
            at += length + 3;
            continue;
        }
        at += ch.len_utf8();
    }

    let mut cuts: Vec<(Range<usize>, usize)> = pairs
        .iter()
        .enumerate()
        .flat_map(|(index, (start, end, _))| [(start.clone(), index), (end.clone(), index)])
        .collect();
    cuts.sort_by_key(|(range, _)| range.start);
    let mut text = String::with_capacity(source.len());
    let mut offset = 0i32;
    let mut starts = vec![0i32; pairs.len()];
    let mut entities = Vec::new();
    let mut cursor = 0;
    for (range, index) in cuts {
        let chunk = &source[cursor..range.start];
        text.push_str(chunk);
        offset += chunk.encode_utf16().count() as i32;
        cursor = range.end;
        let (start, end, style) = &pairs[index];
        if range == *start {
            starts[index] = offset;
            continue;
        }
        use grammers_client::tl::types::*;
        let (offset, length) = (starts[index], offset - starts[index]);
        let entity: MessageEntity = match style {
            Style::Bold => MessageEntityBold { offset, length }.into(),
            Style::Italic => MessageEntityItalic { offset, length }.into(),
            Style::Underline => MessageEntityUnderline { offset, length }.into(),
            Style::Strike => MessageEntityStrike { offset, length }.into(),
            Style::Spoiler => MessageEntitySpoiler { offset, length }.into(),
            Style::Code => MessageEntityCode { offset, length }.into(),
            _ => MessageEntityTextUrl {
                offset,
                length,
                url: source[end.start + 2..end.end - 1].into(),
            }
            .into(),
        };
        entities.push((offset, entity));
    }
    text.push_str(&source[cursor..]);
    // Inner entities close first: list them by where they start.
    entities.sort_by_key(|(offset, _)| *offset);
    (text, entities.into_iter().map(|(_, entity)| entity).collect())
}

/// The Markdown body Napas shows for composer text once Telegram has it.
pub fn composer_to_markdown(source: &str) -> String {
    let (text, entities) = parse_composer(source);
    entities_to_markdown(&text, &entities)
}

/// Writes a message back in composer markers, so editing it keeps its formatting.
pub fn entities_to_composer(text: &str, entities: &[MessageEntity]) -> String {
    let mut boundaries = Vec::new();
    for (byte, ch) in text.char_indices() {
        boundaries.push(Some(byte));
        if ch.len_utf16() == 2 {
            boundaries.push(None);
        }
    }
    boundaries.push(Some(text.len()));
    // (byte, opens, nesting key, marker): at one byte markers close before others open,
    // and outer markers open first and close last.
    let mut inserts: Vec<(usize, bool, isize, String)> = Vec::new();
    for Span { range, style } in entities.iter().filter_map(|entity| span(text, &boundaries, entity)) {
        let (open, close) = match style {
            Style::Url(Some(url)) if is_web_link(url) => ("[".to_owned(), format!("]({url})")),
            Style::Code => ("`".to_owned(), "`".to_owned()),
            style => match MARKERS.iter().find(|(_, marker)| *marker == style) {
                Some((marker, _)) => (marker.to_string(), marker.to_string()),
                None => continue,
            },
        };
        inserts.push((range.start, true, -(range.end as isize), open));
        inserts.push((range.end, false, -(range.start as isize), close));
    }
    inserts.sort_by_key(|(byte, opens, key, _)| (*byte, *opens, *key));
    let mut result = String::with_capacity(text.len());
    let mut cursor = 0;
    for (byte, _, _, marker) in inserts {
        result.push_str(&text[cursor..byte]);
        result.push_str(&marker);
        cursor = byte;
    }
    result.push_str(&text[cursor..]);
    result
}

/// The message to send for composer text, with its formatting as entities.
pub(crate) fn input_message(source: &str) -> grammers_client::message::InputMessage {
    message_with(parse_composer(source))
}

fn message_with((text, entities): (String, Vec<MessageEntity>)) -> grammers_client::message::InputMessage {
    grammers_client::message::InputMessage::new()
        .text(text)
        .fmt_entities(entities)
        .link_preview(true)
}

/// The edited message, or `None` when formatting the composer cannot show would be lost.
pub(crate) fn edited_message(
    old: &str,
    old_entities: &[MessageEntity],
    source: &str,
) -> Option<grammers_client::message::InputMessage> {
    edited_entities(old, old_entities, source).map(message_with)
}

/// Parses an edit and puts back the entities the composer has no marker for: they move with
/// the text around the one changed stretch, or with their own text inside it.
fn edited_entities(
    old: &str,
    old_entities: &[MessageEntity],
    source: &str,
) -> Option<(String, Vec<MessageEntity>)> {
    let block = |entity: &MessageEntity| {
        matches!(entity, MessageEntity::Pre(_) | MessageEntity::Blockquote(_))
    };
    let hidden: Vec<_> = old_entities
        .iter()
        .filter(|entity| {
            block(entity)
                || matches!(
                    entity,
                    MessageEntity::CustomEmoji(_)
                        | MessageEntity::MentionName(_)
                        | MessageEntity::FormattedDate(_)
                )
        })
        .collect();
    let (text, mut entities) = parse_composer(source);
    if hidden.is_empty() {
        return Some((text, entities));
    }
    // Code such as `__init__` reads as markers, so even an untouched block would change.
    if parse_composer(&entities_to_composer(old, old_entities)).0 != old {
        return None;
    }
    let old: Vec<u16> = old.encode_utf16().collect();
    let new: Vec<u16> = text.encode_utf16().collect();
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (old_tail, new_tail) = (old.len() - suffix, new.len() - suffix);
    let mut searched = prefix;
    for entity in hidden {
        let (Ok(start), Ok(length)) =
            (usize::try_from(entity.offset()), usize::try_from(entity.length()))
        else {
            continue;
        };
        let end = start + length;
        let Some(covered) = old.get(start..end).filter(|covered| !covered.is_empty()) else {
            continue;
        };
        let from = if start >= old_tail {
            start - old_tail + new_tail
        } else if start <= prefix {
            start
        } else {
            new_tail
        };
        let to = if end <= prefix {
            end
        } else if end >= old_tail {
            end - old_tail + new_tail
        } else {
            prefix
        };
        // A custom emoji belongs to its exact fallback emoji.
        let resizable = !matches!(entity, MessageEntity::CustomEmoji(_));
        let mut range = (from < to && (resizable || new[from..to] == *covered)).then_some(from..to);
        if range.is_none() {
            let search = if block(entity) { prefix } else { searched };
            range = new[search..new_tail.max(search)]
                .windows(length)
                .position(|window| window == covered)
                .map(|at| search + at..search + at + length);
            if let Some(found) = range.as_ref().filter(|_| !block(entity)) {
                searched = found.end;
            }
        }
        match range {
            Some(range) => {
                let mut entity = entity.clone();
                place(&mut entity, range);
                entities.push(entity);
            }
            None if block(entity) && prefix < new_tail => return None,
            // Its text was deleted.
            None => {}
        }
    }
    entities.sort_by_key(MessageEntity::offset);
    Some((text, entities))
}

fn place(entity: &mut MessageEntity, range: Range<usize>) {
    let (offset, length) = match entity {
        MessageEntity::Pre(e) => (&mut e.offset, &mut e.length),
        MessageEntity::Blockquote(e) => (&mut e.offset, &mut e.length),
        MessageEntity::CustomEmoji(e) => (&mut e.offset, &mut e.length),
        MessageEntity::MentionName(e) => (&mut e.offset, &mut e.length),
        MessageEntity::FormattedDate(e) => (&mut e.offset, &mut e.length),
        _ => return,
    };
    (*offset, *length) = (range.start as i32, range.len() as i32);
}

fn span<'a>(
    text: &str,
    boundaries: &[Option<usize>],
    entity: &'a MessageEntity,
) -> Option<Span<'a>> {
    let (offset, length, style) = match entity {
        MessageEntity::Bold(e) => (e.offset, e.length, Style::Bold),
        MessageEntity::Italic(e) => (e.offset, e.length, Style::Italic),
        MessageEntity::Underline(e) => (e.offset, e.length, Style::Underline),
        MessageEntity::Strike(e) => (e.offset, e.length, Style::Strike),
        MessageEntity::Code(e) => (e.offset, e.length, Style::Code),
        MessageEntity::Pre(e) => (e.offset, e.length, Style::Pre(&e.language)),
        MessageEntity::Url(e) => (e.offset, e.length, Style::Url(None)),
        MessageEntity::TextUrl(e) => (e.offset, e.length, Style::Url(Some(&e.url))),
        MessageEntity::Mention(e) => (e.offset, e.length, Style::Mention),
        MessageEntity::Spoiler(e) => (e.offset, e.length, Style::Spoiler),
        MessageEntity::CustomEmoji(e) => (e.offset, e.length, Style::Emoji(e.document_id)),
        _ => return None,
    };
    let end = offset.checked_add(length)?;
    let mut start = (*boundaries.get(usize::try_from(offset).ok()?)?)?;
    let mut end = (*boundaries.get(usize::try_from(end).ok()?)?)?;
    if start >= end {
        return None;
    }
    if style.inline() {
        let content = &text[start..end];
        start += content.len() - content.trim_start().len();
        end -= content.len() - content.trim_end().len();
    }
    (start < end).then_some(Span {
        range: start..end,
        style,
    })
}

fn escape(result: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            // Entity references keep these out of Napas's delimiter scan.
            '\\' => result.push_str("&#92;"),
            '|' => result.push_str("&#124;"),
            ch if ch.is_ascii_punctuation() => {
                result.push('\\');
                result.push(ch);
            }
            ch => result.push(ch),
        }
    }
}

fn code(result: &mut String, text: &str, language: Option<&str>) {
    let width = text.split(|ch| ch != '`').map(str::len).max().unwrap_or(0) + 1;
    if let Some(language) = language {
        let fence = "`".repeat(width.max(3));
        result.push_str("\n\n");
        result.push_str(&fence);
        if language
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'+'))
        {
            result.push_str(language);
        }
        result.push('\n');
        result.push_str(text);
        if !text.ends_with('\n') {
            result.push('\n');
        }
        result.push_str(&fence);
        result.push_str("\n\n");
    } else {
        let marker = "`".repeat(width);
        let pad = text.starts_with('`')
            || text.ends_with('`')
            || (text.starts_with(' ') && text.ends_with(' ') && !text.trim_matches(' ').is_empty());
        result.push_str(&marker);
        if pad {
            result.push(' ');
        }
        result.push_str(text);
        if pad {
            result.push(' ');
        }
        result.push_str(&marker);
    }
}

fn spoiler(result: &mut String, text: &str) {
    for (index, line) in text.split('\n').enumerate() {
        if index != 0 {
            result.push('\n');
        }
        if line.is_empty() {
            continue;
        }
        result.push_str("||");
        let mut characters = line.chars().peekable();
        while let Some(ch) = characters.next() {
            result.push(ch);
            // Leave literal pipes visible while preventing an early closing delimiter.
            if ch == '|' && matches!(characters.peek(), Some('|') | None) {
                result.push('\u{200b}');
            }
        }
        result.push_str("||");
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use grammers_client::tl::types::*;
    use napas_core::markdown::render;

    use super::*;

    #[test]
    fn an_edit_keeps_formatting_the_composer_cannot_show() {
        // 😀 is two UTF-16 units: code 3..7, emoji 8..10, name 11..14.
        let old = "aa code 😀 Bob end";
        let entities: Vec<MessageEntity> = vec![
            MessageEntityPre { offset: 3, length: 4, language: "rust".into() }.into(),
            MessageEntityCustomEmoji { offset: 8, length: 2, document_id: 7 }.into(),
            MessageEntityMentionName { offset: 11, length: 3, user_id: 5 }.into(),
        ];
        let edit = |source: &str| {
            super::edited_entities(old, &entities, source).map(|(_, entities)| {
                entities.iter().map(|e| (e.offset(), e.length())).collect::<Vec<_>>()
            })
        };
        assert_eq!(edit(old), Some(vec![(3, 4), (8, 2), (11, 3)]));
        assert_eq!(edit("aaa code 😀 Bob end"), Some(vec![(4, 4), (9, 2), (12, 3)]));
        assert_eq!(edit("aa coode 😀 Bob end"), Some(vec![(3, 5), (9, 2), (12, 3)]));
        assert_eq!(edit("**aa** code 😀 Bob end"), Some(vec![(0, 2), (3, 4), (8, 2), (11, 3)]));
        // Changes on both sides: found by their own text.
        assert_eq!(edit("bb code 😀 Bob END"), Some(vec![(3, 4), (8, 2), (11, 3)]));
        // The emoji was deleted.
        assert_eq!(edit("aa code Bob end"), Some(vec![(3, 4), (8, 3)]));
        // The code changed together with both ends.
        assert_eq!(edit("bb cxde 😀 Bob END"), None);

        let literal: [MessageEntity; 1] = [MessageEntityPre { offset: 0, length: 8, language: String::new() }.into()];
        assert_eq!(super::edited_entities("__init__", &literal, "x"), None);
    }

    #[test]
    fn custom_emoji_becomes_a_widget_tag_around_its_fallback() {
        let text = "hi 😀 there";
        let entities = [MessageEntityCustomEmoji { offset: 3, length: 2, document_id: 5_000_000_001 }.into()];
        let markdown = entities_to_markdown(text, &entities);
        assert_eq!(markdown, "hi [😀](tg-emoji:5000000001) there");
        let html = render(&markdown, &HashSet::new(), 0);
        assert!(html.contains("<cemoji doc=\"5000000001\">😀</cemoji>"), "{html}");
        // Inside a link the fallback stays plain, links cannot nest.
        let linked = [
            MessageEntityTextUrl { offset: 0, length: 11, url: "https://a.example".into() }.into(),
            MessageEntityCustomEmoji { offset: 3, length: 2, document_id: 7 }.into(),
        ];
        assert!(!entities_to_markdown(text, &linked).contains("tg-emoji"));
    }

    #[test]
    fn renders_utf16_entities_across_emoji_and_cyrillic() {
        let text = "😀 жирный курсив `код` ссылка тайна";
        let entities = [
            MessageEntityBold {
                offset: 3,
                length: 6,
            }
            .into(),
            MessageEntityItalic {
                offset: 10,
                length: 6,
            }
            .into(),
            MessageEntityCode {
                offset: 17,
                length: 5,
            }
            .into(),
            MessageEntityTextUrl {
                offset: 23,
                length: 6,
                url: "https://example.org/a(b)".into(),
            }
            .into(),
            MessageEntitySpoiler {
                offset: 30,
                length: 5,
            }
            .into(),
        ];
        let markdown = entities_to_markdown(text, &entities);
        let hidden = render(&markdown, &HashSet::new(), 0);
        assert!(
            hidden.contains("😀 <strong>жирный</strong> <em>курсив</em> <code>`код`</code>"),
            "{hidden}"
        );
        assert!(
            hidden.contains("href=\"https://example.org/a(b)\">ссылка</a>"),
            "{hidden}"
        );
        assert!(hidden.contains("napas-spoiler:0"));
        assert!(!hidden.contains("тайна"));
        assert!(render(&markdown, &HashSet::from([0]), 0).contains("тайна"));
    }

    #[test]
    fn skips_invalid_ranges_and_preserves_literal_markdown() {
        let text = "😀 *raw* ||x|| <t:0>";
        let entities = [
            MessageEntityBold {
                offset: -1,
                length: 2,
            }
            .into(),
            MessageEntityBold {
                offset: 0,
                length: 1,
            }
            .into(),
            MessageEntityItalic {
                offset: 1,
                length: 1,
            }
            .into(),
            MessageEntityBold {
                offset: 3,
                length: i32::MAX,
            }
            .into(),
            MessageEntityItalic {
                offset: 2,
                length: 99,
            }
            .into(),
        ];
        let html = render(&entities_to_markdown(text, &entities), &HashSet::new(), 0);
        assert_eq!(html.trim(), "<p>😀 *raw* ||x|| &lt;t:0&gt;</p>");
    }

    #[test]
    fn mentions_and_tg_links_become_t_me_links() {
        use grammers_client::tl::types::MessageEntityMention;
        let text = "hi @durov and join";
        let entities = [
            MessageEntityMention {
                offset: 3,
                length: 6,
            }
            .into(),
            MessageEntityTextUrl {
                offset: 14,
                length: 4,
                url: "tg://join?invite=AbCd".into(),
            }
            .into(),
        ];
        let html = render(&entities_to_markdown(text, &entities), &HashSet::new(), 0);
        assert!(
            html.contains("href=\"https://t.me/durov\">@durov</a>"),
            "{html}"
        );
        assert!(
            html.contains("href=\"https://t.me/+AbCd\">join</a>"),
            "{html}"
        );
    }

    #[test]
    fn renders_nested_styles_bare_links_and_fenced_code() {
        let text = "strong both example.org\n```\n";
        let entities = [
            MessageEntityItalic {
                offset: 7,
                length: 4,
            }
            .into(),
            MessageEntityBold {
                offset: 0,
                length: 11,
            }
            .into(),
            MessageEntityUrl {
                offset: 12,
                length: 11,
            }
            .into(),
            MessageEntityPre {
                offset: 24,
                length: 4,
                language: "rust".into(),
            }
            .into(),
        ];
        let html = render(&entities_to_markdown(text, &entities), &HashSet::new(), 0);
        assert!(
            html.contains("<strong>strong <em>both</em></strong>"),
            "{html}"
        );
        assert!(
            html.contains("href=\"https://example.org/\">example.org</a>"),
            "{html}"
        );
        assert!(
            html.contains("<pre><code class=\"language-rust\">```\n</code></pre>"),
            "{html}"
        );
    }

    #[test]
    fn does_not_expose_multiline_spoilers_or_activate_unsafe_links() {
        let text = "first||secret\nsecond| open";
        let entities = [
            MessageEntitySpoiler {
                offset: 0,
                length: 21,
            }
            .into(),
            MessageEntityTextUrl {
                offset: 0,
                length: 13,
                url: "https://example.org".into(),
            }
            .into(),
            MessageEntityTextUrl {
                offset: 22,
                length: 4,
                url: "javascript:alert(1)".into(),
            }
            .into(),
        ];
        let html = render(&entities_to_markdown(text, &entities), &HashSet::new(), 0);
        assert!(html.contains("napas-spoiler:0"));
        assert!(html.contains("napas-spoiler:1"));
        assert!(
            !html.contains("secret") && !html.contains("second") && !html.contains("javascript")
        );
    }
}

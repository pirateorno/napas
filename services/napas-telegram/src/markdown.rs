use std::ops::Range;

use grammers_client::tl::enums::MessageEntity;
use napas_core::markdown::is_web_link;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style<'a> {
    Bold,
    Italic,
    Code,
    Pre(&'a str),
    Url(Option<&'a str>),
    /// `@username`, opened as its t.me link.
    Mention,
    Spoiler,
}

struct Span<'a> {
    range: Range<usize>,
    style: Style<'a>,
}

impl Style<'_> {
    fn order(self) -> u8 {
        match self {
            Self::Spoiler | Self::Pre(_) | Self::Code => 0,
            Self::Url(_) | Self::Mention => 1,
            Self::Bold => 2,
            Self::Italic => 3,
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
    // Prism looks for spoilers outside of links and code. Crossing ranges cannot be nested.
    spans.retain(|span| {
        if span.style == Style::Spoiler {
            return false;
        }
        let first = spoilers.partition_point(|spoiler| spoiler.end <= span.range.start);
        spoilers[first..]
            .iter()
            .take_while(|spoiler| spoiler.start < span.range.end)
            .all(|spoiler| {
                matches!(span.style, Style::Bold | Style::Italic)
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
            Style::Bold | Style::Italic => {
                let marker = if style == Style::Bold { "**" } else { "*" };
                result.push_str(marker);
                open.push((range.end, style, marker.into()));
            }
            Style::Url(_) | Style::Mention => {
                let url = match style {
                    Style::Mention => format!("https://t.me/{}", content.trim_start_matches('@')),
                    // tg:// links become their t.me form, which Prism opens itself.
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

fn span<'a>(
    text: &str,
    boundaries: &[Option<usize>],
    entity: &'a MessageEntity,
) -> Option<Span<'a>> {
    let (offset, length, style) = match entity {
        MessageEntity::Bold(e) => (e.offset, e.length, Style::Bold),
        MessageEntity::Italic(e) => (e.offset, e.length, Style::Italic),
        MessageEntity::Code(e) => (e.offset, e.length, Style::Code),
        MessageEntity::Pre(e) => (e.offset, e.length, Style::Pre(&e.language)),
        MessageEntity::Url(e) => (e.offset, e.length, Style::Url(None)),
        MessageEntity::TextUrl(e) => (e.offset, e.length, Style::Url(Some(&e.url))),
        MessageEntity::Mention(e) => (e.offset, e.length, Style::Mention),
        MessageEntity::Spoiler(e) => (e.offset, e.length, Style::Spoiler),
        _ => return None,
    };
    let end = offset.checked_add(length)?;
    let mut start = (*boundaries.get(usize::try_from(offset).ok()?)?)?;
    let mut end = (*boundaries.get(usize::try_from(end).ok()?)?)?;
    if start >= end {
        return None;
    }
    if matches!(style, Style::Bold | Style::Italic) {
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
            // Entity references keep these out of Prism's delimiter scan.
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
        assert!(hidden.contains("prism-spoiler:0"));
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
        assert!(html.contains("prism-spoiler:0"));
        assert!(html.contains("prism-spoiler:1"));
        assert!(
            !html.contains("secret") && !html.contains("second") && !html.contains("javascript")
        );
    }
}

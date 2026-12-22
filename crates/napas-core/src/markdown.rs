use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
};

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};

pub fn plain_text(markdown: &str) -> String {
    let mut text = String::new();
    for event in Parser::new_ext(markdown, Options::ENABLE_STRIKETHROUGH) {
        match event {
            Event::Text(content)
            | Event::Code(content)
            | Event::Html(content)
            | Event::InlineHtml(content) => text.push_str(&content),
            Event::SoftBreak | Event::HardBreak => text.push('\n'),
            Event::End(
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::CodeBlock,
            ) if !text.ends_with('\n') => text.push('\n'),
            _ => {}
        }
    }
    text
}

pub fn web_links(body: &str) -> impl Iterator<Item = String> + '_ {
    Parser::new(body).filter_map(|event| match event {
        Event::Start(Tag::Link { dest_url, .. }) if is_web_link(&dest_url) => {
            Some(dest_url.into_string())
        }
        _ => None,
    })
}

#[test]
fn gallery_uses_only_safe_web_destinations_in_message_order() {
    let body = "[текст](<https://example.org/a(b)>) [нет](tg://user) [нет](https://user@example.org) <http://example.org>";
    assert_eq!(
        web_links(body).collect::<Vec<_>>(),
        ["https://example.org/a(b)", "http://example.org"]
    );
}

pub fn is_web_link(value: &str) -> bool {
    url::Url::parse(value).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

/// Produces only trusted markup for Makepad's Html widget.
pub fn render(body: &str, revealed: &HashSet<usize>, now_seconds: i64) -> String {
    let options = Options::ENABLE_STRIKETHROUGH;
    let protected: Vec<_> = Parser::new_ext(body, options)
        .into_offset_iter()
        .filter_map(|(event, range)| {
            matches!(
                event,
                Event::Code(_)
                    | Event::Start(Tag::CodeBlock(_) | Tag::Link { .. } | Tag::Image { .. })
            )
            .then_some(range)
        })
        .collect();
    let mut marker = String::from("\u{e000}napas-field-");
    while body.contains(&marker) {
        marker.push('x');
    }
    let mut source = String::new();
    let mut fields = Vec::new();
    let mut spoiler = 0;
    let mut end = 0;
    // Where the open `++` underline closes.
    let mut underline = None;
    for (offset, token) in body.match_indices(&['|', '<', '+']) {
        if offset < end || protected.iter().any(|range| range.contains(&offset)) {
            continue;
        }
        let tail = &body[offset..];
        let field = match token {
            "|" if tail.starts_with("||") && !body[..offset].ends_with('\\') => {
                let rest = &tail[2..];
                rest.find("||").filter(|length| *length != 0 && !rest[..*length].contains('\n')).map(|length| {
                    let shown = revealed.contains(&spoiler);
                    let mut label = String::new();
                    if shown {
                        html::push_html(&mut label, [Event::Text(rest[..length].into())].into_iter());
                    } else {
                        label.push_str("Спойлер ▪ показать");
                    }
                    let link = format!("<a id=\"spoiler-{spoiler}\" href=\"napas-spoiler:{spoiler}\">{label}</a>");
                    spoiler += 1;
                    (length + 4, link)
                })
            }
            "<" if !body[..offset].ends_with('\\') => timestamp(tail, now_seconds),
            "+" if Some(offset) == underline => {
                underline = None;
                Some((2, "</u>".to_owned()))
            }
            // `C++` stays literal: `++` never touches a word from outside.
            "+" if underline.is_none()
                && tail.starts_with("++")
                && tail[2..].starts_with(|ch: char| !ch.is_whitespace())
                && !body[..offset].ends_with(['\\', '+'])
                && !body[..offset].ends_with(char::is_alphanumeric) =>
            {
                let line = tail[2..].split('\n').next().unwrap_or_default();
                line.match_indices("++")
                    .map(|(index, _)| offset + 2 + index)
                    .find(|close| {
                        !body[..*close].ends_with([' ', '\t', '\\'])
                            && !body[close + 2..].starts_with(char::is_alphanumeric)
                            && !protected.iter().any(|range| range.contains(close))
                    })
                    .map(|close| {
                        underline = Some(close);
                        (2, "<u>".to_owned())
                    })
            }
            _ => None,
        };
        if let Some((length, value)) = field {
            source.push_str(&body[end..offset]);
            source.push_str(&format!("{marker}{}\u{e001}", fields.len()));
            fields.push(value);
            end = offset + length;
        }
    }
    source.push_str(&body[end..]);
    let mut valid_link = false;
    let mut custom_emoji = false;
    let mut link_index = 0;
    let mut rendered = String::new();
    let parsed = Parser::new_ext(&source, options).filter_map(|event| {
        Some(match event {
            Event::Html(raw) | Event::InlineHtml(raw) => Event::Text(raw),
            // Premium emoji: the fallback text stays inside for the widget to show until its picture loads.
            Event::Start(Tag::Link { dest_url, .. })
                if let Some(id) = dest_url.strip_prefix("tg-emoji:").and_then(|id| id.parse::<i64>().ok()) =>
            {
                custom_emoji = true;
                Event::InlineHtml(format!("<cemoji doc=\"{id}\">").into())
            }
            Event::End(TagEnd::Link) if custom_emoji => {
                custom_emoji = false;
                Event::InlineHtml("</cemoji>".into())
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                let Ok(url) = url::Url::parse(&dest_url) else {
                    return None;
                };
                valid_link = is_web_link(url.as_str());
                if !valid_link {
                    return None;
                }
                let mut hash = DefaultHasher::new();
                url.as_str().hash(&mut hash);
                link_index += 1;
                let safe = url.as_str().replace('&', "&amp;").replace('"', "&quot;");
                Event::InlineHtml(
                    format!(
                        "<a id=\"link-{link_index}-{:x}\" href=\"{safe}\">",
                        hash.finish()
                    )
                    .into(),
                )
            }
            Event::End(TagEnd::Link) if valid_link => {
                valid_link = false;
                Event::InlineHtml("</a>".into())
            }
            Event::End(TagEnd::Link)
            | Event::Start(Tag::Image { .. })
            | Event::End(TagEnd::Image) => return None,
            Event::SoftBreak => Event::HardBreak,
            event => event,
        })
    });
    let mut events = Vec::new();
    for event in pulldown_cmark::TextMergeStream::new(parsed) {
        match event {
            Event::Text(text) if text.contains(&marker) => {
                let mut rest = text.as_ref();
                while let Some((before, field)) = rest.split_once(&marker) {
                    let Some((index, after)) = field.split_once('\u{e001}') else {
                        break;
                    };
                    let Some(value) = index
                        .parse::<usize>()
                        .ok()
                        .and_then(|index| fields.get(index))
                    else {
                        break;
                    };
                    events.push(Event::Text(before.to_owned().into()));
                    events.push(Event::InlineHtml(value.as_str().into()));
                    rest = after;
                }
                events.push(Event::Text(rest.to_owned().into()));
            }
            event => events.push(event),
        }
    }
    html::push_html(&mut rendered, events.into_iter());
    rendered
}

fn timestamp(source: &str, now: i64) -> Option<(usize, String)> {
    let rest = source.strip_prefix("<t:")?;
    let end = rest.find('>')?;
    let (number, kind) = rest[..end].split_once(':').unwrap_or((&rest[..end], "f"));
    let value: i64 = number.parse().ok()?;
    let date = jiff::Timestamp::from_second(value).ok()?;
    let format = match kind {
        "t" => "%H:%M",
        "T" => "%H:%M:%S",
        "d" => "%d.%m.%Y",
        "D" => "%d %B %Y",
        "f" => "%d.%m.%Y %H:%M",
        "F" => "%A, %d %B %Y %H:%M",
        "R" => {
            let delta = now.saturating_sub(value);
            let seconds = delta.unsigned_abs();
            let (count, unit) = if seconds >= 86_400 {
                (seconds / 86_400, "дн.")
            } else if seconds >= 3_600 {
                (seconds / 3_600, "ч.")
            } else if seconds >= 60 {
                (seconds / 60, "мин.")
            } else {
                (seconds, "сек.")
            };
            let text = if delta >= 0 {
                format!("{count} {unit} назад")
            } else {
                format!("через {count} {unit}")
            };
            return Some((end + 4, format!("<code>{text}</code>")));
        }
        _ => return None,
    };
    Some((end + 4, format!("<code>{} UTC</code>", date.strftime(format))))
}

use super::*;
use makepad_widgets::makepad_draw::text::selection::{Cursor, Selection};

/// Composer markers per hotkey; the syntax is what `napas_telegram::parse_composer` reads.
fn markers(key: &KeyEvent) -> Option<(&'static str, &'static str)> {
    if !key.modifiers.control || key.modifiers.alt {
        return None;
    }
    Some(match (key.modifiers.shift, key.key_code) {
        (false, KeyCode::KeyB) => ("**", "**"),
        (false, KeyCode::KeyI) => ("__", "__"),
        (false, KeyCode::KeyU) => ("++", "++"),
        // shortcut: the URL is typed between the brackets, no dialog; add one if it gets asked for.
        (false, KeyCode::KeyK) => ("[", "](https://)"),
        (true, KeyCode::KeyX) => ("~~", "~~"),
        (true, KeyCode::KeyP) => ("||", "||"),
        (true, KeyCode::KeyM) => ("`", "`"),
        _ => return None,
    })
}

/// Wraps `text[start..end]` (byte offsets) in the markers; returns the new text and the new
/// selection. An empty selection leaves the cursor between the markers, a link puts it on the URL.
fn wrap(text: &str, start: usize, end: usize, open: &str, close: &str) -> Option<(String, usize, usize)> {
    let (start, end) = (start.min(end), start.max(end));
    if end > text.len() || !text.is_char_boundary(start) || !text.is_char_boundary(end) {
        return None;
    }
    let wrapped = format!("{}{open}{}{close}{}", &text[..start], &text[start..end], &text[end..]);
    let inner_end = end + open.len();
    Some(if close.starts_with("](") {
        let url = inner_end + 2;
        (wrapped, url, url + close.len() - 3)
    } else {
        (wrapped, start + open.len(), inner_end)
    })
}

impl App {
    /// Ctrl+B/I/U/K and Ctrl+Shift+X/P/M while the composer has focus.
    pub(crate) fn format_key_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        let Event::KeyDown(key) = event else { return false };
        let Some((open, close)) = markers(key) else { return false };
        let input = self.ui.text_input(cx, ids!(draft));
        if !cx.has_key_focus(input.area()) {
            return false;
        }
        let selection = input.selection();
        let text = input.text();
        let Some((text, from, to)) = wrap(&text, selection.anchor.index, selection.cursor.index, open, close)
        else {
            return false;
        };
        input.set_text(cx, &text);
        let at = |index| Cursor { index, prefer_next_row: false };
        input.set_selection(cx, Selection { anchor: at(from), cursor: at(to) });
        true
    }
}

#[test]
fn wraps_selection_and_places_the_cursor() {
    assert_eq!(wrap("say hi", 4, 6, "**", "**"), Some(("say **hi**".into(), 6, 8)));
    // Reversed selection and an empty one.
    assert_eq!(wrap("say hi", 6, 4, "__", "__"), Some(("say __hi__".into(), 6, 8)));
    assert_eq!(wrap("ab", 1, 1, "||", "||"), Some(("a||||b".into(), 3, 3)));
    // A link selects the placeholder URL.
    let (text, from, to) = wrap("go here", 3, 7, "[", "](https://)").unwrap();
    assert_eq!(&text[from..to], "https://");
    // Cyrillic is multi-byte: offsets inside a char are refused.
    assert_eq!(wrap("привет", 1, 2, "**", "**"), None);
    assert_eq!(wrap("привет", 0, 4, "**", "**"), Some(("**пр**ивет".into(), 2, 6)));
}

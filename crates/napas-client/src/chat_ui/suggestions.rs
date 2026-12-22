use super::*;
use napas_telegram::PackSticker;

const TILES: [&[LiveId]; 6] = [
    ids!(suggestion_a),
    ids!(suggestion_b),
    ids!(suggestion_c),
    ids!(suggestion_d),
    ids!(suggestion_e),
    ids!(suggestion_f),
];

fn single_emoji(text: &str) -> Option<&str> {
    if text.len() > 128 {
        return None;
    }
    let mut chars = text.chars();
    match chars.next()? {
        '🇦'..='🇿' => {
            return (matches!(chars.next(), Some('🇦'..='🇿')) && chars.next().is_none())
                .then_some(text);
        }
        '🏴' if chars.as_str().starts_with('\u{e0067}') => {
            return matches!(
                chars.as_str(),
                "\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}"
                    | "\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}"
                    | "\u{e0067}\u{e0062}\u{e0077}\u{e006c}\u{e0073}\u{e007f}"
            )
            .then_some(text);
        }
        '0'..='9' | '#' | '*' => {
            return matches!(chars.as_str(), "\u{20e3}" | "\u{fe0f}\u{20e3}").then_some(text);
        }
        _ => {}
    }
    for part in text.split('\u{200d}') {
        let mut chars = part.chars();
        let base = chars.next()?;
        // Makepad covers default emoji presentation. These symbols default to text.
        const SYMBOLS: &str = concat!(
            "©®™↔↕↖↗↘↙‼⁉ℹ↩↪⌨⏏⏭⏮⏯⏱⏲⏸⏹⏺Ⓜ▪▫▶◀◻◼☀☁☂☃☄☎☑☘☝☠☢☣☦☪☮☯☸☹☺♀♂",
            "♟♠♣♥♦♨♻♾⚒⚔⚕⚖⚗⚙⚛⚜⚠⚧⚰⚱⛈⛏⛑⛓⛩⛰⛱⛴⛷⛸⛹✂✈✉✌✍✏✒✔✖✝✡✳✴❄❇❣❤➡⤴⤵⬅⬆⬇〰〽㊗㊙🅰🅱🅾🅿🈂🈷",
            "🌡🌤🌥🌦🌧🌨🌩🌪🌫🌬🌶🍽🎖🎗🎙🎚🎛🎞🎟🏋🏌🏍🏎🏔🏕🏖🏗🏘🏙🏚🏛🏜🏝🏞🏟🏳🏵🏷🐿👁📽🕉🕊🕯🕰🕳🕴🕵🕶🕷🕸🕹🖇🖊🖋🖌🖍🖐🖥🖨🖱🖲🖼🗂🗃🗄🗑🗒🗓🗜🗝🗞🗡🗣🗨🗯🗳🗺🛋🛍🛎🛏🛠🛡🛢🛣🛤🛥🛩🛰🛳",
        );
        if matches!(base, '\u{fe0f}' | '🏻'..='🏿' | '🇦'..='🇿')
            || !(makepad_widgets::makepad_platform::font_policy::needs_emoji_presentation(
                &part[..base.len_utf8()],
            ) || SYMBOLS.contains(base))
        {
            return None;
        }
        let tail = chars
            .as_str()
            .strip_prefix('\u{fe0f}')
            .unwrap_or(chars.as_str());
        if !tail.is_empty()
            && !matches!(
                (tail.chars().next(), tail.chars().nth(1)),
                (Some('🏻'..='🏿'), None)
            )
        {
            return None;
        }
    }
    Some(text)
}

#[derive(Default)]
pub(super) struct Suggestions {
    pub(super) timer: Timer,
    pub(super) cache: HashMap<String, Vec<PackSticker>>,
    pub(super) pending: HashSet<String>,
    pub(super) requested_packs: bool,
    pub(super) installed: HashMap<String, Vec<PackSticker>>,
    emoji: String,
    shown: Vec<PackSticker>,
}

impl Suggestions {
    pub(super) fn remember(&mut self, items: &[PackSticker]) {
        for item in items {
            if let Some(emoji) = item.emoji() {
                let group = self
                    .installed
                    .entry(emoji.replace('\u{fe0f}', ""))
                    .or_default();
                if group.len() < TILES.len() && !group.iter().any(|s| s.id() == item.id()) {
                    group.push(item.clone());
                }
            }
        }
    }
}

impl App {
    fn suggestion_allowed(&self) -> bool {
        self.can_pick_sticker()
            && !self.chat.quiet
            && !self.chat.picker.open
            && self.chat.tab != Tab::Friends
    }

    pub(super) fn sync_suggestions(&mut self, cx: &mut Cx) {
        let draft = self.ui.text_input(cx, ids!(draft)).text();
        let emoji = single_emoji(&draft)
            .filter(|_| self.suggestion_allowed())
            .unwrap_or("");
        let s = &mut self.chat.suggestions;
        if s.emoji == emoji {
            return;
        }
        cx.stop_timer(s.timer);
        s.timer = Timer::empty();
        s.emoji = emoji.to_owned();
        s.shown.clear();
        self.ui.view(cx, ids!(suggestions)).set_visible(cx, false);
        if !emoji.is_empty() {
            s.timer = cx.start_timeout(0.3);
        }
    }

    pub(super) fn ask_stickers(&mut self, cx: &mut Cx) {
        self.chat.suggestions.timer = Timer::empty();
        let s = &self.chat.suggestions;
        let emoji = s.emoji.clone();
        if emoji.is_empty() {
            return;
        }
        if !s.cache.contains_key(&emoji)
            && !s.pending.contains(&emoji)
            && self.chat.send(Request::Suggest(emoji.clone()))
        {
            self.chat.suggestions.pending.insert(emoji);
        }
        if !self.chat.suggestions.requested_packs {
            self.chat.suggestions.requested_packs = self.chat.send(Request::InstalledStickers);
        }
        self.render_suggestions(cx);
    }

    pub(super) fn render_suggestions(&mut self, cx: &mut Cx) {
        let s = &mut self.chat.suggestions;
        if s.emoji.is_empty() || !s.timer.is_empty() {
            return;
        }
        s.shown.clear();
        for item in s
            .installed
            .get(&s.emoji.replace('\u{fe0f}', ""))
            .into_iter()
            .flatten()
            .chain(s.cache.get(&s.emoji).into_iter().flatten())
        {
            if !s.shown.iter().any(|other| other.id() == item.id()) {
                s.shown.push(item.clone());
                if s.shown.len() == TILES.len() {
                    break;
                }
            }
        }
        self.ui
            .view(cx, ids!(suggestions))
            .set_visible(cx, !s.shown.is_empty());
        for (i, key) in TILES.iter().enumerate() {
            let tile = self.ui.widget(cx, key);
            let item = self.chat.suggestions.shown.get(i);
            tile.set_visible(cx, item.is_some());
            let Some(item) = item else { continue };
            let id = item.id();
            let p = &self.chat.picker;
            let preview = p.previews.get(&id);
            post_image(
                cx,
                &tile,
                ids!(sticker_art),
                preview.and_then(Option::as_ref),
            );
            tile.button(cx, ids!(sticker_send)).set_text(
                cx,
                match preview {
                    None => "…",
                    Some(None) => "×",
                    Some(Some(_)) => "",
                },
            );
            if preview.is_none()
                && p.pending.len() < 2
                && !p.pending.contains(&id)
                && self
                    .chat
                    .send(Request::PackPreview(p.revision, item.clone()))
            {
                self.chat.picker.pending.insert(id);
            }
        }
    }

    pub(super) fn suggestion_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let s = &self.chat.suggestions;
        if s.shown.is_empty()
            || !self.suggestion_allowed()
            || self.ui.text_input(cx, ids!(draft)).text() != s.emoji
        {
            return false;
        }
        for (key, item) in TILES.iter().zip(&s.shown) {
            if self
                .ui
                .widget(cx, key)
                .button(cx, ids!(sticker_send))
                .clicked(actions)
                && self
                    .chat
                    .picker
                    .previews
                    .get(&item.id())
                    .is_some_and(Option::is_some)
            {
                self.submit_message(
                    cx,
                    "[Стикер]",
                    Some(compose::Special::Suggestion(item.clone())),
                );
                return true;
            }
        }
        false
    }
}

#[test]
fn one_emoji_only() {
    for emoji in [
        "🏴\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}",
        "😀",
        "❤️",
        "👩🏽‍💻",
        "🇺🇦",
        "1️⃣",
        "👍🏿",
    ] {
        assert_eq!(single_emoji(emoji), Some(emoji));
    }
    for text in [
        "",
        " ",
        " 😀",
        "😀 ",
        "😀\n",
        "️",
        "❤️️",
        "1",
        "я",
        "👍!",
        "🇺",
        "😀😀",
        "🏽",
        "👩‍",
        "a️",
    ] {
        assert_eq!(single_emoji(text), None);
    }
}

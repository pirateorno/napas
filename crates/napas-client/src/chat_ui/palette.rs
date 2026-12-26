//! Command palette: Ctrl+P anywhere, Ctrl+K outside the composer (there it inserts a link).
//! Finds loaded chats, Personas and app actions by name; Up/Down pick, Enter runs, Esc closes.

use super::*;

// shortcut: 12 fixed rows like the Persona menu; make it a PortalList if more results are needed.
const ROWS: [&[LiveId]; 12] = [
    ids!(palette_0), ids!(palette_1), ids!(palette_2), ids!(palette_3),
    ids!(palette_4), ids!(palette_5), ids!(palette_6), ids!(palette_7),
    ids!(palette_8), ids!(palette_9), ids!(palette_10), ids!(palette_11),
];

#[derive(Clone)]
enum Target {
    Chat(EntityId),
    /// The board and the card.
    Card(usize, u64),
    Persona(String),
    Lock,
    Home,
    Settings,
    #[cfg(feature = "telegram")]
    Saved,
    #[cfg(all(windows, feature = "spotify"))]
    Music,
}

#[derive(Default)]
pub(crate) struct Palette {
    open: bool,
    /// Only cards of the board, for Ctrl+F there.
    cards: bool,
    found: Vec<(String, Target)>,
    selected: usize,
    focus: NextFrame,
}

/// How well `label` matches the lowercased `query`, best first: its first word starts with the
/// query, every query word starts a label word, the query is somewhere inside.
fn rank(label: &str, query: &str) -> Option<u8> {
    let label = label.to_lowercase();
    let words = || label.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty());
    if query.is_empty() || words().next().is_some_and(|word| word.starts_with(query)) {
        return Some(0);
    }
    if query.split_whitespace().all(|part| words().any(|word| word.starts_with(part))) {
        return Some(1);
    }
    label.contains(query).then_some(2)
}

/// The matching items, best rank first and in their given order within a rank.
fn best<T>(items: Vec<(String, T)>, query: &str) -> Vec<(String, T)> {
    let query = query.trim().to_lowercase();
    let mut hits: Vec<_> = items
        .into_iter()
        .filter_map(|item| Some((rank(&item.0, &query)?, item)))
        .collect();
    hits.sort_by_key(|(rank, _)| *rank);
    hits.into_iter().take(ROWS.len()).map(|(_, item)| item).collect()
}

/// Chats worth jumping to: no categories or voice rooms, no Telegram comment threads.
fn listed(chat: &ChatUi, channel: &napas_core::model::UnifiedChannel) -> bool {
    if channel.name.is_empty()
        || matches!(channel.kind, ChannelKind::Category | ChannelKind::Voice | ChannelKind::Stage)
    {
        return false;
    }
    // Comment threads are all called «Комментарии»: they open from their post.
    #[cfg(feature = "telegram")]
    if chat.is_telegram() && channel.parent.as_ref().is_some_and(|parent| !chat.is_forum(parent)) {
        return false;
    }
    #[cfg(not(feature = "telegram"))]
    let _ = chat;
    true
}

impl App {
    /// Opens on its hotkeys; while open it takes the keyboard and the mouse like a modal.
    pub(crate) fn palette_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        if self.vault.is_none() {
            return false;
        }
        if !self.chat.palette.open {
            if let Event::KeyDown(key) = event
                && key.modifiers.control
                && (key.key_code == KeyCode::KeyP
                    || key.key_code == KeyCode::KeyK
                        && !cx.has_key_focus(self.ui.text_input(cx, ids!(draft)).area()))
            {
                self.open_palette(cx);
                return true;
            }
            return false;
        }
        if self.chat.palette.focus.is_event(event).is_some() {
            // NextFrame runs before that frame's draw: wait until the field has been drawn.
            let query = self.ui.widget(cx, ids!(palette_query));
            if query.area().is_valid(cx) {
                query.set_key_focus(cx);
            } else {
                self.chat.palette.focus = cx.new_next_frame();
            }
            return false;
        }
        match event {
            Event::KeyDown(key) => {
                let count = self.chat.palette.found.len();
                match key.key_code {
                    KeyCode::Escape => self.close_palette(cx),
                    KeyCode::KeyP | KeyCode::KeyK if key.modifiers.control => self.close_palette(cx),
                    KeyCode::ArrowUp | KeyCode::ArrowDown if count > 0 => {
                        let step = if key.key_code == KeyCode::ArrowUp { count - 1 } else { 1 };
                        self.chat.palette.selected = (self.chat.palette.selected + step) % count;
                        self.show_palette_rows(cx);
                    }
                    KeyCode::ReturnKey => self.run_palette(cx, self.chat.palette.selected),
                    _ => self.ui.widget(cx, ids!(palette)).handle_event(cx, event, &mut Scope::empty()),
                }
                true
            }
            Event::MouseDown(mouse) if !area_contains(cx, self.ui.view(cx, ids!(palette_card)).area(), mouse.abs) => {
                self.close_palette(cx);
                true
            }
            Event::MouseDown(_)
            | Event::MouseUp(_)
            | Event::MouseMove(_)
            | Event::Scroll(_)
            | Event::KeyUp(_)
            | Event::TextInput(_)
            | Event::TextCopy(_)
            | Event::TextCut(_) => {
                self.ui.widget(cx, ids!(palette)).handle_event(cx, event, &mut Scope::empty());
                true
            }
            Event::Actions(actions) => {
                if let Some(query) = self.ui.text_input(cx, ids!(palette_query)).changed(actions) {
                    self.filter_palette(cx, &query);
                    return true;
                }
                if let Some(index) = ROWS.iter().position(|row| self.ui.button(cx, row).clicked(actions)) {
                    self.run_palette(cx, index);
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    /// The search of the board.
    pub(super) fn find_card(&mut self, cx: &mut Cx) {
        self.open_palette(cx);
        self.chat.palette.cards = true;
        self.filter_palette(cx, "");
    }

    fn open_palette(&mut self, cx: &mut Cx) {
        self.chat.palette.cards = false;
        self.chat.palette.open = true;
        self.chat.palette.focus = cx.new_next_frame();
        self.ui.text_input(cx, ids!(palette_query)).set_text(cx, "");
        self.ui.view(cx, ids!(palette)).set_visible(cx, true);
        self.filter_palette(cx, "");
    }

    pub(crate) fn close_palette(&mut self, cx: &mut Cx) {
        if !std::mem::take(&mut self.chat.palette.open) {
            return;
        }
        self.chat.palette.found.clear();
        self.ui.view(cx, ids!(palette)).set_visible(cx, false);
        self.ui.redraw(cx);
    }

    fn filter_palette(&mut self, cx: &mut Cx, query: &str) {
        let mut items = vec![("Заблокировать".to_owned(), Target::Lock), ("Главная".to_owned(), Target::Home)];
        items.push(("Настройки".to_owned(), Target::Settings));
        #[cfg(feature = "telegram")]
        {
            if self.chat.is_telegram() && self.chat.saved_messages_id().is_some() {
                items.push(("Новое сообщение в Избранное".to_owned(), Target::Saved));
            }
        }
        #[cfg(all(windows, feature = "spotify"))]
        items.push(("Музыка".to_owned(), Target::Music));
        if !self.personas_broken {
            for group in &self.personas.groups {
                for persona in group.personas.iter().filter(|persona| persona.id != self.personas.active) {
                    let label = format!("Персона: {} · {}", persona.name, group.name);
                    items.push((label, Target::Persona(persona.id.clone())));
                }
            }
        }
        let snapshot = &self.chat.snapshot;
        for channel in snapshot.channels.iter().filter(|channel| listed(&self.chat, channel)) {
            let mut label = match channel.kind {
                ChannelKind::Text => format!("# {}", channel.name),
                _ => channel.name.clone(),
            };
            // Discord servers repeat channel names: say whose it is.
            if let Some(guild) = channel.guild.as_ref().and_then(|id| snapshot.guilds.iter().find(|guild| &guild.id == id)) {
                label.push_str(&format!(" · {}", guild.name));
            }
            items.push((label, Target::Chat(channel.id.clone())));
        }
        if self.chat.palette.cards {
            items.clear();
        }
        let cards = self.chat.board.cards().into_iter().filter(|(.., text)| !text.is_empty());
        items.extend(cards.map(|(board, card, text)| (text, Target::Card(board, card))));
        self.chat.palette.found = best(items, query);
        self.chat.palette.selected = 0;
        self.show_palette_rows(cx);
    }

    fn show_palette_rows(&mut self, cx: &mut Cx) {
        let palette = &self.chat.palette;
        for (index, row) in ROWS.iter().enumerate() {
            let button = self.ui.button(cx, row);
            let item = palette.found.get(index);
            button.set_visible(cx, item.is_some());
            if let Some((label, _)) = item {
                let mark = if index == palette.selected { "›  " } else { "    " };
                // A card may hold a whole message.
                let label: String = label.chars().take(70).collect();
                button.set_text(cx, &format!("{mark}{label}"));
            }
        }
        self.ui.label(cx, ids!(palette_empty)).set_visible(cx, palette.found.is_empty());
        self.ui.redraw(cx);
    }

    fn run_palette(&mut self, cx: &mut Cx, index: usize) {
        let Some((_, target)) = self.chat.palette.found.get(index).cloned() else { return };
        self.close_palette(cx);
        match target {
            Target::Chat(id) => {
                if self.chat.home {
                    self.show_home(cx, false);
                }
                self.open_chat(cx, id, None);
            }
            Target::Card(board, card) => self.show_board_card(cx, board, card),
            Target::Persona(id) => self.switch_persona(cx, id),
            Target::Lock => self.lock_vault(cx),
            Target::Home => self.show_home(cx, true),
            Target::Settings => self.open_settings(cx, settings::SettingsPage::Look),
            #[cfg(feature = "telegram")]
            Target::Saved => {
                if self.chat.home {
                    self.show_home(cx, false);
                }
                if self.open_saved_messages(cx) {
                    self.ui.widget(cx, ids!(draft)).set_key_focus(cx);
                }
            }
            #[cfg(all(windows, feature = "spotify"))]
            Target::Music => self.show_music(cx),
        }
    }
}

#[cfg(test)]
#[test]
fn palette_ranks_word_prefixes_before_substrings() {
    let items = ["Избранное", "Новое сообщение в Избранное", "# general · Rust", "Генерал", "Заблокировать"]
        .map(|label| (label.to_owned(), ()))
        .to_vec();
    let found = |query| best(items.clone(), query).into_iter().map(|(label, _)| label).collect::<Vec<_>>();
    assert_eq!(found("ИЗБ"), ["Избранное", "Новое сообщение в Избранное"]);
    assert_eq!(found("нов изб"), ["Новое сообщение в Избранное"]);
    assert_eq!(found("gen"), ["# general · Rust"]);
    assert_eq!(found("ран"), ["Избранное", "Новое сообщение в Избранное"]);
    assert_eq!(found("  ").len(), items.len());
    assert!(found("xyz").is_empty());
    let many = (0..40).map(|n| (format!("чат {n}"), ())).collect();
    assert_eq!(best(many, "чат").len(), ROWS.len());
}

#[cfg(all(test, windows, feature = "fixture-preview"))]
#[test]
fn palette_opens_the_picked_chat() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    let (send, requests) = std::sync::mpsc::sync_channel(16);
    app.chat.outgoing = Some(send);
    let id = EntityId { service: napas_core::model::ServiceId("telegram".into()), remote: "chat:77".into() };
    app.chat.snapshot.channels.push(napas_core::model::UnifiedChannel {
        id: id.clone(),
        guild: None,
        parent: None,
        name: "Книжный клуб".into(),
        kind: ChannelKind::GroupDirect,
        participants: vec![],
        position: None,
        topic: None,
    });
    app.open_palette(&mut cx);
    assert!(app.ui.view(&cx, ids!(palette)).visible());
    app.filter_palette(&mut cx, "клуб");
    let row = app.ui.button(&cx, ids!(palette_0));
    assert!(row.visible() && row.text().contains("Книжный клуб"), "{}", row.text());
    assert!(!app.ui.button(&cx, ids!(palette_1)).visible());
    app.run_palette(&mut cx, 0);
    assert!(!app.ui.view(&cx, ids!(palette)).visible());
    assert!(std::iter::from_fn(|| requests.try_recv().ok())
        .any(|request| matches!(request, Request::Open(_, channel, None, _) if channel == id)));
}

//! Dynamic Island, like the iPhone's: a black pill at the top centre of the
//! window that grows into a card. It holds the playing track (`music.rs`):
//! compact with the cover and an equalizer, a card with lyrics, time and
//! buttons while the mouse is over it. A new message from another chat takes
//! its place for a while. While Napas is in the background the island lives
//! in a topmost window at the top of the desktop (`island_window.rs`).

use napas_telegram::split_topic;

use super::*;

/// How long a message stays on the island.
const MESSAGE_FOR: f64 = 6.0;
/// Older messages arrive in bulk when the account catches up after a reconnect.
const FRESH_MS: i64 = 60_000;
const MAX_TEXT: usize = 44;
/// Hover, the equalizer, the time and the lyrics move at this pace.
const TICK: f64 = 0.12;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Shape {
    Compact,
    Card,
    Message,
}

impl Shape {
    fn size(self) -> DVec2 {
        match self {
            Shape::Compact => dvec2(210.0, 38.0),
            Shape::Card => dvec2(420.0, 196.0),
            Shape::Message => dvec2(400.0, 76.0),
        }
    }

    fn radius(self) -> f64 {
        match self {
            Shape::Compact => 19.0,
            Shape::Card => 34.0,
            Shape::Message => 38.0,
        }
    }

    fn content(self) -> &'static [LiveId] {
        match self {
            Shape::Compact => ids!(island_compact),
            Shape::Card => ids!(island_card),
            Shape::Message => ids!(island_message),
        }
    }
}

#[derive(Default)]
pub(super) struct Island {
    /// The chat of the message on the island.
    pub(super) chat: Option<EntityId>,
    reminder: Option<EntityId>,
    message_timer: Timer,
    /// Napas's own window is in the background: the island goes to the desktop.
    pub(super) background: bool,
    pub(crate) anonymous: bool,
    /// The island is on the desktop now, not in the window.
    notice: bool,
    #[cfg(windows)]
    window: crate::island_window::IslandWindow,
    /// What the island shows or grows into; None while hidden.
    shape: Option<Shape>,
    /// Its size on screen, on the way to `shape`'s.
    size: DVec2,
    frame: NextFrame,
    tick: Timer,
    ticks: u32,
    hover: bool,
    /// The mouse in the main window, for hover.
    mouse: DVec2,
    /// A press on the card's bars: the click under it must not open the tab.
    bar_press: bool,
}

impl ChatUi {
    /// Whether a new message deserves the island: fresh and from an unmuted chat.
    fn wants_island(&self, row: &ChatMessage, now_ms: i64) -> bool {
        let channel = &row.message.channel;
        let forum = split_topic(channel).map(|(forum, _)| forum);
        now_ms.saturating_sub(row.message.sent_at_unix_ms) < FRESH_MS
            && !std::iter::once(channel)
                .chain(forum.as_ref())
                .any(|id| self.chat_muted(id, now_ms / 1000))
    }

    fn island_lines(&self, row: &ChatMessage) -> (String, String) {
        if self.island.anonymous {
            return ("Napas".into(), "Новое сообщение".into());
        }
        let channel = &row.message.channel;
        let title = self.user_name(channel).to_owned();
        if !self.notify_default(channel).previews {
            return (title, "Новое сообщение".into());
        }
        let mut text: String = preview(&row.message.body).chars().take(MAX_TEXT).collect();
        if row.message.author != *channel {
            text = format!("{}: {text}", self.user_name(&row.message.author));
        }
        (title, text)
    }
}

/// A round picture on the island: a photo, or the title's first letter.
pub(super) fn island_picture(cx: &mut Cx, avatar: &WidgetRef, title: &str, photo: Option<Texture>) {
    let initial: String = title.chars().next().map_or("?".into(), |ch| ch.to_uppercase().collect());
    avatar.label(cx, ids!(avatar)).set_text(cx, &initial);
    super::rows::bind_avatar_photo(cx, avatar, photo);
}

impl App {
    /// Both faces of the island: in the window and on the desktop.
    pub(super) fn island_faces(&self, cx: &mut Cx) -> [WidgetRef; 2] {
        [self.ui.widget(cx, ids!(island)), self.ui.widget(cx, ids!(island_notice))]
    }

    pub(super) fn show_island(&mut self, cx: &mut Cx, row: ChatMessage) {
        if self.vault_locked() || !self.chat.wants_island(&row, unix_millis()) {
            return;
        }
        let (title, text) = self.chat.island_lines(&row);
        #[cfg(windows)]
        if self.chat.island.background {
            self.notify_windows(
                cx,
                &row.message.channel,
                &row.message.id,
                &title,
                &text,
                false,
            );
        }
        self.island_message(cx, row.message.channel, None, &title, &text);
    }

    pub(super) fn show_reminder(
        &mut self,
        cx: &mut Cx,
        channel: EntityId,
        id: EntityId,
        text: String,
    ) {
        let text = if self.chat.island.anonymous {
            "Сообщение"
        } else {
            &text
        };
        #[cfg(windows)]
        self.notify_windows(cx, &channel, &id, "Напоминание", text, true);
        self.island_message(cx, channel, Some(id), "Напоминание", text);
    }

    fn island_message(
        &mut self,
        cx: &mut Cx,
        channel: EntityId,
        reminder: Option<EntityId>,
        title: &str,
        text: &str,
    ) {
        self.chat.island.reminder = reminder;
        // A topic shows its forum's photo.
        let peer = split_topic(&channel).map_or_else(|| channel.clone(), |(forum, _)| forum);
        let photo = if self.chat.island.anonymous { None } else { self.chat.avatar_photo(&peer) };
        for face in self.island_faces(cx) {
            face.label(cx, ids!(island_title)).set_text(cx, title);
            face.label(cx, ids!(island_text)).set_text(cx, text);
            island_picture(
                cx,
                &face.widget(cx, ids!(island_avatar)),
                title,
                photo.clone(),
            );
        }
        self.chat.island.chat = Some(channel);
        cx.stop_timer(self.chat.island.message_timer);
        self.chat.island.message_timer = cx.start_timeout(MESSAGE_FOR);
        self.update_island(cx);
    }

    /// A chat photo that came after the island showed its initial.
    pub(super) fn island_photo(&mut self, cx: &mut Cx, peer: &EntityId, photo: Option<Texture>) {
        if self.chat.island.anonymous {
            return;
        }
        let Some(chat) = &self.chat.island.chat else { return };
        if split_topic(chat).map_or_else(|| chat.clone(), |(forum, _)| forum) != *peer || photo.is_none() {
            return;
        }
        for face in self.island_faces(cx) {
            super::rows::bind_avatar_photo(cx, &face.widget(cx, ids!(island_avatar)), photo.clone());
        }
        self.ui.redraw(cx);
    }

    /// Picks what the island shows and where, and starts it growing there.
    pub(crate) fn update_island(&mut self, cx: &mut Cx) {
        let island = &self.chat.island;
        #[cfg(all(windows, feature = "spotify"))]
        let (music, off) = (self.music_on_island(island.background), self.chat.music.island_off);
        #[cfg(not(all(windows, feature = "spotify")))]
        let (music, off) = (false, false);
        let target = if off || self.vault_locked() {
            None
        } else if island.chat.is_some() {
            Some(Shape::Message)
        } else if music {
            Some(if island.hover { Shape::Card } else { Shape::Compact })
        } else {
            None
        };
        #[cfg(windows)]
        let notice = island.background && self.chat.island.window.ready();
        #[cfg(not(windows))]
        let notice = false;
        let Some(target) = target else {
            return self.hide_island(cx);
        };
        let island = &mut self.chat.island;
        let moved = island.shape.is_some() && island.notice != notice;
        if island.shape == Some(target) && !moved {
            return;
        }
        if island.shape.is_none() || moved {
            // It appears small and grows, as on the iPhone.
            island.size = target.size() * 0.55;
            if moved {
                self.hide_faces(cx);
            }
        }
        let island = &mut self.chat.island;
        island.shape = Some(target);
        island.notice = notice;
        if island.tick.0 == 0 {
            island.tick = cx.start_interval(TICK);
        }
        island.frame = cx.new_next_frame();
        let face = if notice { ids!(island_notice) } else { ids!(island) };
        // The content shows once the island has its size.
        for shape in [Shape::Compact, Shape::Card, Shape::Message] {
            self.ui.widget(cx, face).widget(cx, shape.content()).set_visible(cx, false);
        }
        self.ui.widget(cx, ids!(island)).set_visible(cx, !notice);
        self.apply_island_size(cx);
    }

    /// A chat was read, here or on another device: its messages are not news any more.
    pub(super) fn chat_was_read(&mut self, cx: &mut Cx, channel: &EntityId) {
        #[cfg(windows)]
        self.chat.notifications.dismiss(channel);
        if self.chat.island.chat.as_ref() == Some(channel) && self.chat.island.reminder.is_none() {
            cx.stop_timer(self.chat.island.message_timer);
            self.chat.island.chat = None;
            self.update_island(cx);
        }
    }

    fn hide_faces(&mut self, cx: &mut Cx) {
        self.ui.widget(cx, ids!(island)).set_visible(cx, false);
        #[cfg(windows)]
        self.chat.island.window.hide();
    }

    fn hide_island(&mut self, cx: &mut Cx) {
        let island = &mut self.chat.island;
        island.shape = None;
        island.hover = false;
        cx.stop_timer(island.tick);
        island.tick = Timer(0);
        self.hide_faces(cx);
        self.ui.redraw(cx);
    }

    pub(super) fn apply_island_size(&mut self, cx: &mut Cx) {
        let Some(shape) = self.chat.island.shape else { return };
        let size = self.chat.island.size;
        let radius = shape.radius().min(size.y * 0.5);
        if self.chat.island.notice {
            #[cfg(windows)]
            if !self.chat.island.window.show((size.x, size.y), radius) {
                return self.hide_island(cx);
            }
            self.ui.view(cx, ids!(island_notice)).set_uniform(cx, live_id!(radius), &[radius as f32]);
        } else {
            // Centred, unless that puts it over the tabs: then just right of them.
            let tabs = [ids!(home_service), ids!(discord_service), ids!(telegram_service), ids!(music_service)]
                .into_iter()
                .map(|tab| self.ui.widget(cx, tab))
                .filter(|tab| tab.visible())
                .map(|tab| { let rect = tab.area().rect(cx); rect.pos.x + rect.size.x })
                .fold(0.0, f64::max);
            let slot = self.ui.view(cx, ids!(island_slot));
            let width = slot.area().rect(cx).size.x;
            if let Some(mut slot) = slot.borrow_mut() {
                slot.layout.padding.left = (2.0 * (tabs + 12.0) + size.x - width).clamp(0.0, (width - size.x).max(0.0));
            }
            let island = self.ui.view(cx, ids!(island));
            if let Some(mut view) = island.borrow_mut() {
                view.walk.width = Size::Fixed(size.x);
                view.walk.height = Size::Fixed(size.y);
            }
            island.set_uniform(cx, live_id!(radius), &[radius as f32]);
        }
        self.ui.redraw(cx);
    }

    /// One frame of the island's growth; the content shows at the end.
    fn grow_island(&mut self, cx: &mut Cx) {
        let Some(shape) = self.chat.island.shape else { return };
        let island = &mut self.chat.island;
        let target = shape.size();
        island.size += (target - island.size) * 0.3;
        let done = (target - island.size).length() < 0.75;
        if done {
            island.size = target;
            let face = if island.notice { ids!(island_notice) } else { ids!(island) };
            self.ui.widget(cx, face).widget(cx, shape.content()).set_visible(cx, true);
        } else {
            island.frame = cx.new_next_frame();
        }
        self.apply_island_size(cx);
    }

    fn island_hovered(&self, cx: &mut Cx) -> bool {
        if self.chat.island.notice {
            #[cfg(windows)]
            return self.chat.island.window.cursor_inside();
        }
        let rect = self.ui.widget(cx, ids!(island)).area().rect(cx);
        let mouse = self.chat.island.mouse;
        mouse.x >= rect.pos.x
            && mouse.y >= rect.pos.y
            && mouse.x < rect.pos.x + rect.size.x
            && mouse.y < rect.pos.y + rect.size.y
    }

    fn island_tick(&mut self, cx: &mut Cx) {
        if self.chat.island.shape.is_none() {
            return;
        }
        let hover = self.island_hovered(cx);
        if hover != self.chat.island.hover {
            self.chat.island.hover = hover;
            self.update_island(cx);
        }
        #[cfg(all(windows, feature = "spotify"))]
        self.tick_music_island(cx);
        // About once a second: Win+D («Show desktop») hides even topmost windows.
        self.chat.island.ticks = self.chat.island.ticks.wrapping_add(1);
        if self.chat.island.notice && self.chat.island.ticks.is_multiple_of(8) {
            self.apply_island_size(cx);
        }
    }

    /// Focus, timers and the mouse: the island follows Napas's window between
    /// the window and the desktop.
    /// The window is gone (tray): the island leaves it for the desktop.
    #[cfg(windows)]
    pub(crate) fn island_to_desktop(&mut self, cx: &mut Cx) {
        self.chat.island.background = true;
        self.update_island(cx);
    }

    pub(super) fn island_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        // Once Makepad has made the island window it hides until it is needed.
        #[cfg(windows)]
        self.chat.island.window.ready();
        #[cfg(all(windows, feature = "spotify"))]
        if matches!(event, Event::MouseDown(_)) {
            self.chat.island.bar_press = self.music_bar_event(cx, event);
        } else {
            self.music_bar_event(cx, event);
        }
        let main = self.ui.window(cx, ids!(main_window)).window_id();
        match event {
            Event::MouseMove(moved) if Some(moved.window_id) == main => {
                self.chat.island.mouse = moved.abs;
                false
            }
            Event::WindowGotFocus(id) if Some(*id) == main => {
                #[cfg(windows)]
                self.chat.update_badge(true);
                self.chat.island.background = false;
                self.update_island(cx);
                false
            }
            Event::WindowLostFocus(id) if Some(*id) == main => {
                self.chat.island.background = true;
                self.update_island(cx);
                false
            }
            Event::NextFrame(frame) if frame.set.contains(&self.chat.island.frame) => {
                self.grow_island(cx);
                false
            }
            _ if self.chat.island.message_timer.is_event(event).is_some() => {
                self.chat.island.chat = None;
                self.update_island(cx);
                true
            }
            _ if self.chat.island.tick.is_event(event).is_some() => {
                self.island_tick(cx);
                true
            }
            _ => false,
        }
    }

    pub(super) fn island_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let clicked = self.island_faces(cx).iter().any(|face| face.button(cx, ids!(island_open)).clicked(actions));
        if !clicked {
            return false;
        }
        if std::mem::take(&mut self.chat.island.bar_press) {
            return true;
        }
        #[cfg(windows)]
        if self.chat.island.notice {
            // Hidden in the tray, the window comes back first.
            self.ui.window(cx, ids!(main_window)).set_visible(cx, true);
            crate::island_window::raise_main();
        }
        if let Some(chat) = self.chat.island.chat.take() {
            cx.stop_timer(self.chat.island.message_timer);
            if let Some(id) = self.chat.island.reminder.take() {
                self.open_in_service(cx, chat, Some(id));
            } else {
                if self.chat.home {
                    self.show_home(cx, false);
                }
                self.open_chat(cx, chat, None);
            }
            self.update_island(cx);
        } else {
            #[cfg(all(windows, feature = "spotify"))]
            self.show_music(cx);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(remote: &str) -> EntityId {
        EntityId {
            service: napas_core::model::ServiceId("telegram".into()),
            remote: remote.into(),
        }
    }

    fn message(channel: &str, author: &str, sent: i64) -> ChatMessage {
        ChatMessage::from(UnifiedMessage {
            id: id("message:1"),
            channel: id(channel),
            author: id(author),
            sent_at_unix_ms: sent,
            body: "**привет**   мир".into(),
            attachments: vec![],
        })
    }

    #[test]
    fn island_skips_stale_and_muted_chats_and_names_the_sender() {
        let mut chat = ChatUi::default();
        let now = 1_000_000_000;
        assert!(chat.wants_island(&message("chat", "chat", now - 1_000), now));
        assert!(!chat.wants_island(&message("chat", "chat", now - FRESH_MS), now));
        let muted = napas_telegram::DialogState {
            mute_until: i32::MAX,
            ..Default::default()
        };
        chat.telegram_dialogs.insert(id("chat"), muted);
        assert!(!chat.wants_island(&message("chat", "chat", now), now));

        let (_, own) = chat.island_lines(&message("dm", "dm", now));
        assert_eq!(own, "привет мир");
        let (_, group) = chat.island_lines(&message("group", "anna", now));
        assert_eq!(group, "Участник: привет мир");
        chat.island.anonymous = true;
        assert_eq!(chat.island_lines(&message("group", "anna", now)), ("Napas".into(), "Новое сообщение".into()));
    }
}

//! Floating Island: a capsule with the latest message from another chat. Over
//! the window while Prism has the focus, otherwise in a notice window above
//! every other window of the desktop. A click opens that chat; it hides itself
//! after a while. It also shows the track Spotify starts (`music.rs`).

use prism_telegram::split_topic;

use super::*;

const SHOW_FOR: f64 = 6.0;
/// Older messages arrive in bulk when the account catches up after a reconnect.
const FRESH_MS: i64 = 60_000;
const MAX_TEXT: usize = 44;

#[derive(Default)]
pub(super) struct Island {
    pub(super) chat: Option<EntityId>,
    /// The island shows the playing track and its controls.
    pub(super) music: bool,
    timer: Timer,
    /// Prism's own window is in the background: the island goes to the desktop.
    pub(super) background: bool,
    pub(super) notice: bool,
    #[cfg(windows)]
    window: crate::island_window::IslandWindow,
    /// Where the island was dragged in the window, from its centred place.
    offset: DVec2,
    /// A press on the island: where it began and the offset then.
    press: Option<(DVec2, DVec2)>,
    /// The press moved the island: its release is not a click.
    pub(super) dragged: bool,
}

/// A press that moves less than this is still a click.
const DRAG_SLOP: f64 = 4.0;

impl ChatUi {
    /// Whether a new message deserves the island: fresh and from an unmuted chat.
    fn wants_island(&self, row: &ChatMessage, now_ms: i64) -> bool {
        let channel = &row.message.channel;
        let forum = split_topic(channel).map(|(forum, _)| forum);
        now_ms.saturating_sub(row.message.sent_at_unix_ms) < FRESH_MS
            && !std::iter::once(channel)
                .chain(forum.as_ref())
                .any(|id| self.dialog_state(id).muted(now_ms / 1000))
    }

    fn island_lines(&self, row: &ChatMessage) -> (String, String) {
        let channel = &row.message.channel;
        let title = self.user_name(channel).to_owned();
        let mut text: String = preview(&row.message.body).chars().take(MAX_TEXT).collect();
        if row.message.author != *channel {
            text = format!("{}: {text}", self.user_name(&row.message.author));
        }
        (title, text)
    }
}

/// The capsule's round picture: a photo, or the title's first letter.
pub(super) fn island_avatar(cx: &mut Cx, capsule: &WidgetRef, title: &str, photo: Option<Texture>) {
    let avatar = capsule.widget(cx, ids!(island_avatar));
    let initial: String = title.chars().next().map_or("?".into(), |ch| ch.to_uppercase().collect());
    avatar.label(cx, ids!(avatar)).set_text(cx, &initial);
    super::rows::bind_avatar_photo(cx, &avatar, photo);
}

impl App {
    pub(super) fn show_island(&mut self, cx: &mut Cx, row: ChatMessage) {
        if !self.chat.wants_island(&row, unix_millis()) {
            return;
        }
        let (title, text) = self.chat.island_lines(&row);
        let capsule = self.present_island(cx, &title, &text, false);
        let channel = row.message.channel;
        // A topic shows its forum's photo.
        let peer = split_topic(&channel).map_or_else(|| channel.clone(), |(forum, _)| forum);
        let photo = self.chat.avatar_photo(&peer);
        island_avatar(cx, &capsule, &title, photo);
        self.chat.island.chat = Some(channel);
    }

    /// Shows the island with these lines, in the window or on the desktop
    /// while Prism is in the background, and returns the capsule shown.
    pub(super) fn present_island(&mut self, cx: &mut Cx, title: &str, text: &str, music: bool) -> WidgetRef {
        #[cfg(windows)]
        let notice = self.chat.island.background && self.chat.island.window.show();
        #[cfg(not(windows))]
        let notice = false;
        if !notice {
            self.hide_notice();
        }
        self.ui.widget(cx, ids!(island)).set_visible(cx, !notice);
        self.chat.island.notice = notice;
        self.chat.island.music = music;
        self.chat.island.chat = None;
        let capsule = self.ui.widget(cx, if notice { ids!(island_notice) } else { ids!(island) });
        capsule.label(cx, ids!(island_title)).set_text(cx, title);
        capsule.label(cx, ids!(island_text)).set_text(cx, text);
        capsule.widget(cx, ids!(island_controls)).set_visible(cx, music);
        self.keep_island(cx);
        capsule
    }

    pub(super) fn drop_island_timer(&mut self, cx: &mut Cx) {
        cx.stop_timer(self.chat.island.timer);
    }

    /// Restarts the island's time on screen.
    pub(super) fn keep_island(&mut self, cx: &mut Cx) {
        cx.stop_timer(self.chat.island.timer);
        self.chat.island.timer = cx.start_timeout(SHOW_FOR);
        self.ui.redraw(cx);
    }

    /// A chat photo that came after the island showed its initial.
    pub(super) fn island_photo(&mut self, cx: &mut Cx, peer: &EntityId, photo: Option<Texture>) {
        let Some(chat) = &self.chat.island.chat else { return };
        if split_topic(chat).map_or_else(|| chat.clone(), |(forum, _)| forum) != *peer || photo.is_none() {
            return;
        }
        for capsule in [ids!(island), ids!(island_notice)] {
            let avatar = self.ui.widget(cx, capsule).widget(cx, ids!(island_avatar));
            super::rows::bind_avatar_photo(cx, &avatar, photo.clone());
        }
        self.ui.redraw(cx);
    }

    fn hide_notice(&mut self) {
        if std::mem::take(&mut self.chat.island.notice) {
            #[cfg(windows)]
            self.chat.island.window.hide();
        }
    }

    pub(super) fn hide_island(&mut self, cx: &mut Cx) {
        cx.stop_timer(self.chat.island.timer);
        self.hide_notice();
        self.chat.island.chat = None;
        self.chat.island.music = false;
        self.ui.widget(cx, ids!(island)).set_visible(cx, false);
        self.ui.redraw(cx);
    }

    /// Timer and focus: the island follows Prism's window between the window
    /// and the desktop.
    pub(super) fn island_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        // Once Makepad has made the island window it hides until a message comes.
        #[cfg(windows)]
        self.chat.island.window.ready();
        let main = self.ui.window(cx, ids!(main_window)).window_id();
        self.drag_island(cx, event, main);
        match event {
            Event::WindowGotFocus(id) if Some(*id) == main => {
                self.chat.island.background = false;
                if self.chat.island.notice {
                    self.hide_island(cx);
                }
                #[cfg(all(windows, feature = "telegram"))]
                self.sync_music_island(cx);
                false
            }
            Event::WindowLostFocus(id) if Some(*id) == main => {
                self.chat.island.background = true;
                false
            }
            _ if self.chat.island.timer.is_event(event).is_some() => {
                self.hide_island(cx);
                #[cfg(all(windows, feature = "telegram"))]
                self.sync_music_island(cx);
                true
            }
            _ => false,
        }
    }

    /// Drags the island with the mouse: in the window by its margin, on the
    /// desktop by moving its window. Events pass on, so its buttons still work.
    fn drag_island(&mut self, cx: &mut Cx, event: &Event, main: Option<WindowId>) {
        #[cfg(windows)]
        let desktop = self.ui.window(cx, ids!(island_window)).window_id();
        match event {
            Event::MouseDown(down) if down.button.is_primary() => {
                self.chat.island.dragged = false;
                #[cfg(windows)]
                if Some(down.window_id) == desktop && self.chat.island.notice {
                    self.chat.island.window.begin_drag();
                    return;
                }
                let rect = self.ui.widget(cx, ids!(island)).area().rect(cx);
                let inside = down.abs.x >= rect.pos.x
                    && down.abs.y >= rect.pos.y
                    && down.abs.x < rect.pos.x + rect.size.x
                    && down.abs.y < rect.pos.y + rect.size.y;
                if Some(down.window_id) == main && !self.chat.island.notice && inside {
                    self.chat.island.press = Some((down.abs, self.chat.island.offset));
                }
            }
            Event::MouseMove(moved) => {
                #[cfg(windows)]
                if self.chat.island.window.drag(DRAG_SLOP) {
                    self.chat.island.dragged = true;
                    return;
                }
                let Some((start, offset)) = self.chat.island.press else { return };
                let delta = moved.abs - start;
                if !self.chat.island.dragged && delta.length() < DRAG_SLOP {
                    return;
                }
                self.chat.island.dragged = true;
                self.chat.island.offset = offset + delta;
                self.place_island(cx);
            }
            Event::MouseUp(_) => {
                self.chat.island.press = None;
                #[cfg(windows)]
                self.chat.island.window.end_drag();
            }
            Event::WindowGeomChange(change) if Some(change.window_id) == main => self.place_island(cx),
            _ => {}
        }
    }

    /// Keeps the dragged island inside the window: centred plus its offset.
    fn place_island(&mut self, cx: &mut Cx) {
        let width = self.chat.window_width;
        let size = self.ui.widget(cx, ids!(island)).area().rect(cx).size;
        let room = ((width - size.x.max(400.0)) * 0.5).max(0.0);
        let offset = &mut self.chat.island.offset;
        offset.x = offset.x.clamp(-room, room);
        // From under the tab bar down to well inside any window.
        offset.y = offset.y.clamp(-48.0, 640.0);
        let offset = *offset;
        if let Some(mut slot) = self.ui.view(cx, ids!(island_drag)).borrow_mut() {
            slot.walk.margin = Inset { left: offset.x, right: -offset.x, top: offset.y, bottom: -offset.y };
        }
        self.ui.redraw(cx);
    }

    pub(super) fn island_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let capsules = [self.ui.widget(cx, ids!(island)), self.ui.widget(cx, ids!(island_notice))];
        let clicked = |cx: &mut Cx, button| capsules.iter().any(|capsule| capsule.button(cx, button).clicked(actions));
        if !clicked(cx, ids!(island_open)) {
            return false;
        }
        if self.chat.island.dragged {
            return true;
        }
        let chat = self.chat.island.chat.take();
        let music = self.chat.island.music;
        #[cfg(windows)]
        if self.chat.island.notice {
            crate::island_window::raise_main();
        }
        self.hide_island(cx);
        #[cfg(windows)]
        if music {
            self.show_music(cx);
        }
        if let Some(chat) = chat {
            if self.chat.home {
                self.show_home(cx, false);
            }
            self.open_chat(cx, chat, None);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(remote: &str) -> EntityId {
        EntityId {
            service: prism_core::model::ServiceId("telegram".into()),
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
        let muted = prism_telegram::DialogState {
            mute_until: i32::MAX,
            ..Default::default()
        };
        chat.telegram_dialogs.insert(id("chat"), muted);
        assert!(!chat.wants_island(&message("chat", "chat", now), now));

        let (_, own) = chat.island_lines(&message("dm", "dm", now));
        assert_eq!(own, "привет мир");
        let (_, group) = chat.island_lines(&message("group", "anna", now));
        assert_eq!(group, "Участник: привет мир");
    }
}

//! Floating Island: a capsule over the window with the latest message from
//! another chat. A click opens that chat; it hides itself after a while.

use prism_telegram::split_topic;

use super::*;

const SHOW_FOR: f64 = 6.0;
/// Older messages arrive in bulk when the account catches up after a reconnect.
const FRESH_MS: i64 = 60_000;
const MAX_TEXT: usize = 64;

#[derive(Default)]
pub(super) struct Island {
    chat: Option<EntityId>,
    timer: Timer,
}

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

impl App {
    pub(super) fn show_island(&mut self, cx: &mut Cx, row: ChatMessage) {
        if !self.chat.wants_island(&row, unix_millis()) {
            return;
        }
        let (title, text) = self.chat.island_lines(&row);
        self.ui.label(cx, ids!(island_title)).set_text(cx, &title);
        self.ui.label(cx, ids!(island_text)).set_text(cx, &text);
        self.ui.widget(cx, ids!(island)).set_visible(cx, true);
        self.chat.island.chat = Some(row.message.channel);
        cx.stop_timer(self.chat.island.timer);
        self.chat.island.timer = cx.start_timeout(SHOW_FOR);
        self.ui.redraw(cx);
    }

    fn hide_island(&mut self, cx: &mut Cx) {
        cx.stop_timer(self.chat.island.timer);
        self.chat.island = Island::default();
        self.ui.widget(cx, ids!(island)).set_visible(cx, false);
        self.ui.redraw(cx);
    }

    pub(super) fn island_timer(&mut self, cx: &mut Cx, event: &Event) -> bool {
        let fired = self.chat.island.timer.is_event(event).is_some();
        if fired {
            self.hide_island(cx);
        }
        fired
    }

    pub(super) fn island_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if !self.ui.button(cx, ids!(island_open)).clicked(actions) {
            return false;
        }
        let chat = self.chat.island.chat.take();
        self.hide_island(cx);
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

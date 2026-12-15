//! Telegram forums in the chat list: opening a forum lists its topics under it,
//! and each topic opens like a chat of its own.

use prism_telegram::split_topic;

use super::*;

/// The longest topic title Telegram accepts.
const MAX_TOPIC_TITLE: usize = 128;

impl ChatUi {
    /// Asks for a forum's topics unless a request is already out; `again`
    /// refreshes a list that was loaded before.
    fn request_topics(&mut self, forum: &EntityId, again: bool) {
        if again {
            self.topics_requested.remove(forum);
        }
        if self.topics_requested.insert(forum.clone())
            && !self.send(Request::ForumTopics(forum.clone()))
        {
            self.topics_requested.remove(forum);
        }
    }

    fn has_topics(&self, forum: &EntityId) -> bool {
        self.snapshot
            .channels
            .iter()
            .any(|channel| channel.parent.as_ref() == Some(forum))
    }

    /// Lists topics again for open forums that lost them, as after a reconnect.
    pub(super) fn relist_open_forums(&mut self) {
        let missing: Vec<_> = self
            .forums_open
            .iter()
            .filter(|forum| self.snapshot.channels.iter().any(|item| &&item.id == forum))
            .filter(|forum| !self.has_topics(forum))
            .cloned()
            .collect();
        for forum in missing {
            self.request_topics(&forum, false);
        }
    }

    /// Forgets which forums were open, as when another account's chats arrive.
    pub(super) fn reset_forums(&mut self) {
        self.forums_open.clear();
        self.topics_requested.clear();
    }

    /// Topic lists asked for before a reconnect will not be answered.
    pub(super) fn forget_topic_requests(&mut self) {
        self.topics_requested.clear();
    }

    pub(super) fn is_forum(&self, id: &EntityId) -> bool {
        self.is_telegram()
            && self
                .snapshot
                .channels
                .iter()
                .any(|channel| &channel.id == id && channel.kind == ChannelKind::Forum)
    }
}

impl App {
    /// Opens a forum in the chat list. A click (`toggle`) closes an open one,
    /// and opening by click refreshes the topics from Telegram.
    pub(super) fn show_forum(&mut self, cx: &mut Cx, forum: EntityId, toggle: bool) {
        if toggle && self.chat.forums_open.remove(&forum) {
            self.chat.rebuild_navigation();
            self.refresh_chat(cx);
            return;
        }
        self.chat.forums_open.insert(forum.clone());
        self.chat.request_topics(&forum, toggle);
        self.chat.rebuild_navigation();
        self.refresh_chat(cx);
    }

    pub(super) fn forum_response(&mut self, cx: &mut Cx, response: Response) {
        match response {
            Response::ForumTopicsFailed(forum, error) => {
                self.chat.topics_requested.remove(&forum);
                self.status(cx, &format!("Не удалось загрузить темы: {error}"));
            }
            Response::CommentsOpened(thread) => {
                self.status(cx, "");
                self.open_chat(cx, thread, None);
            }
            Response::TopicCreated(topic) => {
                if let Some((forum, _)) = split_topic(&topic) {
                    self.chat.forums_open.insert(forum);
                }
                self.chat.rebuild_navigation();
                self.open_chat(cx, topic, None);
            }
            _ => {}
        }
    }

    /// The "new topic" row of an open topic's options.
    pub(super) fn topic_actions(
        &mut self,
        cx: &mut Cx,
        actions: &Actions,
        open: &EntityId,
    ) -> bool {
        if !self.ui.button(cx, ids!(topic_create)).clicked(actions) {
            return false;
        }
        let Some((forum, _)) = split_topic(open) else {
            return false;
        };
        let input = self.ui.text_input(cx, ids!(topic_new_name));
        let title = input.text().trim().to_owned();
        if !(1..=MAX_TOPIC_TITLE).contains(&title.chars().count()) {
            self.status(cx, "Введите название темы до 128 символов");
            return true;
        }
        if self.queue_telegram_action(cx, Request::CreateTopic(forum, title)) {
            input.set_text(cx, "");
            self.chat.dialog_options = false;
            self.refresh_chat(cx);
        }
        true
    }
}

/// The options of an open topic or comment thread: only a new topic can be
/// made from a forum topic, since muting, leaving or archiving would act on
/// the whole forum or discussion group.
pub(super) fn render_topic_options(app: &App, cx: &mut Cx, topic: bool, in_forum: bool) {
    app.ui
        .view(cx, ids!(topic_create_row))
        .set_visible(cx, topic && in_forum);
    if !topic {
        return;
    }
    for button in [
        ids!(pin_dialog),
        ids!(mute_dialog),
        ids!(remove_dialog),
        ids!(archive_dialog),
        ids!(unpin_all),
        ids!(clear_mentions),
    ] {
        app.ui.button(cx, button).set_visible(cx, false);
    }
    for row in [ids!(folder_create_row), ids!(remove_prompt)] {
        app.ui.view(cx, row).set_visible(cx, false);
    }
}

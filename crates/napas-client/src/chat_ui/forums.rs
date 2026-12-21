//! Telegram forums in the chat list: opening a forum lists its topics under it,
//! and each topic opens like a chat of its own.

use napas_telegram::split_topic;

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
        self.comment_posts.clear();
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
            Response::CommentsOpened(thread, post) => {
                // The thread root belongs to the discussion group. Jump back using
                // the original channel's message ID, even for an album.
                let Some(row) = self.chat.rows.iter().find(|row| {
                    row.message.id == post && row.deleted_at_ms.is_none()
                }) else {
                    self.status(cx, "");
                    return;
                };
                self.chat.comment_posts.insert(thread.clone(), row.message.clone());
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

    /// The "new topic" row of an open topic's menu. Returns whether the
    /// topic was asked for.
    pub(super) fn topic_actions(&mut self, cx: &mut Cx, open: &EntityId) -> bool {
        let Some((forum, _)) = split_topic(open) else {
            return false;
        };
        let input = self.ui.text_input(cx, ids!(topic_new_name));
        let title = input.text().trim().to_owned();
        if !(1..=MAX_TOPIC_TITLE).contains(&title.chars().count()) {
            self.status(cx, "Введите название темы до 128 символов");
            return false;
        }
        let queued = self.queue_telegram_action(cx, Request::CreateTopic(forum, title));
        if queued {
            input.set_text(cx, "");
        }
        queued
    }
}

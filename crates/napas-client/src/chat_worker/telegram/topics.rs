//! Forum topics as chats: listed under their forum in the snapshot and kept
//! there across dialog refreshes, which only know the forum itself.

use napas_core::model::UnifiedMessage;
use napas_telegram::{ForumTopic, split_topic};

use super::{live::upsert_user, *};

/// Whether a stored message's chat belongs to the chat an update names:
/// Telegram names a forum where Prism files the message under one of its topics.
pub(super) fn same_dialog(update: &EntityId, stored: &EntityId) -> bool {
    update == stored || split_topic(stored).is_some_and(|(forum, _)| &forum == update)
}

impl Live {
    /// Lists a forum's topics, replacing its previous listing, and shows them.
    pub(super) fn install_topics(
        &mut self,
        forum: &EntityId,
        topics: Vec<ForumTopic>,
        users: Vec<UnifiedUser>,
        output: &ToUISender<Response>,
    ) -> ChatResult<()> {
        if !self.has_channel(forum) {
            return Ok(());
        }
        let listed: HashSet<_> = topics.iter().map(|topic| &topic.channel.id).collect();
        // Topics deleted since the last listing leave the list and their read marks.
        self.snapshot.channels.retain(|channel| {
            channel.parent.as_ref() != Some(forum) || listed.contains(&channel.id)
        });
        self.snapshot.read_states.retain(|read| {
            split_topic(&read.channel).is_none_or(|(owner, _)| &owner != forum)
                || listed.contains(&read.channel)
        });
        self.topics.insert(forum.clone(), topics);
        self.list_topics(forum, true)?;
        let mut users = users;
        users.retain(|user| upsert_user(&mut self.snapshot, user));
        self.store
            .replace_client_state(&service(), &self.snapshot)?;
        if !users.is_empty() {
            publish(output, Response::Users(users));
        }
        publish(output, Response::Dialogs(Box::new(self.snapshot.clone())));
        Ok(())
    }

    /// Puts a forum's known topics into the snapshot. Fresh read marks from
    /// Telegram replace cached ones; previews keep whichever message is newer.
    fn list_topics(&mut self, forum: &EntityId, fresh_reads: bool) -> ChatResult<()> {
        let Some(topics) = self.topics.get(forum) else {
            return Ok(());
        };
        let snapshot = &mut self.snapshot;
        for topic in topics {
            let id = &topic.channel.id;
            match snapshot
                .channels
                .iter_mut()
                .find(|channel| &channel.id == id)
            {
                Some(channel) => *channel = topic.channel.clone(),
                None => snapshot.channels.push(topic.channel.clone()),
            }
            match snapshot
                .read_states
                .iter_mut()
                .find(|read| &read.channel == id)
            {
                Some(read) if fresh_reads => *read = topic.read.clone(),
                Some(_) => {}
                None => snapshot.read_states.push(topic.read.clone()),
            }
            if let Some(latest) = &topic.latest {
                newer_preview(&mut snapshot.recent_messages, latest);
            }
        }
        for latest in topics.iter().filter_map(|topic| topic.latest.as_ref()) {
            if self.store.chat_message(&latest.id)?.is_none() {
                self.store.upsert_message(latest)?;
            }
        }
        Ok(())
    }

    /// Lists every known topic again after a dialog refresh replaced the snapshot.
    pub(super) fn relist_topics(&mut self) -> ChatResult<()> {
        let forums: Vec<_> = self.topics.keys().cloned().collect();
        for forum in forums {
            if self.has_channel(&forum) {
                self.list_topics(&forum, false)?;
            } else {
                self.topics.remove(&forum);
            }
        }
        Ok(())
    }

    /// Keeps a topic's listing in step with a new preview or read mark, so a
    /// later relisting does not bring back stale values.
    pub(super) fn remember_topic(
        &mut self,
        channel: &EntityId,
        latest: Option<Option<&UnifiedMessage>>,
        read: Option<&ReadState>,
    ) {
        let Some((forum, _)) = split_topic(channel) else {
            return;
        };
        let Some(topic) = self
            .topics
            .get_mut(&forum)
            .and_then(|topics| topics.iter_mut().find(|topic| &topic.channel.id == channel))
        else {
            return;
        };
        if let Some(latest) = latest {
            topic.latest = latest.cloned();
        }
        if let Some(read) = read {
            topic.read = read.clone();
        }
    }

    /// Lowers a forum's unread count once one of its topics was read.
    pub(super) fn topic_read(
        &mut self,
        topic: &EntityId,
        unread_before: u32,
        output: &ToUISender<Response>,
    ) -> ChatResult<()> {
        let Some((forum, _)) = split_topic(topic) else {
            return Ok(());
        };
        // Comment threads live in an ordinary discussion group: reading one
        // leaves the group's own counter alone.
        if unread_before == 0 || !self.has_channel(&forum) || self.is_comments(topic) {
            return Ok(());
        }
        let mut read = self.read_state(&forum);
        read.unread_count = read
            .unread_count
            .map(|count| count.saturating_sub(unread_before));
        self.record_read(read.clone())?;
        publish(output, Response::Read(read));
        Ok(())
    }

    pub(super) async fn forum_request(
        &mut self,
        request: Request,
        output: &ToUISender<Response>,
    ) -> Option<Response> {
        Some(match request {
            Request::ForumTopics(forum) => match rpc(self.client.forum_topics(&forum)).await {
                Ok((topics, users)) => match self.install_topics(&forum, topics, users, output) {
                    Ok(()) => return None,
                    Err(error) => {
                        Response::ForumTopicsFailed(forum, format!("ошибка кэша: {error}"))
                    }
                },
                Err(error) => Response::ForumTopicsFailed(forum, error.to_string()),
            },
            Request::CreateTopic(forum, title) => {
                match rpc(self.client.create_topic(&forum, &title)).await {
                    Ok(topic) => {
                        match rpc(self.client.forum_topics(&forum)).await {
                            Ok((topics, users)) => {
                                if let Err(error) =
                                    self.install_topics(&forum, topics, users, output)
                                {
                                    publish(
                                        output,
                                        Response::Status(format!(
                                            "Тема создана. Ошибка кэша: {error}"
                                        )),
                                    );
                                }
                            }
                            Err(error) => publish(
                                output,
                                Response::ForumTopicsFailed(forum, error.to_string()),
                            ),
                        }
                        Response::TopicCreated(topic)
                    }
                    Err(error) => action_error("создать тему", error.as_ref()),
                }
            }
            _ => return None,
        })
    }
}

/// Replaces a chat's preview with `latest` unless the cached one is newer.
fn newer_preview(recent: &mut Vec<UnifiedMessage>, latest: &UnifiedMessage) {
    match recent
        .iter_mut()
        .find(|message| message.channel == latest.channel)
    {
        Some(message) if message.sent_at_unix_ms > latest.sent_at_unix_ms => {}
        Some(message) => *message = latest.clone(),
        None => recent.push(latest.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(remote: &str) -> EntityId {
        EntityId {
            service: service(),
            remote: remote.into(),
        }
    }

    #[test]
    fn forum_updates_reach_messages_filed_under_its_topics() {
        let forum = id("-1000000000042");
        let topic = id("-1000000000042:topic:7");
        let other = id("-1000000000043:topic:7");
        assert!(same_dialog(&forum, &forum));
        assert!(same_dialog(&forum, &topic));
        assert!(same_dialog(&topic, &topic));
        assert!(!same_dialog(&forum, &other));
        assert!(!same_dialog(&topic, &forum));
    }

    #[test]
    fn previews_only_move_forward() {
        let message = |channel: &str, at| UnifiedMessage {
            id: id(&format!("message:{at}")),
            channel: id(channel),
            author: id("1"),
            sent_at_unix_ms: at,
            body: String::new(),
            attachments: Vec::new(),
        };
        let mut recent = vec![message("a", 5)];
        newer_preview(&mut recent, &message("a", 3));
        assert_eq!(recent[0].sent_at_unix_ms, 5);
        newer_preview(&mut recent, &message("a", 9));
        assert_eq!(recent[0].sent_at_unix_ms, 9);
        newer_preview(&mut recent, &message("b", 1));
        assert_eq!(recent.len(), 2);
    }
}

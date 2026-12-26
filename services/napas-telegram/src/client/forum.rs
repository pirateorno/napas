//! Forum topics: listing, history pages, reading and creation.
//!
//! A topic is listed and opened as a chat of its own (see
//! [`crate::convert::topic_channel`]), while its messages stay in the forum's
//! message ID space. Topic history comes from `messages.getReplies` with the
//! topic's root, which TDLib also uses for the General topic.

use grammers_client::{Client, message::Message, tl};
use grammers_session::types::PeerRef;
use napas_core::model::{
    ChannelKind, EntityId, ReadState, UnifiedChannel, UnifiedMessage, UnifiedUser,
};

use super::{TelegramClient, describe, peer_ref};
use crate::{
    Result, TelegramError,
    convert::{in_topic, message_id, parse_dialog, peer_id, topic_channel},
};

/// Telegram's page size limit for topic lists.
const TOPIC_LIMIT: i32 = 100;
/// At most this many pages (2000 topics) per listing.
const MAX_TOPIC_PAGES: usize = 20;
/// The longest topic title Telegram accepts.
pub const MAX_TOPIC_TITLE: usize = 128;

/// A forum topic with its unread counters and latest message.
#[derive(Clone, Debug)]
pub struct ForumTopic {
    /// The topic as a chat: `parent` is its forum, `topic` notes a closed topic.
    pub channel: UnifiedChannel,
    pub read: ReadState,
    pub latest: Option<UnifiedMessage>,
    pub closed: bool,
    pub pinned: bool,
}

impl TelegramClient {
    /// A forum's topics in Telegram's order, pinned first, with the authors
    /// of their latest messages.
    pub fn forum_topics(
        &self,
        forum: &EntityId,
    ) -> impl Future<Output = Result<(Vec<ForumTopic>, Vec<UnifiedUser>)>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let own_id = self.account.id();
        let forum = forum.clone();
        async move {
            parse_dialog(&forum)?;
            let peer = peer_ref(&session, &forum).await?;
            // Paged by the last topic's top message: one page of 100 is not the whole forum,
            // and the caller drops every topic missing from this list.
            let mut raw = Vec::new();
            let (mut offset_date, mut offset_id, mut offset_topic) = (0, 0, 0);
            for _ in 0..MAX_TOPIC_PAGES {
                let tl::enums::messages::ForumTopics::Topics(list) = client
                    .invoke(&tl::functions::messages::GetForumTopics {
                        peer: peer.into(),
                        q: None,
                        offset_date,
                        offset_id,
                        offset_topic,
                        limit: TOPIC_LIMIT,
                    })
                    .await?;
                let page = list.topics.len();
                let mut last = None;
                for topic in list.topics {
                    if let tl::enums::ForumTopic::Topic(topic) = topic {
                        last = Some((topic.id, topic.top_message));
                        if !raw.iter().any(|known: &tl::types::ForumTopic| known.id == topic.id) {
                            raw.push(topic);
                        }
                    }
                }
                let Some((id, top)) = last else { break };
                if page < TOPIC_LIMIT as usize || raw.len() >= list.count.max(0) as usize {
                    break;
                }
                offset_date = list
                    .messages
                    .iter()
                    .find_map(|message| match message {
                        tl::enums::Message::Message(message) if message.id == top => Some(message.date),
                        tl::enums::Message::Service(message) if message.id == top => Some(message.date),
                        _ => None,
                    })
                    .unwrap_or(0);
                (offset_id, offset_topic) = (top, id);
            }
            // Full messages carry authors and media labels; the list only has raw ones.
            let latest_ids: Vec<i32> = raw
                .iter()
                .map(|topic| topic.top_message)
                .filter(|&id| id > 0)
                .collect();
            let mut latest = Vec::with_capacity(latest_ids.len());
            // Telegram takes at most 100 IDs in one request.
            for ids in latest_ids.chunks(100) {
                latest.extend(client.get_messages_by_id(peer, ids).await?);
            }
            let mut users = Vec::new();
            let mut topics = Vec::with_capacity(raw.len());
            let mut pinned_rank = 0;
            for topic in raw {
                let channel = topic_channel(peer.id, topic.id);
                let latest = latest
                    .iter()
                    .flatten()
                    .find(|message| message.id() == topic.top_message)
                    .and_then(|message| describe(message, own_id))
                    .map(|mut message| {
                        users.extend(message.author.take());
                        in_topic(message.chat, &channel).message
                    });
                let position = topic.pinned.then(|| {
                    pinned_rank += 1;
                    pinned_rank - 1
                });
                topics.push(ForumTopic {
                    read: ReadState {
                        channel: channel.clone(),
                        last_read_message: (topic.read_inbox_max_id > 0)
                            .then(|| message_id(Some(peer.id), topic.read_inbox_max_id)),
                        unread_count: Some(topic.unread_count.max(0) as u32),
                        mention_count: topic.unread_mentions_count.max(0) as u32,
                    },
                    channel: UnifiedChannel {
                        id: channel,
                        guild: None,
                        parent: Some(peer_id(peer.id)),
                        name: topic.title,
                        kind: ChannelKind::Thread,
                        participants: Vec::new(),
                        position,
                        topic: topic.closed.then(|| "Тема закрыта".to_owned()),
                    },
                    latest,
                    closed: topic.closed,
                    pinned: topic.pinned,
                });
            }
            Ok((topics, users))
        }
    }

    /// Opens a new topic in a forum and returns it as a chat.
    pub fn create_topic(
        &self,
        forum: &EntityId,
        title: &str,
    ) -> impl Future<Output = Result<EntityId>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let forum = forum.clone();
        let title = title.trim().to_owned();
        async move {
            parse_dialog(&forum)?;
            if title.is_empty() || title.chars().count() > MAX_TOPIC_TITLE {
                return Err(TelegramError::InvalidTopicTitle);
            }
            let peer = peer_ref(&session, &forum).await?;
            let updates = client
                .invoke(&tl::functions::messages::CreateForumTopic {
                    title_missing: false,
                    peer: peer.into(),
                    title,
                    icon_color: None,
                    icon_emoji_id: None,
                    random_id: random_id(),
                    send_as: None,
                })
                .await?;
            created_topic(&updates)
                .map(|topic| topic_channel(peer.id, topic))
                .ok_or(TelegramError::MessageNotFound)
        }
    }
}

impl TelegramClient {
    /// Opens the comments of a channel post: the thread its copy starts in
    /// the channel's discussion group. The thread is a chat like a forum
    /// topic (`parent` is the channel), so history, sending and reading work
    /// the same way.
    pub fn open_comments(
        &self,
        channel: &EntityId,
        post: &EntityId,
    ) -> impl Future<Output = Result<(UnifiedChannel, ReadState)>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let channel = channel.clone();
        let post = post.clone();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            parse_dialog(&channel)?;
            let msg_id = crate::convert::parse_message(peer.id, &post)?;
            let tl::enums::messages::DiscussionMessage::Message(discussion) = client
                .invoke(&tl::functions::messages::GetDiscussionMessage {
                    peer: peer.into(),
                    msg_id,
                })
                .await?;
            // The group must be known to the session before it can be asked
            // for history: its access hash comes with this answer.
            for chat in discussion.chats {
                super::links::cache(
                    &session,
                    &grammers_client::peer::Peer::from_raw(&client, chat),
                )
                .await;
            }
            // Like TDLib: the last message of an album is the thread's root.
            let (group, root) = discussion
                .messages
                .iter()
                .rev()
                .find_map(|message| match message {
                    tl::enums::Message::Message(message) => Some((
                        grammers_session::types::PeerId::from(message.peer_id.clone()),
                        message.id,
                    )),
                    _ => None,
                })
                .ok_or(TelegramError::MessageNotFound)?;
            let thread = topic_channel(group, root);
            let read = ReadState {
                channel: thread.clone(),
                last_read_message: discussion
                    .read_inbox_max_id
                    .filter(|&id| id > 0)
                    .map(|id| message_id(Some(group), id)),
                unread_count: Some(discussion.unread_count.max(0) as u32),
                mention_count: 0,
            };
            Ok((
                UnifiedChannel {
                    id: thread,
                    guild: None,
                    parent: Some(channel),
                    name: "Комментарии".into(),
                    kind: ChannelKind::Thread,
                    participants: Vec::new(),
                    position: None,
                    topic: None,
                },
                read,
            ))
        }
    }
}

/// A page of a topic's history, newest first, strictly before `before`.
pub(super) async fn topic_page(
    client: &Client,
    peer: PeerRef,
    topic: i32,
    before: Option<i32>,
    limit: usize,
) -> Result<Vec<Message>> {
    let ids = topic_ids(client, peer, topic, before, limit).await?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(client
        .get_messages_by_id(peer, &ids)
        .await?
        .into_iter()
        .flatten()
        .collect())
}

/// Messages of one topic that match `query`, newest first.
pub(super) async fn search_topic(client: &Client, peer: PeerRef, topic: i32, query: &str, limit: usize) -> Result<Vec<Message>> {
    let found = client
        .invoke(&tl::functions::messages::Search {
            peer: peer.into(),
            q: query.to_owned(),
            from_id: None,
            saved_peer_id: None,
            saved_reaction: None,
            top_msg_id: Some(topic),
            filter: tl::enums::MessagesFilter::InputMessagesFilterEmpty,
            min_date: 0,
            max_date: 0,
            offset_id: 0,
            add_offset: 0,
            limit: i32::try_from(limit).unwrap_or(i32::MAX).clamp(1, 100),
            max_id: 0,
            min_id: 0,
            hash: 0,
        })
        .await?;
    let ids = page_ids(found);
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(client.get_messages_by_id(peer, &ids).await?.into_iter().flatten().collect())
}

/// Marks a topic read up to its latest message.
pub(super) async fn read_topic(client: &Client, peer: PeerRef, topic: i32) -> Result<()> {
    let Some(&latest) = topic_ids(client, peer, topic, None, 1).await?.first() else {
        return Ok(());
    };
    client
        .invoke(&tl::functions::messages::ReadDiscussion {
            peer: peer.into(),
            msg_id: topic,
            read_max_id: latest,
        })
        .await?;
    Ok(())
}

async fn topic_ids(
    client: &Client,
    peer: PeerRef,
    topic: i32,
    before: Option<i32>,
    limit: usize,
) -> Result<Vec<i32>> {
    let limit = i32::try_from(limit).unwrap_or(i32::MAX).clamp(1, 100);
    let page = client
        .invoke(&tl::functions::messages::GetReplies {
            peer: peer.into(),
            msg_id: topic,
            offset_id: before.unwrap_or(0),
            offset_date: 0,
            add_offset: 0,
            limit,
            max_id: 0,
            min_id: 0,
            hash: 0,
        })
        .await?;
    Ok(page_ids(page))
}

fn page_ids(page: tl::enums::messages::Messages) -> Vec<i32> {
    use tl::enums::messages::Messages;
    let messages = match page {
        Messages::Messages(page) => page.messages,
        Messages::Slice(page) => page.messages,
        Messages::ChannelMessages(page) => page.messages,
        Messages::NotModified(_) => Vec::new(),
    };
    messages.iter().filter_map(raw_message_id).collect()
}

fn raw_message_id(message: &tl::enums::Message) -> Option<i32> {
    match message {
        tl::enums::Message::Message(message) => Some(message.id),
        tl::enums::Message::Service(message) => Some(message.id),
        tl::enums::Message::Empty(_) => None,
    }
}

/// The topic that `messages.createForumTopic` opened: its creation message's ID.
fn created_topic(updates: &tl::enums::Updates) -> Option<i32> {
    let tl::enums::Updates::Updates(updates) = updates else {
        return None;
    };
    updates.updates.iter().find_map(|update| match update {
        tl::enums::Update::NewChannelMessage(update) => match &update.message {
            tl::enums::Message::Service(service)
                if matches!(service.action, tl::enums::MessageAction::TopicCreate(_)) =>
            {
                Some(service.id)
            }
            _ => None,
        },
        _ => None,
    })
}

/// A request ID for Telegram's duplicate detection, not a secret.
pub(super) fn random_id() -> i64 {
    use std::hash::BuildHasher;
    std::collections::hash_map::RandomState::new().hash_one(std::time::SystemTime::now()) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_created_topic_among_other_updates() {
        let service = |id, action: tl::enums::MessageAction| {
            tl::enums::Update::NewChannelMessage(tl::types::UpdateNewChannelMessage {
                message: tl::types::MessageService {
                    out: true,
                    mentioned: false,
                    media_unread: false,
                    reactions_are_possible: false,
                    silent: false,
                    post: false,
                    legacy: false,
                    id,
                    from_id: None,
                    peer_id: tl::types::PeerChannel { channel_id: 7 }.into(),
                    saved_peer_id: None,
                    reply_to: None,
                    date: 0,
                    action,
                    reactions: None,
                    ttl_period: None,
                }
                .into(),
                pts: 1,
                pts_count: 1,
            })
        };
        let updates = tl::enums::Updates::Updates(tl::types::Updates {
            updates: vec![
                service(41, tl::enums::MessageAction::Empty),
                service(
                    42,
                    tl::types::MessageActionTopicCreate {
                        title_missing: false,
                        title: "Ideas".into(),
                        icon_color: 0,
                        icon_emoji_id: None,
                    }
                    .into(),
                ),
            ],
            users: Vec::new(),
            chats: Vec::new(),
            date: 0,
            seq: 0,
        });
        assert_eq!(created_topic(&updates), Some(42));
        assert_eq!(
            raw_message_id(
                &tl::types::MessageEmpty {
                    id: 3,
                    peer_id: None
                }
                .into()
            ),
            None
        );
    }
}

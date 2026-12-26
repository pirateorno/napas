use grammers_client::{
    media::{Media, Sticker},
    message::Message,
    peer::{Dialog, Peer, User},
    tl,
};
use grammers_session::types::{PeerId, PeerKind};
use napas_core::model::{
    ChannelKind, ChatMessage, EntityId, MessageReaction, ReadState, ServiceId, UnifiedAttachment,
    UnifiedChannel, UnifiedMessage, UnifiedUser,
};

use crate::{Result, TelegramError, entities_to_markdown};

const SERVICE: &str = "telegram";

fn entity_id(remote: String) -> EntityId {
    EntityId {
        service: ServiceId(SERVICE.into()),
        remote,
    }
}

pub(crate) fn peer_id(peer: PeerId) -> EntityId {
    entity_id(peer.bot_api_dialog_id_unchecked().to_string())
}

/// The peer of a chat or of a forum topic: topic operations run on their forum.
pub(crate) fn parse_peer(id: &EntityId) -> Result<PeerId> {
    if id.service.0 != SERVICE {
        return Err(TelegramError::InvalidId);
    }
    let dialog = id
        .remote
        .split_once(TOPIC)
        .map_or(&*id.remote, |(dialog, _)| dialog);
    dialog
        .parse()
        .ok()
        .and_then(PeerId::from_bot_api_dialog_id)
        .ok_or(TelegramError::InvalidId)
}

/// The peer of a whole dialog. Forum topics are refused, so dialog-wide
/// actions such as leaving or muting never hit a forum by way of one topic.
pub(crate) fn parse_dialog(id: &EntityId) -> Result<PeerId> {
    if topic_of(id).is_some() {
        return Err(TelegramError::InvalidId);
    }
    parse_peer(id)
}

const TOPIC: &str = ":topic:";
/// Telegram's General topic: its messages carry no thread header.
pub(crate) const GENERAL_TOPIC: i32 = 1;

/// A forum topic, listed and opened like a chat of its own.
pub(crate) fn topic_channel(forum: PeerId, topic: i32) -> EntityId {
    entity_id(format!(
        "{}{TOPIC}{topic}",
        forum.bot_api_dialog_id_unchecked()
    ))
}

/// The topic number of a topic chat.
pub(crate) fn topic_of(id: &EntityId) -> Option<i32> {
    if id.service.0 != SERVICE {
        return None;
    }
    let (_, topic) = id.remote.split_once(TOPIC)?;
    topic.parse().ok().filter(|&topic| topic > 0)
}

/// The forum chat of a topic chat and the topic number.
pub fn split_topic(id: &EntityId) -> Option<(EntityId, i32)> {
    let topic = topic_of(id)?;
    let forum = parse_peer(id).ok()?;
    Some((peer_id(forum), topic))
}

/// The message to reply to: the chosen message, else the topic's root so that
/// the message lands in its topic. The General topic takes no reply.
pub(crate) fn reply_target(
    peer: PeerId,
    channel: &EntityId,
    reply: Option<&EntityId>,
) -> Result<Option<i32>> {
    Ok(match reply {
        Some(id) => Some(parse_message(peer, id)?),
        None => topic_of(channel).filter(|&topic| topic != GENERAL_TOPIC),
    })
}

/// Keeps a message sent into a topic in that topic even if Telegram's reply
/// lacks the forum's peer details.
pub(crate) fn in_topic(mut row: ChatMessage, channel: &EntityId) -> ChatMessage {
    if topic_of(channel).is_some() {
        row.message.channel = channel.clone();
    }
    row
}

fn is_forum(peer: Option<&Peer>) -> bool {
    matches!(peer, Some(Peer::Group(group))
        if matches!(&group.raw, tl::enums::Chat::Channel(channel) if channel.forum))
}

/// The forum topic of a message, by TDLib's rules: a thread header names the
/// topic, a topic's creation message opens it, and the rest of a forum is General.
fn message_topic(message: &Message) -> Option<i32> {
    if let Some(tl::enums::MessageReplyHeader::Header(header)) = message.reply_header()
        && header.forum_topic
    {
        return header
            .reply_to_top_id
            .or(header.reply_to_msg_id)
            .or(Some(GENERAL_TOPIC));
    }
    if matches!(
        message.action(),
        Some(tl::enums::MessageAction::TopicCreate(_))
    ) {
        return Some(message.id());
    }
    is_forum(message.peer()).then_some(GENERAL_TOPIC)
}

/// The thread a group message replies in: the root its reply chain starts
/// from. Comments on a channel post are such a thread in the discussion group.
/// Forum messages have topics instead.
pub(crate) fn reply_thread(message: &Message) -> Option<i32> {
    let tl::enums::MessageReplyHeader::Header(header) = message.reply_header()? else {
        return None;
    };
    if header.forum_topic || header.reply_to_peer_id.is_some() || is_forum(message.peer()) {
        return None;
    }
    header.reply_to_top_id.or(header.reply_to_msg_id)
}

// Telegram allocates channel message IDs per channel and other message IDs per account.// Ordinary delete updates only carry IDs, so their Napas IDs must be usable without a peer.
pub(crate) fn message_id(peer: Option<PeerId>, id: i32) -> EntityId {
    match peer.filter(|peer| peer.kind() == PeerKind::Channel) {
        Some(peer) => entity_id(format!(
            "message:{}:{id}",
            peer.bot_api_dialog_id_unchecked()
        )),
        None => entity_id(format!("message:{id}")),
    }
}

pub(crate) fn parse_message(peer: PeerId, id: &EntityId) -> Result<i32> {
    let number = id
        .remote
        .rsplit(':')
        .next()
        .and_then(|part| part.parse().ok());
    number
        .filter(|&number| number > 0 && message_id(Some(peer), number) == *id)
        .ok_or(TelegramError::InvalidId)
}

pub(crate) fn user_model(user: &User) -> UnifiedUser {
    let id = peer_id(user.id());
    let full_name = user.full_name();
    let display_name = if full_name.trim().is_empty() {
        user.username().unwrap_or(&id.remote).to_owned()
    } else {
        full_name
    };
    UnifiedUser {
        id,
        display_name,
        avatar_url: None,
    }
}

/// The chat list entry of a peer.
pub(crate) fn peer_channel(peer: &Peer, position: Option<i32>) -> UnifiedChannel {
    let id = peer_id(peer.id());
    let (kind, name) = match peer {
        Peer::User(user) => (ChannelKind::Direct, user_model(user).display_name),
        Peer::Group(_) | Peer::Community(_) => (
            if is_forum(Some(peer)) {
                ChannelKind::Forum
            } else {
                ChannelKind::GroupDirect
            },
            peer.name().unwrap_or(&id.remote).to_owned(),
        ),
        Peer::Channel(channel) => (ChannelKind::Announcement, channel.title().to_owned()),
    };
    UnifiedChannel {
        id,
        guild: None,
        parent: None,
        name,
        kind,
        participants: Vec::new(),
        position,
        topic: None,
    }
}

pub(crate) fn dialog_model(dialog: &Dialog, pin_index: i32) -> Option<(UnifiedChannel, ReadState)> {
    let peer = dialog.peer();
    let peer_key = peer.id();
    let id = peer_id(peer_key);
    let (last_read_message, unread_count, mention_count, position) = match &dialog.raw {
        tl::enums::Dialog::Dialog(raw) => (
            (raw.read_inbox_max_id > 0).then(|| message_id(Some(peer_key), raw.read_inbox_max_id)),
            // The manual «unread» mark counts as one unread message.
            Some((raw.unread_count.max(0) as u32).max(raw.unread_mark as u32)),
            raw.unread_mentions_count.max(0) as u32,
            raw.pinned.then_some(pin_index),
        ),
        tl::enums::Dialog::Community(_) => (None, None, 0, None),
        tl::enums::Dialog::Folder(_) => return None,
    };
    let channel = peer_channel(peer, position);
    let read = ReadState {
        channel: id,
        last_read_message,
        unread_count,
        mention_count,
    };
    Some((channel, read))
}

pub(crate) fn sticker_size(sticker: &Sticker) -> Option<usize> {
    let document = &sticker.document;
    let size = document.size()?;
    let limit = match document.mime_type()? {
        "image/webp" if !sticker.is_animated() => crate::MAX_STICKER_BYTES,
        "application/x-tgsticker" => crate::MAX_TGS_BYTES,
        "video/webm" => crate::MAX_WEBM_STICKER_BYTES,
        _ => return None,
    };
    if document.is_spoiler() || document.raw.ttl_seconds.is_some() || !(1..=limit).contains(&size) {
        return None;
    }
    Some(size)
}

pub(crate) fn sticker_attachment(sticker: &Sticker) -> Option<UnifiedAttachment> {
    let size = sticker_size(sticker)?;
    let mime = sticker.document.mime_type()?;
    Some(UnifiedAttachment {
        id: entity_id(format!("sticker:{}", sticker.document.id())),
        filename: match mime {
            "image/webp" => "sticker.webp",
            "video/webm" => "sticker.webm",
            _ => "sticker.tgs",
        }
        .into(),
        url: String::new(),
        content_type: Some(mime.into()),
        size_bytes: size as u64,
    })
}

pub(crate) fn message_model(message: &Message, own_id: PeerId) -> Option<ChatMessage> {
    if matches!(message.raw, tl::enums::Message::Empty(_)) {
        return None;
    }
    let peer = message.peer_id();
    let author = match message.sender_id() {
        _ if message.outgoing() => own_id,
        Some(id) if id != PeerId::self_user() => id,
        _ => peer,
    };
    let topic = message_topic(message);
    let (reply_to, reply_preview, quote_offset) = match message.reply_header() {
        // A topic's messages point at its root without replying to it.
        Some(tl::enums::MessageReplyHeader::Header(reply))
            if reply.forum_topic
                && reply.reply_to_top_id.is_none()
                && reply.reply_to_peer_id.is_none()
                && reply.quote_text.is_none() =>
        {
            (None, None, None)
        }
        Some(tl::enums::MessageReplyHeader::Header(reply)) => {
            let reply_peer = reply.reply_to_peer_id.map(PeerId::from).unwrap_or(peer);
            (
                reply
                    .reply_to_msg_id
                    .map(|id| message_id(Some(reply_peer), id)),
                reply.quote_text,
                reply.quote_offset,
            )
        }
        _ => (None, None, None),
    };
    let entities = message
        .fmt_entities()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let id = message_id(Some(peer), message.id());
    let media = message.media();
    let attachments = match &media {
        Some(Media::Sticker(sticker)) => sticker_attachment(sticker).into_iter().collect(),
        Some(Media::Photo(photo)) if photo.ttl_seconds().is_none() && photo.raw.photo.is_some() => {
            vec![UnifiedAttachment {
                id: if photo.is_spoiler() {
                    entity_id(format!("spoiler:{}:photo", photo.id()))
                } else {
                    entity_id(format!("{}:photo", id.remote))
                },
                filename: "photo.jpg".into(),
                url: String::new(),
                content_type: Some("image/jpeg".into()),
                size_bytes: photo.size().unwrap_or_default() as u64,
            }]
        }
        Some(Media::Document(document)) if document.raw.ttl_seconds.is_none() => document
            .size()
            .map(|size| UnifiedAttachment {
                id: if document.is_animated() || document.mime_type() == Some("image/gif") {
                    if document.is_spoiler() {
                        entity_id(format!("spoiler:{}:gif", document.id()))
                    } else {
                        entity_id(format!("gif:{}", document.id()))
                    }
                } else if document.is_spoiler() {
                    entity_id(format!("spoiler:{}:document", document.id()))
                } else if crate::client::round_document(document) {
                    // Round videos have no file card: the UI draws them as circles.
                    entity_id(format!("{}:round", id.remote))
                } else {
                    entity_id(format!("{}:document", id.remote))
                },
                filename: document
                    .name()
                    .filter(|name| !name.is_empty())
                    .unwrap_or("document")
                    .into(),
                url: String::new(),
                content_type: document.mime_type().map(str::to_owned),
                size_bytes: size as u64,
            })
            .into_iter()
            .collect(),
        _ => Vec::new(),
    };
    let voice = voice_note(media.as_ref());
    let body = if message.text().trim().is_empty() {
        media.map_or_else(
            || message.text().to_owned(),
            |media| media_text(&media).unwrap_or_else(|| media_label(media).to_owned()),
        )
    } else {
        entities_to_markdown(message.text(), entities)
    };
    let mut extras = message_extras(message);
    if body != message.text() {
        extras.original_text = Some(message.text().to_owned());
    }
    extras.quote = reply_preview
        .as_ref()
        .map(|text| (text.clone(), quote_offset.unwrap_or_default()));
    Some(ChatMessage {
        grouped_id: message.grouped_id(),
        voice_duration: voice.as_ref().map(|(_, duration)| *duration),
        voice_waveform: voice.map(|(waveform, _)| waveform),
        message: UnifiedMessage {
            id,
            channel: topic.map_or_else(|| peer_id(peer), |topic| topic_channel(peer, topic)),
            author: peer_id(author),
            sent_at_unix_ms: message.date().as_millisecond(),
            body,
            attachments,
        },
        reply_to,
        reply_preview,
        edited_at_ms: message.edit_date().map(|date| date.as_millisecond()),
        deleted_at_ms: None,
        has_edits: false,
        reactions: message_reactions(message).map_or_else(Vec::new, reaction_models),
        comments: post_comments(message),
        extras,
    })
}

/// The poll and inline keyboard of a message.
pub(crate) fn message_extras(message: &Message) -> napas_core::model::MessageExtras {
    use napas_core::model::{ButtonAction, Keyboard, MessageButton, MessageExtras};
    let tl::enums::Message::Message(raw) = &message.raw else {
        return MessageExtras::default();
    };
    let poll = match &raw.media {
        Some(tl::enums::MessageMedia::Poll(media)) => Some(poll_model(media)),
        _ => None,
    };
    let buttons = match &raw.reply_markup {
        Some(tl::enums::ReplyMarkup::ReplyInlineMarkup(markup)) => markup
            .rows
            .iter()
            .map(|tl::enums::KeyboardInlineButtonRow::Row(row)| {
                row.buttons
                    .iter()
                    .map(|tl::enums::KeyboardInlineButton::Button(button)| MessageButton {
                        text: button.text.clone(),
                        action: match &button.r#type {
                            tl::enums::InlineButtonType::Callback(callback) => {
                                ButtonAction::Callback(callback.data.clone())
                            }
                            tl::enums::InlineButtonType::Url(url) => ButtonAction::Url(url.url.clone()),
                            tl::enums::InlineButtonType::UrlAuth(url) => {
                                ButtonAction::Url(url.url.clone())
                            }
                            tl::enums::InlineButtonType::WebView(view) => {
                                ButtonAction::Url(view.url.clone())
                            }
                            tl::enums::InlineButtonType::Copy(copy) => {
                                ButtonAction::Copy(copy.copy_text.clone())
                            }
                            _ => ButtonAction::Other,
                        },
                    })
                    .collect()
            })
            .collect(),
        Some(tl::enums::ReplyMarkup::ReplyKeyboardMarkup(markup)) if !markup.selective || raw.mentioned => markup
            .rows
            .iter()
            .map(|tl::enums::KeyboardButtonRow::Row(row)| {
                row.buttons
                    .iter()
                    .map(|tl::enums::KeyboardButton::Button(button)| MessageButton {
                        text: button.text.clone(),
                        action: match &button.r#type {
                            tl::enums::ButtonType::Default => ButtonAction::Text(button.text.clone()),
                            tl::enums::ButtonType::SimpleWebView(view) => ButtonAction::Url(view.url.clone()),
                            _ => ButtonAction::Other,
                        },
                    })
                    .collect()
            })
            .collect(),
        _ => Vec::new(),
    };
    // In a group a selective keyboard is only for the people the bot answers.
    let keyboard = match &raw.reply_markup {
        Some(tl::enums::ReplyMarkup::ReplyKeyboardMarkup(markup)) if !markup.selective || raw.mentioned => {
            Some(if markup.single_use { Keyboard::Once } else { Keyboard::Stay })
        }
        Some(tl::enums::ReplyMarkup::ReplyKeyboardHide(hide)) if !hide.selective || raw.mentioned => Some(Keyboard::Hide),
        _ => None,
    };
    let forwarded = raw.fwd_from.as_ref().map(|tl::enums::MessageFwdHeader::Header(header)| napas_core::model::Forwarded {
        // A channel post signed by its author reads «Channel (Author)» in Telegram.
        name: header.from_name.clone().or_else(|| header.post_author.clone()),
        peer: header.from_id.clone().map(|peer| peer_id(PeerId::from(peer)).remote),
    });
    MessageExtras {
        edit_hidden: raw.edit_hide,
        poll,
        buttons,
        keyboard,
        forwarded,
        ..Default::default()
    }
}

pub(crate) fn poll_model(media: &tl::types::MessageMediaPoll) -> napas_core::model::Poll {
    use napas_core::model::{Poll, PollAnswer};
    let tl::enums::Poll::Poll(poll) = &media.poll;
    let tl::enums::PollResults::Results(results) = &media.results;
    let voters = results.results.as_deref().unwrap_or_default();
    let text = |t: &tl::enums::TextWithEntities| {
        let tl::enums::TextWithEntities::Entities(t) = t;
        t.text.clone()
    };
    Poll {
        question: text(&poll.question),
        answers: poll
            .answers
            .iter()
            .filter_map(|answer| match answer {
                tl::enums::PollAnswer::Answer(answer) => Some(answer),
                tl::enums::PollAnswer::InputPollAnswer(_) => None,
            })
            .map(|answer| {
                let result = voters.iter().find_map(|tl::enums::PollAnswerVoters::Voters(v)| {
                    (v.option == answer.option).then_some(v)
                });
                PollAnswer {
                    text: text(&answer.text),
                    option: answer.option.clone(),
                    voters: result.and_then(|v| v.voters).unwrap_or_default().max(0) as u32,
                    chosen: result.is_some_and(|v| v.chosen),
                    correct: result.is_some_and(|v| v.correct),
                }
            })
            .collect(),
        closed: poll.closed,
        multiple: poll.multiple_choice,
        quiz: poll.quiz,
        total: results.total_voters.unwrap_or_default().max(0) as u32,
    }
}

/// Comments under a channel post that has a discussion group.
pub(crate) fn post_comments(message: &Message) -> Option<u32> {
    match &message.raw {
        tl::enums::Message::Message(tl::types::Message {
            replies: Some(tl::enums::MessageReplies::Replies(replies)),
            ..
        }) if replies.comments => Some(replies.replies.max(0) as u32),
        _ => None,
    }
}

/// A voice note's waveform and length in seconds.
fn voice_note(media: Option<&Media>) -> Option<(Vec<u8>, u32)> {
    let Media::Document(doc) = media? else {
        return None;
    };
    if doc.raw.ttl_seconds.is_some() {
        return None;
    }
    let tl::enums::Document::Document(raw) = doc.raw.document.as_ref()? else {
        return None;
    };
    raw.attributes.iter().find_map(|attr| {
        let tl::enums::DocumentAttribute::Audio(audio) = attr else {
            return None;
        };
        if !audio.voice {
            return None;
        }
        // An empty waveform still marks the document as a playable voice note.
        Some((
            unpack_waveform(audio.waveform.as_deref().unwrap_or_default()),
            audio.duration.max(0) as u32,
        ))
    })
}

// Telegram stores unsigned 5-bit amplitudes, least significant bit first.
fn unpack_waveform(bytes: &[u8]) -> Vec<u8> {
    let bytes = &bytes[..bytes.len().min(256)];
    (0..bytes.len() * 8 / 5)
        .map(|i| {
            let bit = i * 5;
            let offset = bit / 8;
            let pair =
                u16::from_le_bytes([bytes[offset], bytes.get(offset + 1).copied().unwrap_or(0)]);
            ((pair >> (bit % 8)) & 31) as u8
        })
        .collect()
}

#[test]
fn waveform_crosses_byte_boundaries() {
    assert_eq!(unpack_waveform(&[0x41, 0x7c]), [1, 2, 31]);
    assert_eq!(unpack_waveform(&[255; 5]), [31; 8]);
    assert!(unpack_waveform(&[]).is_empty());
}

pub(crate) fn message_reactions(message: &Message) -> Option<&tl::types::MessageReactions> {
    match &message.raw {
        tl::enums::Message::Message(tl::types::Message {
            reactions: Some(tl::enums::MessageReactions::Reactions(reactions)),
            ..
        }) => Some(reactions),
        _ => None,
    }
}

pub(crate) fn reaction_models(reactions: &tl::types::MessageReactions) -> Vec<MessageReaction> {
    reactions
        .results
        .iter()
        .filter_map(|tl::enums::ReactionCount::Count(reaction)| {
            let emoji = match &reaction.reaction {
                tl::enums::Reaction::Emoji(emoji) => emoji.emoticon.clone(),
                tl::enums::Reaction::CustomEmoji(emoji) => MessageReaction::custom(emoji.document_id),
                _ => return None,
            };
            let count = u32::try_from(reaction.count)
                .ok()
                .filter(|&count| count != 0)?;
            Some(MessageReaction {
                emoji,
                count,
                chosen: reaction.chosen_order.is_some(),
            })
        })
        .collect()
}

/// Locations and contacts carry no file: their body is their content.
fn media_text(media: &Media) -> Option<String> {
    let place = |geo: &Option<grammers_client::media::Geo>| {
        geo.as_ref().map(|geo| location_markdown(geo.latitue(), geo.longitude()))
    };
    match media {
        Media::Geo(geo) => Some(location_markdown(geo.latitue(), geo.longitude())),
        Media::GeoLive(live) => place(&live.geo),
        Media::Venue(venue) => place(&venue.geo).map(|place| {
            format!("{place} {}", entities_to_markdown(venue.title(), &[]))
        }),
        Media::Contact(contact) => Some(contact_markdown(
            contact.phone_number(),
            contact.first_name(),
            contact.last_name(),
        )),
        _ => None,
    }
}

/// «📍 lat, lon» linking to the point on openstreetmap.org.
pub(crate) fn location_markdown(latitude: f64, longitude: f64) -> String {
    format!(
        "📍 [{latitude:.5}, {longitude:.5}](https://www.openstreetmap.org/?mlat={latitude:.6}&mlon={longitude:.6}#map=16/{latitude:.6}/{longitude:.6})"
    )
}

/// «👤 First Last, phone», escaped: names are arbitrary text.
pub(crate) fn contact_markdown(phone: &str, first_name: &str, last_name: &str) -> String {
    let name = format!("{first_name} {last_name}");
    let text = [name.trim(), phone].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ");
    format!("👤 {}", entities_to_markdown(&text, &[]))
}

fn media_label(media: Media) -> &'static str {
    use tl::enums::DocumentAttribute;

    match media {
        Media::Photo(_) => "[Фото]",
        Media::Poll(_) => "[Опрос]",
        Media::Sticker(_) | Media::Dice(_) => "[Стикер]",
        Media::Document(document) => {
            let attributes = match &document.raw.document {
                Some(tl::enums::Document::Document(raw)) => raw.attributes.as_slice(),
                _ => &[],
            };
            if document.raw.round || attributes.iter().any(|attribute| {
                matches!(attribute, DocumentAttribute::Video(video) if video.round_message)
            }) {
                "[Кружок]"
            } else if document.raw.voice || attributes.iter().any(|attribute| {
                matches!(attribute, DocumentAttribute::Audio(audio) if audio.voice)
            }) {
                "[Голосовое]"
            } else if document.is_animated() || document.mime_type()==Some("image/gif") { "[GIF]" } else if document.raw.video
                || attributes.iter().any(|attribute| matches!(attribute, DocumentAttribute::Video(_)))
                || document.mime_type().is_some_and(|mime| mime.starts_with("video/"))
            {
                "[Видео]"
            } else {
                "[Файл]"
            }
        }
        _ => "[Файл]",
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use grammers_client::Client;
    use grammers_mtsender::SenderPool;
    use grammers_session::storages::MemorySession;

    use super::*;

    fn dialog(peer: Peer) -> Dialog {
        let raw = tl::types::Dialog {
            pinned: false,
            unread_mark: false,
            view_forum_as_messages: false,
            peer: peer.id().into(),
            top_message: 80,
            read_inbox_max_id: 74,
            read_outbox_max_id: 79,
            unread_count: 6,
            unread_mentions_count: 2,
            unread_reactions_count: 0,
            unread_poll_votes_count: 0,
            notify_settings: tl::types::PeerNotifySettings {
                show_previews: None,
                silent: None,
                mute_until: None,
                ios_sound: None,
                android_sound: None,
                other_sound: None,
                stories_muted: None,
                stories_hide_sender: None,
                stories_ios_sound: None,
                stories_android_sound: None,
                stories_other_sound: None,
            }
            .into(),
            pts: None,
            draft: None,
            folder_id: None,
            ttl_period: None,
        };
        Dialog {
            raw: raw.into(),
            peer,
            last_message: None,
        }
    }

    #[test]
    fn only_supported_non_expiring_stickers_get_an_inline_attachment() {
        let mut raw = tl::types::MessageMediaDocument {
            nopremium: false,
            spoiler: false,
            video: false,
            round: false,
            voice: false,
            document: Some(
                tl::types::Document {
                    id: -42,
                    access_hash: 123,
                    file_reference: vec![4, 5],
                    date: 0,
                    mime_type: "image/webp".into(),
                    size: crate::MAX_STICKER_BYTES as i64,
                    thumbs: None,
                    video_thumbs: None,
                    dc_id: 2,
                    attributes: vec![
                        tl::types::DocumentAttributeSticker {
                            mask: false,
                            alt: "🙂".into(),
                            stickerset: tl::enums::InputStickerSet::Empty,
                            mask_coords: None,
                        }
                        .into(),
                    ],
                }
                .into(),
            ),
            alt_documents: None,
            video_cover: None,
            video_timestamp: None,
            ttl_seconds: None,
        };
        let attachment = |raw: &tl::types::MessageMediaDocument| {
            let media = Media::from_raw(raw.clone().into()).unwrap();
            let Media::Sticker(sticker) = &media else {
                panic!("expected sticker")
            };
            assert_eq!(media_label(media.clone()), "[Стикер]");
            sticker_attachment(sticker)
        };
        let sticker = crate::PackSticker::from_document(raw.document.clone().unwrap()).unwrap();
        assert_eq!(sticker.id(), -42);
        assert_eq!(sticker.attachment(), attachment(&raw).unwrap());
        let file = attachment(&raw).unwrap();
        assert_eq!(file.id.remote, "sticker:-42");
        assert_eq!(file.content_type.as_deref(), Some("image/webp"));
        assert!(file.url.is_empty());
        raw.spoiler = true;
        assert!(attachment(&raw).is_none());
        raw.spoiler = false;
        raw.ttl_seconds = Some(5);
        assert!(attachment(&raw).is_none());
        raw.ttl_seconds = None;
        if let Some(tl::enums::Document::Document(doc)) = &mut raw.document {
            doc.mime_type = "application/x-tgsticker".into();
            doc.size = crate::MAX_TGS_BYTES as i64;
        }
        assert_eq!(attachment(&raw).unwrap().filename, "sticker.tgs");
        if let Some(tl::enums::Document::Document(doc)) = &mut raw.document {
            doc.mime_type = "video/webm".into();
            doc.size = crate::MAX_WEBM_STICKER_BYTES as i64;
        }
        assert_eq!(attachment(&raw).unwrap().filename, "sticker.webm");
        for (mime, size, animated) in [
            (
                "application/x-tgsticker",
                crate::MAX_TGS_BYTES as i64 + 1,
                false,
            ),
            (
                "video/webm",
                crate::MAX_WEBM_STICKER_BYTES as i64 + 1,
                false,
            ),
            ("video/mp4", 123, false),
            ("image/webp", 0, false),
            ("image/webp", crate::MAX_STICKER_BYTES as i64 + 1, false),
            ("image/webp", 123, true),
        ] {
            let Some(tl::enums::Document::Document(doc)) = &mut raw.document else {
                unreachable!()
            };
            doc.mime_type = mime.into();
            doc.size = size;
            if animated {
                doc.attributes.push(tl::enums::DocumentAttribute::Animated);
            }
            assert!(attachment(&raw).is_none());
            assert!(crate::PackSticker::from_document(raw.document.clone().unwrap()).is_none());
        }
    }

    #[test]
    fn labels_photos_and_telegram_document_types() {
        let photo = tl::types::MessageMediaPhoto {
            spoiler: false,
            photo: None,
            ttl_seconds: None,
            live_photo: false,
            video: None,
        };
        assert_eq!(
            media_label(Media::from_raw(photo.into()).unwrap()),
            "[Фото]"
        );

        for (video, round, voice, label) in [
            (false, false, false, "[Файл]"),
            (true, false, false, "[Видео]"),
            (true, true, false, "[Кружок]"),
            (false, false, true, "[Голосовое]"),
        ] {
            let raw = tl::types::MessageMediaDocument {
                nopremium: false,
                spoiler: false,
                video,
                round,
                voice,
                document: None,
                alt_documents: None,
                video_cover: None,
                video_timestamp: None,
                ttl_seconds: None,
            };
            assert_eq!(media_label(Media::from_raw(raw.into()).unwrap()), label);
        }
    }

    #[test]
    fn received_locations_and_contacts_show_their_content() {
        let geo = tl::types::MessageMediaGeo {
            geo: tl::types::GeoPoint { long: 37.6173, lat: 55.7558, access_hash: 0, accuracy_radius: None }
                .into(),
        };
        let body = media_text(&Media::from_raw(geo.into()).unwrap()).unwrap();
        assert!(body.starts_with("📍 [55.75580, 37.61730](https://www.openstreetmap.org/?mlat=55.755800"));
        let contact = tl::types::MessageMediaContact {
            phone_number: "79991234567".into(),
            first_name: "Иван".into(),
            last_name: "Петров".into(),
            vcard: String::new(),
            user_id: 0,
        };
        assert_eq!(
            media_text(&Media::from_raw(contact.into()).unwrap()).as_deref(),
            Some("👤 Иван Петров\\, 79991234567")
        );
    }

    #[test]
    fn converts_private_group_supergroup_and_broadcast_dialogs() {
        let pool = SenderPool::new(Arc::new(MemorySession::default()), 123);
        let client = Client::new(pool.handle);
        let user = Peer::User(User::from_raw(
            &client,
            tl::types::UserEmpty { id: 42 }.into(),
        ));
        let basic_group = Peer::from_raw(
            &client,
            tl::types::ChatForbidden {
                id: 42,
                title: "Group".into(),
            }
            .into(),
        );
        for (peer, kind) in [
            (user, ChannelKind::Direct),
            (basic_group, ChannelKind::GroupDirect),
        ] {
            let mut dialog = dialog(peer);
            assert_eq!(dialog_model(&dialog, 3).unwrap().0.position, None);
            if let tl::enums::Dialog::Dialog(raw) = &mut dialog.raw {
                raw.pinned = true;
            }
            let (channel, read) = dialog_model(&dialog, 3).unwrap();
            assert_eq!(channel.position, Some(3));
            assert_eq!(channel.id.service.0, SERVICE);
            assert_eq!(channel.kind, kind);
            assert_eq!(read.channel, channel.id);
            assert_eq!(read.unread_count, Some(6));
            assert_eq!(read.mention_count, 2);
            assert_eq!(read.last_read_message, Some(message_id(None, 74)));
        }
        let user = Peer::User(User::from_raw(&client, tl::types::UserEmpty { id: 7 }.into()));
        let mut marked = dialog(user);
        if let tl::enums::Dialog::Dialog(raw) = &mut marked.raw {
            (raw.unread_count, raw.unread_mark) = (0, true);
        }
        assert_eq!(dialog_model(&marked, 0).unwrap().1.unread_count, Some(1), "the unread mark counts as one");

        for (broadcast, kind) in [
            (false, ChannelKind::GroupDirect),
            (true, ChannelKind::Announcement),
        ] {
            let peer = Peer::from_raw(
                &client,
                tl::types::ChannelForbidden {
                    broadcast,
                    megagroup: !broadcast,
                    monoforum: false,
                    id: 42,
                    access_hash: 1,
                    title: "Channel".into(),
                    until_date: None,
                }
                .into(),
            );
            let expected_id = peer.id();
            let (channel, read) = dialog_model(&dialog(peer), 0).unwrap();
            assert_eq!(channel.kind, kind);
            assert_eq!(channel.name, "Channel");
            assert_eq!(parse_peer(&channel.id).unwrap(), expected_id);
            assert_eq!(
                read.last_read_message,
                Some(message_id(Some(expected_id), 74))
            );
        }
    }

    #[test]
    fn topics_act_on_their_forum_but_never_as_the_whole_dialog() {
        let forum = PeerId::channel(42).unwrap();
        let general = topic_channel(forum, GENERAL_TOPIC);
        let ideas = topic_channel(forum, 77);
        assert_ne!(general, ideas);
        assert_ne!(ideas, peer_id(forum));
        assert_eq!(parse_peer(&ideas).unwrap(), forum);
        assert!(parse_dialog(&ideas).is_err());
        assert_eq!(parse_dialog(&peer_id(forum)).unwrap(), forum);
        assert_eq!(split_topic(&ideas), Some((peer_id(forum), 77)));
        assert_eq!(split_topic(&peer_id(forum)), None);

        // Messages keep the forum's ID space, so replies and actions still resolve.
        let reply = message_id(Some(forum), 90);
        assert_eq!(
            parse_message(parse_peer(&ideas).unwrap(), &reply).unwrap(),
            90
        );
        assert_eq!(reply_target(forum, &ideas, None).unwrap(), Some(77));
        assert_eq!(reply_target(forum, &general, None).unwrap(), None);
        assert_eq!(reply_target(forum, &ideas, Some(&reply)).unwrap(), Some(90));
        assert_eq!(reply_target(forum, &peer_id(forum), None).unwrap(), None);

        let row: ChatMessage = UnifiedMessage {
            id: reply,
            channel: peer_id(forum),
            author: peer_id(forum),
            sent_at_unix_ms: 0,
            body: String::new(),
            attachments: Vec::new(),
        }
        .into();
        assert_eq!(in_topic(row.clone(), &ideas).message.channel, ideas);
        assert_eq!(
            in_topic(row, &peer_id(forum)).message.channel,
            peer_id(forum)
        );
    }

    #[test]
    fn message_ids_match_deletions_and_keep_channel_ids_distinct() {
        let direct = PeerId::user(42).unwrap();
        let group = PeerId::chat(42).unwrap();
        let channel = PeerId::channel(42).unwrap();
        let other_channel = PeerId::channel(43).unwrap();
        assert_ne!(peer_id(direct), peer_id(group));
        assert_ne!(peer_id(group), peer_id(channel));
        assert_eq!(message_id(Some(direct), 5), message_id(None, 5));
        assert_eq!(message_id(Some(group), 5), message_id(None, 5));
        let id = message_id(Some(channel), 5);
        assert_eq!(parse_message(channel, &id).unwrap(), 5);
        assert!(parse_message(other_channel, &id).is_err());
        assert!(parse_message(group, &id).is_err());
    }
}

//! Cloud drafts: the unsent text of each chat, shared by the account's devices
//! (messages.saveDraft, messages.getAllDrafts and updateDraftMessage).
//! Napas keeps the text; reply targets and media of drafts stay on the server.

use napas_core::storage::Draft;

use super::*;

/// A draft update for a chat. Forum topics and saved-message threads keep
/// their own drafts, which Napas does not show yet.
fn draft_model(update: tl::types::UpdateDraftMessage) -> Option<Draft> {
    if update.top_msg_id.is_some() || update.saved_peer_id.is_some() {
        return None;
    }
    let channel = peer_id(PeerId::from(update.peer));
    let (body, date) = match update.draft {
        tl::enums::DraftMessage::Message(draft) => (draft.message, i64::from(draft.date)),
        tl::enums::DraftMessage::Empty(empty) => {
            (String::new(), i64::from(empty.date.unwrap_or(0)))
        }
    };
    Some(Draft {
        channel,
        body,
        updated_at_ms: date * 1000,
        synced: true,
    })
}

pub(crate) fn draft_event(update: tl::types::UpdateDraftMessage) -> Option<TelegramEvent> {
    draft_model(update).map(TelegramEvent::Draft)
}

/// The drafts carried by the result of messages.getAllDrafts.
fn drafts_in(updates: tl::enums::Updates) -> Vec<Draft> {
    let updates = match updates {
        tl::enums::Updates::Updates(updates) => updates.updates,
        tl::enums::Updates::Combined(updates) => updates.updates,
        tl::enums::Updates::UpdateShort(update) => vec![update.update],
        _ => Vec::new(),
    };
    updates
        .into_iter()
        .filter_map(|update| match update {
            tl::enums::Update::DraftMessage(update) => draft_model(update),
            _ => None,
        })
        .collect()
}

pub(crate) async fn all_drafts(client: &Client) -> Result<Vec<Draft>> {
    let updates = client
        .invoke(&tl::functions::messages::GetAllDrafts {})
        .await?;
    Ok(drafts_in(updates))
}

impl TelegramClient {
    /// Stores the unsent text of a chat in the cloud; empty text clears it.
    pub async fn save_draft(&self, channel: &EntityId, text: &str) -> Result<()> {
        let peer = self.peer_ref(channel).await?;
        let saved = self
            .client
            .invoke(&tl::functions::messages::SaveDraft {
                no_webpage: false,
                invert_media: false,
                reply_to: None,
                peer: peer.into(),
                message: text.to_owned(),
                entities: None,
                media: None,
                effect: None,
                suggested_post: None,
                rich_message: None,
            })
            .await?;
        // `false` means not stored: the draft stays unsynced and is retried later.
        if saved { Ok(()) } else { Err(TelegramError::DraftRejected) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(peer: tl::enums::Peer, draft: tl::enums::DraftMessage) -> tl::enums::Update {
        tl::types::UpdateDraftMessage {
            peer,
            top_msg_id: None,
            saved_peer_id: None,
            draft,
        }
        .into()
    }

    #[test]
    fn reads_chat_drafts_and_skips_topic_drafts() {
        let user = tl::types::PeerUser { user_id: 42 }.into();
        let text = tl::types::DraftMessage {
            no_webpage: false,
            invert_media: false,
            reply_to: None,
            message: "привет".into(),
            entities: None,
            media: None,
            date: 1_700_000_000,
            effect: None,
            suggested_post: None,
            rich_message: None,
        }
        .into();
        let cleared = tl::types::DraftMessageEmpty {
            date: Some(1_700_000_100),
        }
        .into();
        let topic = tl::types::UpdateDraftMessage {
            peer: tl::types::PeerChannel { channel_id: 7 }.into(),
            top_msg_id: Some(3),
            saved_peer_id: None,
            draft: tl::types::DraftMessageEmpty { date: None }.into(),
        };
        let updates = tl::types::Updates {
            updates: vec![
                update(user, text),
                update(tl::types::PeerChat { chat_id: 5 }.into(), cleared),
                topic.into(),
            ],
            users: Vec::new(),
            chats: Vec::new(),
            date: 0,
            seq: 0,
        }
        .into();
        let drafts = drafts_in(updates);
        assert_eq!(drafts.len(), 2);
        assert_eq!(drafts[0].channel.remote, "42");
        assert_eq!(drafts[0].body, "привет");
        assert_eq!(drafts[0].updated_at_ms, 1_700_000_000_000);
        assert_eq!(drafts[1].channel.remote, "-5");
        assert!(drafts[1].body.is_empty());
    }
}

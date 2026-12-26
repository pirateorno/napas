use rkyv::{rancor, util::AlignedVec};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};

use super::{StorageEngine, StorageError};
use crate::model::{ChatMessage, EntityId, MessageReaction, ServiceId, UnifiedMessage};

impl StorageEngine {
    /// The existing archived message format remains readable after adding chat metadata.
    pub fn save_chat_message(&self, chat: &ChatMessage) -> Result<(), StorageError> {
        self.save_chat_messages([chat])
    }

    pub fn save_chat_messages<'a>(
        &self,
        messages: impl IntoIterator<Item = &'a ChatMessage>,
    ) -> Result<(), StorageError> {
        let mut messages = messages.into_iter().peekable();
        if messages.peek().is_none() {
            return Ok(());
        }
        let transaction =
            Transaction::new_unchecked(&self.messages, TransactionBehavior::Immediate)?;
        for message in messages {
            self.write_chat_message(message)?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Caches server messages in order, keeping newer edits and soft deletions.
    /// The boolean indicates that a snapshot omits the user's chosen reactions.
    pub fn cache_remote_chat_messages(
        &self,
        messages: impl IntoIterator<Item = (ChatMessage, bool)>,
    ) -> Result<(), StorageError> {
        let mut messages = messages.into_iter().peekable();
        if messages.peek().is_none() {
            return Ok(());
        }
        let transaction =
            Transaction::new_unchecked(&self.messages, TransactionBehavior::Immediate)?;
        {
            let mut metadata = transaction.prepare_cached(
                "SELECT deleted_at_ms, edited_at_ms, CASE WHEN ?3 THEN reactions_json END
                 FROM messages WHERE service = ?1 AND id = ?2",
            )?;
            for (mut row, partial) in messages {
                let id = &row.message.id;
                let prior = metadata
                    .query_row(params![id.service.0, id.remote, partial], |row| {
                        Ok((
                            row.get::<_, Option<i64>>(0)?,
                            row.get::<_, Option<i64>>(1)?,
                            row.get::<_, Option<String>>(2)?,
                        ))
                    })
                    .optional()?;
                if let Some((deleted_at, edited_at, reactions)) = prior {
                    if deleted_at.is_some() || edited_at > row.edited_at_ms {
                        continue;
                    }
                    if let Some(reactions) = reactions {
                        let previous: Vec<MessageReaction> = serde_json::from_str(&reactions)?;
                        MessageReaction::preserve_chosen(&mut row.reactions, &previous);
                    }
                }
                self.write_chat_message(&row)?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    fn write_chat_message(&self, chat: &ChatMessage) -> Result<(), StorageError> {
        self.messages
            .prepare_cached(
                "INSERT INTO message_edits(service, message_id, edited_at_ms, body)
             SELECT service, id, COALESCE(?3, CAST(unixepoch('subsec') * 1000 AS INTEGER)), body
             FROM messages WHERE service = ?1 AND id = ?2 AND body != ?4",
            )?
            .execute(params![
                chat.message.id.service.0,
                chat.message.id.remote,
                chat.edited_at_ms,
                chat.message.body,
            ])?;
        self.upsert_message(&chat.message)?;
        self.messages
            .prepare_cached(
                "UPDATE messages SET reply_to = ?3, edited_at_ms = ?4,
                deleted_at_ms = COALESCE(deleted_at_ms, ?5), reactions_json = ?6, grouped_id = ?7, voice_waveform = ?8, comments = ?9, voice_duration = ?10, extras_json = ?11
             WHERE service = ?1 AND id = ?2",
            )?
            .execute(params![
                chat.message.id.service.0,
                chat.message.id.remote,
                chat.reply_to.as_ref().map(|id| id.remote.as_str()),
                chat.edited_at_ms,
                chat.deleted_at_ms,
                reactions_json(&chat.reactions)?,
                chat.grouped_id,chat.voice_waveform,chat.comments,chat.voice_duration,
                (!chat.extras.is_empty()).then(|| serde_json::to_string(&chat.extras)).transpose()?,
            ])?;
        Ok(())
    }

    pub fn update_message_reactions(
        &self,
        id: &EntityId,
        reactions: &[MessageReaction],
    ) -> Result<(), StorageError> {
        self.messages.execute(
            "UPDATE messages SET reactions_json = ?3 WHERE service = ?1 AND id = ?2",
            params![id.service.0, id.remote, reactions_json(reactions)?],
        )?;
        Ok(())
    }

    pub fn mark_message_deleted(
        &self,
        id: &EntityId,
        deleted_at_ms: i64,
    ) -> Result<(), StorageError> {
        self.messages.execute(
            "UPDATE messages SET deleted_at_ms = ?3
             WHERE service = ?1 AND id = ?2 AND deleted_at_ms IS NULL",
            params![id.service.0, id.remote, deleted_at_ms],
        )?;
        Ok(())
    }

    /// Returns previous bodies in the order in which they were superseded.
    pub fn message_edits(&self, id: &EntityId) -> Result<Vec<(i64, String)>, StorageError> {
        let mut statement = self.messages.prepare_cached(
            "SELECT edited_at_ms, body FROM message_edits
             WHERE service = ?1 AND message_id = ?2 ORDER BY id",
        )?;
        let edits = statement.query_map(params![id.service.0, id.remote], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
        Ok(edits.collect::<Result<_, _>>()?)
    }

    pub fn chat_message(&self, id: &EntityId) -> Result<Option<ChatMessage>, StorageError> {
        Ok(self.chat_messages(std::slice::from_ref(id))?.pop())
    }

    /// Rows of `ids` in the same order; missing ones are skipped. One compiled statement for the
    /// whole page instead of one per message.
    pub fn chat_messages(&self, ids: &[EntityId]) -> Result<Vec<ChatMessage>, StorageError> {
        let mut statement = self.messages.prepare_cached(
                "SELECT m.record, m.reply_to, m.edited_at_ms, substr(o.body, 1, 160), m.deleted_at_ms,
                    EXISTS (SELECT 1 FROM message_edits e WHERE e.service = m.service AND e.message_id = m.id),
                    m.reactions_json,m.grouped_id,m.voice_waveform,m.comments,m.voice_duration,m.extras_json
             FROM messages m LEFT JOIN messages o ON o.service = m.service AND o.id = m.reply_to
                AND o.channel_service = m.channel_service AND o.channel_id = m.channel_id
             WHERE m.service = ?1 AND m.id = ?2",
        )?;
        let mut rows = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(row) = statement.query_row(params![id.service.0, id.remote], read_chat).optional()? {
                rows.push(row?);
            }
        }
        Ok(rows)
    }

    /// Loads a bounded page in display order. An anchor loads history through that message.
    /// Services count IDs up, so messages of one moment (Telegram's is a second) go by ID.
    pub fn chat_page(
        &self,
        channel: &EntityId,
        through: Option<&EntityId>,
    ) -> Result<Vec<ChatMessage>, StorageError> {
        let mut statement = self.messages.prepare_cached(
            "SELECT m.record, m.reply_to, m.edited_at_ms, substr(o.body, 1, 160), m.deleted_at_ms,
                    EXISTS (SELECT 1 FROM message_edits e WHERE e.service = m.service AND e.message_id = m.id),
                    m.reactions_json,m.grouped_id,m.voice_waveform,m.comments,m.voice_duration,m.extras_json
             FROM messages m LEFT JOIN messages o ON o.service = m.service AND o.id = m.reply_to
                AND o.channel_service = m.channel_service AND o.channel_id = m.channel_id
             WHERE m.channel_service = ?1 AND m.channel_id = ?2
                AND (?3 IS NULL OR (m.sent_at_ms, length(m.id), m.id) <= (
                    SELECT sent_at_ms, length(id), id FROM messages
                    WHERE service = ?4 AND id = ?3 AND channel_service = ?1 AND channel_id = ?2
                ))
             ORDER BY m.sent_at_ms DESC, length(m.id) DESC, m.id DESC LIMIT 100",
        )?;
        let mut rows = statement.query(params![
            channel.service.0,
            channel.remote,
            through.map(|id| &id.remote),
            through.map(|id| &id.service.0),
        ])?;
        let mut page = Vec::new();
        while let Some(row) = rows.next()? {
            page.push(read_chat(row)??);
        }
        page.reverse();
        Ok(page)
    }

    /// Messages deleted by others that the service no longer lists, between `after` (`None`: from
    /// the start) and `before`, both excluded, in display order.
    // shortcut: the newest 1000 per call; page through them if one gap ever holds more.
    pub fn deleted_between(
        &self,
        channel: &EntityId,
        after: Option<&EntityId>,
        before: &EntityId,
    ) -> Result<Vec<ChatMessage>, StorageError> {
        // The plain `sent_at_ms` bounds let the index skip the rest of the chat.
        let mut statement = self.messages.prepare_cached(
            "SELECT id FROM messages
             WHERE channel_service = ?1 AND channel_id = ?2 AND deleted_at_ms IS NOT NULL
                AND sent_at_ms <= (SELECT sent_at_ms FROM messages WHERE service = ?1 AND id = ?3)
                AND sent_at_ms >= coalesce((SELECT sent_at_ms FROM messages WHERE service = ?1 AND id = ?4), -9223372036854775808)
                AND (sent_at_ms, length(id), id) < (SELECT sent_at_ms, length(id), id FROM messages WHERE service = ?1 AND id = ?3)
                AND (?4 IS NULL OR (sent_at_ms, length(id), id) > (SELECT sent_at_ms, length(id), id FROM messages WHERE service = ?1 AND id = ?4))
             ORDER BY sent_at_ms DESC, length(id) DESC, id DESC LIMIT 1000",
        )?;
        let ids = statement.query_map(
            params![channel.service.0, channel.remote, before.remote, after.map(|id| &id.remote)],
            |row| Ok(EntityId { service: channel.service.clone(), remote: row.get(0)? }),
        )?;
        let mut ids: Vec<_> = ids.collect::<Result<_, _>>()?;
        ids.reverse();
        self.chat_messages(&ids)
    }

    pub fn latest_service_messages(
        &self,
        service: &ServiceId,
    ) -> Result<Vec<UnifiedMessage>, StorageError> {
        let mut statement = self.messages.prepare_cached(
            "SELECT record FROM messages WHERE service = ?1 ORDER BY sent_at_ms DESC, rowid DESC LIMIT 100",
        )?;
        let mut rows = statement.query([&service.0])?;
        let mut messages = Vec::new();
        while let Some(row) = rows.next()? {
            messages.push(read_message(row)??);
        }
        messages.reverse();
        Ok(messages)
    }
}

fn read_chat(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<ChatMessage, StorageError>> {
    let reply: Option<String> = row.get(1)?;
    let edited_at_ms = row.get(2)?;
    let reply_preview: Option<String> = row.get(3)?;
    let deleted_at_ms = row.get(4)?;
    let has_edits = row.get(5)?;
    let grouped_id = row.get(7)?;
    let voice_waveform = row.get(8)?;
    let comments = row.get(9)?;
    let voice_duration = row.get(10)?;
    let extras: Option<String> = row.get(11)?;
    let reactions: Option<String> = row.get(6)?;
    Ok(read_message(row)?.and_then(|message| {
        let extras: crate::model::MessageExtras = extras
            .map(|json| serde_json::from_str(&json))
            .transpose()?
            .unwrap_or_default();
        let reply_preview = extras.quote.as_ref().map(|q| q.0.clone()).or(reply_preview);
        Ok(ChatMessage {
            extras,
            grouped_id,
            voice_waveform,
            voice_duration,
            comments,
            reply_to: reply.map(|remote| EntityId {
                service: message.id.service.clone(),
                remote,
            }),
            message,
            reply_preview,
            edited_at_ms,
            deleted_at_ms,
            has_edits,
            reactions: reactions
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?
                .unwrap_or_default(),
        })
    }))
}

fn reactions_json(reactions: &[MessageReaction]) -> Result<Option<String>, serde_json::Error> {
    (!reactions.is_empty())
        .then(|| serde_json::to_string(reactions))
        .transpose()
}

fn read_message(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<UnifiedMessage, StorageError>> {
    let mut bytes = AlignedVec::<16>::new();
    bytes.extend_from_slice(row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?);
    Ok(rkyv::from_bytes::<UnifiedMessage, rancor::Error>(&bytes).map_err(StorageError::from))
}

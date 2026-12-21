use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use napas_core::{
    events::{EventBus, NapasEvent},
    model::{ChatMessage, EntityId, ReadState, StateSnapshot, UnifiedUser},
    storage::{MessageHit, StorageEngine, StorageError},
};

#[derive(Debug, thiserror::Error)]
pub enum LocalError {
    #[cfg(feature = "transport")]
    #[error(transparent)]
    Discord(#[from] crate::DiscordError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("Сообщение или канал недоступны")]
    Missing,
    #[error("Редактировать и удалять можно только свои сообщения")]
    NotOwner,
    #[error("Сообщение должно содержать от 1 до 2000 символов")]
    InvalidBody,
}

pub struct LocalSession {
    store: StorageEngine,
    state: StateSnapshot,
    user: UnifiedUser,
    bus: EventBus,
    pub cache_warning: Option<String>,
}

impl LocalSession {
    pub fn open(profile: &Path, seed: StateSnapshot, bus: EventBus) -> Result<Self, LocalError> {
        let user = seed.users.first().ok_or(LocalError::Missing)?.clone();
        let mut store = StorageEngine::open(profile, 64 * 1024 * 1024)?;
        let mut state = store.read_client_state(&user.id.service)?;
        if state.users.is_empty() {
            for message in &seed.recent_messages {
                store.upsert_message(message)?;
            }
            state = seed;
            store.replace_client_state(&user.id.service, &state)?;
        }
        let mut session = Self {
            store,
            state,
            user,
            bus,
            cache_warning: None,
        };
        session.refresh_cache();
        Ok(session)
    }

    pub fn state(&self) -> &StateSnapshot {
        &self.state
    }

    #[cfg(feature = "transport")]
    pub fn open_remote(
        profile: &Path,
        state: StateSnapshot,
        bus: EventBus,
    ) -> Result<Self, LocalError> {
        let user = state.users.first().ok_or(LocalError::Missing)?.clone();
        let mut store = StorageEngine::open(profile, 64 * 1024 * 1024)?;
        for message in &state.recent_messages {
            if store.chat_message(&message.id)?.is_none() {
                store.upsert_message(message)?;
            }
        }
        store.replace_client_state(&user.id.service, &state)?;
        let mut session = Self {
            store,
            state,
            user,
            bus,
            cache_warning: None,
        };
        session.refresh_cache();
        Ok(session)
    }

    /// Drops cached remote history through the store's one owner (see `StorageEngine::clear_remote_cache`).
    #[cfg(feature = "transport")]
    pub fn clear_remote_cache(&mut self) -> Result<(), LocalError> {
        Ok(self.store.clear_remote_cache()?)
    }

    #[cfg(feature = "transport")]
    pub fn cache_remote(
        &mut self,
        rows: impl IntoIterator<Item = ChatMessage>,
    ) -> Result<(), LocalError> {
        let rows: Vec<_> = rows.into_iter().collect();
        self.store.save_chat_messages(&rows)?;
        self.refresh_cache();
        Ok(())
    }

    #[cfg(feature = "transport")]
    pub fn remote_message(&self, id: &EntityId) -> Result<Option<ChatMessage>, LocalError> {
        Ok(self.store.chat_message(id)?)
    }

    /// Someone else deleted it: kept and marked, like Telegram's anti-delete.
    #[cfg(feature = "transport")]
    pub fn mark_remote_deleted(&mut self, id: &EntityId) -> Result<(), LocalError> {
        self.store.mark_message_deleted(id, unix_millis())?;
        self.refresh_cache();
        Ok(())
    }

    #[cfg(feature = "transport")]
    pub fn remove_remote(&mut self, id: &EntityId) -> Result<(), LocalError> {
        self.store.remove_message(id)?;
        self.refresh_cache();
        Ok(())
    }

    pub fn open_channel(
        &mut self,
        channel: &EntityId,
        through: Option<&EntityId>,
    ) -> Result<(Vec<ChatMessage>, ReadState), LocalError> {
        if !self.state.channels.iter().any(|entry| &entry.id == channel) {
            return Err(LocalError::Missing);
        }
        let rows = self.store.chat_page(channel, through)?;
        if through.is_some() && rows.is_empty() {
            return Err(LocalError::Missing);
        }
        let newest = match through {
            Some(_) => self
                .store
                .recent_messages(channel, 1)?
                .pop()
                .map(|message| message.id),
            None => rows.last().map(|row| row.message.id.clone()),
        };
        let read = ReadState {
            channel: channel.clone(),
            last_read_message: newest,
            unread_count: Some(0),
            mention_count: 0,
        };
        let existing = self
            .state
            .read_states
            .iter_mut()
            .find(|entry| &entry.channel == channel);
        if existing.as_deref() != Some(&read) {
            self.store.upsert_read_state(&read)?;
            match existing {
                Some(entry) => *entry = read.clone(),
                None => self.state.read_states.push(read.clone()),
            }
            self.refresh_cache();
            self.bus.publish(NapasEvent::ReadStateChanged(read.clone()));
        }
        Ok((rows, read))
    }

    pub fn send(&mut self, mut row: ChatMessage) -> Result<ChatMessage, LocalError> {
        if row.message.author != self.user.id
            || row.message.id.service != self.user.id.service
            || !self
                .state
                .channels
                .iter()
                .any(|channel| channel.id == row.message.channel)
        {
            return Err(LocalError::Missing);
        }
        row.message.body = validate_body(&row.message.body)?.into();
        if let Some(target) = &row.reply_to {
            let original = self
                .store
                .chat_message(target)?
                .ok_or(LocalError::Missing)?;
            if original.message.channel != row.message.channel
                || target.service != row.message.id.service
            {
                return Err(LocalError::Missing);
            }
            row.reply_preview = Some(original.message.body.chars().take(160).collect());
        }
        self.commit(row)
    }

    pub fn edit(&mut self, id: &EntityId, body: &str) -> Result<ChatMessage, LocalError> {
        let mut row = self.owned_message(id)?;
        let body = validate_body(body)?;
        row.has_edits |= row.message.body != body;
        row.message.body = body.into();
        row.edited_at_ms = Some(unix_millis());
        self.commit(row)
    }

    pub fn delete(&mut self, id: &EntityId) -> Result<(), LocalError> {
        let row = self.owned_message(id)?;
        self.store.remove_message(id)?;
        self.refresh_cache();
        self.bus.publish(NapasEvent::MessageRemoved {
            message: id.clone(),
            channel: row.message.channel,
        });
        Ok(())
    }

    pub fn search(&self, text: &str) -> Result<Vec<MessageHit>, LocalError> {
        Ok(self.store.search(text, 50)?)
    }

    pub fn message_edits(&self, id: &EntityId) -> Result<Vec<(i64, String)>, LocalError> {
        Ok(self.store.message_edits(id)?)
    }

    pub fn typing(&self, channel: EntityId, active: bool) {
        self.bus.publish(NapasEvent::Typing {
            channel,
            user: self.user.id.clone(),
            active,
        });
    }

    fn owned_message(&self, id: &EntityId) -> Result<ChatMessage, LocalError> {
        let row = self.store.chat_message(id)?.ok_or(LocalError::Missing)?;
        if row.message.author != self.user.id {
            return Err(LocalError::NotOwner);
        }
        Ok(row)
    }

    fn commit(&mut self, row: ChatMessage) -> Result<ChatMessage, LocalError> {
        self.store.save_chat_message(&row)?;
        self.refresh_cache();
        self.bus
            .publish(NapasEvent::MessageUpserted(row.message.clone().into()));
        Ok(row)
    }

    fn refresh_cache(&mut self) {
        let result = self
            .store
            .latest_service_messages(&self.user.id.service)
            .and_then(|messages| {
                self.state.recent_messages = messages;
                self.store.write_snapshot(&self.state)
            });
        self.cache_warning = result
            .err()
            .map(|error| format!("SQLite сохранена. Снимок rkyv: {error}"));
    }
}

pub fn validate_body(body: &str) -> Result<&str, LocalError> {
    let body = body.trim();
    if body.is_empty() || body.chars().take(2_001).count() > 2_000 {
        return Err(LocalError::InvalidBody);
    }
    Ok(body)
}

pub fn unix_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

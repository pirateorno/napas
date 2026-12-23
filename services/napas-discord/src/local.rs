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
    /// Messages deleted before they were ever stored: a history page asked for earlier may
    /// still bring them.
    #[cfg(feature = "transport")]
    deleted: std::collections::HashSet<EntityId>,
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
            #[cfg(feature = "transport")]
            deleted: Default::default(),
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
            #[cfg(feature = "transport")]
            deleted: Default::default(),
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

    /// Stores a server copy that may be older than what the Gateway has brought since:
    /// newer edits and deletions stay.
    #[cfg(feature = "transport")]
    pub fn cache_fetched(&mut self, rows: impl IntoIterator<Item = ChatMessage>) -> Result<(), LocalError> {
        let rows = rows.into_iter().filter(|row| !self.deleted.contains(&row.message.id));
        self.store.cache_remote_chat_messages(rows.map(|row| (row, false)))?;
        self.refresh_cache();
        Ok(())
    }

    /// Stores a new message; one from someone else outside the open chat counts as unread.
    #[cfg(feature = "transport")]
    pub fn receive(&mut self, row: ChatMessage, open: Option<&EntityId>) -> Result<Option<ReadState>, LocalError> {
        let (author, channel) = (row.message.author.clone(), row.message.channel.clone());
        self.cache_remote([row])?;
        if author == self.user.id || open == Some(&channel) {
            return Ok(None);
        }
        let mut read = self.read_state(&channel);
        read.unread_count = Some(read.unread_count.unwrap_or(0).saturating_add(1));
        self.set_read_state(read.clone())?;
        Ok(Some(read))
    }

    /// A new READY after a reconnect: channels, names and unread counts as they are now.
    #[cfg(feature = "transport")]
    pub fn resync(&mut self, state: StateSnapshot) -> Result<(), LocalError> {
        if state.users.first().map(|user| &user.id) != Some(&self.user.id) {
            return Err(LocalError::Missing);
        }
        self.store.replace_client_state(&self.user.id.service, &state)?;
        self.state = state;
        self.refresh_cache();
        Ok(())
    }

    fn read_state(&self, channel: &EntityId) -> ReadState {
        self.state.read_states.iter().find(|read| &read.channel == channel).cloned().unwrap_or(ReadState {
            channel: channel.clone(),
            last_read_message: None,
            unread_count: None,
            mention_count: 0,
        })
    }

    fn set_read_state(&mut self, read: ReadState) -> Result<(), LocalError> {
        self.store.upsert_read_state(&read)?;
        match self.state.read_states.iter_mut().find(|entry| entry.channel == read.channel) {
            Some(entry) => *entry = read.clone(),
            None => self.state.read_states.push(read.clone()),
        }
        self.refresh_cache();
        self.bus.publish(NapasEvent::ReadStateChanged(read));
        Ok(())
    }

    #[cfg(feature = "transport")]
    pub fn remote_message(&self, id: &EntityId) -> Result<Option<ChatMessage>, LocalError> {
        Ok(self.store.chat_message(id)?)
    }

    /// Someone else deleted it: kept and marked, like Telegram's anti-delete.
    #[cfg(feature = "transport")]
    pub fn mark_remote_deleted(&mut self, id: &EntityId) -> Result<(), LocalError> {
        if self.store.chat_message(id)?.is_none() {
            // shortcut: only pages still on their way matter, so the set is simply emptied when it grows
            if self.deleted.len() >= 4096 {
                self.deleted.clear();
            }
            self.deleted.insert(id.clone());
        }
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

    /// `mark_read` is false for a chat shown by itself: its unread count stays.
    pub fn open_channel(
        &mut self,
        channel: &EntityId,
        through: Option<&EntityId>,
        mark_read: bool,
    ) -> Result<(Vec<ChatMessage>, ReadState), LocalError> {
        if !self.state.channels.iter().any(|entry| &entry.id == channel) {
            return Err(LocalError::Missing);
        }
        let rows = self.store.chat_page(channel, through)?;
        if through.is_some() && rows.is_empty() {
            return Err(LocalError::Missing);
        }
        if !mark_read {
            return Ok((rows, self.read_state(channel)));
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
        if self.read_state(channel) != read {
            self.set_read_state(read.clone())?;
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

#[cfg(all(test, feature = "transport"))]
#[test]
fn late_history_unread_counts_and_a_new_ready() {
    use napas_core::model::{ServiceId, UnifiedMessage};
    let id = |remote: &str| EntityId { service: ServiceId("discord".into()), remote: remote.into() };
    let user = |remote: &str| UnifiedUser { id: id(remote), display_name: remote.into(), avatar_url: None };
    let row = |remote: &str, author: &str, body: &str, edited: Option<i64>| {
        let mut row: ChatMessage = UnifiedMessage {
            id: id(remote),
            channel: id("c"),
            author: id(author),
            sent_at_unix_ms: 1,
            body: body.into(),
            attachments: vec![],
        }
        .into();
        row.edited_at_ms = edited;
        row
    };
    let state = |names: &[&str]| StateSnapshot { users: names.iter().map(|name| user(name)).collect(), ..Default::default() };
    let folder = tempfile::tempdir().unwrap();
    let bus = EventBus::new(std::num::NonZeroUsize::new(8).unwrap());
    let mut local = LocalSession::open_remote(folder.path(), state(&["me", "you"]), bus).unwrap();

    // A page asked for before an edit and a deletion arrives after them.
    local.cache_remote([row("1", "you", "new", Some(20))]).unwrap();
    local.mark_remote_deleted(&id("2")).unwrap();
    local.cache_fetched([row("1", "you", "old", None), row("2", "you", "gone", None)]).unwrap();
    assert_eq!(local.remote_message(&id("1")).unwrap().unwrap().message.body, "new");
    assert!(local.remote_message(&id("2")).unwrap().is_none());

    // Only someone else's message outside the open chat is unread.
    let unread = |read: Option<ReadState>| read.and_then(|read| read.unread_count);
    assert_eq!(unread(local.receive(row("3", "you", "a", None), None).unwrap()), Some(1));
    assert_eq!(unread(local.receive(row("4", "you", "b", None), None).unwrap()), Some(2));
    assert_eq!(unread(local.receive(row("5", "me", "c", None), None).unwrap()), None);
    assert_eq!(unread(local.receive(row("6", "you", "d", None), Some(&id("c"))).unwrap()), None);
    assert_eq!(local.read_state(&id("c")).unread_count, Some(2));

    local.resync(state(&["me", "new friend"])).unwrap();
    assert_eq!(local.state().users[1].display_name, "new friend");
    assert!(local.resync(state(&["someone else"])).is_err());
}

use rkyv::{rancor, util::AlignedVec};
use rusqlite::{OptionalExtension, params};

use super::{MAX_SNAPSHOT_BYTES, StorageEngine, StorageError};
use crate::model::{EntityId, ReadState, ServiceId, StateSnapshot};

impl StorageEngine {
    pub fn save_reminder(
        &self,
        channel: &EntityId,
        message: &EntityId,
        due_ms: i64,
        preview: &str,
    ) -> Result<(), StorageError> {
        self.messages.execute(
            "INSERT INTO reminders (due_ms, service, channel_id, message_id, preview)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                due_ms,
                channel.service.0,
                channel.remote,
                message.remote,
                preview
            ],
        )?;
        Ok(())
    }

    /// Deliver one at a time so simultaneous reminders get separate turns on the island.
    pub fn take_due_reminder(
        &self,
        now_ms: i64,
    ) -> Result<Option<(EntityId, EntityId, String)>, StorageError> {
        Ok(self
            .messages
            .query_row(
                "DELETE FROM reminders WHERE (due_ms, service, channel_id, message_id) = (
                SELECT due_ms, service, channel_id, message_id FROM reminders
                WHERE due_ms <= ?1 ORDER BY due_ms LIMIT 1
             ) RETURNING service, channel_id, message_id, preview",
                [now_ms],
                |row| {
                    let service = ServiceId(row.get(0)?);
                    Ok((
                        EntityId {
                            service: service.clone(),
                            remote: row.get(1)?,
                        },
                        EntityId {
                            service,
                            remote: row.get(2)?,
                        },
                        row.get(3)?,
                    ))
                },
            )
            .optional()?)
    }

    /// Replaces a service's cached client projection and clears its incremental read overrides.
    pub fn replace_client_state(
        &mut self,
        service: &ServiceId,
        state: &StateSnapshot,
    ) -> Result<(), StorageError> {
        let record = rkyv::to_bytes::<rancor::Error>(state)?;
        if record.len() > MAX_SNAPSHOT_BYTES {
            return Err(StorageError::InvalidSnapshot);
        }
        let transaction = self.messages.transaction()?;
        transaction.execute(
            "INSERT INTO client_views(service, record) VALUES (?1, ?2)
             ON CONFLICT(service) DO UPDATE SET record = excluded.record",
            params![service.0, record.as_slice()],
        )?;
        transaction.execute(
            "DELETE FROM channel_read_states WHERE service = ?1",
            [&service.0],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub fn read_client_state(&self, service: &ServiceId) -> Result<StateSnapshot, StorageError> {
        let transaction = self.messages.unchecked_transaction()?;
        let stored = transaction
            .query_row(
                "SELECT record FROM client_views WHERE service = ?1",
                [&service.0],
                aligned_record,
            )
            .optional()?;
        let mut state = stored
            .map(|bytes| rkyv::from_bytes::<StateSnapshot, rancor::Error>(&bytes))
            .transpose()?
            .unwrap_or_default();
        {
            let mut query = transaction.prepare_cached(
                "SELECT record FROM channel_read_states WHERE service = ?1 ORDER BY channel_id",
            )?;
            let mut rows = query.query([&service.0])?;
            let mut overrides = std::collections::BTreeMap::new();
            while let Some(row) = rows.next()? {
                let update = rkyv::from_bytes::<ReadState, rancor::Error>(&aligned_record(row)?)?;
                overrides.insert(update.channel.remote.clone(), update);
            }
            for read in &mut state.read_states {
                if let Some(update) = overrides.remove(&read.channel.remote) {
                    *read = update;
                }
            }
            state.read_states.extend(overrides.into_values());
        }
        transaction.commit()?;
        Ok(state)
    }

    pub fn upsert_read_state(&self, state: &ReadState) -> Result<(), StorageError> {
        let record = rkyv::to_bytes::<rancor::Error>(state)?;
        if record.len() > MAX_SNAPSHOT_BYTES {
            return Err(StorageError::InvalidSnapshot);
        }
        self.messages.execute(
            "INSERT INTO channel_read_states(service, channel_id, record) VALUES (?1, ?2, ?3)
             ON CONFLICT(service, channel_id) DO UPDATE SET record = excluded.record",
            params![
                state.channel.service.0,
                state.channel.remote,
                record.as_slice()
            ],
        )?;
        Ok(())
    }
}

fn aligned_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<AlignedVec> {
    let record = row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?;
    if record.len() > MAX_SNAPSHOT_BYTES {
        return Err(rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Blob,
            Box::new(StorageError::InvalidSnapshot),
        ));
    }
    let mut bytes = AlignedVec::with_capacity(record.len());
    bytes.extend_from_slice(record);
    Ok(bytes)
}

#[test]
fn reminders_survive_reopen_and_fire_once_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let store = StorageEngine::open(dir.path(), 64).unwrap();
    let id = |s: &str| EntityId {
        service: ServiceId("telegram".into()),
        remote: s.into(),
    };
    let channel = id("user:42");
    store
        .save_reminder(&channel, &id("message:1"), 200, "later")
        .unwrap();
    store
        .save_reminder(&channel, &id("message:2"), 100, "first")
        .unwrap();
    drop(store);
    let store = StorageEngine::open(dir.path(), 64).unwrap();
    assert_eq!(store.take_due_reminder(99).unwrap(), None);
    assert_eq!(
        store.take_due_reminder(100).unwrap(),
        Some((channel.clone(), id("message:2"), "first".into()))
    );
    assert_eq!(
        store.take_due_reminder(300).unwrap(),
        Some((channel, id("message:1"), "later".into()))
    );
    assert_eq!(store.take_due_reminder(300).unwrap(), None);
}

use rusqlite::{OptionalExtension, TransactionBehavior, params};

use super::{StorageEngine, StorageError};
use crate::model::{EntityId, ServiceId};

/// At most one typing row per chat and person in this window.
const TYPING_WINDOW_MS: i64 = 10_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoggedEvent {
    pub at_ms: i64,
    pub service: ServiceId,
    pub kind: String,
    pub peer: Option<String>,
    pub payload: String,
}

impl StorageEngine {
    pub fn log_event(
        &self,
        service: &ServiceId,
        at_ms: i64,
        kind: &str,
        peer: Option<&str>,
        payload: &str,
    ) -> Result<(), StorageError> {
        self.messages
            .prepare_cached(
                "INSERT INTO events_log(at_ms, service, kind, peer, payload) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?
            .execute(params![at_ms, service.0, kind, peer, payload])?;
        Ok(())
    }

    /// Logs that `user` is typing in `channel`, unless a row for the pair is under 10 s old.
    pub fn log_typing(&self, channel: &EntityId, user: &EntityId, at_ms: i64) -> Result<bool, StorageError> {
        let added = self
            .messages
            .prepare_cached(
                "INSERT INTO events_log(at_ms, service, kind, peer, payload)
                 SELECT ?1, ?2, 'typing', ?3, ?4 WHERE NOT EXISTS (
                     SELECT 1 FROM events_log
                     WHERE kind = 'typing' AND at_ms > ?5 AND at_ms <= ?1
                       AND service = ?2 AND peer = ?3 AND payload = ?4)",
            )?
            .execute(params![at_ms, channel.service.0, channel.remote, user.remote, at_ms - TYPING_WINDOW_MS])?;
        Ok(added > 0)
    }

    /// Remembers `value` as the `field` of `user`'s profile and logs an event of kind `field`
    /// if it differs from the remembered one. The first sighting is only the baseline.
    /// An absent username or bio is the empty string. Returns whether an event was logged.
    pub fn record_profile(
        &mut self,
        user: &EntityId,
        field: &str,
        value: &str,
        at_ms: i64,
    ) -> Result<bool, StorageError> {
        let old: Option<String> = self
            .messages
            .prepare_cached("SELECT value FROM profile_seen WHERE service = ?1 AND user_id = ?2 AND field = ?3")?
            .query_row(params![user.service.0, user.remote, field], |row| row.get(0))
            .optional()?;
        if old.as_deref() == Some(value) {
            return Ok(false);
        }
        let transaction = self.messages.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "INSERT OR REPLACE INTO profile_seen(service, user_id, field, value) VALUES (?1, ?2, ?3, ?4)",
            params![user.service.0, user.remote, field, value],
        )?;
        if let Some(old) = &old {
            transaction.execute(
                "INSERT INTO events_log(at_ms, service, kind, peer, payload)
                 VALUES (?1, ?2, ?3, ?4, json_object('old', ?5, 'new', ?6))",
                params![at_ms, user.service.0, field, user.remote, old, value],
            )?;
        }
        transaction.commit()?;
        Ok(old.is_some())
    }

    /// Events of `kind` at or after `since_ms`, oldest first.
    pub fn events(&self, kind: &str, since_ms: i64) -> Result<Vec<LoggedEvent>, StorageError> {
        let mut statement = self.messages.prepare_cached(
            "SELECT at_ms, service, kind, peer, payload FROM events_log
             WHERE kind = ?1 AND at_ms >= ?2 ORDER BY at_ms, id",
        )?;
        let rows = statement.query_map(params![kind, since_ms], |row| {
            Ok(LoggedEvent {
                at_ms: row.get(0)?,
                service: ServiceId(row.get(1)?),
                kind: row.get(2)?,
                peer: row.get(3)?,
                payload: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn prune_events(&self, before_ms: i64) -> Result<usize, StorageError> {
        Ok(self.messages.execute("DELETE FROM events_log WHERE at_ms < ?1", [before_ms])?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(remote: &str) -> EntityId {
        EntityId { service: ServiceId("telegram".into()), remote: remote.into() }
    }

    #[test]
    fn events_are_queried_by_kind_and_pruned_by_age() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let service = id("").service;
        engine.log_event(&service, 100, "start", None, "").unwrap();
        engine.log_event(&service, 200, "stop", None, "").unwrap();
        engine.log_event(&service, 300, "start", None, "").unwrap();
        assert_eq!(engine.events("start", 0).unwrap().iter().map(|e| e.at_ms).collect::<Vec<_>>(), [100, 300]);
        assert_eq!(engine.events("start", 101).unwrap().len(), 1);
        assert_eq!(engine.prune_events(300).unwrap(), 2);
        assert_eq!(engine.events("start", 0).unwrap().len(), 1);
        assert!(engine.events("stop", 0).unwrap().is_empty());
    }

    #[test]
    fn typing_is_throttled_per_chat_and_person() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let (chat, ann, bob) = (id("-1"), id("1"), id("2"));
        assert!(engine.log_typing(&chat, &ann, 1_000).unwrap());
        assert!(!engine.log_typing(&chat, &ann, 10_999).unwrap());
        assert!(engine.log_typing(&chat, &bob, 2_000).unwrap());
        assert!(engine.log_typing(&ann, &ann, 2_000).unwrap());
        assert!(engine.log_typing(&chat, &ann, 11_000).unwrap());
        let rows = engine.events("typing", 0).unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!((rows[0].peer.as_deref(), rows[0].payload.as_str()), (Some("-1"), "1"));
    }

    #[test]
    fn profile_changes_are_logged_only_when_the_value_differs() {
        let directory = tempfile::tempdir().unwrap();
        let mut engine = StorageEngine::open(directory.path(), 64).unwrap();
        let user = id("7");
        assert!(!engine.record_profile(&user, "bio", "a", 1).unwrap());
        assert!(!engine.record_profile(&user, "bio", "a", 2).unwrap());
        assert!(engine.record_profile(&user, "bio", "", 3).unwrap());
        // The baseline outlives the log.
        engine.prune_events(10).unwrap();
        assert!(!engine.record_profile(&user, "bio", "", 11).unwrap());
        assert!(engine.record_profile(&user, "bio", "b \"c\"", 12).unwrap());
        let rows = engine.events("bio", 0).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].payload, r#"{"old":"","new":"b \"c\""}"#);
    }
}

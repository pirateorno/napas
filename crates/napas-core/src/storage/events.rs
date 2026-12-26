use rusqlite::{OptionalExtension, TransactionBehavior, params};

use super::{OnlineSpan, StorageEngine, StorageError};
use crate::model::{EntityId, ServiceId};

/// At most one typing row per chat and person in this window.
const TYPING_WINDOW_MS: i64 = 10_000;

/// Each half repeats the WHERE of its partial index in events_index.sql, or SQLite ignores the index.
const PERSON_EVENTS: &str = "SELECT at_ms, service, kind, peer, payload, id FROM events_log
     WHERE service = ?1 AND peer = ?2 AND kind IN ('name', 'username', 'bio', 'photo')
     UNION ALL
     SELECT at_ms, service, kind, peer, payload, id FROM events_log
     WHERE service = ?1 AND payload = ?2 AND kind = 'typing'
     ORDER BY at_ms, id";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoggedEvent {
    pub at_ms: i64,
    pub service: ServiceId,
    pub kind: String,
    pub peer: Option<String>,
    pub payload: String,
}

impl LoggedEvent {
    fn from_row(row: &rusqlite::Row) -> rusqlite::Result<Self> {
        Ok(Self {
            at_ms: row.get(0)?,
            service: ServiceId(row.get(1)?),
            kind: row.get(2)?,
            peer: row.get(3)?,
            payload: row.get(4)?,
        })
    }

    /// The old and new value of a profile change.
    pub fn change(&self) -> Option<(String, String)> {
        let value: serde_json::Value = serde_json::from_str(&self.payload).ok()?;
        let text = |key| value.get(key)?.as_str().map(str::to_owned);
        Some((text("old")?, text("new")?))
    }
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
        let rows = statement.query_map(params![kind, since_ms], LoggedEvent::from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// What the log knows of one person: their profile changes and when they typed, oldest first.
    pub fn person_events(&self, user: &EntityId) -> Result<Vec<LoggedEvent>, StorageError> {
        let mut statement = self.messages.prepare_cached(PERSON_EVENTS)?;
        let rows = statement.query_map(params![user.service.0, user.remote], LoggedEvent::from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// When Napas was closed or had no connection, unix seconds within `[since, until)`.
    pub fn napas_away(&self, service: &ServiceId, since: i64, until: i64) -> Result<Vec<OnlineSpan>, StorageError> {
        // Rows are stamped with the clock as they are written, so the previous row is the latest one.
        let mut statement = self.messages.prepare_cached(
            "SELECT e.at_ms / 1000, e.kind, CASE e.kind WHEN 'start' THEN (
                 SELECT max(seen) FROM (
                     SELECT (SELECT p.at_ms FROM events_log p WHERE p.id < e.id ORDER BY p.id DESC LIMIT 1) / 1000 AS seen
                     UNION ALL
                     SELECT max(coalesce(online_to, online_from)) FROM presence_log WHERE coalesce(online_to, online_from) <= e.at_ms / 1000
                 )) END
             FROM events_log e WHERE e.kind IN ('start', 'online', 'offline', 'stop') AND e.service = ?1 ORDER BY e.id",
        )?;
        let markers = statement
            .query_map([&service.0], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<Vec<(i64, String, Option<i64>)>, _>>()?;
        let mut away = Vec::new();
        // Nothing was seen before the first marker, unless it says Napas ran until then.
        let mut from = markers.first().is_none_or(|(_, kind, _)| kind == "start" || kind == "online").then_some(since);
        for (at, kind, last_seen) in markers {
            if kind == "offline" || kind == "stop" {
                from = from.or(Some(at));
            } else if let Some(from) = from.take().or(last_seen.filter(|_| kind == "start")) {
                // A start with no stop before it: Napas was killed some time after its last row.
                away.push((from, at));
            }
        }
        away.extend(from.map(|from| (from, until)));
        Ok(away
            .into_iter()
            .map(|(from, to)| (from.max(since), to.min(until)))
            .filter(|(from, to)| from < to)
            .map(|(from, to)| OnlineSpan { from, to: Some(to) })
            .collect())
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
    fn time_without_napas_is_known() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let service = id("").service;
        let away = |since, until| {
            let spans = engine.napas_away(&service, since, until).unwrap();
            spans.into_iter().map(|span| (span.from, span.to.unwrap())).collect::<Vec<_>>()
        };
        assert_eq!(away(0, 100), [(0, 100)]);
        for (at, kind) in [(10, "start"), (20, "offline"), (25, "online"), (30, "offline"), (31, "stop"), (40, "start")] {
            engine.log_event(&service, at * 1000, kind, None, "").unwrap();
        }
        assert_eq!(away(5, 100), [(5, 10), (20, 25), (30, 40)]);
        // Killed: the last thing it wrote was at 50.
        engine.log_typing(&id("1"), &id("1"), 50_000).unwrap();
        engine.log_event(&service, 60_000, "start", None, "").unwrap();
        engine.log_event(&service, 70_000, "stop", None, "").unwrap();
        assert_eq!(away(35, 100), [(35, 40), (50, 60), (70, 100)]);
        // Someone was seen online later than that, so Napas still ran.
        engine.presence_online(&id("1"), 52).unwrap();
        engine.presence_offline(&id("1"), 55).unwrap();
        assert_eq!(away(35, 100), [(35, 40), (55, 60), (70, 100)]);
        assert_eq!(engine.person_events(&id("1")).unwrap().len(), 1);
        assert!(engine.person_events(&id("2")).unwrap().is_empty());
    }

    #[test]
    fn person_events_are_only_theirs_and_use_the_indexes() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let (ann, discord) = (id("1"), ServiceId("discord".into()));
        for (at, service, kind, peer, payload) in [
            (50, &ann.service, "typing", Some("-1"), "1"),
            (40, &ann.service, "photo", Some("1"), "p"),
            (30, &ann.service, "name", Some("1"), "n"),
            (20, &ann.service, "username", Some("1"), "u"),
            (10, &ann.service, "bio", Some("1"), "b"),
            // Bob, in Ann's chat and with her id as his new name.
            (11, &ann.service, "typing", Some("1"), "2"),
            (12, &ann.service, "name", Some("2"), "1"),
            // The same id elsewhere, and kinds that are not about a person.
            (13, &discord, "typing", Some("-1"), "1"),
            (14, &discord, "name", Some("1"), "n"),
            (15, &ann.service, "start", Some("1"), "1"),
        ] {
            engine.log_event(service, at, kind, peer, payload).unwrap();
        }
        let rows = engine.person_events(&ann).unwrap();
        assert_eq!(
            rows.iter().map(|row| (row.at_ms, row.kind.as_str())).collect::<Vec<_>>(),
            [(10, "bio"), (20, "username"), (30, "name"), (40, "photo"), (50, "typing")]
        );

        let mut statement = engine.messages.prepare(&format!("EXPLAIN QUERY PLAN {PERSON_EVENTS}")).unwrap();
        let plan = statement
            .query_map(params![ann.service.0, ann.remote], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
            .join("\n");
        assert!(!plan.contains("SCAN"), "{plan}");
        assert!(plan.contains("events_log_profile") && plan.contains("events_log_typing"), "{plan}");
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

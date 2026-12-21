use rusqlite::{OptionalExtension, params};

use super::{StorageEngine, StorageError};
use crate::model::{EntityId, ServiceId};

/// One observed online session, unix seconds; `to` is None while it lasts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OnlineSpan {
    pub from: i64,
    pub to: Option<i64>,
}

impl StorageEngine {
    /// Records that `user` went online at `at` (a no-op while a session is already open).
    pub fn presence_online(&self, user: &EntityId, at: i64) -> Result<(), StorageError> {
        let key = params![user.service.0, user.remote];
        let open: Option<i64> = self
            .messages
            .query_row(
                "SELECT online_from FROM presence_log
                 WHERE service = ?1 AND user_id = ?2 AND online_to IS NULL",
                key,
                |row| row.get(0),
            )
            .optional()?;
        if open.is_none() {
            self.messages.execute(
                "INSERT OR IGNORE INTO presence_log(service, user_id, online_from) VALUES (?1, ?2, ?3)",
                params![user.service.0, user.remote, at],
            )?;
        }
        Ok(())
    }

    /// Closes the open session of `user` at `at` (its last-seen time). Returns whether one was open.
    pub fn presence_offline(&self, user: &EntityId, at: i64) -> Result<bool, StorageError> {
        // Last-seen can predate the moment Napas saw the account come online.
        let closed = self.messages.execute(
            "UPDATE presence_log SET online_to = max(online_from, ?3)
             WHERE service = ?1 AND user_id = ?2 AND online_to IS NULL",
            params![user.service.0, user.remote, at],
        )?;
        Ok(closed > 0)
    }

    /// Closes sessions left open by a previous run: nobody watched them since, so their end is
    /// unknown and they are cut at their start rather than shown as "still online".
    pub fn close_stale_presence(&self) -> Result<usize, StorageError> {
        Ok(self.messages.execute("UPDATE presence_log SET online_to = online_from WHERE online_to IS NULL", [])?)
    }

    /// Forgets closed sessions older than `before` (unix seconds), except for watched accounts,
    /// which keep `watched_before`. Other people's activity is not kept forever.
    pub fn prune_presence(&self, before: i64, watched_before: i64) -> Result<usize, StorageError> {
        Ok(self.messages.execute(
            "DELETE FROM presence_log WHERE online_to IS NOT NULL AND online_to < CASE
                 WHEN EXISTS (SELECT 1 FROM presence_watch w
                              WHERE w.service = presence_log.service AND w.user_id = presence_log.user_id)
                 THEN ?2 ELSE ?1 END",
            params![before, watched_before],
        )?)
    }

    /// Sessions of `user` that overlap `[since, until)`, oldest first.
    pub fn presence_log(&self, user: &EntityId, since: i64, until: i64) -> Result<Vec<OnlineSpan>, StorageError> {
        let mut statement = self.messages.prepare_cached(
            "SELECT online_from, online_to FROM presence_log
             WHERE service = ?1 AND user_id = ?2 AND online_from < ?4 AND coalesce(online_to, ?4) >= ?3
             ORDER BY online_from",
        )?;
        let rows = statement.query_map(params![user.service.0, user.remote, since, until], |row| {
            Ok(OnlineSpan { from: row.get(0)?, to: row.get(1)? })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn set_presence_watched(&self, user: &EntityId, watched: bool) -> Result<(), StorageError> {
        let sql = if watched {
            "INSERT OR IGNORE INTO presence_watch(service, user_id) VALUES (?1, ?2)"
        } else {
            "DELETE FROM presence_watch WHERE service = ?1 AND user_id = ?2"
        };
        self.messages.execute(sql, params![user.service.0, user.remote])?;
        Ok(())
    }

    /// Whether `user` is on the watch list: only then is their presence logged.
    pub fn is_presence_watched(&self, user: &EntityId) -> Result<bool, StorageError> {
        let mut statement = self
            .messages
            .prepare_cached("SELECT EXISTS (SELECT 1 FROM presence_watch WHERE service = ?1 AND user_id = ?2)")?;
        Ok(statement.query_row(params![user.service.0, user.remote], |row| row.get(0))?)
    }

    /// Deletes the whole log of `user` (unwatched: nothing of theirs is kept).
    pub fn forget_presence(&self, user: &EntityId) -> Result<(), StorageError> {
        self.messages
            .execute("DELETE FROM presence_log WHERE service = ?1 AND user_id = ?2", params![user.service.0, user.remote])?;
        Ok(())
    }

    pub fn presence_watched(&self, service: &ServiceId) -> Result<Vec<EntityId>, StorageError> {
        let mut statement =
            self.messages.prepare_cached("SELECT user_id FROM presence_watch WHERE service = ?1")?;
        let rows = statement.query_map([&service.0], |row| {
            Ok(EntityId { service: service.clone(), remote: row.get(0)? })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_open_once_and_close_at_last_seen() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let user = EntityId { service: ServiceId("telegram".into()), remote: "7".into() };
        engine.presence_online(&user, 100).unwrap();
        engine.presence_online(&user, 130).unwrap();
        assert!(engine.presence_offline(&user, 160).unwrap());
        assert!(!engine.presence_offline(&user, 170).unwrap());
        engine.presence_online(&user, 300).unwrap();
        // Last seen before Napas noticed the session: the span never ends before it starts.
        engine.presence_offline(&user, 250).unwrap();
        engine.presence_online(&user, 400).unwrap();
        assert_eq!(
            engine.presence_log(&user, 0, 1000).unwrap(),
            vec![
                OnlineSpan { from: 100, to: Some(160) },
                OnlineSpan { from: 300, to: Some(300) },
                OnlineSpan { from: 400, to: None },
            ]
        );
        assert_eq!(engine.presence_log(&user, 161, 299).unwrap(), Vec::new());

        assert!(engine.presence_watched(&user.service).unwrap().is_empty());
        engine.set_presence_watched(&user, true).unwrap();
        engine.set_presence_watched(&user, true).unwrap();
        assert_eq!(engine.presence_watched(&user.service).unwrap(), vec![user.clone()]);
        engine.set_presence_watched(&user, false).unwrap();
        assert!(engine.presence_watched(&user.service).unwrap().is_empty());

        // Pruning keeps the open session and, for a watched account, the longer window.
        assert_eq!(engine.prune_presence(200, 200).unwrap(), 1);
        engine.set_presence_watched(&user, true).unwrap();
        assert_eq!(engine.prune_presence(1000, 0).unwrap(), 0);
        assert_eq!(engine.prune_presence(1000, 1000).unwrap(), 1);
        assert_eq!(engine.presence_log(&user, 0, 1000).unwrap(), vec![OnlineSpan { from: 400, to: None }]);
        assert!(engine.is_presence_watched(&user).unwrap());
        engine.forget_presence(&user).unwrap();
        assert!(engine.presence_log(&user, 0, 1000).unwrap().is_empty());
    }
}

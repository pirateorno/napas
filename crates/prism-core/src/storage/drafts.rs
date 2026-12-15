use rusqlite::params;

use super::{StorageEngine, StorageError};
use crate::model::{EntityId, ServiceId};

/// The unsent text of a chat. An empty body is a cleared draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub channel: EntityId,
    pub body: String,
    pub updated_at_ms: i64,
    /// The service has this text. Unsynced drafts, cleared ones included, wait to be sent.
    pub synced: bool,
}

impl StorageEngine {
    /// The stored drafts of a service, unsent clears (empty bodies) included.
    pub fn drafts(&self, service: &ServiceId) -> Result<Vec<Draft>, StorageError> {
        let mut statement = self.messages.prepare_cached(
            "SELECT channel_id, body, updated_at_ms, synced FROM drafts WHERE service = ?1",
        )?;
        let rows = statement.query_map([&service.0], |row| {
            Ok(Draft {
                channel: EntityId {
                    service: service.clone(),
                    remote: row.get(0)?,
                },
                body: row.get(1)?,
                updated_at_ms: row.get(2)?,
                synced: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Stores a draft unless a newer one is stored. Returns whether its text changed.
    /// A synced empty draft removes the row; an unsynced one stays until it is sent.
    pub fn save_draft(&self, draft: &Draft) -> Result<bool, StorageError> {
        let channel = &draft.channel;
        let key = params![channel.service.0, channel.remote];
        let stored: Option<(String, i64, bool)> = {
            let mut statement = self.messages.prepare_cached(
                "SELECT body, updated_at_ms, synced FROM drafts WHERE service = ?1 AND channel_id = ?2",
            )?;
            let mut rows = statement.query(key)?;
            match rows.next()? {
                Some(row) => Some((row.get(0)?, row.get(1)?, row.get(2)?)),
                None => None,
            }
        };
        let remove = "DELETE FROM drafts WHERE service = ?1 AND channel_id = ?2";
        match &stored {
            Some((body, _, synced)) if *body == draft.body => {
                if draft.synced && !synced {
                    if body.is_empty() {
                        self.messages.execute(remove, key)?;
                    } else {
                        self.messages.execute(
                            "UPDATE drafts SET synced = 1 WHERE service = ?1 AND channel_id = ?2",
                            key,
                        )?;
                    }
                }
                return Ok(false);
            }
            Some((_, at, _)) if *at > draft.updated_at_ms => return Ok(false),
            None if draft.body.is_empty() && draft.synced => return Ok(false),
            _ => {}
        }
        if draft.body.is_empty() && draft.synced {
            self.messages.execute(remove, key)?;
        } else {
            self.messages.execute(
                "INSERT INTO drafts(service, channel_id, body, updated_at_ms, synced)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(service, channel_id) DO UPDATE SET body = excluded.body,
                 updated_at_ms = excluded.updated_at_ms, synced = excluded.synced",
                params![
                    channel.service.0,
                    channel.remote,
                    draft.body,
                    draft.updated_at_ms,
                    draft.synced
                ],
            )?;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(channel: &str, body: &str, at: i64) -> Draft {
        Draft {
            channel: EntityId {
                service: ServiceId("telegram".into()),
                remote: channel.into(),
            },
            body: body.into(),
            updated_at_ms: at,
            synced: true,
        }
    }

    #[test]
    fn keeps_the_newest_draft_and_clears_empty_ones() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let service = ServiceId("telegram".into());
        assert!(engine.save_draft(&draft("1", "привет", 10)).unwrap());
        assert!(engine.save_draft(&draft("2", "second", 10)).unwrap());
        // An older draft from another device does not replace a newer one.
        assert!(!engine.save_draft(&draft("1", "old", 5)).unwrap());
        // The same text is not a change.
        assert!(!engine.save_draft(&draft("1", "привет", 20)).unwrap());
        assert!(engine.save_draft(&draft("2", "", 30)).unwrap());
        assert_eq!(engine.drafts(&service).unwrap(), [draft("1", "привет", 10)]);
        // Other services keep their own drafts.
        assert!(
            engine
                .drafts(&ServiceId("discord".into()))
                .unwrap()
                .is_empty()
        );
        drop(engine);
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        assert_eq!(engine.drafts(&service).unwrap().len(), 1);
    }

    #[test]
    fn unsent_clears_wait_until_the_service_has_them() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let service = ServiceId("telegram".into());
        let unsent = |body: &str, at| Draft {
            synced: false,
            ..draft("1", body, at)
        };
        assert!(engine.save_draft(&unsent("text", 10)).unwrap());
        assert!(engine.save_draft(&unsent("", 20)).unwrap());
        // The clear is kept as a row to send.
        assert_eq!(engine.drafts(&service).unwrap(), [unsent("", 20)]);
        // Once sent, it goes.
        assert!(!engine.save_draft(&draft("1", "", 20)).unwrap());
        assert!(engine.drafts(&service).unwrap().is_empty());
        // A sent text is marked synced without counting as a change.
        assert!(engine.save_draft(&unsent("again", 30)).unwrap());
        assert!(!engine.save_draft(&draft("1", "again", 30)).unwrap());
        assert!(engine.drafts(&service).unwrap()[0].synced);
    }
}

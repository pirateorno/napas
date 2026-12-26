mod archive;
mod chat;
mod client_state;
mod drafts;
mod events;
mod media;
mod people;
mod presence;

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

pub use archive::ARCHIVE_LIMIT;
pub use client_state::{Autoload, MediaKind, MediaRule};
pub use drafts::Draft;
pub use events::LoggedEvent;
pub use media::MediaCache;
pub use people::{Meeting, MeetingKind, TimelineEvent, TimelineKind};
pub use presence::OnlineSpan;
use rkyv::{rancor, util::AlignedVec};
use rusqlite::{Connection, TransactionBehavior, params};

use crate::model::{ArchivedStateSnapshot, EntityId, ServiceId, StateSnapshot, UnifiedMessage};

const SNAPSHOT_HEADER: &[u8; 16] = b"NAPAS-SNAPSHOT\0\x02";
const MAX_SNAPSHOT_BYTES: usize = 16 * 1024 * 1024;
/// VACUUM builds its copy in RAM (`temp_store=MEMORY`): a larger database is not compacted.
const MAX_VACUUM_BYTES: u64 = 512 << 20;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
    #[error(transparent)]
    Archive(#[from] rancor::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("invalid or unsupported snapshot")]
    InvalidSnapshot,
    #[error("unsupported database version {0}")]
    DatabaseVersion(i64),
    #[error("база зашифрована другим ключом")]
    ForeignKey,
}

#[derive(Clone, Debug)]
pub struct MessageHit {
    pub id: EntityId,
    pub channel: EntityId,
    pub sent_at_unix_ms: i64,
    pub snippet: String,
}

/// Use one engine per account profile, owned by a worker outside the UI thread.
pub struct StorageEngine {
    snapshot: PathBuf,
    messages: Connection,
    media: MediaCache,
}

impl StorageEngine {
    pub fn open(profile: &Path, media_budget_bytes: u64) -> Result<Self, StorageError> {
        fs::create_dir_all(profile)?;
        let key = crate::vault::database_key();
        // Locked after an unlock: opening without the key would create a plaintext database.
        if key.is_none() && crate::vault::locked() {
            return Err(StorageError::Io(io::Error::new(io::ErrorKind::PermissionDenied, "сейф закрыт")));
        }
        let mut messages = connect(&profile.join("messages.sqlite3"), key.as_deref())?;
        messages.busy_timeout(Duration::from_secs(3))?;
        // Sorts and temp tables stay in RAM so no plaintext spills into %TEMP%.
        messages.execute_batch("PRAGMA journal_mode=WAL; PRAGMA temp_store=MEMORY;")?;
        let migration = messages.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = migration.pragma_query_value(None, "user_version", |row| row.get(0))?;
        match version {
            0 => migration.execute_batch(include_str!("storage/schema.sql"))?,
            1..=17 => {}
            other => return Err(StorageError::DatabaseVersion(other)),
        }
        if version < 3 {
            migration.execute_batch(include_str!("storage/chat.sql"))?;
        }
        if version < 4 {
            migration.execute_batch(include_str!("storage/anti_delete.sql"))?;
        }
        if version < 5 {
            migration.execute_batch(include_str!("storage/reactions.sql"))?;
        }
        if version < 6 {
            migration.execute_batch(
                "ALTER TABLE messages ADD COLUMN grouped_id INTEGER; PRAGMA user_version=6;",
            )?;
        }
        if version < 7 {
            migration.execute_batch(
                "ALTER TABLE messages ADD COLUMN voice_waveform BLOB; PRAGMA user_version=7;",
            )?;
        }
        if version < 8 {
            migration.execute_batch(include_str!("storage/drafts.sql"))?;
        }
        if version < 9 {
            migration.execute_batch(
                "ALTER TABLE messages ADD COLUMN comments INTEGER; PRAGMA user_version=9;",
            )?;
        }
        if version < 10 {
            migration.execute_batch(
                "ALTER TABLE messages ADD COLUMN voice_duration INTEGER; PRAGMA user_version=10;",
            )?;
        }
        if version < 11 {
            migration.execute_batch(
                "ALTER TABLE messages ADD COLUMN extras_json TEXT; PRAGMA user_version=11;",
            )?;
        }
        if version < 12 {
            migration.execute_batch(include_str!("storage/presence.sql"))?;
        }
        if version < 14 {
            migration.execute_batch(include_str!("storage/client_state.sql"))?;
        }
        if version < 15 {
            migration.execute_batch(include_str!("storage/events.sql"))?;
        }
        if version < 16 {
            migration.execute_batch(include_str!("storage/events_index.sql"))?;
        }
        if version < 17 {
            migration.execute_batch("ALTER TABLE messages ADD COLUMN author_id TEXT;")?;
            people::fill_authors(&migration)?;
            migration.execute_batch(include_str!("storage/people.sql"))?;
        }
        migration.commit()?;
        Ok(Self {
            snapshot: profile.join("state.rkyv"),
            messages,
            media: MediaCache::open(profile.join("media"), media_budget_bytes)?,
        })
    }

    pub fn write_snapshot(&self, state: &StateSnapshot) -> Result<(), StorageError> {
        let bytes = rkyv::to_bytes::<rancor::Error>(state)?;
        if bytes.len() > MAX_SNAPSHOT_BYTES {
            return Err(StorageError::InvalidSnapshot);
        }
        let sealed = crate::vault::seal(&self.snapshot, &[SNAPSHOT_HEADER.as_slice(), &bytes].concat())?;
        persist(&self.snapshot, &[&sealed])?;
        Ok(())
    }

    /// The callback can read archived fields in place for as long as the aligned buffer lives.
    pub fn read_snapshot<T>(
        &self,
        inspect: impl FnOnce(&ArchivedStateSnapshot) -> T,
    ) -> Result<Option<T>, StorageError> {
        let file = match File::open(&self.snapshot) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        // Header, payload and the vault's nonce and tag: refuse anything larger before reading it.
        let limit = (SNAPSHOT_HEADER.len() + MAX_SNAPSHOT_BYTES + 64) as u64;
        if file.metadata()?.len() > limit {
            return Err(StorageError::InvalidSnapshot);
        }
        let mut raw = Vec::new();
        file.take(limit).read_to_end(&mut raw)?;
        let plain = crate::vault::unseal(&self.snapshot, raw)?;
        let payload = plain
            .strip_prefix(SNAPSHOT_HEADER.as_slice())
            .filter(|payload| (1..=MAX_SNAPSHOT_BYTES).contains(&payload.len()))
            .ok_or(StorageError::InvalidSnapshot)?;
        let mut bytes: AlignedVec = AlignedVec::with_capacity(payload.len());
        bytes.extend_from_slice(payload);
        let state = rkyv::access::<ArchivedStateSnapshot, rancor::Error>(&bytes)?;
        Ok(Some(inspect(state)))
    }

    pub fn upsert_message(&self, message: &UnifiedMessage) -> Result<(), StorageError> {
        let record = rkyv::to_bytes::<rancor::Error>(message)?;
        self.messages.prepare_cached(
            "INSERT INTO messages(service, id, channel_service, channel_id, sent_at_ms, body, record, author_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(service, id) DO UPDATE SET
                channel_service=excluded.channel_service, channel_id=excluded.channel_id,
                sent_at_ms=excluded.sent_at_ms, body=excluded.body, record=excluded.record,
                author_id=excluded.author_id",
        )?.execute(params![
                message.id.service.0,
                message.id.remote,
                message.channel.service.0,
                message.channel.remote,
                message.sent_at_unix_ms,
                message.body,
                record.as_slice(),
                message.author.remote,
            ],
        )?;
        Ok(())
    }

    /// Stores the messages that are not cached yet, in one transaction; known rows (with their
    /// edits, reactions and deleted marks) are left exactly as they are.
    pub fn insert_missing_messages(&mut self, messages: &[UnifiedMessage]) -> Result<(), StorageError> {
        let transaction = self.messages.transaction()?;
        {
            let mut insert = transaction.prepare_cached(
                "INSERT INTO messages(service, id, channel_service, channel_id, sent_at_ms, body, record, author_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT(service, id) DO NOTHING",
            )?;
            for message in messages {
                let record = rkyv::to_bytes::<rancor::Error>(message)?;
                insert.execute(params![
                    message.id.service.0,
                    message.id.remote,
                    message.channel.service.0,
                    message.channel.remote,
                    message.sent_at_unix_ms,
                    message.body,
                    record.as_slice(),
                    message.author.remote,
                ])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn remove_message(&self, message: &EntityId) -> Result<(), StorageError> {
        self.messages.execute(
            "DELETE FROM messages WHERE service = ?1 AND id = ?2",
            params![message.service.0, message.remote],
        )?;
        Ok(())
    }

    /// Returns the newest messages in the channel, newest first.
    pub fn recent_messages(
        &self,
        channel: &EntityId,
        limit: u32,
    ) -> Result<Vec<UnifiedMessage>, StorageError> {
        let mut statement = self.messages.prepare_cached(
            "SELECT record FROM messages
             WHERE channel_service = ?1 AND channel_id = ?2
             ORDER BY sent_at_ms DESC, length(id) DESC, id DESC LIMIT ?3",
        )?;
        let mut rows =
            statement.query(params![channel.service.0, channel.remote, limit.min(100)])?;
        let mut buffer = AlignedVec::<16>::new();
        let mut messages = Vec::new();
        while let Some(row) = rows.next()? {
            buffer.clear();
            buffer.extend_from_slice(row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?);
            messages.push(rkyv::from_bytes::<UnifiedMessage, rancor::Error>(&buffer)?);
        }
        Ok(messages)
    }

    pub fn search(&self, text: &str, limit: u32) -> Result<Vec<MessageHit>, StorageError> {
        self.search_messages(text, limit, false, None)
    }

    pub fn search_deleted(&self, text: &str, limit: u32) -> Result<Vec<MessageHit>, StorageError> {
        self.search_messages(text, limit, true, None)
    }

    pub fn search_messages(
        &self,
        text: &str,
        limit: u32,
        deleted_only: bool,
        channel: Option<&EntityId>,
    ) -> Result<Vec<MessageHit>, StorageError> {
        let Some(query) = fts_query(text).filter(|_| limit > 0) else {
            return Ok(Vec::new());
        };
        let mut statement = self.messages.prepare_cached(
            "SELECT m.service, m.id, m.channel_service, m.channel_id, m.sent_at_ms,
                    snippet(messages_fts, 0, '', '', ' … ', 18)
             FROM messages_fts JOIN messages m ON m.rowid = messages_fts.rowid
             WHERE messages_fts MATCH ?1 AND (NOT ?3 OR m.deleted_at_ms IS NOT NULL)
               AND (?4 IS NULL OR (m.channel_service = ?4 AND m.channel_id = ?5))
             ORDER BY rank, m.sent_at_ms DESC, m.rowid DESC LIMIT ?2",
        )?;
        let matches = statement.query_map(
            params![
                query,
                limit.min(100),
                deleted_only,
                channel.map(|id| &id.service.0),
                channel.map(|id| &id.remote)
            ],
            |row| {
                Ok(MessageHit {
                    id: EntityId {
                        service: ServiceId(row.get(0)?),
                        remote: row.get(1)?,
                    },
                    channel: EntityId {
                        service: ServiceId(row.get(2)?),
                        remote: row.get(3)?,
                    },
                    sent_at_unix_ms: row.get(4)?,
                    snippet: row.get(5)?,
                })
            },
        )?;
        Ok(matches.collect::<Result<_, _>>()?)
    }

    /// Drops downloaded history and releases SQLite pages. Only use for remote account caches.
    /// Deleted and edited messages stay: the server can no longer give them back.
    pub fn clear_remote_cache(&mut self) -> Result<(), StorageError> {
        let transaction = self
            .messages
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute_batch(
            "DELETE FROM messages WHERE deleted_at_ms IS NULL AND NOT EXISTS (
                 SELECT 1 FROM message_edits e
                 WHERE e.service = messages.service AND e.message_id = messages.id);
             DELETE FROM message_edits WHERE NOT EXISTS (
                 SELECT 1 FROM messages m
                 WHERE m.service = message_edits.service AND m.id = message_edits.message_id);
             DELETE FROM client_views; DELETE FROM channel_read_states;",
        )?;
        transaction.commit()?;
        match fs::remove_file(&self.snapshot) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
        self.compact()?;
        self.media.clear()?;
        Ok(())
    }

    /// Gives the space of deleted rows back to the disk; refuses when that is pointless or unsafe.
    pub fn vacuum(&self) -> Result<(), StorageError> {
        let pragma = |name: &str| self.messages.pragma_query_value(None, name, |row| row.get::<_, i64>(0));
        let page = pragma("page_size")? as u64;
        let free = pragma("freelist_count")? as u64 * page;
        let live = (pragma("page_count")? as u64 * page).saturating_sub(free);
        let folder = self.snapshot.parent().expect("storage paths have a directory");
        if let Some(reason) = vacuum_refusal(live, free, disk_free(folder)?) {
            return Err(io::Error::other(reason).into());
        }
        self.compact()
    }

    fn compact(&self) -> Result<(), StorageError> {
        Ok(self.messages.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?)
    }

    pub fn media(&mut self) -> &mut MediaCache {
        &mut self.media
    }
}

/// `available` is the free disk space, None when the system does not tell.
fn vacuum_refusal(live: u64, free: u64, available: Option<u64>) -> Option<String> {
    const MIB: u64 = 1 << 20;
    // The rewritten pages go through the WAL, beside the old file, until the checkpoint.
    let needed = live + live / 5 + 100 * MIB;
    if free < MIB {
        Some("Сжимать нечего".into())
    } else if live > MAX_VACUUM_BYTES {
        Some(format!("База слишком большая для сжатия: {} МиБ, предел {} МиБ", live / MIB, MAX_VACUUM_BYTES / MIB))
    } else if available.is_some_and(|available| available < needed) {
        Some(format!("Мало места на диске: нужно {} МиБ", needed.div_ceil(MIB)))
    } else {
        None
    }
}

#[cfg(windows)]
fn disk_free(folder: &Path) -> io::Result<Option<u64>> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(folder: *const u16, available: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    }
    let folder: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut available = 0;
    // SAFETY: the path ends with a zero, `available` outlives the call, the other two may be null.
    if unsafe { GetDiskFreeSpaceExW(folder.as_ptr(), &mut available, std::ptr::null_mut(), std::ptr::null_mut()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Some(available))
}

/// shortcut: std cannot tell the free space; a full disk then fails the VACUUM, which rolls back.
#[cfg(not(windows))]
fn disk_free(_: &Path) -> io::Result<Option<u64>> {
    Ok(None)
}

/// Every word must occur, in any order; the last may still be half typed. Words are quoted, so
/// input cannot add FTS5 operators. The index tells «ё» from «е», people often do not: each word
/// is looked up in both spellings.
fn fts_query(text: &str) -> Option<String> {
    let words: Vec<String> = text
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .take(32)
        .map(str::to_lowercase)
        .collect();
    let last = words.len().checked_sub(1)?;
    let terms: Vec<String> = words
        .iter()
        .enumerate()
        .map(|(at, word)| {
            let mut forms = vec![word.clone()];
            if word.len() <= 64 {
                let plain = word.replace('ё', "е");
                // A word almost never has two «ё»; one with more is still found as typed.
                forms.extend(plain.match_indices('е').map(|(i, e)| format!("{}ё{}", &plain[..i], &plain[i + e.len()..])));
                forms.push(plain);
                forms.sort_unstable();
                forms.dedup();
            }
            let star = if at == last { "*" } else { "" };
            let quoted: Vec<_> = forms.iter().map(|form| format!("\"{}\"{star}", form.replace('"', "\"\""))).collect();
            format!("({})", quoted.join(" OR "))
        })
        .collect();
    Some(terms.join(" AND "))
}

/// Opens a database, encrypted with SQLite3 Multiple Ciphers (ChaCha20-Poly1305 pages, WAL
/// included) when the vault is open. A database this key cannot read (another vault's, or a
/// planted plaintext one) is refused and never overwritten.
fn connect(path: &Path, key: Option<&[u8; 32]>) -> Result<Connection, StorageError> {
    let connection = Connection::open(path)?;
    let Some(key) = key else {
        return Ok(connection);
    };
    // Plain SQLite ignores `PRAGMA hexkey` silently: insist on the SQLite3 Multiple Ciphers codec.
    let cipher: Option<String> = connection.query_row("PRAGMA cipher", [], |row| row.get(0)).ok();
    if cipher.is_none_or(|cipher| cipher.is_empty()) {
        return Err(StorageError::Io(io::Error::other("SQLite собран без шифрования (нужен SQLite3 Multiple Ciphers)")));
    }
    apply_key(&connection, key)?;
    if connection.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(())).is_err() {
        return Err(StorageError::ForeignKey);
    }
    Ok(connection)
}

fn apply_key(connection: &Connection, key: &[u8; 32]) -> rusqlite::Result<()> {
    use std::fmt::Write as _;
    // Sized up front so the buffer never reallocates and leaves key copies on the heap.
    let mut statement = zeroize::Zeroizing::new(String::with_capacity(96));
    statement.push_str("PRAGMA hexkey='");
    key.iter().for_each(|byte| write!(statement, "{byte:02x}").unwrap());
    statement.push_str("';");
    connection.execute_batch(&statement)
}

pub(crate) fn persist(destination: &Path, chunks: &[&[u8]]) -> io::Result<()> {
    write_atomic(destination, chunks, true)
}

/// Like `persist`, but fails with `AlreadyExists` instead of replacing a file.
pub(crate) fn persist_new(destination: &Path, chunks: &[&[u8]]) -> io::Result<()> {
    write_atomic(destination, chunks, false)
}

fn write_atomic(destination: &Path, chunks: &[&[u8]], replace: bool) -> io::Result<()> {
    let directory = destination
        .parent()
        .expect("storage paths have a directory");
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    for chunk in chunks {
        temporary.write_all(chunk)?;
    }
    temporary.as_file().sync_all()?;
    if replace {
        temporary.persist(destination).map_err(|error| error.error)?;
    } else {
        temporary.persist_noclobber(destination).map_err(|error| error.error)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {

    #[test]
    fn refuses_databases_the_key_cannot_read() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("messages.sqlite3");
        {
            let plain = connect(&path, None).unwrap();
            plain.execute_batch("CREATE TABLE t(v); INSERT INTO t VALUES('тайна');").unwrap();
        }
        // A plaintext database in an encrypted profile is planted: refused, left untouched.
        assert!(matches!(connect(&path, Some(&[3; 32])), Err(StorageError::ForeignKey)));
        assert!(fs::read(&path).unwrap().starts_with(b"SQLite format 3"));
        let other = directory.path().join("other.sqlite3");
        connect(&other, Some(&[3; 32])).unwrap().execute_batch("CREATE TABLE t(v);").unwrap();
        assert!(matches!(connect(&other, Some(&[4; 32])), Err(StorageError::ForeignKey)));
        assert!(connect(&other, Some(&[3; 32])).is_ok());
    }

    use super::*;
    use crate::model::{ChatMessage, MessageReaction};

    fn sample() -> UnifiedMessage {
        let id = |remote: &str| EntityId {
            service: ServiceId("test".into()),
            remote: remote.into(),
        };
        UnifiedMessage {
            id: id("message"),
            channel: id("channel"),
            author: id("author"),
            body: "violet spectrum".into(),
            sent_at_unix_ms: 42,
            attachments: Vec::new(),
        }
    }

    /// A history page (50 rows) read back after Telegram returns it: one cached statement
    /// (now) against one fresh `query_row` per row (before).
    /// `cargo test --release -p napas-core measure_history_page -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn measure_history_page() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let ids: Vec<EntityId> = (0..50)
            .map(|at| {
                let mut message = sample();
                message.id.remote = format!("m{at}");
                engine
                    .save_chat_message(&ChatMessage {
                        grouped_id: None,
                        voice_waveform: None,
                        voice_duration: None,
                        message: message.clone(),
                        reply_to: None,
                        reply_preview: None,
                        edited_at_ms: None,
                        deleted_at_ms: None,
                        has_edits: false,
                        reactions: Vec::new(),
                        comments: None,
                        extras: Default::default(),
                    })
                    .unwrap();
                message.id
            })
            .collect();
        let sql = "SELECT m.record FROM messages m LEFT JOIN messages o ON o.service = m.service AND o.id = m.reply_to
             WHERE m.service = ?1 AND m.id = ?2";
        let runs = 200;
        let started = std::time::Instant::now();
        for _ in 0..runs {
            for id in &ids {
                let _: Vec<u8> = engine.messages.query_row(sql, rusqlite::params![id.service.0, id.remote], |row| row.get(0)).unwrap();
            }
        }
        let before = started.elapsed() / runs;
        let started = std::time::Instant::now();
        for _ in 0..runs {
            assert_eq!(engine.chat_messages(&ids).unwrap().len(), 50);
        }
        let after = started.elapsed() / runs;
        println!("MEASURE history page (50 rows): before {before:?}, after {after:?}");
    }

    #[test]
    fn reads_archived_snapshot_and_rejects_other_versions() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        assert_eq!(engine.read_snapshot(|_| ()).unwrap(), None);
        engine
            .write_snapshot(&StateSnapshot {
                recent_messages: vec![sample()],
                ..StateSnapshot::default()
            })
            .unwrap();
        let body = engine
            .read_snapshot(|snapshot| snapshot.recent_messages[0].body.as_str().to_owned())
            .unwrap();
        assert_eq!(body.as_deref(), Some("violet spectrum"));
        let mut bytes = fs::read(&engine.snapshot).unwrap();
        bytes[15] = 1;
        fs::write(&engine.snapshot, bytes).unwrap();
        assert!(matches!(
            engine.read_snapshot(|_| ()),
            Err(StorageError::InvalidSnapshot)
        ));
    }

    #[test]
    fn fts_tracks_message_edits_and_deletes() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let mut message = sample();
        engine.upsert_message(&message).unwrap();
        assert_eq!(engine.search("violet", 5).unwrap()[0].id, message.id);
        assert_eq!(
            engine.recent_messages(&message.channel, 5).unwrap(),
            [message.clone()]
        );
        message.body = "green".into();
        engine.upsert_message(&message).unwrap();
        assert!(engine.search("violet", 5).unwrap().is_empty());
        assert_eq!(engine.search("green", 5).unwrap().len(), 1);
        engine.remove_message(&message.id).unwrap();
        assert!(engine.search("green", 5).unwrap().is_empty());
    }

    #[test]
    fn batch_write_rolls_back_bodies_history_and_search_together() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let mut first = ChatMessage::from(sample());
        engine.save_chat_message(&first).unwrap();
        first.message.body = "green".into();
        let mut second = first.clone();
        second.message.id.remote = "rejected".into();
        engine
            .messages
            .execute_batch(
                "CREATE TRIGGER reject_batch BEFORE INSERT ON messages
             WHEN NEW.id = 'rejected' BEGIN SELECT RAISE(ABORT, 'rejected'); END;",
            )
            .unwrap();

        assert!(engine.save_chat_messages([&first, &second]).is_err());
        let first_id = &first.message.id;
        assert_eq!(
            engine.chat_message(first_id).unwrap().unwrap().message.body,
            "violet spectrum"
        );
        assert!(engine.message_edits(first_id).unwrap().is_empty());
        assert!(engine.search("green", 10).unwrap().is_empty());
        assert_eq!(&engine.search("violet", 10).unwrap()[0].id, first_id);
    }

    #[test]
    fn remote_batch_preserves_deleted_and_newer_rows_and_partial_reactions() {
        use crate::model::MessageReaction;

        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let mut newer = ChatMessage::from(sample());
        newer.edited_at_ms = Some(20);
        newer.reactions = vec![MessageReaction {
            emoji: "heart".into(),
            count: 2,
            chosen: true,
        }];
        let mut deleted = newer.clone();
        deleted.message.id.remote = "deleted".into();
        engine.save_chat_messages([&newer, &deleted]).unwrap();
        engine
            .mark_message_deleted(&deleted.message.id, 21)
            .unwrap();
        let mut older = newer.clone();
        older.edited_at_ms = Some(10);
        older.message.body = "stale body".into();
        let mut partial = newer.clone();
        partial.reactions[0].count = 3;
        partial.reactions[0].chosen = false;
        deleted.message.body = "should stay deleted".into();

        engine
            .cache_remote_chat_messages([(older, false), (deleted.clone(), false), (partial, true)])
            .unwrap();
        assert!(engine.message_edits(&newer.message.id).unwrap().is_empty());
        let stored = engine.chat_message(&newer.message.id).unwrap().unwrap();
        assert_eq!(stored.message.body, newer.message.body);
        assert!(stored.reactions[0].chosen);
        assert_eq!(stored.reactions[0].count, 3);
        let deleted = engine.chat_message(&deleted.message.id).unwrap().unwrap();
        assert_eq!(deleted.deleted_at_ms, Some(21));
        assert_eq!(deleted.message.body, "violet spectrum");
    }

    #[test]
    fn oversized_client_projection_is_rejected_before_deserialization() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        engine
            .messages
            .execute(
                "INSERT INTO client_views(service, record) VALUES ('telegram', zeroblob(?1))",
                [i64::try_from(MAX_SNAPSHOT_BYTES + 1).unwrap()],
            )
            .unwrap();
        assert!(matches!(
            engine.read_client_state(&ServiceId("telegram".into())),
            Err(StorageError::Sql(
                rusqlite::Error::FromSqlConversionFailure(..)
            ))
        ));
    }

    #[test]
    fn clearing_remote_cache_removes_history_orphans_and_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        let mut engine = StorageEngine::open(directory.path(), 64).unwrap();
        let mut row = ChatMessage::from(sample());
        engine.save_chat_message(&row).unwrap();
        row.message.body = "green".into();
        engine.save_chat_message(&row).unwrap();
        engine.messages.execute(
            "INSERT INTO message_edits (service, message_id, edited_at_ms, body) VALUES ('telegram', 'orphan', 1, 'old')",
            [],
        ).unwrap();
        engine.write_snapshot(&StateSnapshot::default()).unwrap();
        let mut plain = ChatMessage::from(sample());
        plain.message.id = EntityId { service: plain.message.id.service.clone(), remote: "plain".into() };
        plain.message.body = "blue".into();
        engine.save_chat_message(&plain).unwrap();
        engine.clear_remote_cache().unwrap();
        assert!(engine.search("blue", 10).unwrap().is_empty());
        // The edit history is the anti-delete archive: it survives a cache clear.
        assert_eq!(engine.search("green", 10).unwrap().len(), 1);
        assert_eq!(engine.message_edits(&row.message.id).unwrap().len(), 1);
        let edits: i64 = engine
            .messages
            .query_row("SELECT count(*) FROM message_edits", [], |row| row.get(0))
            .unwrap();
        assert_eq!(edits, 1);
        assert_eq!(engine.read_snapshot(|_| ()).unwrap(), None);
    }

    /// Turns a new database back into what v16 left.
    const UNDO_V17: &str = "DROP INDEX messages_by_author; ALTER TABLE messages DROP COLUMN author_id;
        DROP TABLE group_members; DROP TABLE entity_snapshots; DROP TABLE entity_presence;
        PRAGMA user_version=16;";

    #[test]
    fn a_v16_database_learns_its_authors_in_one_step() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        // More than one page of the backfill.
        let rows: Vec<ChatMessage> = (0..2100)
            .map(|at| {
                let mut row = ChatMessage::from(sample());
                row.message.id.remote = format!("m{at}");
                row.message.author.remote = format!("author{}", at % 2);
                row
            })
            .collect();
        engine.save_chat_messages(&rows).unwrap();
        let mut edited = rows[1].clone();
        edited.message.body = "green".into();
        engine.save_chat_message(&edited).unwrap();
        engine.mark_message_deleted(&rows[2].message.id, 5).unwrap();
        engine.messages.execute("UPDATE messages SET record = x'00' WHERE id = 'm0'", []).unwrap();
        engine.messages.execute_batch(UNDO_V17).unwrap();
        // Something in the way of the last step: the whole migration must be undone.
        engine.messages.execute_batch("CREATE TABLE entity_presence(x);").unwrap();
        drop(engine);

        assert!(StorageEngine::open(directory.path(), 64).is_err());
        let connection = Connection::open(directory.path().join("messages.sqlite3")).unwrap();
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
        assert_eq!(version, 16);
        assert!(connection.prepare("SELECT author_id FROM messages").is_err());
        connection.execute_batch("DROP TABLE entity_presence;").unwrap();
        drop(connection);

        for _ in 0..2 {
            let engine = StorageEngine::open(directory.path(), 64).unwrap();
            let count = |sql: &str| engine.messages.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
            assert_eq!(count("PRAGMA user_version"), 17);
            assert_eq!(count("SELECT count(*) FROM messages"), 2100);
            // The unreadable record stays unknown.
            assert_eq!(count("SELECT count(*) FROM messages WHERE author_id IS NULL AND id = 'm0'"), 1);
            assert_eq!(count("SELECT count(*) FROM messages WHERE author_id = 'author0'"), 1049);
            assert_eq!(count("SELECT count(*) FROM messages WHERE author_id = 'author1'"), 1050);
            assert_eq!(engine.search("green", 5).unwrap().len(), 1);
            assert_eq!(engine.message_edits(&rows[1].message.id).unwrap().len(), 1);
            assert_eq!(engine.chat_message(&rows[2].message.id).unwrap().unwrap().deleted_at_ms, Some(5));
        }
    }

    #[test]
    fn both_ways_of_storing_a_message_keep_its_author() {
        let directory = tempfile::tempdir().unwrap();
        let mut engine = StorageEngine::open(directory.path(), 64).unwrap();
        let mut other = sample();
        other.id.remote = "other".into();
        engine.insert_missing_messages(&[other]).unwrap();
        engine.upsert_message(&sample()).unwrap();
        let known: i64 = engine
            .messages
            .query_row("SELECT count(*) FROM messages WHERE author_id = 'author'", [], |row| row.get(0))
            .unwrap();
        assert_eq!(known, 2);
    }

    #[test]
    fn vacuum_refuses_what_is_pointless_or_unsafe() {
        const MIB: u64 = 1 << 20;
        assert!(vacuum_refusal(10 * MIB, MIB - 1, None).unwrap().contains("нечего"));
        assert!(vacuum_refusal(513 * MIB, 9 * MIB, None).unwrap().contains("слишком большая"));
        assert!(vacuum_refusal(100 * MIB, 9 * MIB, Some(219 * MIB)).unwrap().contains("Мало места"));
        assert_eq!(vacuum_refusal(100 * MIB, 9 * MIB, Some(220 * MIB)), None);

        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        assert!(engine.vacuum().is_err());
        engine.upsert_message(&sample()).unwrap();
        engine
            .messages
            .execute_batch("CREATE TABLE junk(x); INSERT INTO junk VALUES(zeroblob(3000000)); DROP TABLE junk;")
            .unwrap();
        let pages = || engine.messages.pragma_query_value(None, "page_count", |row| row.get::<_, i64>(0)).unwrap();
        let before = pages();
        engine.vacuum().unwrap();
        assert!(pages() < before);
        assert_eq!(engine.search("violet", 5).unwrap().len(), 1);
    }

    #[test]
    fn a_v14_database_gets_the_events_log() {
        let directory = tempfile::tempdir().unwrap();
        drop(StorageEngine::open(directory.path(), 64).unwrap());
        let connection = Connection::open(directory.path().join("messages.sqlite3")).unwrap();
        // As a build before events_log left it.
        connection.execute_batch(UNDO_V17).unwrap();
        connection
            .execute_batch("DROP TABLE events_log; DROP TABLE profile_seen; PRAGMA user_version=14;")
            .unwrap();
        drop(connection);

        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        engine.log_event(&ServiceId("telegram".into()), 1, "start", None, "").unwrap();
        assert_eq!(engine.events("start", 0).unwrap().len(), 1);
        let version: i64 = engine.messages.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
        assert_eq!(version, 17);
    }

    #[test]
    fn a_v15_database_keeps_its_events_and_gets_their_indexes() {
        let directory = tempfile::tempdir().unwrap();
        let service = ServiceId("telegram".into());
        let user = EntityId { service: service.clone(), remote: "7".into() };
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        engine.log_event(&service, 1, "bio", Some("7"), "").unwrap();
        engine.presence_online(&user, 1).unwrap();
        // As a build before the indexes left it.
        engine.messages.execute_batch(UNDO_V17).unwrap();
        engine
            .messages
            .execute_batch(
                "DROP INDEX events_log_profile; DROP INDEX events_log_typing; DROP INDEX presence_log_seen;
                 PRAGMA user_version=15;",
            )
            .unwrap();
        drop(engine);

        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let count = |sql: &str| engine.messages.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
        assert_eq!(count("PRAGMA user_version"), 17);
        assert_eq!(
            count(
                "SELECT count(*) FROM sqlite_master WHERE type = 'index'
                 AND name IN ('events_log_profile', 'events_log_typing', 'presence_log_seen')"
            ),
            3
        );
        assert_eq!(count("SELECT count(*) FROM presence_log"), 1);
        assert_eq!(engine.person_events(&user).unwrap().len(), 1);
    }

    #[test]
    fn migrates_v3_messages_and_search_to_v7() {
        let directory = tempfile::tempdir().unwrap();
        let connection = Connection::open(directory.path().join("messages.sqlite3")).unwrap();
        connection
            .execute_batch(include_str!("storage/schema.sql"))
            .unwrap();
        connection
            .execute_batch(include_str!("storage/client_state.sql"))
            .unwrap();
        connection
            .execute_batch(include_str!("storage/chat.sql"))
            .unwrap();
        let mut message = sample();
        message.body = "cached violet".into();
        let record = rkyv::to_bytes::<rancor::Error>(&message).unwrap();
        connection.execute(
            "INSERT INTO messages(service, id, channel_service, channel_id, sent_at_ms, body, record, edited_at_ms)
             VALUES (?1, ?2, ?1, ?3, ?4, ?5, ?6, 43)",
            params![
                message.id.service.0,
                message.id.remote,
                message.channel.remote,
                message.sent_at_unix_ms,
                message.body,
                record.as_slice(),
            ],
        ).unwrap();
        drop(connection);

        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let version: i64 = engine
            .messages
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 17);
        engine.log_event(&ServiceId("telegram".into()), 1, "start", None, "").unwrap();
        let mut expected = ChatMessage::from(message.clone());
        expected.edited_at_ms = Some(43);
        assert_eq!(engine.chat_message(&message.id).unwrap(), Some(expected));
        assert_eq!(engine.search("violet", 5).unwrap()[0].id, message.id);
        assert!(engine.message_edits(&message.id).unwrap().is_empty());
        drop(engine);
        assert!(StorageEngine::open(directory.path(), 64).is_ok());
    }

    #[test]
    fn saves_previous_bodies_once_per_text_change() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let mut row = ChatMessage::from(sample());
        engine.save_chat_message(&row).unwrap();
        row.message.body = "green".into();
        row.edited_at_ms = Some(100);
        engine.save_chat_message(&row).unwrap();
        engine.save_chat_message(&row).unwrap();
        row.edited_at_ms = Some(110);
        engine.save_chat_message(&row).unwrap();
        row.message.body = "violet spectrum".into();
        row.edited_at_ms = Some(120);
        engine.save_chat_message(&row).unwrap();
        row.message.body = "blue".into();
        engine.save_chat_message(&row).unwrap();

        assert_eq!(
            engine.message_edits(&row.message.id).unwrap(),
            [
                (100, "violet spectrum".into()),
                (120, "green".into()),
                (120, "violet spectrum".into())
            ]
        );
        row.has_edits = true;
        assert_eq!(engine.chat_message(&row.message.id).unwrap(), Some(row));
    }

    #[test]
    fn saves_reactions_and_updates_them_without_changing_the_message() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let mut row = ChatMessage::from(sample());
        row.grouped_id = Some(-123);
        row.voice_waveform = Some(vec![0, 31]);
        row.voice_duration = Some(5);
        row.extras.poll = Some(crate::model::Poll {
            question: "Q".into(),
            answers: vec![crate::model::PollAnswer {
                text: "A".into(),
                option: vec![0],
                voters: 1,
                chosen: true,
                correct: false,
            }],
            total: 1,
            ..Default::default()
        });
        row.reactions.push(MessageReaction {
            emoji: "❤️".into(),
            count: 2,
            chosen: true,
        });
        engine.save_chat_message(&row).unwrap();
        assert_eq!(
            engine.chat_page(&row.message.channel, None).unwrap(),
            [row.clone()]
        );

        row.reactions[0].count = 1;
        row.reactions[0].chosen = false;
        engine
            .update_message_reactions(&row.message.id, &row.reactions)
            .unwrap();
        drop(engine);
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        assert_eq!(
            engine.chat_message(&row.message.id).unwrap().as_ref(),
            Some(&row)
        );
        assert!(engine.message_edits(&row.message.id).unwrap().is_empty());
        assert_eq!(engine.search("violet", 5).unwrap()[0].id, row.message.id);

        engine
            .update_message_reactions(&row.message.id, &[])
            .unwrap();
        assert!(
            engine
                .chat_message(&row.message.id)
                .unwrap()
                .unwrap()
                .reactions
                .is_empty()
        );
    }

    #[test]
    fn scoped_search_filters_before_limit_and_respects_soft_deletion() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let mut row = ChatMessage::from(sample());
        let id = row.message.id.clone();
        let channel = row.message.channel.clone();
        engine.save_chat_message(&row).unwrap();
        row.message.id.remote.push('2');
        row.message.channel.remote.push('2');
        row.message.sent_at_unix_ms += 1;
        engine.save_chat_message(&row).unwrap();
        let search = |deleted, scope: &EntityId| {
            engine
                .search_messages("violet", 1, deleted, Some(scope))
                .unwrap()
        };
        assert_eq!(search(false, &channel)[0].id, id);
        assert!(search(true, &channel).is_empty());
        engine.mark_message_deleted(&id, 123).unwrap();
        assert_eq!(search(true, &channel)[0].id, id);
        assert!(search(true, &row.message.channel).is_empty());
        let mut other = channel;
        other.service.0.push('2');
        assert!(search(false, &other).is_empty());
    }

    #[test]
    fn search_finds_unfinished_and_separate_words_and_ignores_operators() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let mut message = sample();
        message.body = "Привет, как дела? Ещё трёхколёсный".into();
        engine.upsert_message(&message).unwrap();
        let found = |text: &str| engine.search(text, 5).unwrap().len();
        for text in ["прив", "дела привет", "ещ", "еще", "ЕЩЁ", "трёхколёсный", "привет !!!", "\"привет\" (дела)", "при\0"] {
            assert_eq!(found(text), 1, "{text}");
        }
        // Only the last word may be unfinished, and operators are plain words.
        for text in ["прив дела", "привет OR нет", "NOT привет", "body:нет", "ривет", "\"", "*", "", " ? "] {
            assert_eq!(found(text), 0, "{text}");
        }
    }

    #[test]
    fn messages_of_one_second_are_ordered_by_number_not_by_arrival() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        for prefix in ["message:", "message:-100:", ""] {
            let mut row = ChatMessage::from(sample());
            row.message.channel.remote = format!("chat{prefix}");
            let id = |number: i32| EntityId { remote: format!("{prefix}{number}"), ..row.message.id.clone() };
            // The chat list brings the last one first, history the others later.
            for number in [11, 9, 10] {
                let mut row = row.clone();
                row.message.id = id(number);
                engine.save_chat_message(&row).unwrap();
            }
            let page = |through: Option<&EntityId>| -> Vec<EntityId> {
                engine.chat_page(&row.message.channel, through).unwrap().into_iter().map(|row| row.message.id).collect()
            };
            assert_eq!(page(None), [id(9), id(10), id(11)]);
            assert_eq!(page(Some(&id(10))), [id(9), id(10)]);
            assert_eq!(engine.recent_messages(&row.message.channel, 1).unwrap()[0].id, id(11));
        }
        let plan: String = engine
            .messages
            .prepare(
                "EXPLAIN QUERY PLAN SELECT record FROM messages WHERE channel_service = '' AND channel_id = ''
                 ORDER BY sent_at_ms DESC, length(id) DESC, id DESC LIMIT 1",
            )
            .unwrap()
            .query_map([], |row| row.get::<_, String>(3))
            .unwrap()
            .map(|line| line.unwrap() + "\n")
            .collect();
        // Only messages of one moment are sorted, not the whole chat.
        assert!(plan.contains("messages_by_channel") && !plan.contains("FOR ORDER BY"), "{plan}");
    }

    #[test]
    fn deleted_messages_are_found_between_two_others() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let mut row = ChatMessage::from(sample());
        let id = |number: i64| EntityId { remote: format!("message:{number}"), ..row.message.id.clone() };
        let channel = row.message.channel.clone();
        let ids: Vec<_> = (8..=12).map(id).collect();
        for (at, id) in ids.iter().enumerate() {
            row.message.id = id.clone();
            // 9 and 10 share a moment.
            row.message.sent_at_unix_ms = [80, 90, 90, 110, 120][at];
            engine.save_chat_message(&row).unwrap();
        }
        for at in [0, 2, 4] {
            engine.mark_message_deleted(&ids[at], 500).unwrap();
        }
        let found = |after: Option<&EntityId>, before: &EntityId| -> Vec<EntityId> {
            engine.deleted_between(&channel, after, before).unwrap().into_iter().map(|row| row.message.id).collect()
        };
        assert_eq!(found(Some(&ids[1]), &ids[3]), [ids[2].clone()]);
        assert_eq!(found(None, &ids[3]), [ids[0].clone(), ids[2].clone()]);
        assert!(found(Some(&ids[2]), &ids[4]).is_empty(), "both ends stay out");
    }

    #[test]
    fn soft_delete_preserves_search_and_history_until_explicit_removal() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        let mut row = ChatMessage::from(sample());
        let id = row.message.id.clone();
        let channel = row.message.channel.clone();
        engine.save_chat_message(&row).unwrap();
        row.message.body = "green".into();
        engine.save_chat_message(&row).unwrap();
        engine.mark_message_deleted(&id, 100).unwrap();
        engine.mark_message_deleted(&id, 110).unwrap();
        engine.save_chat_message(&row).unwrap();
        drop(engine);

        let engine = StorageEngine::open(directory.path(), 64).unwrap();
        row.deleted_at_ms = Some(100);
        row.has_edits = true;
        assert_eq!(engine.chat_message(&id).unwrap().as_ref(), Some(&row));
        assert_eq!(engine.chat_page(&channel, Some(&id)).unwrap(), [row]);
        assert_eq!(engine.search("green", 5).unwrap()[0].id, id);
        assert_eq!(engine.search_deleted("green", 5).unwrap()[0].id, id);
        assert_eq!(engine.message_edits(&id).unwrap()[0].1, "violet spectrum");
        engine.remove_message(&id).unwrap();
        assert!(engine.chat_message(&id).unwrap().is_none());
        assert!(engine.search("green", 5).unwrap().is_empty());
        assert!(engine.message_edits(&id).unwrap().is_empty());
    }

    #[test]
    fn evicts_least_recently_used_media_within_budget() {
        let directory = tempfile::tempdir().unwrap();
        let mut engine = StorageEngine::open(directory.path(), 8).unwrap();
        let media = engine.media();
        media.put(1, b"1111").unwrap();
        media.put(2, b"2222").unwrap();
        let older = File::options()
            .write(true)
            .open(
                directory
                    .path()
                    .join("media/00000000000000000000000000000002.media"),
            )
            .unwrap();
        older
            .set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000))
            .unwrap();
        assert!(media.get(1).unwrap().is_some());
        media.put(3, b"3333").unwrap();
        assert!(media.get(1).unwrap().is_some());
        assert!(media.get(2).unwrap().is_none());
        assert!(media.get(3).unwrap().is_some());
    }
}

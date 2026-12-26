//! Files kept for good: `archive_blobs/ab/cd/<name>` beside the account's database, outside
//! `MediaCache` and its clearing, with an index in `archive.sqlite3`.
//!
//! A blob is a run of 64 KiB chunks. Each is sealed by the vault for the place
//! `<blob path>/<number>/<count>`, so a chunk that was moved, cut off, added or taken from another
//! blob or Persona does not open. Without a vault the chunks are plain, like the rest of storage,
//! and only the name (a hash of the contents) guards them.

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use super::{StorageEngine, StorageError, connect};
use crate::vault;

/// The archive never evicts anything: past this size it refuses new files.
pub const ARCHIVE_LIMIT: u64 = 5 << 30;
const CHUNK: usize = 64 * 1024;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS blobs (
    blob TEXT PRIMARY KEY,
    bytes INTEGER NOT NULL,
    stored INTEGER NOT NULL,
    added_ms INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS blob_refs (
    blob TEXT NOT NULL,
    reason TEXT NOT NULL,
    name TEXT NOT NULL,
    image INTEGER NOT NULL,
    at_ms INTEGER NOT NULL,
    PRIMARY KEY (blob, reason, name)
) WITHOUT ROWID;";

impl StorageEngine {
    /// Keeps `bytes` for good and returns the blob's name; the same contents are stored once.
    pub fn archive_put(&self, name: &str, image: bool, bytes: &[u8], reason: &str) -> Result<String, StorageError> {
        self.archive_put_within(ARCHIVE_LIMIT, name, image, bytes, reason)
    }

    fn archive_put_within(
        &self,
        limit: u64,
        name: &str,
        image: bool,
        bytes: &[u8],
        reason: &str,
    ) -> Result<String, StorageError> {
        let blob = vault::content_name(bytes)?;
        let mut index = self.archive_index()?;
        // Held while the file is written: two writers cannot both take the last free space.
        let index = index.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as i64);
        let known = index.query_row("SELECT 1 FROM blobs WHERE blob = ?1", [&blob], |_| Ok(())).optional()?.is_some();
        // A known blob that no longer opens is written again from the bytes at hand.
        if !known || self.archive_get(&blob).is_err() {
            let others: i64 = index.query_row(
                "SELECT coalesce(sum(stored), 0) FROM blobs WHERE blob <> ?1",
                [&blob],
                |row| row.get(0),
            )?;
            let count = bytes.len().div_ceil(CHUNK).max(1);
            let overhead = if vault::is_open() { vault::SEAL_OVERHEAD } else { 0 };
            let stored = (bytes.len() + count * overhead) as u64;
            if (others as u64).saturating_add(stored) > limit {
                return Err(io::Error::new(
                    io::ErrorKind::QuotaExceeded,
                    format!("архив заполнен (предел {} ГиБ): файл не сохранён", limit >> 30),
                )
                .into());
            }
            self.write_blob(&blob, bytes)?;
            index.execute(
                "INSERT OR REPLACE INTO blobs (blob, bytes, stored, added_ms) VALUES (?1, ?2, ?3, ?4)",
                params![blob, bytes.len() as i64, stored as i64, now],
            )?;
        }
        index.execute(
            "INSERT OR IGNORE INTO blob_refs (blob, reason, name, image, at_ms) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![blob, reason, name, image, now],
        )?;
        index.commit()?;
        Ok(blob)
    }

    /// The whole file, or an error if any part of it is missing, changed or out of place.
    pub fn archive_get(&self, blob: &str) -> Result<Vec<u8>, StorageError> {
        if vault::locked() {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "сейф закрыт").into());
        }
        let path = self.blob_path(blob)?;
        let mut file = File::open(&path).map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => io::Error::new(error.kind(), "файл архива пропал"),
            _ => error,
        })?;
        let sealed = vault::is_open();
        let stride = (CHUNK + if sealed { vault::SEAL_OVERHEAD } else { 0 }) as u64;
        let count = file.metadata()?.len().div_ceil(stride).max(1);
        let mut bytes = Vec::new();
        for number in 0..count {
            let mut chunk = Vec::new();
            (&mut file).take(stride).read_to_end(&mut chunk)?;
            if sealed {
                chunk = vault::unseal(&path.join(format!("{number}/{count}")), chunk)?;
            }
            bytes.extend_from_slice(&chunk);
        }
        if vault::content_name(&bytes)? != blob {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "содержимое файла архива не совпадает с его именем").into());
        }
        Ok(bytes)
    }

    /// Bytes the archive takes on disk.
    pub fn archive_size(&self) -> Result<u64, StorageError> {
        let size: i64 =
            self.archive_index()?.query_row("SELECT coalesce(sum(stored), 0) FROM blobs", [], |row| row.get(0))?;
        Ok(size as u64)
    }

    fn write_blob(&self, blob: &str, bytes: &[u8]) -> Result<(), StorageError> {
        let path = self.blob_path(blob)?;
        let directory = path.parent().expect("a blob lies in a directory");
        fs::create_dir_all(directory)?;
        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
        let count = bytes.len().div_ceil(CHUNK).max(1);
        for number in 0..count {
            let chunk = &bytes[number * CHUNK..bytes.len().min((number + 1) * CHUNK)];
            // Nonces: `seal` draws a fresh random 192-bit one for every chunk, never a counter, so
            // rewriting a blob cannot reuse one and a chance repeat is out of reach at this size.
            temporary.write_all(&vault::seal(&path.join(format!("{number}/{count}")), chunk)?)?;
        }
        temporary.as_file().sync_all()?;
        temporary.persist(&path).map_err(|error| error.error)?;
        Ok(())
    }

    /// `blob` comes from board files too, so only an exact name may become a path.
    fn blob_path(&self, blob: &str) -> Result<PathBuf, StorageError> {
        if blob.len() != 64 || !blob.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "неверное имя файла архива").into());
        }
        Ok(self.snapshot.with_file_name("archive_blobs").join(&blob[..2]).join(&blob[2..4]).join(blob))
    }

    fn archive_index(&self) -> Result<Connection, StorageError> {
        let key = vault::database_key();
        // As in `open`: without the key this would create a plaintext database.
        if key.is_none() && vault::locked() {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "сейф закрыт").into());
        }
        let index = connect(&self.snapshot.with_file_name("archive.sqlite3"), key.as_deref())?;
        // Longer than for messages: the other writer may be flushing a large file.
        index.busy_timeout(Duration::from_secs(30))?;
        index.execute_batch("PRAGMA journal_mode=WAL; PRAGMA temp_store=MEMORY;")?;
        index.execute_batch(SCHEMA)?;
        Ok(index)
    }
}

// With an open vault (process-wide): `tests/archive_at_rest.rs`.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_each_content_once_and_survives_a_cache_clear() {
        let directory = tempfile::tempdir().unwrap();
        let mut engine = StorageEngine::open(directory.path(), 1 << 20).unwrap();
        assert_eq!(engine.archive_size().unwrap(), 0);
        let blob = engine.archive_put("a.jpg", true, b"photo", "board").unwrap();
        assert_eq!(engine.archive_put("b.jpg", true, b"photo", "deleted").unwrap(), blob);
        assert_eq!(engine.archive_size().unwrap(), 5);
        let refs: i64 = engine
            .archive_index()
            .unwrap()
            .query_row("SELECT count(*) FROM blob_refs", [], |row| row.get(0))
            .unwrap();
        assert_eq!(refs, 2);

        engine.media().put(1, b"cached").unwrap();
        engine.clear_remote_cache().unwrap();
        assert!(engine.media().get(1).unwrap().is_none());
        assert_eq!(engine.archive_get(&blob).unwrap(), b"photo");

        // Damaged or lost on disk: refused, then healed by the next put of the same file.
        let path = engine.blob_path(&blob).unwrap();
        fs::write(&path, b"phot0").unwrap();
        assert!(engine.archive_get(&blob).is_err());
        engine.archive_put("a.jpg", true, b"photo", "board").unwrap();
        assert_eq!(engine.archive_get(&blob).unwrap(), b"photo");
        fs::remove_file(&path).unwrap();
        assert!(engine.archive_get(&blob).unwrap_err().to_string().contains("пропал"));
    }

    #[test]
    fn refuses_past_the_limit_and_foreign_names() {
        let directory = tempfile::tempdir().unwrap();
        let engine = StorageEngine::open(directory.path(), 1 << 20).unwrap();
        let first = engine.archive_put_within(10, "a", false, b"123456", "board").unwrap();
        let error = engine.archive_put_within(10, "b", false, b"abcde", "board").unwrap_err();
        assert!(error.to_string().contains("архив заполнен"), "{error}");
        // What is already kept costs nothing more, and the rest still fits exactly.
        engine.archive_put_within(10, "c", false, b"123456", "board").unwrap();
        engine.archive_put_within(10, "d", false, b"abcd", "board").unwrap();
        assert_eq!(engine.archive_size().unwrap(), 10);
        assert_eq!(engine.archive_get(&first).unwrap(), b"123456");

        for name in ["", "../../state.rkyv", &first.to_uppercase()[..63], &"A".repeat(64), &"я".repeat(32)] {
            assert!(engine.archive_get(name).is_err(), "{name}");
        }
    }
}

use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File, FileTimes},
    io::{self, Read, Write},
    path::PathBuf,
    time::SystemTime,
};

const MAX_ENTRIES: usize = 4096;
/// Names of unfinished writes; the same as `tempfile`'s own, which older versions left behind.
const TEMPORARY: &str = ".tmp";
const TEMPORARY_RANDOM: usize = 6;

/// Disk cache for one profile worker. Modification time persists the last successful
/// access between runs; during a run an in-memory index keeps the LRU order, so reads
/// and writes never rescan the directory.
pub struct MediaCache {
    directory: PathBuf,
    budget: u64,
    /// Key -> (access stamp, size in bytes).
    entries: HashMap<u128, (u64, u64)>,
    /// Access stamp -> key, oldest first.
    order: BTreeMap<u64, u128>,
    total: u64,
    clock: u64,
}

impl MediaCache {
    pub fn open(directory: PathBuf, budget: u64) -> io::Result<Self> {
        fs::create_dir_all(&directory)?;
        let mut found = Vec::new();
        for entry in fs::read_dir(&directory)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let key = parse_name(name);
            if (key.is_none() && !is_leftover(name)) || !entry.file_type()?.is_file() {
                continue;
            }
            let Some(key) = key else {
                // A write cut short by a crash; one still held by someone is left for next time.
                let _ = fs::remove_file(entry.path());
                continue;
            };
            let metadata = entry.metadata()?;
            found.push((metadata.modified()?, key, metadata.len()));
        }
        found.sort_unstable();
        let mut cache = Self {
            directory,
            budget,
            entries: HashMap::with_capacity(found.len()),
            order: BTreeMap::new(),
            total: 0,
            clock: 0,
        };
        for (_, key, bytes) in found {
            cache.insert(key, bytes);
        }
        cache.evict(0, 0)?;
        Ok(cache)
    }

    /// Opens a cached file and marks it used. Cheap: reading and decrypting happen on the first
    /// `read` of the result, so callers do them off their event loop (`spawn_blocking`).
    pub fn get(&mut self, key: u128) -> io::Result<Option<impl Read + Send + use<>>> {
        let file = match File::options().read(true).write(true).open(self.path(key)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // Another owner (cache cleanup) may have removed the file.
                self.forget(key);
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        file.set_times(FileTimes::new().set_modified(SystemTime::now()))?;
        // A file bigger than the whole cache budget was not written by us: refuse it before
        // allocating a buffer for it.
        let length = file.metadata()?.len();
        if length > self.budget {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "файл кэша больше бюджета"));
        }
        self.insert(key, length);
        Ok(Some(Sealed { file: Some((file, self.budget, self.path(key))), plain: io::Cursor::new(Vec::new()) }))
    }

    pub fn put(&mut self, key: u128, bytes: &[u8]) -> io::Result<bool> {
        // Sealing adds a small header and tag: refuse an oversized payload before encrypting it.
        if bytes.len() as u64 > self.budget {
            return Ok(false);
        }
        let sealed = crate::vault::seal(&self.path(key), bytes)?;
        let bytes = sealed.as_slice();
        if bytes.is_empty() || bytes.len() as u64 > self.budget {
            return Ok(false);
        }
        self.forget(key);
        self.evict(bytes.len() as u64, 1)?;
        // Cached media can always be downloaded again, so an atomic rename is enough
        // and the write skips the fsync that durable profile data needs.
        let mut temporary = tempfile::Builder::new().prefix(TEMPORARY).rand_bytes(TEMPORARY_RANDOM).tempfile_in(&self.directory)?;
        temporary.write_all(bytes)?;
        temporary
            .persist(self.path(key))
            .map_err(|error| error.error)?;
        self.insert(key, bytes.len() as u64);
        Ok(true)
    }

    /// Removes cached media while retaining the cache directory and its budget.
    pub fn clear(&mut self) -> io::Result<()> {
        let budget = std::mem::replace(&mut self.budget, 0);
        let result = self.evict(0, 0);
        self.budget = budget;
        result
    }

    fn path(&self, key: u128) -> PathBuf {
        self.directory.join(format!("{key:032x}.media"))
    }

    fn insert(&mut self, key: u128, bytes: u64) {
        self.forget(key);
        self.clock += 1;
        self.entries.insert(key, (self.clock, bytes));
        self.order.insert(self.clock, key);
        self.total = self.total.saturating_add(bytes);
    }

    fn forget(&mut self, key: u128) {
        if let Some((stamp, bytes)) = self.entries.remove(&key) {
            self.order.remove(&stamp);
            self.total = self.total.saturating_sub(bytes);
        }
    }

    /// Evicts least recently used files until `incoming` bytes in `reserved` new
    /// entries fit. A zero budget removes everything.
    fn evict(&mut self, incoming: u64, reserved: usize) -> io::Result<()> {
        let allowed = self.budget.saturating_sub(incoming);
        while self.budget == 0
            || self.total > allowed
            || self.entries.len() + reserved > MAX_ENTRIES
        {
            let Some((_, key)) = self.order.pop_first() else {
                break;
            };
            match fs::remove_file(self.path(key)) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    // Keep the index consistent with the file that is still on disk.
                    let stamp = self.entries.get(&key).map_or(0, |entry| entry.0);
                    self.order.insert(stamp, key);
                    return Err(error);
                }
            }
            if let Some((_, bytes)) = self.entries.remove(&key) {
                self.total = self.total.saturating_sub(bytes);
            }
        }
        Ok(())
    }
}

fn is_leftover(name: &str) -> bool {
    name.strip_prefix(TEMPORARY)
        .is_some_and(|random| random.len() == TEMPORARY_RANDOM && random.bytes().all(|byte| byte.is_ascii_alphanumeric()))
}

fn parse_name(name: &str) -> Option<u128> {
    let key = name.strip_suffix(".media")?;
    (key.len() == 32 && key.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| u128::from_str_radix(key, 16).ok())
        .flatten()
}

/// A cache file read and decrypted on first use: in RAM only, media never reaches the disk in
/// plaintext once the vault is open.
struct Sealed {
    file: Option<(File, u64, std::path::PathBuf)>,
    plain: io::Cursor<Vec<u8>>,
}

impl Read for Sealed {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if let Some((file, budget, path)) = self.file.take() {
            let mut raw = Vec::new();
            file.take(budget).read_to_end(&mut raw)?;
            self.plain = io::Cursor::new(crate::vault::unseal(&path, raw)?);
        }
        self.plain.read(buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_survives_reopen_and_external_removal() {
        let directory = tempfile::tempdir().unwrap();
        let media_dir = directory.path().join("media");
        let mut cache = MediaCache::open(media_dir.clone(), 10).unwrap();
        assert!(cache.put(1, b"aaaa").unwrap());
        assert!(cache.put(2, b"bbbb").unwrap());
        // Another worker clears the directory behind this cache's back.
        fs::remove_file(cache.path(1)).unwrap();
        assert!(cache.get(1).unwrap().is_none());
        assert_eq!(cache.total, 4);
        // Replacing a key does not count its old size twice.
        assert!(cache.put(2, b"bbbbbb").unwrap());
        assert!(cache.put(3, b"cccc").unwrap());
        assert_eq!(cache.total, 10);
        drop(cache);

        let mut reopened = MediaCache::open(media_dir, 6).unwrap();
        assert_eq!(reopened.entries.len(), 1);
        assert!(reopened.get(3).unwrap().is_some());
        assert!(!reopened.put(4, b"too large").unwrap());
    }

    #[test]
    fn opening_removes_only_unfinished_writes_of_the_cache() {
        let directory = tempfile::tempdir().unwrap();
        let media = directory.path().join("media");
        fs::create_dir_all(media.join(".tmpFolder")).unwrap();
        let temporary = tempfile::NamedTempFile::new_in(&media).unwrap();
        let unfinished = temporary.path().file_name().unwrap().to_str().unwrap().to_owned();
        assert!(is_leftover(&unfinished), "{unfinished}");
        drop(temporary);
        let others = [media.join(".tmp-notes"), media.join("notes.tmp"), directory.path().join(".tmpAbc123")];
        for path in others.iter().chain([&media.join(".tmpAbc123")]) {
            fs::write(path, b"x").unwrap();
        }
        let mut cache = MediaCache::open(media.clone(), 64).unwrap();
        assert!(!media.join(".tmpAbc123").exists());
        assert!(others.iter().all(|path| path.exists()) && media.join(".tmpFolder").is_dir());
        assert!(cache.put(1, b"x").unwrap());
        assert!(cache.get(1).unwrap().is_some());
    }

    #[test]
    fn entry_limit_evicts_oldest_without_a_directory_scan() {
        let directory = tempfile::tempdir().unwrap();
        let mut cache = MediaCache::open(directory.path().join("media"), u64::MAX).unwrap();
        for key in 0..MAX_ENTRIES as u128 + 2 {
            cache.put(key, b"x").unwrap();
        }
        assert_eq!(cache.entries.len(), MAX_ENTRIES);
        assert!(cache.get(0).unwrap().is_none());
        assert!(cache.get(1).unwrap().is_none());
        assert!(cache.get(2).unwrap().is_some());
        cache.clear().unwrap();
        assert!(cache.entries.is_empty());
        assert_eq!(fs::read_dir(&cache.directory).unwrap().count(), 0);
    }

    /// Startup with a full cache: 4096 entries in the flat folder.
    /// `cargo test --release -p napas-core measure_open_full_cache -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn measure_open_full_cache() {
        let directory = tempfile::tempdir().unwrap();
        let mut cache = MediaCache::open(directory.path().to_path_buf(), u64::MAX).unwrap();
        for key in 0..4096u128 {
            cache.put(key, &[1; 512]).unwrap();
        }
        drop(cache);
        let runs = 20;
        let started = std::time::Instant::now();
        for _ in 0..runs {
            drop(MediaCache::open(directory.path().to_path_buf(), u64::MAX).unwrap());
        }
        println!("MEASURE media cache open (4096 files): {:?}", started.elapsed() / runs);
    }
}


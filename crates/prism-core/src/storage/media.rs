use std::{
    fs::{self, File, FileTimes},
    io::{self, Read, Seek},
    path::PathBuf,
    time::SystemTime,
};

use super::persist;

const MAX_ENTRIES: usize = 4096;

/// Disk cache for one profile worker. Modification time tracks the last successful access.
pub struct MediaCache {
    directory: PathBuf,
    budget: u64,
}

impl MediaCache {
    pub(super) fn open(directory: PathBuf, budget: u64) -> io::Result<Self> {
        fs::create_dir_all(&directory)?;
        let cache = Self { directory, budget };
        cache.evict_for(None, 0)?;
        Ok(cache)
    }

    pub fn get(&mut self, key: u128) -> io::Result<Option<impl Read + Seek + use<>>> {
        let path = self.directory.join(format!("{key:032x}.media"));
        let file = match File::options().read(true).write(true).open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        file.set_times(FileTimes::new().set_modified(SystemTime::now()))?;
        Ok(Some(file))
    }

    pub fn put(&mut self, key: u128, bytes: &[u8]) -> io::Result<bool> {
        if bytes.is_empty() || bytes.len() as u64 > self.budget {
            return Ok(false);
        }
        let name = format!("{key:032x}.media");
        self.evict_for(Some(&name), bytes.len() as u64)?;
        persist(&self.directory.join(name), &[bytes])?;
        Ok(true)
    }

    /// Removes cached media while retaining the cache directory and its budget.
    pub fn clear(&mut self) -> io::Result<()> {
        Self {
            directory: self.directory.clone(),
            budget: 0,
        }
        .evict_for(None, 0)
    }

    fn evict_for(&self, replacement: Option<&str>, incoming: u64) -> io::Result<()> {
        let mut candidates = Vec::new();
        let mut total = 0u64;
        for entry in fs::read_dir(&self.directory)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(key) = name.to_str().and_then(|name| name.strip_suffix(".media")) else {
                continue;
            };
            if key.len() != 32 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                continue;
            }
            if name.to_str() == replacement || !entry.file_type()?.is_file() {
                continue;
            }
            let metadata = entry.metadata()?;
            total = total.saturating_add(metadata.len());
            candidates.push((metadata.modified()?, entry.path(), metadata.len()));
        }
        candidates.sort_unstable();
        let allowed = self.budget - incoming;
        let reserved_entries = usize::from(replacement.is_some());
        let mut entries = candidates.len() + reserved_entries;
        for (_, path, bytes) in candidates {
            if self.budget != 0 && total <= allowed && entries <= MAX_ENTRIES {
                break;
            }
            fs::remove_file(path)?;
            total -= bytes;
            entries -= 1;
        }
        Ok(())
    }
}

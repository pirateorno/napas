//! Master password vault: Argon2id turns the password into a KEK that wraps a random DEK.
//!
//! `vault.bin` = magic | salt | Argon2 m/t/p | nonce | XChaCha20-Poly1305(DEK).
//! The header is the AEAD's associated data, so a tampered salt or cost fails like a wrong password.

use std::{
    io,
    path::{Path, PathBuf},
    sync::RwLock,
};

#[cfg(windows)]
mod tpm;
#[cfg(windows)]
pub use tpm::{disable_pin, enable_pin, has_pin, unlock_pin};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use zeroize::Zeroizing;

const FILE: &str = "vault.bin";
const MAGIC: &[u8; 12] = b"NAPAS-VAULT1";
const SALT: usize = 16;
const NONCE: usize = 24;
const HEADER: usize = MAGIC.len() + SALT + 12;
/// 64 MiB, 3 passes, 1 lane (OWASP's Argon2id floor is 19 MiB / 2 passes).
const COST: [u32; 3] = [64 * 1024, 3, 1];

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("неверный пароль")]
    WrongPassword,
    #[error("файл сейфа повреждён")]
    Corrupt,
    #[error("зашифрованные данные есть, а файл сейфа vault.bin пропал. Верните его из копии: новый сейф эти данные не откроет")]
    Missing,
    #[error("эта копия от другого сейфа: здешние данные она не откроет")]
    Foreign,
    #[error("ошибка сейфа: {0}")]
    Io(#[from] io::Error),
}

/// The data key and its profile root; the key is wiped from memory when dropped (copies too).
#[derive(Clone)]
pub struct Key(Zeroizing<[u8; 32]>, PathBuf);

impl Key {
    /// Makes this key encrypt the profile's files (SQLite, snapshot, media, Telegram session).
    /// One vault per process, so the at-rest key is process-wide like the files it guards.
    pub fn activate(&self) {
        *DATA_KEY.write().unwrap_or_else(|poison| poison.into_inner()) = Some(subkey(&self.0, b"napas/files"));
        *DATABASE_KEY.write().unwrap_or_else(|poison| poison.into_inner()) = Some(subkey(&self.0, b"napas/sqlite"));
        *FINGERPRINT.write().unwrap_or_else(|poison| poison.into_inner()) = Some(*subkey(&self.0, b"napas/fingerprint"));
        *ROOT.write().unwrap_or_else(|poison| poison.into_inner()) = Some(self.1.clone());
        #[cfg(windows)]
        for slot in [&DATA_KEY, &DATABASE_KEY] {
            // Keeps the keys' page in RAM: never written to pagefile.sys (hiberfil.sys can still hold it).
            let address = (slot as *const RwLock<_>).cast::<std::ffi::c_void>();
            // Fails past the working-set quota; the key still works, only the pagefile guard is lost.
            if unsafe { windows_sys::Win32::System::Memory::VirtualLock(address, size_of_val(slot)) } == 0 {
                eprintln!("vault: key page not locked in RAM ({})", std::io::Error::last_os_error());
            }
        }
    }

    /// Whether this is the vault this process opened first (true before any unlock). Re-unlocking
    /// must not accept a vault swapped in while locked; only a one-way fingerprint survives a lock.
    pub fn matches_active(&self) -> bool {
        FINGERPRINT
            .read()
            .unwrap_or_else(|poison| poison.into_inner())
            .is_none_or(|active| active == *subkey(&self.0, b"napas/fingerprint"))
    }
}

/// Lock: the file and SQLite keys leave RAM (zeroized on drop). Until the next `activate`,
/// nothing can be read or written, and nothing falls back to plaintext.
pub fn deactivate() {
    *DATA_KEY.write().unwrap_or_else(|poison| poison.into_inner()) = None;
    *DATABASE_KEY.write().unwrap_or_else(|poison| poison.into_inner()) = None;
}

/// The vault is open now: secrets then live in sealed files, not in the OS keyring.
pub fn is_open() -> bool {
    DATA_KEY.read().unwrap_or_else(|poison| poison.into_inner()).is_some()
}

/// Saves a secret (a token) sealed into `path`. Refused with the vault closed: a token is never
/// written in plaintext.
pub fn save_secret(path: &Path, secret: &[u8]) -> io::Result<()> {
    if !is_open() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "сейф закрыт"));
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    crate::storage::persist(path, &[&seal(path, secret)?])
}

/// The secret saved at `path`, None when there is none.
pub fn load_secret(path: &Path) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(Zeroizing::new(unseal(path, bytes)?))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Where a token whose sealed place is `file` lives now: that file with the vault open, None (the
/// OS keyring) in a process without a vault. An error once locked: a job that outlives the lock
/// must not put a token in the keyring.
pub fn secret_file(file: Option<&Path>) -> io::Result<Option<&Path>> {
    match file {
        Some(_) if is_open() => Ok(file),
        Some(_) if was_opened() => Err(io::Error::new(io::ErrorKind::PermissionDenied, "сейф закрыт")),
        _ => Ok(None),
    }
}

pub fn remove_secret(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Not secret: identifies the vault opened first, so another one is refused after a lock.
static FINGERPRINT: RwLock<Option<[u8; 32]>> = RwLock::new(None);

/// The vault was opened in this process and is locked now.
pub fn locked() -> bool {
    was_opened() && DATA_KEY.read().unwrap_or_else(|poison| poison.into_inner()).is_none()
}

/// A vault was opened in this process: from now on a missing key means "locked", never "no vault".
pub(crate) fn was_opened() -> bool {
    FINGERPRINT.read().unwrap_or_else(|poison| poison.into_inner()).is_some()
}

static DATA_KEY: RwLock<Option<Zeroizing<[u8; 32]>>> = RwLock::new(None);
static DATABASE_KEY: RwLock<Option<Zeroizing<[u8; 32]>>> = RwLock::new(None);
/// The open vault's profile root: sealed files are bound to their path inside it.
static ROOT: RwLock<Option<PathBuf>> = RwLock::new(None);
/// Prefix of files sealed with the data key, bound to nothing (read only, for older profiles).
const SEALED: &[u8; 10] = b"NAPAS-ENC1";
/// Prefix of files sealed for their own path: the AEAD's associated data names the file
/// relative to the profile root, so a file copied over another one (another purpose, another
/// Persona's copy) fails to open instead of being read as the wrong thing.
const SEALED_AT: &[u8; 10] = b"NAPAS-ENC2";
/// How much longer [`seal`] makes the data while the vault is open.
pub(crate) const SEAL_OVERHEAD: usize = SEALED_AT.len() + NONCE + 16;

/// Associated data for `path`: the prefix and the path inside the profile, `/`-separated.
fn context(path: &Path) -> Vec<u8> {
    let root = ROOT.read().unwrap_or_else(|poison| poison.into_inner());
    context_in(root.as_deref(), path)
}

fn context_in(root: Option<&Path>, path: &Path) -> Vec<u8> {
    let inside = root.and_then(|root| path.strip_prefix(root).ok()).unwrap_or(path);
    let mut aad = SEALED_AT.to_vec();
    aad.push(0);
    aad.extend(inside.to_string_lossy().replace('\\', "/").bytes());
    aad
}

fn subkey(key: &[u8; 32], purpose: &[u8]) -> Zeroizing<[u8; 32]> {
    use blake2::{Blake2sMac256, digest::Mac};
    let mut mac = <Blake2sMac256 as Mac>::new_from_slice(key).expect("32-byte key");
    mac.update(purpose);
    Zeroizing::new(mac.finalize().into_bytes().into())
}

/// SQLite3 Multiple Ciphers key of the open vault, if any.
pub(crate) fn database_key() -> Option<Zeroizing<[u8; 32]>> {
    DATABASE_KEY.read().unwrap_or_else(|poison| poison.into_inner()).clone()
}

/// A name for `plain` made from its contents. Keyed by the open vault, so nobody without it can
/// check whether a known file is in the profile; without a vault the key is all zeros.
pub(crate) fn content_name(plain: &[u8]) -> io::Result<String> {
    let key = match DATA_KEY.read().unwrap_or_else(|poison| poison.into_inner()).as_ref() {
        Some(key) => subkey(key, b"napas/blob-names"),
        None if was_opened() => return Err(io::Error::new(io::ErrorKind::PermissionDenied, "сейф закрыт")),
        None => Zeroizing::new([0; 32]),
    };
    Ok(subkey(&key, plain).iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Encrypts the contents of the file at `path` with the open vault's key, bound to that path;
/// without a vault they stay as they are.
pub fn seal(path: &Path, plain: &[u8]) -> io::Result<Vec<u8>> {
    match DATA_KEY.read().unwrap_or_else(|poison| poison.into_inner()).as_ref() {
        Some(key) => seal_with(key, &context(path), plain),
        None if was_opened() => Err(io::Error::new(io::ErrorKind::PermissionDenied, "сейф закрыт")),
        None => Ok(plain.to_vec()),
    }
}

/// Decrypts what [`seal`] wrote for `path`. With the vault open a plaintext file is refused:
/// it can only have been planted. Files from before path binding (`NAPAS-ENC1`) still open and
/// move to the new format on their next write.
pub fn unseal(path: &Path, bytes: Vec<u8>) -> io::Result<Vec<u8>> {
    let key = DATA_KEY.read().unwrap_or_else(|poison| poison.into_inner());
    let aad = if bytes.starts_with(SEALED_AT) {
        context(path)
    } else if bytes.starts_with(SEALED) {
        SEALED.to_vec()
    } else {
        return if key.is_none() && !was_opened() {
            Ok(bytes)
        } else {
            Err(io::Error::new(io::ErrorKind::InvalidData, "незашифрованный файл в защищённом профиле"))
        };
    };
    match key.as_ref() {
        Some(key) => open_with(key, &aad, &bytes),
        None => Err(io::Error::new(io::ErrorKind::PermissionDenied, "сейф закрыт")),
    }
}

fn seal_with(key: &[u8; 32], aad: &[u8], plain: &[u8]) -> io::Result<Vec<u8>> {
    let mut nonce = [0; NONCE];
    getrandom::fill(&mut nonce).map_err(io::Error::other)?;
    let sealed = XChaCha20Poly1305::new(key.into())
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: plain, aad })
        .map_err(|_| io::Error::other("encrypt"))?;
    let mut bytes = Vec::with_capacity(SEALED_AT.len() + NONCE + sealed.len());
    bytes.extend_from_slice(&aad[..SEALED_AT.len()]);
    bytes.extend_from_slice(&nonce);
    bytes.extend_from_slice(&sealed);
    Ok(bytes)
}

fn open_with(key: &[u8; 32], aad: &[u8], bytes: &[u8]) -> io::Result<Vec<u8>> {
    let rest = &bytes[SEALED.len()..];
    if rest.len() < NONCE + 16 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "обрезанный файл"));
    }
    let (nonce, sealed) = rest.split_at(NONCE);
    XChaCha20Poly1305::new(key.into())
        .decrypt(XNonce::from_slice(nonce), Payload { msg: sealed, aad })
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "файл повреждён, чужой ключ или чужое место"))
}

/// Sealed files of a profile's root: they tell whether a vault was here, and whose.
const SEALED_FILES: [&str; 7] = [
    "personas.json", "state.rkyv", "board.json", "disabled-modules", "discord.token", "spotify.token",
    "telegram/telegram.session",
];

pub fn exists(profile: &Path) -> bool {
    profile.join(FILE).is_file()
}

/// Data sealed by a vault whose `vault.bin` is gone: a new vault could never open it.
pub fn missing(profile: &Path) -> bool {
    use std::io::Read;
    if exists(profile) {
        return false;
    }
    let start = |name: &str| {
        let mut start = Vec::new();
        match std::fs::File::open(profile.join(name)).and_then(|file| file.take(16).read_to_end(&mut start)) {
            Ok(_) => Some(start),
            // Unreadable is not absent: refuse rather than guess.
            Err(error) => (error.kind() != io::ErrorKind::NotFound).then(|| SEALED_AT.to_vec()),
        }
    };
    profile.join("vault.tpm").is_file()
        || SEALED_FILES.into_iter().filter_map(start).any(|start| start.starts_with(SEALED) || start.starts_with(SEALED_AT))
        || start("messages.sqlite3").is_some_and(|start| !start.is_empty() && !start.starts_with(b"SQLite format 3"))
}

/// Creates `vault.bin` with a fresh DEK; refuses to replace an existing one, or to start over
/// beside data only a lost one can open.
pub fn create(profile: &Path, password: &[u8]) -> Result<Key, VaultError> {
    if exists(profile) {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists).into());
    }
    if missing(profile) {
        return Err(VaultError::Missing);
    }
    std::fs::create_dir_all(profile)?;
    let mut dek = Zeroizing::new([0; 32]);
    getrandom::fill(&mut dek[..]).map_err(io::Error::other)?;
    // No-clobber: two first launches racing through Argon2 must not overwrite each other's DEK.
    wrap(profile, password, &dek, false)?;
    Ok(Key(dek, profile.to_path_buf()))
}

/// Re-wraps the same DEK under a new password: only `vault.bin` changes, no data is re-encrypted.
pub fn change_password(profile: &Path, old: &[u8], new: &[u8]) -> Result<(), VaultError> {
    let key = unlock(profile, old)?;
    wrap(profile, new, &key.0, true)
}

/// Copies `vault.bin` to `to`. The password proves that the copy will open: a PIN unlock never
/// reads this file, so damage could go unnoticed until the day the copy is needed.
pub fn backup(profile: &Path, to: &Path, password: &[u8]) -> Result<(), VaultError> {
    let bytes = std::fs::read(profile.join(FILE))?;
    unwrap(&bytes, password)?;
    Ok(crate::storage::persist(to, &[&bytes])?)
}

/// Puts a copy in the place of a lost or damaged `vault.bin` and opens it. A `vault.bin` that is
/// there is replaced only when the copy opens this profile's own data, so it held the same key.
pub fn restore(profile: &Path, from: &Path, password: &[u8]) -> Result<Key, VaultError> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(from)?.take(1024).read_to_end(&mut bytes)?;
    let dek = unwrap(&bytes, password)?;
    let files = subkey(&dek, b"napas/files");
    let mut opens = SEALED_FILES.into_iter().filter_map(|name| {
        let path = profile.join(name);
        let sealed = std::fs::read(&path).ok()?;
        let aad = if sealed.starts_with(SEALED_AT) {
            context_in(Some(profile), &path)
        } else if sealed.starts_with(SEALED) {
            SEALED.to_vec()
        } else {
            return None;
        };
        Some(open_with(&files, &aad, &sealed).is_ok())
    });
    // One damaged file must not stand in the way, so any that opens will do.
    let own = match opens.next() {
        Some(first) => first || opens.any(|open| open),
        None => !exists(profile),
    };
    if !own {
        return Err(VaultError::Foreign);
    }
    crate::storage::persist(&profile.join(FILE), &[&bytes])?;
    Ok(Key(dek, profile.to_path_buf()))
}

fn wrap(profile: &Path, password: &[u8], dek: &[u8; 32], replace: bool) -> Result<(), VaultError> {
    let mut salt = [0; SALT];
    let mut nonce = [0; NONCE];
    for buffer in [&mut salt[..], &mut nonce] {
        getrandom::fill(buffer).map_err(io::Error::other)?;
    }
    let mut header = Vec::with_capacity(HEADER);
    header.extend_from_slice(MAGIC);
    header.extend_from_slice(&salt);
    COST.iter().for_each(|value| header.extend_from_slice(&value.to_le_bytes()));
    let kek = derive(password, &salt, COST)?;
    let wrapped = XChaCha20Poly1305::new(kek.as_ref().into())
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: &dek[..], aad: &header })
        .map_err(|_| VaultError::Corrupt)?;
    let chunks: &[&[u8]] = &[&header, &nonce, &wrapped];
    if replace {
        crate::storage::persist(&profile.join(FILE), chunks)?;
    } else {
        crate::storage::persist_new(&profile.join(FILE), chunks)?;
    }
    Ok(())
}

pub fn unlock(profile: &Path, password: &[u8]) -> Result<Key, VaultError> {
    let bytes = std::fs::read(profile.join(FILE))?;
    Ok(Key(unwrap(&bytes, password)?, profile.to_path_buf()))
}

fn unwrap(bytes: &[u8], password: &[u8]) -> Result<Zeroizing<[u8; 32]>, VaultError> {
    if bytes.len() != HEADER + NONCE + 32 + 16 || !bytes.starts_with(MAGIC) {
        return Err(VaultError::Corrupt);
    }
    let (header, rest) = bytes.split_at(HEADER);
    let (nonce, wrapped) = rest.split_at(NONCE);
    let salt = &header[MAGIC.len()..MAGIC.len() + SALT];
    let mut cost = [0; 3];
    for (value, chunk) in cost.iter_mut().zip(header[MAGIC.len() + SALT..].chunks_exact(4)) {
        *value = u32::from_le_bytes(chunk.try_into().unwrap());
    }
    // The file is untrusted: cap the cost so a tampered header cannot exhaust RAM or CPU.
    if cost[0] > 1024 * 1024 || cost[1] > 16 || cost[2] > 16 {
        return Err(VaultError::Corrupt);
    }
    let kek = derive(password, salt, cost)?;
    let dek = Zeroizing::new(
        XChaCha20Poly1305::new(kek.as_ref().into())
            .decrypt(XNonce::from_slice(nonce), Payload { msg: wrapped, aad: header })
            .map_err(|_| VaultError::WrongPassword)?,
    );
    let mut key = Zeroizing::new([0; 32]);
    key.copy_from_slice(&dek);
    Ok(key)
}

fn derive(password: &[u8], salt: &[u8], [m, t, p]: [u32; 3]) -> Result<Zeroizing<[u8; 32]>, VaultError> {
    let params = Params::new(m, t, p, Some(32)).map_err(|_| VaultError::Corrupt)?;
    let mut kek = Zeroizing::new([0; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password, salt, &mut kek[..])
        .map_err(|_| VaultError::Corrupt)?;
    Ok(kek)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_unbound_files_still_open() {
        // `NAPAS-ENC1` files, from before path binding, use the bare prefix as associated data.
        let key = [7; 32];
        let mut legacy = seal_with(&key, SEALED, b"old").unwrap();
        assert!(legacy.starts_with(SEALED));
        assert_eq!(open_with(&key, SEALED, &legacy).unwrap(), b"old");
        legacy[SEALED.len() + NONCE] ^= 1;
        assert!(open_with(&key, SEALED, &legacy).is_err());
    }

    #[test]
    fn unlocks_only_with_the_right_password() {
        let directory = tempfile::tempdir().unwrap();
        assert!(!exists(directory.path()));
        let created = create(directory.path(), b"correct horse").unwrap();
        assert!(exists(directory.path()));
        assert_eq!(*unlock(directory.path(), b"correct horse").unwrap().0, *created.0);
        assert!(matches!(unlock(directory.path(), b"wrong"), Err(VaultError::WrongPassword)));
        assert!(create(directory.path(), b"other").is_err());
    }

    #[test]
    fn password_change_keeps_the_data_key() {
        let directory = tempfile::tempdir().unwrap();
        let created = create(directory.path(), b"first").unwrap();
        assert!(matches!(change_password(directory.path(), b"bad", b"x"), Err(VaultError::WrongPassword)));
        change_password(directory.path(), b"first", b"second").unwrap();
        assert!(unlock(directory.path(), b"first").is_err());
        assert_eq!(*unlock(directory.path(), b"second").unwrap().0, *created.0);
    }

    #[test]
    fn a_copy_brings_back_only_its_own_vault() {
        let (home, other, away) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (copy, foreign) = (away.path().join("copy.bin"), away.path().join("foreign.bin"));
        let key = create(home.path(), b"mine").unwrap();
        create(other.path(), b"theirs").unwrap();
        assert!(matches!(backup(home.path(), &copy, b"wrong"), Err(VaultError::WrongPassword)));
        assert!(!copy.exists());
        backup(home.path(), &copy, b"mine").unwrap();
        backup(other.path(), &foreign, b"theirs").unwrap();
        let personas = home.path().join("personas.json");
        let aad = context_in(Some(home.path()), &personas);
        std::fs::write(&personas, seal_with(&subkey(&key.0, b"napas/files"), &aad, b"{}").unwrap()).unwrap();

        // A good vault survives a foreign copy.
        let good = std::fs::read(home.path().join(FILE)).unwrap();
        assert!(matches!(restore(home.path(), &foreign, b"theirs"), Err(VaultError::Foreign)));
        assert_eq!(std::fs::read(home.path().join(FILE)).unwrap(), good);

        let mut broken = good.clone();
        broken[MAGIC.len()] ^= 1;
        std::fs::write(home.path().join(FILE), broken).unwrap();
        assert!(matches!(unlock(home.path(), b"mine"), Err(VaultError::WrongPassword)));
        assert!(matches!(restore(home.path(), &copy, b"wrong"), Err(VaultError::WrongPassword)));
        assert_eq!(*restore(home.path(), &copy, b"mine").unwrap().0, *key.0);
        assert_eq!(*unlock(home.path(), b"mine").unwrap().0, *key.0);

        std::fs::remove_file(home.path().join(FILE)).unwrap();
        assert!(missing(home.path()));
        assert!(matches!(restore(home.path(), &foreign, b"theirs"), Err(VaultError::Foreign)));
        restore(home.path(), &copy, b"mine").unwrap();
        assert!(exists(home.path()));
        // Nothing here to tell whose it is: the vault that is there stays.
        assert!(matches!(restore(other.path(), &copy, b"mine"), Err(VaultError::Foreign)));
    }

    #[test]
    fn sealed_files_need_the_same_key() {
        let key = [7; 32];
        let aad = context(Path::new("a/file"));
        let sealed = seal_with(&key, &aad, b"secret").unwrap();
        assert!(sealed.starts_with(SEALED_AT) && !sealed.windows(6).any(|w| w == b"secret"));
        assert_eq!(open_with(&key, &aad, &sealed).unwrap(), b"secret");
        assert!(open_with(&[8; 32], &aad, &sealed).is_err());
        assert!(open_with(&key, &aad, &sealed[..SEALED.len() + 5]).is_err());
        assert!(open_with(&key, &context(Path::new("a/other")), &sealed).is_err());
        assert_ne!(*subkey(&key, b"a"), *subkey(&key, b"b"));
    }

    #[test]
    fn rejects_tampered_or_truncated_files() {
        let directory = tempfile::tempdir().unwrap();
        create(directory.path(), b"pw").unwrap();
        let path = directory.path().join(FILE);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[MAGIC.len()] ^= 1; // salt
        std::fs::write(&path, &bytes).unwrap();
        assert!(matches!(unlock(directory.path(), b"pw"), Err(VaultError::WrongPassword)));
        bytes[HEADER - 12..HEADER - 8].copy_from_slice(&u32::MAX.to_le_bytes()); // memory cost
        std::fs::write(&path, &bytes).unwrap();
        assert!(matches!(unlock(directory.path(), b"pw"), Err(VaultError::Corrupt)));
        std::fs::write(&path, &bytes[..10]).unwrap();
        assert!(matches!(unlock(directory.path(), b"pw"), Err(VaultError::Corrupt)));
    }
}

//! Master password vault: Argon2id turns the password into a KEK that wraps a random DEK.
//!
//! `vault.bin` = magic | salt | Argon2 m/t/p | nonce | XChaCha20-Poly1305(DEK).
//! The header is the AEAD's associated data, so a tampered salt or cost fails like a wrong password.

use std::{io, path::Path};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use zeroize::Zeroizing;

const FILE: &str = "vault.bin";
const MAGIC: &[u8; 12] = b"PRISM-VAULT1";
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
    #[error("ошибка сейфа: {0}")]
    Io(#[from] io::Error),
}

/// The data key; wiped from memory when dropped.
// shortcut: the DEK only gates startup until files are encrypted with it (next vault step).
#[allow(dead_code)]
pub struct Key(Zeroizing<[u8; 32]>);

pub fn exists(profile: &Path) -> bool {
    profile.join(FILE).is_file()
}

/// Creates `vault.bin` with a fresh DEK; refuses to replace an existing one.
pub fn create(profile: &Path, password: &[u8]) -> Result<Key, VaultError> {
    if exists(profile) {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists).into());
    }
    std::fs::create_dir_all(profile)?;
    let mut dek = Zeroizing::new([0; 32]);
    let mut salt = [0; SALT];
    let mut nonce = [0; NONCE];
    for buffer in [&mut dek[..], &mut salt, &mut nonce] {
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
    crate::storage::persist(&profile.join(FILE), &[&header, &nonce, &wrapped])?;
    Ok(Key(dek))
}

pub fn unlock(profile: &Path, password: &[u8]) -> Result<Key, VaultError> {
    let bytes = std::fs::read(profile.join(FILE))?;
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
    Ok(Key(key))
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

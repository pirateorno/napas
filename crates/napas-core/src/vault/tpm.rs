//! Quick unlock with a PIN: a second wrap of the DEK under an RSA key that lives inside this
//! PC's TPM (Microsoft Platform Crypto Provider). The TPM checks the PIN and locks itself out
//! after repeated failures, so a short PIN is safe, and a copied profile is useless elsewhere.
//! The master password keeps working; `vault.tpm` is optional.

use std::{io, path::Path, ptr::null_mut};

use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_OAEP_PADDING_INFO, BCRYPT_RSA_ALGORITHM, BCRYPT_SHA256_ALGORITHM, MS_PLATFORM_CRYPTO_PROVIDER,
    NCRYPT_LENGTH_PROPERTY, NCRYPT_OVERWRITE_KEY_FLAG, NCRYPT_PAD_OAEP_FLAG, NCRYPT_PIN_PROPERTY, NCRYPT_SILENT_FLAG,
    NCryptCreatePersistedKey, NCryptDecrypt, NCryptDeleteKey, NCryptEncrypt, NCryptFinalizeKey, NCryptFreeObject,
    NCryptOpenKey, NCryptOpenStorageProvider, NCryptSetProperty,
};
use windows_sys::Win32::Foundation::NTE_BAD_KEYSET;
use zeroize::Zeroizing;

use super::{Key, VaultError};

const FILE: &str = "vault.tpm";
const MAGIC: &[u8; 10] = b"NAPAS-TPM1";
const ID: usize = 16;
/// Wrong PIN: the Platform Crypto Provider reports NTE_PERM; raw TPM_E_AUTHFAIL forms too.
const AUTH_FAIL: [i32; 3] = [0x8009_0010_u32 as i32, 0x8028_008E_u32 as i32, 0x8028_098E_u32 as i32];
/// NTE_AUTHENTICATION_IGNORED / TPM_E_PCP_AUTHENTICATION_IGNORED: after a wrong PIN the provider
/// refuses every PIN use (unlock and creating a new PIN key) for a while to spare the TPM's
/// lockout counter. Not a wrong PIN: the attempt was never checked.
const THROTTLED: [i32; 2] = [0x8009_0031_u32 as i32, 0x8029_0409_u32 as i32];
/// TPM 2.0 dictionary-attack lockout.
const LOCKOUT: i32 = 0x8028_0921_u32 as i32;

pub fn has_pin(profile: &Path) -> bool {
    profile.join(FILE).is_file()
}

/// Wraps the open vault's DEK under a new TPM key guarded by `pin`; replaces any previous one.
pub fn enable_pin(profile: &Path, key: &Key, pin: &str) -> Result<(), VaultError> {
    disable_pin(profile)?;
    let mut id = [0; ID];
    getrandom::fill(&mut id).map_err(io::Error::other)?;
    let name = key_name(&id);
    let provider = Handle::provider()?;
    let mut handle = 0;
    check(unsafe { NCryptCreatePersistedKey(provider.0, &mut handle, BCRYPT_RSA_ALGORITHM, name.as_ptr(), 0, NCRYPT_OVERWRITE_KEY_FLAG) })?;
    let created = Handle(handle);
    let bits = 2048u32.to_le_bytes();
    check(unsafe { NCryptSetProperty(created.0, NCRYPT_LENGTH_PROPERTY, bits.as_ptr(), 4, 0) })?;
    set_pin(&created, pin)?;
    // A half-made persisted key would stay in the TPM store forever: delete it.
    if let Err(error) = check(unsafe { NCryptFinalizeKey(created.0, NCRYPT_SILENT_FLAG) }) {
        let _ = created.delete();
        return Err(error);
    }
    let padding = oaep();
    let mut wrapped = vec![0; 256];
    let mut length = 0;
    let encrypted = check(unsafe {
        NCryptEncrypt(
            created.0,
            key.0.as_ptr(),
            32,
            (&padding as *const BCRYPT_OAEP_PADDING_INFO).cast(),
            wrapped.as_mut_ptr(),
            wrapped.len() as u32,
            &mut length,
            NCRYPT_PAD_OAEP_FLAG | NCRYPT_SILENT_FLAG,
        )
    });
    if let Err(error) = encrypted {
        let _ = created.delete();
        return Err(error);
    }
    wrapped.truncate(length as usize);
    crate::storage::persist(&profile.join(FILE), &[MAGIC, &id, &wrapped]).map_err(|error| {
        let _ = created.delete();
        VaultError::from(error)
    })
}

/// Opens the vault with the PIN. `WrongPassword` for a wrong PIN; a TPM lockout is reported.
pub fn unlock_pin(profile: &Path, pin: &str) -> Result<Key, VaultError> {
    let bytes = std::fs::read(profile.join(FILE))?;
    let rest = bytes.strip_prefix(MAGIC.as_slice()).filter(|rest| rest.len() > ID).ok_or(VaultError::Corrupt)?;
    let (id, wrapped) = rest.split_at(ID);
    let provider = Handle::provider()?;
    let mut handle = 0;
    check(unsafe { NCryptOpenKey(provider.0, &mut handle, key_name(id).as_ptr(), 0, NCRYPT_SILENT_FLAG) })?;
    let opened = Handle(handle);
    set_pin(&opened, pin)?;
    let padding = oaep();
    let mut dek = Zeroizing::new([0; 32]);
    let mut length = 0;
    check(unsafe {
        NCryptDecrypt(
            opened.0,
            wrapped.as_ptr(),
            wrapped.len() as u32,
            (&padding as *const BCRYPT_OAEP_PADDING_INFO).cast(),
            dek.as_mut_ptr(),
            32,
            &mut length,
            NCRYPT_PAD_OAEP_FLAG | NCRYPT_SILENT_FLAG,
        )
    })?;
    if length != 32 {
        return Err(VaultError::Corrupt);
    }
    Ok(Key(dek, profile.to_path_buf()))
}

/// Removes the PIN: deletes the TPM key and `vault.tpm`. The password still opens the vault.
pub fn disable_pin(profile: &Path) -> Result<(), VaultError> {
    let path = profile.join(FILE);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    // A corrupt file has no key to delete; otherwise the TPM key must go before the file,
    // so a failure leaves the PIN still on (and retryable), never a key with no file.
    if let Some(id) = bytes.strip_prefix(MAGIC.as_slice()).and_then(|rest| rest.get(..ID)) {
        let provider = Handle::provider()?;
        let mut handle = 0;
        match unsafe { NCryptOpenKey(provider.0, &mut handle, key_name(id).as_ptr(), 0, NCRYPT_SILENT_FLAG) } {
            0 => Handle(handle).delete()?,
            NTE_BAD_KEYSET => {}
            status => check(status)?,
        }
    }
    std::fs::remove_file(path)?;
    Ok(())
}

fn key_name(id: &[u8]) -> Vec<u16> {
    let hex: String = id.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("Napas-Vault-{hex}").encode_utf16().chain([0]).collect()
}

fn oaep() -> BCRYPT_OAEP_PADDING_INFO {
    BCRYPT_OAEP_PADDING_INFO { pszAlgId: BCRYPT_SHA256_ALGORITHM, pbLabel: null_mut(), cbLabel: 0 }
}

fn set_pin(key: &Handle, pin: &str) -> Result<(), VaultError> {
    let wide = Zeroizing::new(pin.encode_utf16().chain([0]).collect::<Vec<u16>>());
    let bytes = (wide.len() * 2) as u32;
    check(unsafe { NCryptSetProperty(key.0, NCRYPT_PIN_PROPERTY, wide.as_ptr().cast(), bytes, NCRYPT_SILENT_FLAG) })
}

fn check(status: i32) -> Result<(), VaultError> {
    match status {
        0 => Ok(()),
        status if AUTH_FAIL.contains(&status) => Err(VaultError::WrongPassword),
        status if THROTTLED.contains(&status) => {
            Err(VaultError::Io(io::Error::other("TPM временно не принимает PIN после неверного ввода: подождите несколько минут или войдите паролем")))
        }
        LOCKOUT => Err(VaultError::Io(io::Error::other("TPM заблокирован после неверных PIN: войдите паролем"))),
        status => Err(VaultError::Io(io::Error::other(format!("TPM: ошибка 0x{:08X}", status as u32)))),
    }
}

struct Handle(usize);

impl Handle {
    fn provider() -> Result<Self, VaultError> {
        let mut handle = 0;
        check(unsafe { NCryptOpenStorageProvider(&mut handle, MS_PLATFORM_CRYPTO_PROVIDER, 0) })
            .map_err(|_| VaultError::Io(io::Error::other("TPM недоступен на этом ПК")))?;
        Ok(Self(handle))
    }

    /// Deletes the persisted key. NCryptDeleteKey frees the handle only when it succeeds;
    /// on failure `Drop` still frees it.
    fn delete(self) -> Result<(), VaultError> {
        check(unsafe { NCryptDeleteKey(self.0, NCRYPT_SILENT_FLAG) })?;
        std::mem::forget(self);
        Ok(())
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { NCryptFreeObject(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uses the real TPM and spends one failed attempt of its lockout counter, so it runs only
    /// on request: `cargo test -p napas-core tpm -- --ignored`.
    #[test]
    #[ignore]
    fn pin_unlocks_the_same_key_and_wrong_pin_fails() {
        if Handle::provider().is_err() {
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let key = Key(Zeroizing::new([9; 32]), directory.path().to_path_buf());
        if let Err(error) = enable_pin(directory.path(), &key, "482916") {
            panic!("enable_pin: {error}");
        }
        assert!(has_pin(directory.path()));
        let wrong = unlock_pin(directory.path(), "000000");
        assert!(matches!(wrong, Err(VaultError::WrongPassword)), "{:?}", wrong.err());
        assert_eq!(*unlock_pin(directory.path(), "482916").unwrap().0, [9; 32]);
        disable_pin(directory.path()).unwrap();
        assert!(!has_pin(directory.path()));
    }
}

#[cfg(test)]
mod status_tests {
    use super::{VaultError, check};

    #[test]
    fn throttling_is_not_a_wrong_pin() {
        assert!(matches!(check(0x8009_0010_u32 as i32), Err(VaultError::WrongPassword)));
        for status in [0x8009_0031_u32, 0x8029_0409] {
            let Err(VaultError::Io(error)) = check(status as i32) else { panic!("{status:X}") };
            assert!(error.to_string().contains("подождите"));
        }
    }
}

//! What an open, a locked and a lost vault allow, in its own process (the key is process-wide).

use std::fs;

use napas_core::{
    personas::Registry,
    vault::{self, VaultError},
};

#[test]
fn a_lock_or_a_lost_file_never_falls_back() {
    let directory = tempfile::tempdir().unwrap();
    let profile = directory.path();
    let password = b"kapusta tramvaj oblako 47 vilka";
    let token = profile.join("spotify.token");

    // No vault in this process: the OS keyring, and the default list whatever the folders.
    assert_eq!(vault::secret_file(Some(&token)).unwrap(), None);
    fs::create_dir_all(profile.join("personas/a1")).unwrap();
    assert_eq!(Registry::load(profile).unwrap(), Registry::default());
    // Plaintext data from before the vault does not stop a new one.
    fs::write(profile.join("messages.sqlite3"), b"SQLite format 3\0").unwrap();
    fs::write(profile.join("personas.json"), b"{}").unwrap();
    assert!(!vault::missing(profile));
    fs::remove_file(profile.join("personas.json")).unwrap();

    vault::create(profile, password).unwrap().activate();
    assert_eq!(vault::secret_file(Some(&token)).unwrap(), Some(token.as_path()));
    vault::save_secret(&token, b"token").unwrap();

    // A lost list beside Persona folders is an error; one Persona that never saved a list is not.
    assert!(Registry::load(profile).is_err());
    fs::remove_dir(profile.join("personas/a1")).unwrap();
    assert_eq!(Registry::load(profile).unwrap(), Registry::default());
    fs::remove_dir(profile.join("personas")).unwrap();
    assert_eq!(Registry::load(profile).unwrap(), Registry::default());

    vault::deactivate();
    assert!(vault::secret_file(Some(&token)).is_err());
    assert_eq!(vault::secret_file(None).unwrap(), None);

    // `vault.bin` is lost: nothing new is made beside data it alone opens.
    assert!(!vault::missing(profile));
    fs::rename(profile.join("vault.bin"), profile.join("moved")).unwrap();
    assert!(vault::missing(profile));
    assert!(matches!(vault::create(profile, password), Err(VaultError::Missing)));
    assert!(!vault::exists(profile));
    fs::rename(profile.join("moved"), profile.join("vault.bin")).unwrap();
    vault::unlock(profile, password).unwrap();
}

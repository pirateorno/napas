//! End to end in its own process (the vault key is process-wide): an unlocked vault leaves
//! no plaintext in the profile's database, WAL or media cache, and a locked one cannot read them.

use std::{fs, io::Read, path::Path};

use napas_core::{
    model::{EntityId, ServiceId},
    storage::{Draft, StorageEngine},
    vault,
};

const SECRET: &str = "секретная встреча у моста";

fn leaks(directory: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![directory.to_path_buf()];
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            stack.extend(fs::read_dir(&path).unwrap().map(|entry| entry.unwrap().path()));
        } else {
            let bytes = fs::read(&path).unwrap();
            if bytes.windows(SECRET.len()).any(|window| window == SECRET.as_bytes())
                || bytes.starts_with(b"SQLite format 3")
            {
                found.push(path.display().to_string());
            }
        }
    }
    found
}

#[test]
fn unlocked_profile_is_encrypted_on_disk() {
    let directory = tempfile::tempdir().unwrap();
    let profile = directory.path();
    let password = b"kapusta tramvaj oblako 47 vilka";
    vault::create(profile, password).unwrap().activate();
    // A plaintext file planted in an encrypted profile is refused, not read.
    assert!(vault::unseal(b"{\"active\":\"main\"}".to_vec()).is_err());

    let mut engine = StorageEngine::open(profile, 1 << 20).unwrap();
    let draft = Draft {
        channel: EntityId { service: ServiceId("telegram".into()), remote: "1".into() },
        body: SECRET.into(),
        updated_at_ms: 1,
        synced: true,
    };
    engine.save_draft(&draft).unwrap();
    engine.media().put(7, SECRET.as_bytes()).unwrap();
    let mut cached = String::new();
    engine.media().get(7).unwrap().unwrap().read_to_string(&mut cached).unwrap();
    assert_eq!(cached, SECRET);
    assert_eq!(engine.drafts(&ServiceId("telegram".into())).unwrap()[0].body, SECRET);

    // While open (WAL not yet checkpointed) and after closing, nothing readable on disk.
    assert_eq!(leaks(profile), Vec::<String>::new());
    drop(engine);
    assert_eq!(leaks(profile), Vec::<String>::new());

    // Locked: the keys are gone and nothing falls back to plaintext.
    vault::deactivate();
    assert!(vault::seal(b"x").is_err());
    assert!(vault::unseal(b"plain".to_vec()).is_err());
    assert!(StorageEngine::open(profile, 1 << 20).is_err());
    // Another vault is refused after the lock; the same password reads everything back.
    let other = tempfile::tempdir().unwrap();
    assert!(!vault::create(other.path(), b"another long password 123").unwrap().matches_active());
    let key = vault::unlock(profile, password).unwrap();
    assert!(key.matches_active());
    key.activate();
    let engine = StorageEngine::open(profile, 1 << 20).unwrap();
    assert_eq!(engine.drafts(&ServiceId("telegram".into())).unwrap()[0].body, SECRET);
}

//! The archive with an open vault, in its own process (the vault key is process-wide).

use std::{
    fs,
    path::{Path, PathBuf},
};

use napas_core::{storage::StorageEngine, vault};

const CHUNK: usize = 64 * 1024;
/// A chunk on disk: prefix, nonce and tag around 64 KiB.
const STORED: usize = CHUNK + 10 + 24 + 16;

fn path(profile: &Path, blob: &str) -> PathBuf {
    profile.join("archive_blobs").join(&blob[..2]).join(&blob[2..4]).join(blob)
}

#[test]
fn archive_is_sealed_and_refuses_every_tampering() {
    let directory = tempfile::tempdir().unwrap();
    let profile = directory.path();
    let password = b"kapusta tramvaj oblako 47 vilka";
    vault::create(profile, password).unwrap().activate();
    let engine = StorageEngine::open(profile, 1 << 20).unwrap();
    let data = |length: usize| (0..length).map(|at| (at / 7 + at / CHUNK) as u8).collect::<Vec<_>>();

    for length in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK, 2 * CHUNK + 1] {
        let before = engine.archive_size().unwrap();
        let blob = engine.archive_put("file", false, &data(length), "board").unwrap();
        assert_eq!(engine.archive_get(&blob).unwrap(), data(length), "{length}");
        let stored = fs::metadata(path(profile, &blob)).unwrap().len();
        assert_eq!(engine.archive_size().unwrap() - before, stored, "{length}");
    }

    let plain = data(3 * CHUNK);
    let blob = engine.archive_put("secret-name.jpg", true, &plain, "board").unwrap();
    let file = path(profile, &blob);
    let good = fs::read(&file).unwrap();
    assert_eq!(good.len(), 3 * STORED);
    assert!(!good.windows(64).any(|part| part == &plain[..64]));
    for name in ["archive.sqlite3", "archive.sqlite3-wal"] {
        let index = fs::read(profile.join(name)).unwrap_or_default();
        assert!(!index.windows(11).any(|part| part == b"secret-name"), "{name}");
    }

    let other = engine.archive_put("other", false, &data(3 * CHUNK - 1), "board").unwrap();
    let foreign = fs::read(path(profile, &other)).unwrap();
    let (first, rest) = good.split_at(STORED);
    let (second, third) = rest.split_at(STORED);
    let mut flipped = good.clone();
    flipped[STORED + 100] ^= 1;
    for (attack, bytes) in [
        ("bit flipped", flipped),
        ("cut inside a chunk", good[..good.len() - 1].to_vec()),
        ("cut at a chunk border", good[..2 * STORED].to_vec()),
        ("emptied", Vec::new()),
        ("chunks swapped", [second, first, third].concat()),
        ("chunk repeated", [first, first, third].concat()),
        ("chunk added", [&good[..], third].concat()),
        ("byte added", [&good[..], b"x"].concat()),
        ("chunk of another blob", [&foreign[..STORED], second, third].concat()),
        ("another blob", foreign.clone()),
        ("plaintext", plain.clone()),
    ] {
        fs::write(&file, bytes).unwrap();
        let error = engine.archive_get(&blob).expect_err(attack).to_string();
        // Stopped by the encryption itself, before the final check of the contents.
        assert!(!error.contains("не совпадает"), "{attack}: {error}");
    }
    fs::write(&file, &good).unwrap();
    assert_eq!(engine.archive_get(&blob).unwrap(), plain);

    // The same name in another Persona's folder is another place.
    let persona = profile.join("personas").join("a1");
    let neighbour = StorageEngine::open(&persona, 1 << 20).unwrap();
    let copy = path(&persona, &blob);
    fs::create_dir_all(copy.parent().unwrap()).unwrap();
    fs::write(&copy, &good).unwrap();
    assert!(neighbour.archive_get(&blob).is_err());

    // Locked: an engine left open neither reads nor writes.
    vault::deactivate();
    assert!(engine.archive_get(&blob).is_err());
    assert!(engine.archive_put("late", false, b"late", "board").is_err());
    assert!(engine.archive_size().is_err());
    vault::unlock(profile, password).unwrap().activate();
    assert_eq!(engine.archive_get(&blob).unwrap(), plain);
}

//! Optional entries of the message menu and the side own messages are on, kept as words in a plain file next to `skin`.

use std::sync::atomic::{AtomicU8, Ordering};

pub(crate) const TRANSLATE: u8 = 1;
pub(crate) const REMIND: u8 = 2;
pub(crate) const DEBUG: u8 = 4;
/// Own Telegram messages on the right, not on the left with the rest.
pub(crate) const OWN_RIGHT: u8 = 8;
const LOADED: u8 = 0x80;
const WORDS: [(&str, u8); 4] = [("translate", TRANSLATE), ("remind", REMIND), ("debug", DEBUG), ("own-right", OWN_RIGHT)];

static PREFS: AtomicU8 = AtomicU8::new(0);

fn parse(text: &str) -> u8 {
    text.split_whitespace().filter_map(|word| WORDS.iter().find(|(name, _)| *name == word)).fold(0, |all, (_, bit)| all | bit)
}

fn words(prefs: u8) -> String {
    WORDS.iter().filter(|(_, bit)| prefs & bit != 0).map(|(name, _)| *name).collect::<Vec<_>>().join(" ")
}

fn file() -> Option<std::path::PathBuf> {
    crate::chat_worker::profile().parent().map(|root| root.join("message_menu"))
}

fn load() -> u8 {
    let prefs = PREFS.load(Ordering::Relaxed);
    if prefs & LOADED != 0 {
        return prefs;
    }
    let saved = if cfg!(test) { None } else { file().and_then(|path| std::fs::read_to_string(path).ok()) };
    let prefs = saved.map_or(TRANSLATE, |text| parse(&text)) | LOADED;
    PREFS.store(prefs, Ordering::Relaxed);
    prefs
}

pub(crate) fn on(pref: u8) -> bool {
    load() & pref != 0
}

pub(crate) fn set(pref: u8, on: bool) {
    let prefs = if on { load() | pref } else { load() & !pref };
    PREFS.store(prefs, Ordering::Relaxed);
    if let Some(path) = file() {
        let _ = std::fs::write(path, words(prefs));
    }
}

#[cfg(test)]
#[test]
fn prefs_survive_the_file_and_ignore_unknown_words() {
    for prefs in 0..16 {
        assert_eq!(parse(&words(prefs)), prefs);
    }
    assert_eq!(parse("debug future"), DEBUG);
}

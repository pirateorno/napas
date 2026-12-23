//! Napas on a made-up Telegram account, for looking at a screen and taking pictures of it.
//! The profile is `target/stage`, made anew at every start, and nothing reaches the internet; the real profile is not
//! touched. The window stays hidden unless `--show` is given. How to drive it: AGENTS.md, section 4.
#[cfg(feature = "telegram")]
#[path = "../../../services/napas-telegram/tests/fake/mod.rs"]
mod fake;

/// A chat fit to be shown to people, in place of the test fixture's one-of-everything history.
#[cfg(feature = "telegram")]
fn furnish(fake: &fake::Fake) {
    use fake::*;
    let now = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap().as_secs() as i32;
    let message = |id: i32, from: i64, peer: T, ago: i32, text: &str, reaction: Option<&str>| {
        // `from_id`, and `out` and `reactions` when present.
        let flags = 1 << 8 | i32::from(from == ME) << 1 | i32::from(reaction.is_some()) << 20;
        let row = t(0x7600b9d3).i(flags).i(0).i(id).t(person(from)).t(peer).i(now - ago * 60).s(text);
        match reaction {
            Some(emoji) => row.t(t(0x0a339f0b).i(0).v([t(0xa3d1cb80).i(0).t(t(0x1b2286b8).s(emoji)).i(1)])),
            None => row,
        }
    };
    let chat = [
        (FRIEND, 24, "hey! how is the messenger going?", None),
        (ME, 23, "pretty good, Telegram already works", Some("🔥")),
        (ME, 23, "chats, folders, reactions, voice messages, polls", None),
        (FRIEND, 21, "nice, is it another Electron app?", None),
        (ME, 20, "nope, pure Rust, the whole UI is drawn with Makepad", Some("❤")),
        (FRIEND, 18, "so the glass is a real shader and not a picture?", None),
        (ME, 17, "yep, the panels blur the wallpaper behind them on the GPU", None),
        (FRIEND, 15, "looks really clean, love the glass", Some("👍")),
        (ME, 14, "there are also retro and Windows 7 styles 😄", None),
        (FRIEND, 12, "haha ok, now I want to try it. send me a build when it's ready!", None),
    ];
    let row = |n: usize| {
        let (from, ago, text, reaction) = chat[n];
        message(101 + n as i32, from, person(FRIEND), ago, text, reaction)
    };
    let last = 100 + chat.len() as i32;
    fake.answer("messages.getHistory", messages((0..chat.len()).rev().map(row).collect()));
    let group = || t(0x36c6019a).l(GROUP);
    let dialog = |peer: T, unread: i32| {
        t(0xfc89f7f3).i(0).t(peer).i(last).i(last).i(last).i(unread).i(0).i(0).i(0).t(notify(0))
    };
    let dialogs = t(0x15ba6c40)
        .v([dialog(person(FRIEND), 0), dialog(group(), 2), dialog(channel(NEWS), 1), dialog(channel(FORUM), 0)])
        .v([
            row(chat.len() - 1),
            message(last, FRIEND, group(), 31, "see you at seven", None),
            message(last, FRIEND, channel(NEWS), 48, "Version 0.3.1 is out", None),
            message(last, FRIEND, channel(FORUM), 95, "thanks, that helped!", None),
        ]);
    fake.answer("messages.getDialogs", dialogs.v(chats()).v(users()));
    fake.answer("messages.getAllDrafts", updates(vec![]));
    fake.answer("messages.search", messages(vec![]));
}

#[cfg(feature = "telegram")]
fn main() {
    const PASSWORD: &str = "stage";
    // Not a temporary folder: the window's exit ends the process before one would be deleted.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/stage");
    if root.exists() {
        std::fs::remove_dir_all(&root).unwrap();
    }
    // One level down, as in a real install: the theme is saved next to the profile.
    let profile = root.join("local-chat");
    std::fs::create_dir_all(&profile).unwrap();
    let profile = std::fs::canonicalize(profile).unwrap();
    let fake = fake::Fake::start();
    furnish(&fake);
    let account = profile.join("telegram");
    fake.sign_in(&account);

    // An open vault refuses plain files, so the session is sealed the way Napas seals it.
    let vault = napas_core::vault::create(&profile, PASSWORD.as_bytes()).unwrap();
    vault.activate();
    let session = account.join("telegram.session");
    let sealed = napas_core::vault::seal(&session, &std::fs::read(&session).unwrap()).unwrap();
    std::fs::write(&session, sealed).unwrap();
    napas_core::vault::deactivate();

    let mut settings = vec![
        ("NAPAS_PROFILE_DIR", profile.to_str().unwrap()),
        ("NAPAS_TG_API_ID", "1"),
        ("NAPAS_TG_API_HASH", "00000000000000000000000000000000"),
        ("MAKEPAD_REMOTE", "1"),
        ("MAKEPAD_MUTE", "1"),
    ];
    if !std::env::args().any(|arg| arg == "--show") {
        settings.push(("MAKEPAD_HIDE_WINDOWS", "1"));
    }
    for (name, value) in settings {
        // SAFETY: the only other thread is the fake server's accept loop, which reads no variables.
        unsafe { std::env::set_var(name, value) };
    }
    eprintln!("[stage] password: {PASSWORD}");
    napas_client::run_stage();
}

#[cfg(not(feature = "telegram"))]
fn main() {}

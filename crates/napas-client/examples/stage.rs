//! Napas on a made-up Telegram account, for looking at a screen and taking pictures of it.
//! The profile is `target/stage`, made anew at every start, and nothing reaches the internet; the real profile is not
//! touched. The window stays hidden unless `--show` is given. `--board` furnishes the
//! chat and the watched friend for «Доска», `--board-big N` starts with a board of N cards.
//! How to drive it: AGENTS.md, section 4.
#[cfg(feature = "telegram")]
#[path = "../../../services/napas-telegram/tests/fake/mod.rs"]
mod fake;

/// A chat fit to be shown to people, in place of the test fixture's one-of-everything history.
#[cfg(feature = "telegram")]
fn furnish(fake: &fake::Fake, board: bool) {
    use fake::*;
    let now = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap().as_secs() as i32;
    let message = |id: i32, from: i64, peer: T, ago: i32, text: &str, reaction: Option<&str>| {
        // `from_id`, and `out` and `reactions` when present.
        let flags = 1 << 8 | i32::from(from == ME) << 1 | i32::from(reaction.is_some()) << 20;
        // The fake dates what is sent 13 minutes back (`raw_message`): the chat must end before that.
        let row = t(0x7600b9d3).i(flags).i(0).i(id).t(person(from)).t(peer).i(now - (ago + 4) * 60).s(text);
        match reaction {
            Some(emoji) => {
                let premium = emoji == "custom";
                let reaction = if premium { t(0x8935fc73).l(913) } else { t(0x1b2286b8).s(emoji) };
                let mut results = vec![t(0xa3d1cb80).i(0).t(reaction).i(1)];
                if premium {
                    results.push(t(0xa3d1cb80).i(0).t(t(0x1b2286b8).s("👍")).i(2));
                }
                row.t(t(0x0a339f0b).i(0).v(results))
            }
            None => row,
        }
    };
    // The picture of the premium emoji, and of any other file.
    let face = image::RgbaImage::from_fn(100, 100, |x, y| {
        let far = (x as f32 - 50.0).hypot(y as f32 - 50.0);
        image::Rgba(if far > 48.0 { [0; 4] } else if far > 30.0 { [255, 200, 40, 255] } else { [220, 60, 160, 255] })
    });
    let mut webp = std::io::Cursor::new(Vec::new());
    face.write_to(&mut webp, image::ImageFormat::WebP).unwrap();
    fake.answer("upload.getFile", t(0x096a18d5).t(t(0x007efe0e)).i(0).b(webp.get_ref()));
    let scam: &[(i64, i32, &str, Option<&str>)] = &[
        (FRIEND, 24, "Привіт! Продаю телефон, майже новий", None),
        (ME, 22, "привіт, скільки?", None),
        (FRIEND, 21, "4000, але ціна тільки сьогодні", None),
        (ME, 19, "можемо зустрітись? я б подивився", None),
        (FRIEND, 16, "Не вийде, я в іншому місті. Скинь передоплату на картку", None),
    ];
    let talk: &[(i64, i32, &str, Option<&str>)] = &[
        (FRIEND, 24, "hey! how is the messenger going?", None),
        (ME, 23, "pretty good, Telegram already works", Some("🔥")),
        (ME, 23, "chats, folders, reactions, voice messages, polls", None),
        (FRIEND, 21, "nice, is it another Electron app?", None),
        (ME, 20, "nope, pure Rust, the whole UI is drawn with Makepad", Some("❤")),
        (FRIEND, 18, "so the glass is a real shader and not a picture?", None),
        (ME, 17, "yep, the panels blur the wallpaper behind them on the GPU", None),
        (FRIEND, 15, "looks really clean, love the glass", Some("custom")),
        (ME, 14, "there are also retro and Windows 7 styles 😄", None),
        (FRIEND, 12, "haha ok, now I want to try it. send me a build when it's ready!", None),
    ];
    let chat = if board { scam } else { talk };
    let row = |n: usize| {
        let (from, ago, text, reaction) = chat[n];
        message(101 + n as i32, from, person(FRIEND), ago, text, reaction)
    };
    let last = 100 + chat.len() as i32;
    let mut history: Vec<T> = (0..chat.len()).rev().map(row).collect();
    if board {
        // `from_id` and `fwd_from`: the friend forwards a post of the news channel.
        let post = t(0x4e4df4bb).i(1).t(channel(NEWS)).i(now - 90 * 60);
        let forwarded = t(0x7600b9d3).i(1 << 8 | 1 << 2).i(0).i(100).t(person(FRIEND)).t(person(FRIEND)).t(post);
        history.push(forwarded.i(now - 25 * 60).s("Розпродаж телефонів, тільки сьогодні"));
    }
    fake.answer("messages.getHistory", messages(history));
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

/// Made-up map tiles, so that the location form needs no internet: a checkerboard with a border.
#[cfg(feature = "telegram")]
fn map_server() -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0; 2048];
            let read = stream.read(&mut request).unwrap_or(0);
            let head = String::from_utf8_lossy(&request[..read]).into_owned();
            let path = head.split_whitespace().nth(1).unwrap_or("").trim_end_matches(".png").to_owned();
            let numbers: Vec<u32> = path.split('/').filter_map(|part| part.parse().ok()).collect();
            let [z, x, y] = numbers[..] else { continue };
            let base = if (x + y) % 2 == 0 { [214, 226, 201] } else { [186, 211, 223] };
            let tile = image::RgbImage::from_fn(256, 256, |px, py| {
                let border = px == 0 || py == 0;
                let road = (px + z * 20) % 128 < 6 || (py + z * 20) % 128 < 6;
                image::Rgb(if border { [90, 90, 90] } else if road { [255, 250, 235] } else { base })
            });
            let mut png = std::io::Cursor::new(Vec::new());
            tile.write_to(&mut png, image::ImageFormat::Png).unwrap();
            let png = png.into_inner();
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", png.len());
            let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&png));
        }
    });
    address
}

/// Two weeks of evenings online for the friend, whom Napas watches.
#[cfg(feature = "telegram")]
fn watch_friend(profile: &std::path::Path) {
    let id = |id: i64| napas_core::model::EntityId {
        service: napas_core::model::ServiceId("telegram".into()),
        remote: id.to_string(),
    };
    let friend = id(fake::FRIEND);
    let folder = profile.join("telegram/accounts").join(fake::ME.to_string());
    let mut store = napas_core::storage::StorageEngine::open(&folder, 64 * 1024 * 1024).unwrap();
    store.set_presence_watched(&friend, true).unwrap();
    // Napas was off one night and the friend changed the name since.
    let now = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64;
    let hour = 3_600_000;
    for (ago, kind) in [(14 * 24, "start"), (60, "stop"), (47, "start")] {
        store.log_event(&friend.service, now - ago * hour, kind, None, "").unwrap();
    }
    store.record_profile(&friend, "name", "Phone Shop", now - 80 * hour).unwrap();
    store.record_profile(&friend, "name", "Nika", now - 30 * hour).unwrap();
    store.log_typing(&friend, &friend, now - 26 * hour).unwrap();
    let today = jiff::ZonedDateTime::now().start_of_day().unwrap().timestamp().as_second();
    for day in 1..14_i64 {
        let shift = day * 37 % 50 * 60;
        for (from, to) in [(9 * 3600 + shift, 9 * 3600 + shift + 1500), (18 * 3600 + shift, 22 * 3600 + shift)] {
            store.presence_online(&friend, today - day * 86_400 + from).unwrap();
            store.presence_offline(&friend, today - day * 86_400 + to).unwrap();
        }
    }
}

/// Edits or deletes the friend's last message as Telegram would, once `target/stage/edit` or
/// `target/stage/delete` appears. `album` makes it send five tall photos and a keyboard; `video`, an
/// mp4 put there whole, a video without a picture; `files`, posts with files, comments and a photo
/// that cannot be downloaded in the channel. The file is removed when that is done.
#[cfg(feature = "telegram")]
fn change_on_request(fake: fake::Fake, root: std::path::PathBuf) {
    use fake::*;
    // The addresses are the examples of RFC 2606 and EIP-55.
    const EDITED: &str = "Скинь передоплату: https://shop.example.com/pay або \
        0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed, питання на seller@example.com";
    let sent = now() - 16 * 60;
    let part = |bytes: &[u8]| t(0x096a18d5).t(t(0x007efe0e)).i(0).b(bytes);
    // `from_id` and the fields in `bits`, which follow the text.
    let row = |id: i32, bits: i32, text: &str, tail: T| {
        t(0x7600b9d3).i(1 << 8 | bits).i(0).i(id).t(person(FRIEND)).t(person(FRIEND)).i(now()).s(text).t(tail)
    };
    std::thread::spawn(move || {
        let (mut pts, mut channel_pts) = (1, 1);
        loop {
            std::thread::sleep(std::time::Duration::from_millis(50));
            if std::fs::remove_file(root.join("album")).is_ok() {
                // A white frame along the edge: a cropped photo loses it.
                let tall = image::RgbImage::from_fn(360, 640, |x, y| {
                    let edge = x < 12 || y < 12 || x >= 348 || y >= 628;
                    image::Rgb(if edge { [255; 3] } else { [(x / 2) as u8, (y / 3) as u8, 150] })
                });
                let mut jpeg = std::io::Cursor::new(Vec::new());
                tall.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
                fake.answer("upload.getFile", part(jpeg.get_ref()));
                let album: Vec<T> = (0..5)
                    .map(|n| row(120 + n as i32, 1 << 9 | 1 << 17, "", t(0xe216eb63).i(1).t(photo(930 + n)).l(77)))
                    .collect();
                fake.answer("messages.getMessages", messages(album.clone()));
                for picture in album {
                    pts += 1;
                    fake.push(t(0x1f2b0afd).t(picture).i(pts).i(1));
                }
                let key = |text: &str| t(0x2f67a72f).i(0).s(text).t(t(0xc9dd90e9));
                let keys = t(0x85dd99d1).i(1).v([t(0x77608b83).v(["1 🚀", "2", "3", "4", "5"].map(key))]);
                pts += 1;
                fake.push(t(0x1f2b0afd).t(row(126, 1 << 6, "pick one", keys)).i(pts).i(1));
            }
            if std::fs::remove_file(root.join("files")).is_ok() {
                // `media`, `grouped_id` and `replies` of a channel post.
                let post = |id: i32, text: &str, media: Option<T>, group: bool, comments: Option<i32>| {
                    let bits = (media.is_some() as i32) << 9 | (group as i32) << 17 | (comments.is_some() as i32) << 23;
                    let row = t(0x7600b9d3).i(1 << 8 | 1 << 14 | bits).i(0).i(id).t(person(FRIEND)).t(channel(NEWS)).i(now()).s(text);
                    let row = row.t(media.unwrap_or_default());
                    let row = row.t(comments.map_or_else(T::default, |n| t(0x83d60fc2).i(1).i(n).i(0).l(77)));
                    if group { row.l(78) } else { row }
                };
                let file = |id: i64, name: &str, size: i64| {
                    t(0x52d8ccd9).i(1).t(document(id, "application/zip", size, vec![t(0x15590068).s(name)]))
                };
                let picture = post(204, "a photo that does not come", Some(t(0xe216eb63).i(1).t(photo(950))), false, Some(2));
                fake.refuse("upload.getFile", 400, "FILE_ID_INVALID");
                fake.answer("channels.getMessages", messages(vec![picture.clone()]));
                for row in [
                    post(200, "", Some(file(951, "Long_Name_-_Of_A_Desktop_Build_v1.0_windows.zip", 431_500_000)), true, Some(0)),
                    post(201, "", Some(file(952, "Long_Name_-_Of_A_Desktop_Build_v1.0_android.apk", 143_200_000)), true, None),
                    post(202, "for phones", None, false, Some(0)),
                    post(203, "for desktops", None, false, Some(3)),
                    picture,
                ] {
                    channel_pts += 1;
                    fake.push(t(0x62ba04d9).t(row).i(channel_pts).i(1));
                }
            }
            if let Ok(film) = std::fs::read(root.join("video")) {
                std::fs::remove_file(root.join("video")).unwrap();
                fake.answer("upload.getFile", part(&film));
                let size = t(0x43c57c48).i(0).d(8.0).i(640).i(360);
                let media = t(0x52d8ccd9).i(1).t(document(940, "video/mp4", film.len() as i64, vec![size]));
                let film = row(127, 1 << 9, "", media);
                fake.answer("messages.getMessages", messages(vec![film.clone()]));
                pts += 1;
                fake.push(t(0x1f2b0afd).t(film).i(pts).i(1));
            }
            for name in ["edit", "delete"] {
                if std::fs::remove_file(root.join(name)).is_err() {
                    continue; // not asked for
                }
                let update = if name == "edit" {
                    // `from_id` and `edit_date`.
                    let row = t(0x7600b9d3).i(1 << 8 | 1 << 15).i(0).i(105).t(person(FRIEND)).t(person(FRIEND));
                    t(0xe40370a3).t(row.i(sent).s(EDITED).i(now()))
                } else {
                    t(0xa20db0e5).t(t(0x1cb5c415).i(1).i(105))
                };
                pts += 1;
                fake.push(update.i(pts).i(1));
            }
        }
    });
}

/// A board of `count` cards, half as many links and an area for every 150 cards. The same at every
/// start, so that measurements compare. Its middle column is empty: `scripts/board_check.py` pans there.
#[cfg(feature = "telegram")]
fn big_board(count: usize) -> napas_core::board::Board {
    use napas_core::board::{Board, Card, Confidence, Content, Context, Link, Source, Zone};
    use napas_core::{entities::Kind, model::{EntityId, ServiceId}};
    const COLUMNS: usize = 40;
    let id = |remote: String| EntityId { service: ServiceId("telegram".into()), remote };
    let place = |n: usize| {
        let (column, row) = (n % COLUMNS, n / COLUMNS);
        (column as f64 * 360.0 + if column < COLUMNS / 2 { 0.0 } else { 400.0 }, row as f64 * 170.0)
    };
    let content = |n: usize| {
        let person = id((100_000 + n).to_string());
        match n % 10 {
            0 => Content::Person { name: format!("Человек {n}"), about: "выдуман".into(), source: Source::new(&person, None) },
            1..=3 => Content::Note { text: format!("Заметка {n}. ") + &"Проверить ещё раз. ".repeat(n % 7) },
            4 if n % 20 == 4 => Content::Entity { kind: Kind::Email, value: format!("user{n}@example.com"), about: String::new() },
            4 => Content::Entity { kind: Kind::Domain, value: format!("site{n}.example.com"), about: String::new() },
            _ => Content::Message {
                chat: "Выдуманный чат".into(),
                author: format!("Человек {}", n % 50),
                text: format!("Сообщение {n}. ") + &"Выдуманный текст для проверки. ".repeat(1 + n % 9),
                sent_at_ms: 1_750_000_000_000 + n as i64 * 60_000,
                deleted: n % 30 == 5,
                source: Source::new(&person, Some(&id(format!("message:{}", 10_000 + n)))),
                context: Context::default(),
                snapshot: None,
            },
        }
    };
    let card = |n: usize| {
        let (x, y) = place(n);
        Card { id: n as u64 + 1, x, y, content: content(n), open: false, color: (n % 4) as u8, role: None, width: None, changed: false }
    };
    let link = |n: usize| {
        // Every tenth goes ten rows down, the rest to the next card.
        let (from, far) = (n * 2, n * 2 + COLUMNS * 10);
        let to = if n.is_multiple_of(10) && far < count { far } else { from + 1 };
        Link {
            from: from as u64 + 1,
            to: to as u64 + 1,
            label: if n.is_multiple_of(4) { "связь".into() } else { String::new() },
            arrow: n.is_multiple_of(2),
            confidence: [Confidence::Fact, Confidence::Likely, Confidence::Guess][n % 3],
            ..Link::default()
        }
    };
    let zone = |n: usize| {
        let (x, y) = place(n * 150);
        Zone { id: n as u64 + 1, x: x - 20.0, y: y - 40.0, width: 1360.0, height: 530.0, title: format!("Область {}", n + 1), color: (n % 4) as u8 }
    };
    Board {
        cards: (0..count).map(card).collect(),
        links: (0..count / 2).map(link).collect(),
        zones: (0..count.div_ceil(150)).map(zone).collect(),
        name: "Большая".into(),
        ..Board::default()
    }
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
    let board = std::env::args().any(|arg| arg == "--board");
    furnish(&fake, board);
    let account = profile.join("telegram");
    fake.sign_in(&account);

    // An open vault refuses plain files, so the session is sealed the way Napas seals it.
    let vault = napas_core::vault::create(&profile, PASSWORD.as_bytes()).unwrap();
    vault.activate();
    let session = account.join("telegram.session");
    let sealed = napas_core::vault::seal(&session, &std::fs::read(&session).unwrap()).unwrap();
    std::fs::write(&session, sealed).unwrap();
    if board {
        watch_friend(&profile);
    }
    let mut arguments = std::env::args().skip_while(|arg| arg != "--board-big");
    if arguments.next().is_some() {
        let count = arguments.next().and_then(|count| count.parse().ok()).expect("--board-big needs a number of cards");
        napas_core::board::save(&[big_board(count)], &profile).unwrap();
    }
    // An archive of boards: `--board-file <file.napas> <password>`.
    let mut arguments = std::env::args().skip_while(|arg| arg != "--board-file").skip(1);
    if let (Some(path), Some(password)) = (arguments.next(), arguments.next()) {
        let boards = napas_core::board_export::open(&std::fs::read(path).unwrap(), password.as_bytes()).unwrap();
        napas_core::board::save(&boards, &profile).unwrap();
    }
    napas_core::vault::deactivate();

    let map = map_server();
    let mut settings = vec![
        ("NAPAS_PROFILE_DIR", profile.to_str().unwrap()),
        ("NAPAS_TG_API_ID", "1"),
        ("NAPAS_TG_API_HASH", "00000000000000000000000000000000"),
        ("NAPAS_MAP_URL", &map),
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
    change_on_request(fake, root);
    napas_client::run_stage();
}

#[cfg(not(feature = "telegram"))]
fn main() {}

//! The whole Telegram client against the fake server: what is asked, and what comes out of the answers.
mod fake;

use std::{path::PathBuf, sync::Arc, time::Duration};

use fake::{Fake, T, t};
use grammers_tl_types as tl;
use napas_core::model::{ChatMessage, EntityId, ServiceId, UnifiedMessage};
use napas_telegram::*;

const FRIEND: &str = "2";
const BOT: &str = "3";
const GROUP: &str = "-10";
const FORUM: &str = "-1000000000020";
const NEWS: &str = "-1000000000030";

fn id(remote: &str) -> EntityId {
    EntityId { service: ServiceId("telegram".into()), remote: remote.into() }
}

fn message(number: i32) -> EntityId {
    id(&format!("message:{number}"))
}

fn draft(channel: &str, body: &str) -> ChatMessage {
    ChatMessage {
        grouped_id: None,
        voice_waveform: None,
        voice_duration: None,
        message: UnifiedMessage {
            id: message(-1),
            channel: id(channel),
            author: id("1"),
            sent_at_unix_ms: 0,
            body: body.into(),
            attachments: vec![],
        },
        reply_to: None,
        reply_preview: None,
        edited_at_ms: None,
        deleted_at_ms: None,
        has_edits: false,
        reactions: vec![],
        comments: None,
        extras: Default::default(),
    }
}

type Events = tokio::sync::broadcast::Receiver<TelegramEvent>;

/// A lost answer fails the test instead of hanging it.
fn run(test: impl Future<Output = ()>) {
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    runtime.block_on(async { tokio::time::timeout(Duration::from_secs(30), test).await.expect("no answer") });
}

/// Signs in, loads the chats (the client addresses only peers it has seen) and runs `test`.
fn with_client(test: impl AsyncFnOnce(&Fake, &TelegramClient, &mut Events)) {
    run(async {
        let profile = tempfile::tempdir().unwrap();
        let fake = Fake::start();
        fake.sign_in(profile.path());
        let session = TelegramSession::resume(profile.path(), None).await.unwrap();
        assert!(matches!(session.login_state(), LoginState::Authorized));
        let (client, mut events) = session.start().await.unwrap();
        client.load_dialogs().await.unwrap();
        test(&fake, &client, &mut events).await;
        client.shutdown().await.unwrap();
    });
}

async fn event(events: &mut Events, wanted: impl Fn(&TelegramEvent) -> bool) -> TelegramEvent {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let event = events.recv().await.unwrap();
            if wanted(&event) {
                return event;
            }
        }
    })
    .await
    .expect("the event arrives")
}

#[test]
fn chats_come_with_folders_drafts_and_people() {
    with_client(async |_, client, _| {
        let all = client.load_dialogs().await.unwrap();
        let names: Vec<_> = all.snapshot.channels.iter().map(|channel| channel.name.as_str()).collect();
        for name in ["Оля Коваль", "Группа", "Форум", "Новости", "Бот"] {
            assert!(names.contains(&name), "{name} in {names:?}");
        }
        assert!(all.bots.contains(&id(BOT)) && !all.bots.contains(&id(FRIEND)));
        assert_eq!(all.usernames[&id(FRIEND)], "olya");
        assert!(matches!(all.presence[&id(FRIEND)], UserPresence::OfflineSince(_)));
        let folders = all.folders.unwrap();
        assert_eq!(folders.iter().map(|folder| folder.title.as_str()).collect::<Vec<_>>(), ["Свои", "Работа"]);
        assert!(folders[0].included.contains(&id(FRIEND)));
        assert_eq!(all.drafts.unwrap()[0].channel, id(FRIEND));
        assert!(all.states[&id(NEWS)].can_post && all.states[&id(FORUM)].can_moderate);
        assert_eq!(client.account().id, id("1"));
        assert_eq!(client.saved_messages().await.id, id("1"));
        client.save_dialog_states(&all.states).unwrap();
        assert_eq!(client.cached_dialog_states().unwrap().len(), all.states.len());
        assert!(!client.load_snapshot().await.unwrap().channels.is_empty());
        client.check_connection().await.unwrap();
    });
}

#[test]
fn history_keeps_every_kind_of_content() {
    with_client(async |_, client, _| {
        let rows = client.history(&id(FRIEND), None, 50).await.unwrap();
        assert_eq!(rows.len(), 12);
        let row = |number| rows.iter().find(|row| row.message.id == message(number)).unwrap();
        assert!(row(101).message.body.contains("**Привет**"), "{}", row(101).message.body);
        let reactions = row(101).reactions.iter().map(|one| one.emoji.as_str());
        assert_eq!(reactions.collect::<Vec<_>>(), ["👍", "❤", "custom:913"]);
        assert_eq!(row(102).message.author, id("1"));
        for (number, kind) in [(104, "text/plain"), (105, "audio/ogg"), (106, "video/mp4")] {
            assert_eq!(row(number).message.attachments[0].content_type.as_deref(), Some(kind));
        }
        assert_eq!(row(105).voice_duration, Some(3));
        assert_eq!(row(112).reply_to, Some(message(101)));
        let poll = row(107).extras.poll.as_ref().unwrap();
        assert_eq!(poll.answers.len(), 2);
        assert!(poll.answers[0].chosen && !poll.answers[1].chosen);
        assert!(!row(111).extras.buttons.is_empty());

        let (older, _) = client.earlier_history(&id(FRIEND), &message(105), 50).await.unwrap();
        assert!(older.iter().all(|row| row.chat.message.id != message(105)));
        assert!(older.iter().any(|row| row.chat.message.id == message(104)));
        let in_channel = client.history_with_authors(&id(NEWS), None, 5).await.unwrap();
        assert!(in_channel[0].chat.message.id.remote.starts_with("message:-1000000000030:"));
    });
}

#[test]
fn single_messages_searches_and_originals_are_found() {
    with_client(async |fake, client, _| {
        let friend = id(FRIEND);
        assert!(client.message(&friend, &message(101)).await.unwrap().chat.message.body.contains("Привет"));
        assert!(client.message(&friend, &message(999)).await.is_err());
        assert!(!client.search_chat(&friend, "тест", 20).await.unwrap().is_empty());
        assert!(!client.search("тест", 20).await.unwrap().is_empty());
        let original = client.reply_original(friend.clone(), message(112), message(101)).await.unwrap().unwrap();
        assert_eq!(original.chat.message.id, message(101));
        assert_eq!(client.translate_message(friend.clone(), message(101)).await.unwrap(), "переклад");
        let post = client.post_preview(friend.clone(), message(108), None, true).await.unwrap();
        assert!(post.is_some());
        // The blurred picture of the message itself stands in for one that does not come.
        let photo = async |download| client.post_preview(friend.clone(), message(103), None, download).await.unwrap().unwrap();
        assert!(photo(true).await.failed.is_none());
        fake.refuse("upload.getFile", 400, "FILE_ID_INVALID");
        let blurred = photo(true).await;
        assert!(blurred.image.unwrap().starts_with(&[0xff, 0xd8]) && blurred.failed.unwrap().contains("FILE_ID_INVALID"));
        fake.restore("upload.getFile");
        let asked = fake.calls("upload.getFile");
        let blurred = photo(false).await;
        assert!(blurred.image.is_some() && blurred.failed.is_some());
        assert_eq!(fake.calls("upload.getFile"), asked, "a forbidden download is not even tried");
        client.pinned_message(&friend).await.unwrap();
        client.next_pin(friend.clone(), message(112)).await.unwrap();
        let topic = id(&format!("{FORUM}:topic:{}", fake::TOPIC));
        client.search_chat(&topic, "тест", 20).await.unwrap();
        assert!(fake.calls("messages.search") >= 3);
        for tab in [GalleryTab::Photos, GalleryTab::Files, GalleryTab::Links] {
            client.gallery(friend.clone(), tab, 0).await.unwrap();
        }
        assert_eq!(client.profile(&friend).await.unwrap().counts, [(GalleryTab::Photos, 3), (GalleryTab::Links, 21)]);
        let feed = client.story_feed().await.unwrap();
        assert!(matches!(&feed[..], [peer] if peer.channel == friend && peer.unseen && !peer.name.is_empty()));
        let (stories, at) = client.peer_stories(&friend).await.unwrap();
        assert_eq!((stories.len(), at), (2, 1), "opens at the first unseen one");
    });
}

#[test]
fn everything_that_can_be_sent_is_sent() {
    with_client(async |fake, client, _| {
        let friend = id(FRIEND);
        let sent = client.send_message(&friend, "привет", None).await.unwrap();
        assert_eq!((sent.message.id, sent.message.body.as_str()), (message(200), "привет"));
        let quote = ("Привет".to_owned(), 0);
        client.send_quote(&friend, "да", &message(101), &quote, true).await.unwrap();
        client.send_text(&friend, "**жирный** ответ", Some(&message(101)), true).await.unwrap();
        client.schedule_text(friend.clone(), "потом".into(), None, i64::from(fake::now()) + 3600).await.unwrap();
        assert_eq!(fake.calls("messages.sendMessage"), 4);

        let progress = Arc::new(UploadProgress::default());
        let photo = MediaSource::Bytes(Arc::from(&b"JPEG"[..]));
        client
            .send_media(&friend, photo.clone(), "a.jpg".into(), true, "подпись".into(), None, None, false, progress.clone())
            .await
            .unwrap();
        assert_eq!(progress.percent(), Some(100));
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("b.txt");
        std::fs::write(&path, "file").unwrap();
        let file = MediaSource::Path(path);
        let later = Some(i64::from(fake::now()) + 3600);
        client
            .send_media(&friend, file.clone(), "b.txt".into(), false, "".into(), Some(&message(101)), later, true, Default::default())
            .await
            .unwrap();
        let voice = VoiceNote { ogg: b"OggS".to_vec(), duration: Duration::from_secs(2), waveform: vec![1; 63] };
        client.send_voice(&friend, voice, "".into(), None, Default::default()).await.unwrap();
        let round = RoundVideo { mp4: b"mp4 ".to_vec(), duration: Duration::from_secs(2), side: 240 };
        client.send_round(&friend, round, None, Default::default()).await.unwrap();

        let row = draft(FRIEND, "альбом");
        let files = vec![(photo.clone(), "a.jpg".into()), (photo, "c.jpg".into())];
        assert_eq!(client.send_album(&row, files, true, Default::default()).await.unwrap().len(), 2);
        client.send_shared(&row, SharedMedia::location("50,45", "30.52").unwrap()).await.unwrap();
        client.send_shared(&row, SharedMedia::contact("+380000000000", "Оля", "").unwrap()).await.unwrap();
        let poll = PollDraft {
            question: "Чай?".into(),
            options: vec!["Да".into(), "Нет".into()],
            anonymous: true,
            multiple: false,
            quiz: None,
        };
        client.send_poll(&row, poll).await.unwrap();
        assert!(client.send_message(&id("999"), "кому?", None).await.is_err(), "an unknown chat is refused");
    });
}

#[test]
fn a_refused_message_is_an_error() {
    with_client(async |fake, client, _| {
        fake.refuse("messages.sendMessage", 403, "CHAT_WRITE_FORBIDDEN");
        assert!(client.send_message(&id(FRIEND), "привет", None).await.is_err());
        fake.restore("messages.sendMessage");
        client.send_message(&id(FRIEND), "привет", None).await.unwrap();
    });
}

#[test]
fn messages_are_changed_and_deleted_where_they_are() {
    with_client(async |fake, client, _| {
        let friend = id(FRIEND);
        client.edit_message(&friend, &message(102), "исправлено").await.unwrap();
        assert_eq!(fake.calls("messages.editMessage"), 1);
        client.delete_message(&friend, &message(102)).await.unwrap();
        let post = id(&format!("message:{NEWS}:102"));
        client.delete_message(&id(NEWS), &post).await.unwrap();
        assert_eq!((fake.calls("messages.deleteMessages"), fake.calls("channels.deleteMessages")), (1, 1));
        client.pin_message(&friend, &message(101), false).await.unwrap();
        client.unpin_message(&friend, &message(101)).await.unwrap();
        client.unpin_all_messages(&friend).await.unwrap();
        client.toggle_reaction(&friend, &message(101), "🔥", true).await.unwrap();
        client.toggle_reaction(&friend, &message(101), "👍", false).await.unwrap();
        let after = client.toggle_reaction(&friend, &message(101), "custom:913", true).await.unwrap();
        let state = |emoji: &str| after.iter().find(|one| one.emoji == emoji).map(|one| (one.count, one.chosen));
        assert_eq!((state("👍"), state("custom:913")), (Some((2, true)), Some((3, true))));
        let forwarded =
            client.forward_messages(&friend, &[message(101), message(102)], &id(GROUP), true).await.unwrap();
        assert_eq!(forwarded.len(), 2);
        assert!(forwarded.iter().all(|row| row.chat.message.channel == id(GROUP)));
        client.vote(&friend, &message(107), vec![vec![0]]).await.unwrap();
        assert_eq!(client.bot_callback(&friend, &message(111), b"more".to_vec()).await.unwrap().as_deref(), Some("готово"));
    });
}

#[test]
fn files_are_downloaded_whole() {
    with_client(async |_, client, _| {
        let friend = id(FRIEND);
        assert_eq!(client.full_photo(&friend, &message(103), None).await.unwrap(), b"DATA");
        assert_eq!(client.voice_bytes(&friend, &message(105)).await.unwrap(), b"DATA");
        assert_eq!(client.video_bytes(&friend, &message(106), None).await.unwrap(), b"DATA");
        assert_eq!(client.gif_bytes(&friend, &message(110), None).await.unwrap(), b"DATA");
        assert_eq!(client.sticker_bytes(friend.clone(), message(109), 906).await.unwrap(), b"DATA");
        let folder = tempfile::tempdir().unwrap();
        let path: PathBuf = folder.path().join("notes.txt");
        client.download_file(&friend, &message(104), path.clone(), None).await.unwrap();
        assert_eq!(std::fs::read(path).unwrap(), b"DATA");
        assert!(client.full_photo(&friend, &message(101), None).await.is_err(), "a text has no photo");
        assert_eq!(client.dialog_photo(friend.clone()).await.unwrap().as_deref(), Some(&b"DATA"[..]));
        assert_eq!(client.profile_photos(&friend, 5).await.unwrap().len(), 2);
    });
}

#[test]
fn chat_settings_reach_the_server() {
    with_client(async |fake, client, _| {
        let friend = id(FRIEND);
        assert_eq!(client.set_muted(&friend, i32::MAX).await.unwrap(), i32::MAX);
        let muted = || -> (tl::enums::InputNotifyPeer, Option<i32>) {
            let ask: tl::functions::account::UpdateNotifySettings = fake.last("account.updateNotifySettings");
            let tl::enums::InputPeerNotifySettings::Settings(settings) = ask.settings;
            (ask.peer, settings.mute_until)
        };
        let (peer, until) = muted();
        assert!(matches!(peer, tl::enums::InputNotifyPeer::Peer(_)), "one chat, not all of them");
        assert_eq!(until, Some(i32::MAX));
        client.set_muted(&friend, 0).await.unwrap();
        assert_eq!(muted().1, Some(0));
        client.set_dialog_pinned(&friend, true).await.unwrap();
        assert_eq!(client.set_archived(&friend, true).await.unwrap(), 1);
        client.set_typing(&friend, true).await.unwrap();
        client.set_typing(&friend, false).await.unwrap();
        client.read_through(&friend, &message(112)).await.unwrap();
        client.mark_as_read(&id(NEWS)).await.unwrap();
        client.mark_unread(&friend).await.unwrap();
        client.clear_mentions(&id(GROUP)).await.unwrap();
        client.save_draft(&friend, "потом допишу").await.unwrap();
        client.clear_history(&friend).await.unwrap();
        client.delete_dialog(&id(NEWS)).await.unwrap();
        for method in ["messages.saveDraft", "messages.markDialogUnread", "messages.toggleDialogPin"] {
            assert_eq!(fake.calls(method), 1, "{method}");
        }
        fake.answer("messages.toggleDialogPin", t(0xbc799737));
        assert!(client.set_dialog_pinned(&friend, false).await.is_err(), "boolFalse is a refusal");

        client.edit_folder(FolderEdit::Create("Новая".into(), friend.clone())).await.unwrap();
        client.edit_folder(FolderEdit::Rename(2, "Свои".into(), "Друзья".into())).await.unwrap();
        client.edit_folder(FolderEdit::Membership(2, "Свои".into(), id(GROUP), true)).await.unwrap();
        client.edit_folder(FolderEdit::Delete(3, "Работа".into())).await.unwrap();
        client.set_folder_pin(2, &friend, false).await.unwrap();
        client.swap_folders(2, 3).await.unwrap();
        assert!(client.edit_folder(FolderEdit::Create("".into(), friend)).await.is_err());
    });
}

#[test]
fn forums_open_topics_and_comments() {
    with_client(async |_, client, _| {
        let (topics, _) = client.forum_topics(&id(FORUM)).await.unwrap();
        assert_eq!(topics.iter().map(|topic| topic.channel.name.as_str()).collect::<Vec<_>>(), ["General", "Разное"]);
        let topic = topics[1].channel.id.clone();
        assert_eq!(split_topic(&topic), Some((id(FORUM), fake::TOPIC)));
        client.history_with_authors(&topic, None, 20).await.unwrap();
        client.send_message(&topic, "в тему", None).await.unwrap();
        client.mark_as_read(&topic).await.unwrap();
        assert_eq!(client.create_topic(&id(FORUM), "Новая").await.unwrap(), topic);
        assert!(client.create_topic(&id(FORUM), "  ").await.is_err());
        let post = id(&format!("message:{NEWS}:101"));
        let (thread, read) = client.open_comments(&id(NEWS), &post).await.unwrap();
        assert_eq!((thread.parent, read.unread_count), (Some(id(NEWS)), Some(3)));
    });
}

#[test]
fn profiles_contacts_and_sessions_are_shown() {
    with_client(async |fake, client, _| {
        let card = client.profile(&id(FRIEND)).await.unwrap();
        assert_eq!((card.title.as_str(), card.about.as_deref()), ("Оля Коваль", Some("о себе")));
        let stories: Vec<_> = card.stories.iter().map(|one| (one.id, one.video, one.caption.as_str())).collect();
        assert_eq!(stories, [(1, false, "на море"), (2, true, "")]);
        assert_eq!(client.story_bytes(&id(FRIEND), 2).await.unwrap(), b"DATA");
        assert!(client.story_bytes(&id(FRIEND), 3).await.is_err(), "an expired story");
        assert_eq!(fake.calls("stories.readStories"), 0, "only `read_story` tells the author");
        client.read_story(&id(FRIEND), 2).await.unwrap();
        assert_eq!(fake.calls("stories.readStories"), 1);
        assert_eq!(client.profile(&id(GROUP)).await.unwrap().about.as_deref(), Some("о группе"));
        assert_eq!(client.profile(&id(NEWS)).await.unwrap().members, Some(5000));
        let mine = client.own_profile().await.unwrap();
        assert_eq!((mine.first_name.as_str(), mine.birthday.as_str()), ("Я", "02.11.2000"));
        let new = OwnProfile { first_name: "Новое".into(), username: "new_name".into(), ..mine };
        client.update_own_profile(new, String::new()).await.unwrap();
        assert_eq!((fake.calls("account.updateProfile"), fake.calls("account.updateUsername")), (1, 1));
        client.set_own_photo(None).await.unwrap();
        assert_eq!(client.presences(vec![id(FRIEND)]).await.unwrap().len(), 1);

        let contact = client.contacts().await.unwrap().remove(0);
        assert_eq!((contact.channel.name.as_str(), contact.phone.as_deref()), ("Оля Коваль", Some("+380501234567")));
        client.set_contact(&id(FRIEND), "Оля".into(), true).await.unwrap();
        client.set_contact(&id(FRIEND), "Оля".into(), false).await.unwrap();
        let sessions = client.sessions().await.unwrap();
        assert_eq!(sessions.iter().filter(|session| session.current).count(), 1);
        client.end_session(55).await.unwrap();

        assert_eq!(client.privacy().await.unwrap().len(), PrivacyKey::ALL.len());
        let rule = client.set_privacy(PrivacyKey::Phone, PrivacyOption::Everyone).await.unwrap();
        assert_eq!(rule.option, PrivacyOption::Everyone);
        assert_eq!(client.notify_defaults().await.unwrap().len(), 3);
        let quiet = NotifyDefault { muted: true, previews: true };
        client.set_notify_default(NotifyScope::Users, quiet).await.unwrap();
    });
}

#[test]
fn links_search_and_new_chats_work() {
    with_client(async |_, client, _| {
        let link = |text: &str| TelegramLink::parse(text).unwrap();
        let LinkTarget::Chat { channel, message, .. } = client.resolve_link(link("https://t.me/news/101")).await.unwrap()
        else {
            panic!("a chat");
        };
        assert_eq!((channel.id, message), (id(NEWS), Some(id(&format!("message:{NEWS}:101")))));
        assert!(client.resolve_link(link("https://t.me/nobody_here")).await.is_err());
        let invite = client.resolve_link(link("https://t.me/+AbCdEf123456")).await.unwrap();
        assert!(matches!(invite, LinkTarget::Invite { title, members: 4, .. } if title == "Закрытый"));
        client.join_link(link("https://t.me/news")).await.unwrap();
        assert!(!client.search_global("новости").await.unwrap().is_empty());
        let _ = client.create_chat(NewChat::Group { title: "Новая".into(), members: vec![id(FRIEND)] }).await;
        for action in
            [Moderation::Mute, Moderation::Unrestrict, Moderation::Promote, Moderation::Demote, Moderation::Kick]
        {
            client.moderate(&id(FORUM), &id(FRIEND), action).await.unwrap();
        }
        assert!(client.moderate(&id(FORUM), &id("1"), Moderation::Kick).await.is_err(), "not oneself");
    });
}

#[test]
fn stickers_gifs_and_inline_bots_are_offered() {
    with_client(async |fake, client, _| {
        assert_eq!(client.sticker_packs().await.unwrap()[0].short_name, "cats");
        let stickers = client.pack_stickers("cats".into()).await.unwrap();
        assert_eq!(stickers[0].emoji(), Some("😀"));
        client.installed_stickers().await.unwrap();
        client.suggested_stickers("😀".into()).await.unwrap();
        let gifs = client.saved_gifs().await.unwrap();
        assert!(gifs[0].is_gif());
        assert_eq!(client.custom_emoji(vec![913]).await.unwrap(), [(913, b"DATA".to_vec())]);

        let found = client.inline_query(&id(FRIEND), "gif".into(), "кот".into()).await.unwrap();
        assert_eq!(found.items.iter().map(|item| item.title.as_str()).collect::<Vec<_>>(), ["Первый", "Второй"]);
        client.send_inline(&id(FRIEND), found.query_id, "a".into()).await.unwrap();
        assert_eq!(fake.calls("messages.sendInlineBotResult"), 1);
    });
}

#[test]
fn updates_become_events() {
    with_client(async |fake, _, events| {
        let friend = || fake::person(fake::FRIEND);
        let push = |update: T| fake.push(update);
        push(t(0x1f2b0afd).t(fake::message(113, fake::FRIEND, friend(), "новое")).i(2).i(1));
        let TelegramEvent::NewMessage(new) = event(events, |e| matches!(e, TelegramEvent::NewMessage(_))).await else {
            unreachable!()
        };
        assert_eq!((new.chat.message.id.clone(), new.chat.message.body.as_str()), (message(113), "новое"));
        push(t(0xe40370a3).t(fake::message(113, fake::FRIEND, friend(), "правка")).i(3).i(1));
        event(events, |e| matches!(e, TelegramEvent::MessageEdited(row) if row.chat.message.body == "правка")).await;
        push(t(0xa20db0e5).t(t(0x1cb5c415).i(1).i(113)).i(4).i(1));
        let gone = |e: &TelegramEvent| {
            matches!(e, TelegramEvent::MessageDeleted { channel: None, messages } if *messages == [message(113)])
        };
        event(events, gone).await;
        push(t(0xe5bdf8de).l(fake::FRIEND).t(t(0xedb93949).i(fake::now() + 60)));
        event(events, |e| matches!(e, TelegramEvent::UserStatus(who, UserPresence::OnlineUntil(_)) if *who == id(FRIEND)))
            .await;
        push(t(0x2a17bf5c).i(0).l(fake::FRIEND).t(t(0x16bf744e)));
        event(events, |e| matches!(e, TelegramEvent::Typing { active: true, .. })).await;
        push(t(0xa7848924).l(fake::FRIEND).s("Ольга").s("").v([]));
        event(events, |e| matches!(e, TelegramEvent::UserName { name, .. } if name == "Ольга")).await;
        push(t(0xedfc111e).i(0).t(friend()).t(t(0x60fe3294).i(0).s("с телефона").i(fake::now())));
        event(events, |e| matches!(e, TelegramEvent::Draft(draft) if draft.channel == id(FRIEND))).await;
    });
}

#[test]
fn signing_in_by_code_needs_the_right_code() {
    run(async {
        let profile = tempfile::tempdir().unwrap();
        let fake = Fake::start();
        fake.sign_in(profile.path());
        fake.refuse("users.getUsers", 401, "AUTH_KEY_UNREGISTERED");
        let config = TelegramConfig::new(1, "0123456789abcdef0123456789abcdef").unwrap();
        let mut session = TelegramSession::with_config(profile.path(), config, None).await.unwrap();
        assert!(matches!(session.login_state(), LoginState::PhoneRequired));
        assert!(session.submit_code("12345").await.is_err(), "no code was asked for yet");
        session.request_code("+380000000000").await.unwrap();
        assert!(matches!(session.login_state(), LoginState::CodeRequired));
        fake.refuse("auth.signIn", 400, "PHONE_CODE_INVALID");
        assert!(session.submit_code("00000").await.is_err());
        assert!(matches!(session.login_state(), LoginState::CodeRequired), "the code can be typed again");
        fake.restore("auth.signIn");
        fake.restore("users.getUsers");
        assert!(matches!(session.submit_code("12345").await.unwrap(), LoginState::Authorized));
        let (client, _events) = session.start().await.unwrap();
        client.sign_out().await.unwrap();
        assert_eq!(fake.calls("auth.logOut"), 1);
        client.shutdown().await.unwrap();
        TelegramSession::forget(profile.path()).unwrap();
        assert!(!profile.path().join("telegram.session").exists());
    });
}

#[test]
fn a_qr_code_is_offered_until_it_is_scanned() {
    run(async {
        let profile = tempfile::tempdir().unwrap();
        let fake = Fake::start();
        fake.sign_in(profile.path());
        fake.refuse("users.getUsers", 401, "AUTH_KEY_UNREGISTERED");
        let config = TelegramConfig::new(1, "0123456789abcdef0123456789abcdef").unwrap();
        let mut session = TelegramSession::with_config(profile.path(), config, None).await.unwrap();
        assert!(session.qr_login().await.unwrap().is_some());
        fake.restore("users.getUsers");
        fake.answer("auth.exportLoginToken", t(0x390d5c5e).t(t(0x2ea2c0d4).i(0).t(fake::user(fake::ME))));
        assert!(session.qr_login().await.unwrap().is_none());
        assert!(matches!(session.login_state(), LoginState::Authorized));
        session.close().await.unwrap();
    });
}

//! The whole app signed in to the fake Telegram server: a click in, a server call and a screen out.
use std::time::{Duration, Instant};

use napas_core::model::ServiceId;

use super::settings::SettingsPage;
use super::*;
use crate::chat_worker::{OwnProfileEdit, Request, Service};
use crate::tests::{assert_draws, change_input, click};

#[path = "../../../../services/napas-telegram/tests/fake/mod.rs"]
mod fake;
use fake::Fake;

const FRIEND: &str = "2";
const GROUP: &str = "-10";
const FORUM: &str = "-1000000000020";
const NEWS: &str = "-1000000000030";

fn id(remote: &str) -> EntityId {
    EntityId { service: ServiceId("telegram".into()), remote: remote.into() }
}

fn message(number: i32) -> EntityId {
    id(&format!("message:{number}"))
}

struct Stage {
    app: App,
    cx: Cx,
    fake: Fake,
    worker: Option<std::thread::JoinHandle<()>>,
    _profile: tempfile::TempDir,
}

impl Stage {
    /// The app after sign-in, with the chat list loaded.
    fn new() -> Self {
        let profile = tempfile::tempdir().unwrap();
        let fake = Fake::start();
        fake.sign_in(&profile.path().join("telegram"));
        let mut cx = Cx::new(Box::new(|_, _| {}));
        cx.with_vm(|vm| vm.capture_errors());
        let mut app = crate::test_app(&mut cx);
        let (sender, worker) = chat_worker::start_at(app.chat.incoming.sender(), profile.path().into());
        app.chat.outgoing = Some(sender);
        let mut stage = Self { app, cx, fake, worker: Some(worker), _profile: profile };
        stage.click(ids!(telegram_service));
        assert!(stage.app.chat.service == Service::Telegram);
        stage.wait("the chat list", |app, _| app.chat.snapshot.channels.iter().any(|channel| channel.id == id(NEWS)));
        stage.wait("the folders", |app, _| app.chat.folders.iter().any(|folder| folder.id == 2));
        stage
    }

    #[track_caller]
    fn wait(&mut self, what: &str, ready: impl Fn(&App, &Cx) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready(&self.app, &self.cx) {
            let status = self.label(ids!(status)) + " / " + &self.label(ids!(telegram_status));
            assert!(Instant::now() < deadline, "no {what}; status: {status}");
            self.app.handle_event(&mut self.cx, &Event::Signal);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Waits until the server has been asked for `method` this many times in total.
    #[track_caller]
    fn called(&mut self, method: &str, times: usize) {
        let fake = self.fake.clone();
        self.wait(method, |_, _| fake.calls(method) >= times);
    }

    #[track_caller]
    fn click(&mut self, button: &[LiveId]) {
        let widget = self.app.ui.widget(&self.cx, button);
        assert!(!widget.is_empty(), "no button {button:?}");
        click(&mut self.app, &mut self.cx, widget, None);
    }

    /// Clicks `button` inside the `row` view.
    #[track_caller]
    fn click_in(&mut self, row: &[LiveId], button: &[LiveId]) {
        let widget = self.app.ui.widget(&self.cx, row).widget(&self.cx, button);
        click(&mut self.app, &mut self.cx, widget, None);
    }

    fn toggle(&mut self, check: &[LiveId], on: bool) {
        let check = self.app.ui.check_box(&self.cx, check);
        check.set_active(&mut self.cx, on, Animate::No);
        let actions = self.cx.capture_actions(|cx| {
            cx.widget_action(check.widget_uid(), makepad_widgets::check_box::CheckBoxAction::Change(on));
        });
        self.app.handle_event(&mut self.cx, &Event::Actions(actions));
    }

    fn write(&mut self, input: &[LiveId], text: &str) {
        change_input(&mut self.app, &mut self.cx, input, text);
    }

    fn label(&self, label: &[LiveId]) -> String {
        self.app.ui.label(&self.cx, label).text()
    }

    #[track_caller]
    fn draw(&mut self) {
        assert_draws(&mut self.app, &mut self.cx);
    }

    #[track_caller]
    fn open(&mut self, chat: &str) {
        self.app.open_chat(&mut self.cx, id(chat), None);
        self.wait("the messages", |app, _| app.chat.rows.len() >= 12);
        self.draw();
    }

    #[track_caller]
    fn send(&mut self, request: Request) {
        assert!(self.app.chat.send(request));
    }

    fn settings(&mut self, page: SettingsPage) {
        self.app.open_settings(&mut self.cx, page);
    }
}

impl Drop for Stage {
    /// The worker must release the profile folder before it is deleted.
    fn drop(&mut self) {
        self.app.chat.outgoing = None;
        if let Some(worker) = self.worker.take()
            && !std::thread::panicking()
        {
            worker.join().unwrap();
        }
    }
}

#[test]
fn a_chat_is_read_answered_and_edited() {
    let mut s = Stage::new();
    s.open(GROUP);
    s.called("messages.readHistory", 1);
    s.open(FRIEND);
    let before = s.app.chat.rows.len();
    s.write(ids!(draft), "привет");
    s.click(ids!(send));
    s.called("messages.sendMessage", 1);
    s.wait("the sent message", |app, _| app.chat.pending.is_empty() && app.chat.rows.len() == before + 1);
    let sent = s.app.chat.rows.last().unwrap().message.clone();
    assert_eq!((sent.id.clone(), sent.body.as_str()), (message(200), "привет"));
    assert_eq!(s.app.ui.text_input(&s.cx, ids!(draft)).text(), "");
    s.send(Request::Edit(sent.id.clone(), id(FRIEND), "исправлено".into()));
    s.called("messages.editMessage", 1);
    s.send(Request::Delete(sent.id, id(FRIEND)));
    s.called("messages.deleteMessages", 1);
    s.draw();
}

#[test]
fn a_refused_message_returns_to_the_input() {
    let mut s = Stage::new();
    s.open(FRIEND);
    s.fake.refuse("messages.sendMessage", 403, "CHAT_WRITE_FORBIDDEN");
    s.write(ids!(draft), "не дойдёт");
    s.click(ids!(send));
    s.called("messages.sendMessage", 1);
    s.wait("the text back", |app, cx| app.ui.text_input(cx, ids!(draft)).text() == "не дойдёт");
    assert!(s.app.chat.pending.is_empty());
}

#[test]
fn the_dialog_menu_changes_the_chat() {
    let mut s = Stage::new();
    s.open(FRIEND);
    let menu = |s: &mut Stage, header| s.app.open_dialog_menu(&mut s.cx, id(FRIEND), dvec2(10.0, 10.0), header);
    menu(&mut s, true);
    s.click(ids!(mute_dialog));
    assert_eq!(s.fake.calls("account.updateNotifySettings"), 0, "the first click asks for how long");
    s.click(ids!(mute_hour));
    s.called("account.updateNotifySettings", 1);
    menu(&mut s, false);
    s.click(ids!(pin_dialog));
    s.called("messages.toggleDialogPin", 1);
    menu(&mut s, true);
    s.click(ids!(archive_dialog));
    s.called("folders.editPeerFolders", 1);
    menu(&mut s, true);
    s.click(ids!(dialog_folders));
    s.draw();
    s.click(ids!(dialog_back));
    s.click(ids!(clear_history));
    assert_eq!(s.fake.calls("messages.deleteHistory"), 0, "deleting asks first");
    s.click(ids!(clear_history));
    s.called("messages.deleteHistory", 1);
    menu(&mut s, true);
    s.click(ids!(remove_dialog));
    s.click(ids!(remove_dialog));
    s.called("messages.deleteHistory", 2);
}

#[test]
fn account_settings_follow_the_server() {
    let mut s = Stage::new();
    s.settings(SettingsPage::Notifications);
    s.wait("the defaults", |app, _| app.chat.account.notify.is_some());
    s.draw();
    s.click_in(ids!(notify_users), ids!(sound));
    s.called("account.updateNotifySettings", 1);
    s.wait("the muted default", |app, _| app.chat.account.notify.is_some_and(|all| all[0].muted));
    s.settings(SettingsPage::Privacy);
    s.wait("the rules", |app, _| !app.chat.account.privacy.is_empty());
    s.draw();
    s.settings(SettingsPage::Autoload);
    s.wait("the limits", |app, _| app.chat.account.autoload.is_some());
    s.draw();
    s.settings(SettingsPage::Contacts);
    s.wait("the contacts", |app, _| app.chat.contacts.len() == 1);
    s.draw();
    s.settings(SettingsPage::Sessions);
    s.wait("the sessions", |app, _| app.chat.sessions.len() == 2);
    s.draw();
    for page in [SettingsPage::Look, SettingsPage::Startup, SettingsPage::Vault, SettingsPage::Storage] {
        s.settings(page);
        s.draw();
    }
}

#[test]
fn my_profile_is_saved_only_with_a_name() {
    let mut s = Stage::new();
    s.settings(SettingsPage::Profile);
    s.wait("my profile", |app, cx| app.ui.text_input(cx, ids!(own_first)).text() == "Я");
    s.write(ids!(own_first), " ");
    s.click(ids!(own_save));
    assert_eq!(s.fake.calls("account.updateProfile"), 0);
    s.write(ids!(own_first), "Новое");
    s.click(ids!(own_save));
    s.called("account.updateProfile", 1);
    s.send(Request::OwnProfile(OwnProfileEdit::Photo(None)));
    s.called("photos.updateProfilePhoto", 1);
    s.draw();
}

#[test]
fn folders_are_renamed_moved_and_deleted() {
    let mut s = Stage::new();
    s.settings(SettingsPage::Folders);
    s.draw();
    s.app.chat.settings_folder = Some(2);
    s.write(ids!(folder_title), "Друзья");
    s.click(ids!(folder_rename));
    s.called("messages.updateDialogFilter", 1);
    s.app.chat.settings_folder = Some(2);
    s.click(ids!(folder_down));
    s.called("messages.updateDialogFiltersOrder", 1);
    s.app.chat.settings_folder = Some(3);
    s.app.chat.confirm_folder_delete = false;
    s.click(ids!(folder_delete));
    assert_eq!(s.fake.calls("messages.updateDialogFilter"), 1, "deleting asks first");
    s.click(ids!(folder_delete));
    s.called("messages.updateDialogFilter", 2);
}

#[test]
fn a_profile_opens_with_its_photos_and_files() {
    let mut s = Stage::new();
    s.open(FRIEND);
    s.app.open_profile(&mut s.cx, id(FRIEND));
    s.called("users.getFullUser", 1);
    s.wait("the profile", |app, cx| app.ui.widget(cx, ids!(profile_about)).text().contains("о себе"));
    s.draw();
    s.click(ids!(profile_mute));
    s.called("account.updateNotifySettings", 1);
    s.click(ids!(profile_avatar_open));
    s.called("photos.getUserPhotos", 1);
    s.draw();
    for chat in [GROUP, NEWS] {
        s.app.open_profile(&mut s.cx, id(chat));
        s.draw();
    }
    s.called("channels.getFullChannel", 1);
    s.called("messages.getFullChat", 1);
    s.click(ids!(profile_close));
    assert!(s.app.chat.profile.is_none());
}

#[test]
fn a_poll_is_checked_and_sent() {
    let mut s = Stage::new();
    s.open(GROUP);
    s.click(ids!(create_poll));
    s.draw();
    s.click(ids!(poll_send));
    assert!(!s.label(ids!(poll_error)).is_empty(), "an empty poll says what is missing");
    s.write(ids!(poll_question), "Чай?");
    let options = ["Да", "Нет", "Потом"];
    s.click(ids!(poll_add));
    for (row, text) in [ids!(poll_row_0), ids!(poll_row_1), ids!(poll_row_2)].into_iter().zip(options) {
        let input = s.app.ui.view(&s.cx, row).text_input(&s.cx, ids!(poll_option));
        input.set_text(&mut s.cx, text);
    }
    s.click_in(ids!(poll_row_2), ids!(poll_remove));
    s.toggle(ids!(poll_multiple), true);
    s.toggle(ids!(poll_quiz), true);
    assert!(!s.app.ui.check_box(&s.cx, ids!(poll_multiple)).active(&s.cx), "a quiz has one answer");
    s.toggle(ids!(poll_quiz), false);
    s.click(ids!(poll_send));
    s.called("messages.sendMedia", 1);
    s.wait("the closed box", |app, _| app.chat.modal.is_none());
}

#[test]
fn a_forum_lists_topics_and_a_topic_opens() {
    let mut s = Stage::new();
    s.app.open_chat(&mut s.cx, id(FORUM), None);
    s.called("messages.getForumTopics", 1);
    let topic = id(&format!("{FORUM}:topic:{}", fake::TOPIC));
    s.wait("the topics", |app, _| app.chat.snapshot.channels.iter().any(|channel| channel.id == topic));
    s.draw();
    let remote = topic.remote.clone();
    s.open(&remote);
    s.write(ids!(draft), "в тему");
    s.click(ids!(send));
    s.called("messages.sendMessage", 1);
    let post = id(&format!("message:{NEWS}:101"));
    s.send(Request::OpenComments(id(NEWS), post));
    s.called("messages.getDiscussionMessage", 1);
}

#[test]
fn stickers_gifs_and_search_come_from_the_server() {
    let mut s = Stage::new();
    s.open(FRIEND);
    s.click(ids!(choose_sticker));
    s.draw();
    s.click(ids!(tab_packs));
    s.called("messages.getAllStickers", 1);
    s.called("messages.getStickerSet", 1);
    s.draw();
    s.click(ids!(tab_gifs));
    s.called("messages.getSavedGifs", 1);
    s.draw();
    s.click(ids!(stickers_close));
    s.send(Request::SearchGlobal(1, "новости".into()));
    s.called("contacts.search", 1);
    s.send(Request::InlineQuery(1, id(FRIEND), "gif".into(), "кот".into()));
    s.called("messages.getInlineBotResults", 1);
}

#[test]
fn moderation_asks_before_removing_someone() {
    let mut s = Stage::new();
    s.app.chat.modal = Some(overlays::Modal::Moderation {
        group: id(FORUM),
        author: id(FRIEND),
        name: "Оля".into(),
    });
    s.click(ids!(menu_kick));
    assert_eq!(s.fake.calls("channels.editBanned"), 0);
    s.click(ids!(menu_kick));
    s.called("channels.editBanned", 1);
}

#[test]
fn the_open_chat_shows_whether_the_person_is_online_now() {
    use napas_telegram::UserPresence;
    let shown = |app: &App| app.chat.presence.get(&id(FRIEND)).copied();
    let recently = || fake::t(0xe5bdf8de).l(fake::FRIEND).t(fake::t(0x7b197dc8).i(0));
    let mut s = Stage::new();
    s.open(FRIEND);
    s.fake.push(recently());
    s.wait("the hidden status", |app, _| shown(app) == Some(UserPresence::Recently));
    s.fake.push(fake::t(0x2a17bf5c).i(0).l(fake::FRIEND).t(fake::t(0x16bf744e)));
    s.wait("online while typing", |app, _| matches!(shown(app), Some(UserPresence::OnlineUntil(_))));

    s.fake.push(recently());
    s.wait("the hidden status again", |app, _| shown(app) == Some(UserPresence::Recently));
    s.open(GROUP);
    s.open(FRIEND);
    s.wait("the status Telegram has now", |app, _| matches!(shown(app), Some(UserPresence::OfflineSince(_))));
}

#[test]
fn stories_open_from_the_profile_and_step() {
    let mut s = Stage::new();
    s.open(FRIEND);
    s.fake.refuse("upload.getFile", 400, "FILE_ID_INVALID");
    s.app.open_profile(&mut s.cx, id(FRIEND));
    s.wait("the stories", |app, _| app.chat.profile_stories.len() == 2);
    s.click(ids!(profile_stories));
    let title = |app: &App| app.chat.lightbox.as_ref().map(|open| open.filename.clone()).unwrap_or_default();
    assert!(title(&s.app).starts_with("История 1 из 2") && title(&s.app).ends_with("на море"), "{}", title(&s.app));
    assert_eq!(s.fake.calls("stories.readStories"), 0, "a story that did not load is not seen");
    s.wait("the photo's answer", |app, cx| app.ui.label(cx, ids!(lightbox_status)).text().starts_with("Фото"));
    s.app.step_lightbox(&mut s.cx, 1);
    assert!(title(&s.app).starts_with("История 2 из 2"));
    s.wait("the video's answer", |app, cx| app.ui.label(cx, ids!(lightbox_status)).text().starts_with("Видео"));
    s.app.step_lightbox(&mut s.cx, 1);
    assert!(title(&s.app).starts_with("История 2 из 2"), "there is no third one");
    // A chat without stories must not keep the button of the one before.
    s.app.open_profile(&mut s.cx, id(GROUP));
    assert!(s.app.chat.profile_stories.is_empty() && !s.app.ui.button(&s.cx, ids!(profile_stories)).visible());
}

#[test]
fn a_photo_shows_without_a_click_even_after_a_failure() {
    let mut s = Stage::new();
    s.fake.refuse("upload.getFile", 400, "FILE_ID_INVALID");
    s.open(FRIEND);
    let photo = message(103);
    // Rows ask for a picture when they are drawn, and the chat opens at its end.
    let at = s.app.chat.rows.iter().position(|row| row.message.id == photo).unwrap();
    let list = s.app.ui.portal_list(&s.cx, ids!(chat));
    list.set_tail_range(false);
    list.set_first_id_and_scroll(at, 0.0);
    s.draw();
    let shown = |app: &App| app.chat.post_previews.get(&message(103)).is_some_and(Option::is_some);
    let failure = |app: &App| app.chat.failed_previews.get(&message(103)).and_then(|failed| failed.2.clone());
    s.wait("the blurred picture and the reason", |app, _| {
        shown(app) && failure(app).is_some_and(|why| why.contains("FILE_ID_INVALID"))
    });
    assert!(s.app.chat.wants_preview(&photo, true));
    assert!(!s.app.chat.wants_preview(&photo, false), "a link without a picture is asked for once");

    let mut png = std::io::Cursor::new(Vec::new());
    ::image::RgbaImage::new(4, 4).write_to(&mut png, ::image::ImageFormat::Png).unwrap();
    s.fake.answer("upload.getFile", fake::t(0x096a18d5).t(fake::t(0x007efe0e)).i(0).b(png.get_ref()));
    s.draw();
    s.wait("the photo", |app, _| shown(app) && failure(app).is_none());
    assert!(!s.app.chat.wants_preview(&photo, true));

    // It gives up in the end, and the button stays.
    let gone = message(999);
    for _ in 0..8 {
        s.app.chat.preview_came(&mut s.cx, &gone, false, None);
    }
    s.app.chat.post_previews.insert(gone.clone(), None);
    assert!(!s.app.chat.wants_preview(&gone, true));
}

#[test]
fn what_was_read_elsewhere_is_not_new_here() {
    let mut s = Stage::new();
    s.open(GROUP);
    let friend = || fake::person(fake::FRIEND);
    let read = |upto, unread, pts| fake::t(0x9e84bc99).i(0).t(friend()).i(upto).i(unread).i(pts).i(1);
    let new = |id, text, pts| fake::t(0x1f2b0afd).t(fake::message(id, fake::FRIEND, friend(), text)).i(pts).i(1);
    let unread = |app: &App| {
        let state = app.chat.snapshot.read_states.iter().find(|read| read.channel == id(FRIEND));
        state.and_then(|read| read.unread_count)
    };
    let arrived = |app: &App, text: &str| app.chat.snapshot.recent_messages.iter().any(|row| row.body == text);
    s.fake.push(read(113, 0, 2));
    s.wait("the receipt", |app, _| unread(app) == Some(0));
    s.fake.push(new(113, "прочитано на телефоне", 3));
    s.wait("the read message", |app, _| arrived(app, "прочитано на телефоне"));
    s.fake.push(new(114, "новое", 4));
    s.wait("the unread message", |app, _| arrived(app, "новое") && unread(app).is_some_and(|n| n > 0));
    assert_eq!(unread(&s.app), Some(1), "only the second message is unread");

    s.app.chat.island.chat = Some(id(FRIEND));
    s.fake.push(read(114, 0, 5));
    s.wait("the second receipt", |app, _| unread(app) == Some(0));
    assert!(s.app.chat.island.chat.is_none(), "a read message leaves the island");
}

#[test]
fn stories_above_the_chats_unfold_and_open() {
    let mut s = Stage::new();
    s.app.reload_stories(&mut s.cx, 0.0);
    s.app.chat.send(Request::StoryFeed);
    s.wait("the faces", |app, _| app.chat.story_feed.len() == 1);
    s.draw();
    assert!(s.app.chat.story_feed[0].unseen);
    assert!(s.app.ui.widget(&s.cx, ids!(story_faces)).visible() && !s.app.ui.widget(&s.cx, ids!(story_bar)).visible());
    s.click(ids!(story_unfold));
    s.draw();
    assert!(s.app.ui.widget(&s.cx, ids!(story_bar)).visible());
    let peer = s.app.chat.story_feed[0].clone();
    s.app.chat.story_peer = Some((peer.channel.clone(), peer.name));
    s.app.chat.send(Request::PeerStories(peer.channel));
    s.wait("the first unseen story", |app, _| app.chat.lightbox.as_ref().is_some_and(|open| open.at == 1));
}

#[test]
fn a_profile_counts_its_media_and_opens_the_list() {
    let mut s = Stage::new();
    s.open(FRIEND);
    s.app.open_profile(&mut s.cx, id(GROUP));
    s.wait("the card", |app, _| app.chat.profile_card.is_some());
    s.draw();
    assert!(s.app.ui.widget(&s.cx, ids!(profile_layer)).visible());
    assert_eq!(s.app.ui.button(&s.cx, ids!(count_photos)).text(), "3 фотографии");
    assert!(!s.app.ui.button(&s.cx, ids!(count_polls)).visible());
    s.click(ids!(count_links));
    assert_eq!(s.label(ids!(profile_title)), "21 ссылка");
    s.click(ids!(gallery_back));
    assert!(s.app.chat.gallery.tab.is_none());
    s.click(ids!(profile_leave));
    assert!(s.app.chat.remove_dialog.is_some() && s.app.chat.profile.is_some(), "leaving asks once more");
    s.app.open_chat(&mut s.cx, id(GROUP), None);
    s.draw();
    assert!(!s.app.ui.widget(&s.cx, ids!(profile_layer)).visible(), "the box closes with a chat opened");
}

#[test]
fn a_seen_story_is_reported_to_its_author() {
    let mut s = Stage::new();
    s.open(FRIEND);
    s.app.open_profile(&mut s.cx, id(FRIEND));
    s.wait("the stories", |app, _| app.chat.profile_stories.len() == 2);
    s.click(ids!(profile_stories));
    let fake = s.fake.clone();
    s.wait("the view", |_, _| fake.calls("stories.readStories") == 1);
}

#[test]
fn an_answer_shows_in_a_chat_opened_at_an_old_message() {
    let mut s = Stage::new();
    s.open(FRIEND);
    s.app.open_chat(&mut s.cx, id(FRIEND), Some(message(103)));
    s.wait("the old page", |app, _| !app.chat.rows.is_empty());
    s.write(ids!(draft), "нет");
    s.click(ids!(send));
    assert!(s.app.chat.anchor.is_none());
    s.wait("the end of the chat", |app, _| app.chat.rows.len() >= 12);
    let friend = || fake::person(fake::FRIEND);
    s.fake.push(fake::t(0x1f2b0afd).t(fake::message(150, fake::FRIEND, friend(), "ответ бота")).i(2).i(1));
    s.wait("the answer", |app, _| app.chat.rows.iter().any(|row| row.message.body == "ответ бота"));
}

#[test]
fn a_bots_keyboard_stays_under_the_composer() {
    let mut s = Stage::new();
    s.open(FRIEND);
    assert!(!s.app.ui.widget(&s.cx, ids!(bot_keys)).visible());
    let friend = || fake::person(fake::FRIEND);
    let key = |text: &str| fake::t(0x2f67a72f).i(0).s(text).t(fake::t(0xc9dd90e9));
    let keys = fake::t(0x85dd99d1).i(1).v([fake::t(0x77608b83).v(["1 🚀", "2", "3", "4", "5"].map(key))]);
    s.fake.push(fake::t(0x1f2b0afd).t(fake::keyboard_message(150, friend(), "выбирай", keys)).i(2).i(1));
    s.wait("the keyboard", |app, _| app.chat.rows.iter().any(|row| row.message.body == "выбирай"));
    s.draw();
    assert!(s.app.ui.widget(&s.cx, ids!(bot_keys)).visible());
    let row = s.app.chat.rows.last().unwrap();
    assert_eq!((row.extras.buttons[0].len(), row.extras.inline_buttons().len()), (5, 0));
    let sent = s.fake.calls("messages.sendMessage");
    s.click(ids!(key_row0.key4));
    s.called("messages.sendMessage", sent + 1);
    s.draw();
    assert!(s.app.ui.widget(&s.cx, ids!(bot_keys)).visible(), "it stays after an answer");
}

#[test]
fn what_happens_elsewhere_appears_here() {
    let mut s = Stage::new();
    s.open(FRIEND);
    let friend = || fake::person(fake::FRIEND);
    s.fake.push(fake::t(0x1f2b0afd).t(fake::message(113, fake::FRIEND, friend(), "новое")).i(2).i(1));
    s.wait("the new message", |app, _| app.chat.rows.iter().any(|row| row.message.body == "новое"));
    s.fake.push(fake::t(0xe40370a3).t(fake::message(113, fake::FRIEND, friend(), "правка")).i(3).i(1));
    s.wait("the edit", |app, _| app.chat.rows.iter().any(|row| row.message.body == "правка"));
    s.fake.push(fake::t(0xa20db0e5).t(fake::t(0x1cb5c415).i(1).i(113)).i(4).i(1));
    s.wait("the deletion", |app, _| {
        app.chat.rows.iter().all(|row| row.message.id != message(113) || row.deleted_at_ms.is_some())
    });
    s.fake.push(fake::t(0x2a17bf5c).i(0).l(fake::FRIEND).t(fake::t(0x16bf744e)));
    s.wait("the typing line", |app, cx| app.ui.view(cx, ids!(typing_indicator)).visible());
    s.draw();
}

#[test]
fn home_lists_telegram_chats_while_discord_is_open() {
    let mut s = Stage::new();
    s.open(GROUP);
    s.click(ids!(discord_service));
    assert!(!s.app.chat.is_telegram());
    s.app.show_home(&mut s.cx, true);
    let friend = fake::person(fake::FRIEND);
    s.fake.push(fake::t(0x1f2b0afd).t(fake::message(113, fake::FRIEND, friend, "новое")).i(2).i(1));
    let row = |app: &App| app.chat.home_unread.iter().position(|chat| *chat == id(FRIEND)).map(|index| super::home::UNREAD[index]);
    s.wait("the unread chat", |app, cx| {
        row(app).is_some_and(|row| app.ui.view(cx, row).label(cx, ids!(home_preview)).text() == "новое")
    });
    s.draw();
    let row = row(&s.app).unwrap();
    s.click_in(row, ids!(home_pick));
    s.wait("the chat in Telegram", |app, _| app.chat.is_telegram() && app.chat.channel == Some(id(FRIEND)));
}

#[test]
#[cfg(all(windows, feature = "link-inspector"))]
fn a_place_is_picked_on_the_map_and_stays_in_its_chat() {
    use crate::map_view::{MapAction, MapViewWidgetRefExt};
    let mut s = Stage::new();
    s.open(GROUP);
    let form = |s: &mut Stage| {
        s.app.ui.view(&s.cx, ids!(attach_options)).set_visible(&mut s.cx, true);
        s.click(ids!(attach_location));
        assert!(s.app.ui.view(&s.cx, ids!(location_page)).visible());
        s.draw();
    };
    let fields = |s: &Stage| [ids!(location_lat), ids!(location_lon)].map(|id| s.app.ui.text_input(&s.cx, id).text());
    form(&mut s);
    let map = s.app.ui.map_view(&s.cx, ids!(location_map)).widget_uid();
    let actions = s.cx.capture_actions(|cx| cx.widget_action(map, MapAction::Picked(52.516_28, -13.377_71)));
    s.app.handle_event(&mut s.cx, &Event::Actions(actions));
    assert_eq!(fields(&s), ["52.516280", "-13.377710"]);
    s.click(ids!(location_send));
    s.called("messages.sendMedia", 1);
    assert_eq!(fields(&s), ["", ""]);

    form(&mut s);
    s.write(ids!(location_lat), "148");
    s.click(ids!(location_send));
    assert!(s.label(ids!(location_error)).starts_with("Широта"), "the box says what is wrong");
    s.app.close_modal(&mut s.cx);
    assert_eq!((fields(&s), s.label(ids!(location_error))), (["", ""].map(String::from), String::new()));
    assert!(s.app.chat.map.is_none());

    form(&mut s);
    s.write(ids!(location_lat), "48.85");
    s.open(FRIEND);
    assert!(s.app.chat.modal.is_none(), "the box belongs to its chat");
    assert_eq!(fields(&s), ["", ""], "a place typed for one chat must not wait in another");
    assert!(s.app.chat.map.is_none(), "the map stops loading with its form");
}

#[test]
fn a_contact_is_picked_from_the_list_or_typed() {
    let mut s = Stage::new();
    s.open(GROUP);
    let form = |s: &mut Stage| {
        s.app.ui.view(&s.cx, ids!(attach_options)).set_visible(&mut s.cx, true);
        s.click(ids!(attach_contact));
        s.wait("the contacts", |app, _| app.chat.contacts.len() == 1);
        s.draw();
    };
    let fields = |s: &Stage| {
        [ids!(contact_phone), ids!(contact_first), ids!(contact_last)].map(|id| s.app.ui.text_input(&s.cx, id).text())
    };
    let pick = |s: &mut Stage| {
        let list = s.app.ui.portal_list(&s.cx, ids!(share_contacts));
        let (_, row) = list.get_item(0).expect("a drawn row");
        let button = row.widget(&s.cx, ids!(share_pick));
        click(&mut s.app, &mut s.cx, button, Some((list.widget_uid(), row.widget_uid())));
    };
    form(&mut s);
    assert!(s.app.ui.view(&s.cx, ids!(contact_page)).visible());
    s.click(ids!(contact_send));
    assert!(s.label(ids!(contact_note)).starts_with("Нужны номер"), "the box says what is missing");
    s.write(ids!(contact_search), "нет такого");
    assert!(s.app.share_contacts(&s.cx).is_empty());
    assert_eq!(s.label(ids!(contact_note)), "Никого не найдено");
    s.write(ids!(contact_search), "КОВАЛЬ");
    s.draw();
    pick(&mut s);
    assert_eq!(fields(&s), ["+380501234567", "Оля", "Коваль"]);
    s.click(ids!(contact_send));
    s.called("messages.sendMedia", 1);
    assert_eq!(fields(&s), ["", "", ""]);
    assert!(s.app.chat.modal.is_none(), "the box closes with the message on its way");

    form(&mut s);
    s.app.chat.contacts[0].phone = None;
    s.draw();
    pick(&mut s);
    assert_eq!(fields(&s), ["", "Оля", "Коваль"], "a hidden number is typed by hand");
    s.write(ids!(contact_phone), "+49 30 1234567");
    s.click(ids!(contact_send));
    s.called("messages.sendMedia", 2);
}

#[test]
fn a_message_is_sent_later_or_quietly() {
    let mut s = Stage::new();
    s.open(FRIEND);
    assert_eq!(s.app.ui.text_input(&s.cx, ids!(draft)).text(), "облачный черновик", "typed on another device");
    s.write(ids!(draft), "");
    s.click(ids!(send_hour));
    assert_eq!(s.fake.calls("messages.sendMessage"), 0, "nothing to send yet");
    s.write(ids!(draft), "через час");
    s.click(ids!(send_hour));
    s.called("messages.sendMessage", 1);
    s.write(ids!(draft), "открыть календарь");
    s.click(ids!(schedule_toggle));
    assert!(s.app.chat.schedule_open);
    let month = s.app.chat.calendar.month;
    s.click(ids!(schedule_next));
    assert!(s.app.chat.calendar.month > month);
    s.draw();
}

#[test]
fn a_file_is_sent_and_one_that_failed_comes_back() {
    let mut s = Stage::new();
    s.open(FRIEND);
    let file = || MediaDraft {
        extra: vec![],
        size_bytes: 4,
        source: napas_telegram::MediaSource::Bytes(std::sync::Arc::from(&b"file"[..])),
        filename: "заметки.txt".into(),
        as_photo: false,
        can_send_as_photo: false,
    };
    s.write(ids!(draft), "подпись");
    s.app.chat.attachment_drafts.insert(id(FRIEND), file());
    s.click(ids!(send));
    s.called("messages.sendMedia", 1);
    assert!(s.fake.calls("upload.saveFilePart") >= 1);
    s.wait("the sent file", |app, _| app.chat.pending.is_empty());
    assert!(s.app.chat.attachment_drafts.is_empty());

    s.fake.refuse("messages.sendMedia", 400, "MEDIA_INVALID");
    s.app.chat.attachment_drafts.insert(id(FRIEND), file());
    s.click(ids!(send));
    s.wait("the file back", |app, _| app.chat.attachment_drafts.contains_key(&id(FRIEND)));
}

#[test]
fn files_open_and_messages_travel() {
    let mut s = Stage::new();
    s.open(FRIEND);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("notes.txt");
    s.send(Request::DownloadFile(id(FRIEND), message(104), path.clone(), None));
    s.wait("the saved file", |_, _| std::fs::read(&path).is_ok_and(|bytes| bytes == b"DATA"));
    s.send(Request::Forward {
        from_channel: id(FRIEND),
        messages: vec![message(101), message(102)],
        to_channels: vec![id(GROUP), id(NEWS)],
        comment: "глянь".into(),
        drop_author: true,
    });
    s.called("messages.forwardMessages", 2);
    s.called("messages.sendMessage", 2);
    s.send(Request::ToggleReaction { channel: id(FRIEND), message: message(101), emoji: "🔥".into(), add: true });
    s.called("messages.sendReaction", 1);
    s.fake.refuse("messages.sendReaction", 403, "PREMIUM_ACCOUNT_REQUIRED");
    s.send(Request::ToggleReaction { channel: id(FRIEND), message: message(101), emoji: "custom:913".into(), add: true });
    s.wait("the reason", |app, cx| app.ui.label(cx, ids!(status)).text().contains("Telegram Premium"));
    s.send(Request::Pin { channel: id(FRIEND), message: message(101), notify: false });
    s.called("messages.updatePinnedMessage", 1);
    s.send(Request::Unpin { channel: id(FRIEND), message: message(101) });
    s.called("messages.updatePinnedMessage", 2);
    s.draw();
}

#[test]
fn personas_are_made_changed_and_kept_on_disk() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    cx.with_vm(|vm| vm.capture_errors());
    let mut app = crate::test_app(&mut cx);
    app.persona_directory();
    app.open_settings(&mut cx, SettingsPage::Personas);
    assert_draws(&mut app, &mut cx);
    app.persona_ui.open(personas::Form::NewGroup, "Игры");
    assert_draws(&mut app, &mut cx);
    app.save_persona_form(&mut cx);
    let group = app.personas.groups.last().unwrap();
    assert_eq!((group.name.as_str(), group.personas.len()), ("Игры", 0));
    // The box went on to the first person of the new group.
    app.persona_ui.name = "Ночь".into();
    app.save_persona_form(&mut cx);
    let person = app.personas.groups.last().unwrap().personas[0].id.clone();
    app.persona_ui.ghost = true;
    app.persona_ui.sleep = Some([1380, 420]);
    assert_draws(&mut app, &mut cx);
    app.save_persona_form(&mut cx);
    let passport = app.personas.persona(&person).unwrap().1.passport.clone();
    assert!(passport.ghost);
    // As before a lock: wait for the writer first. Reading meanwhile would block the file's replacement.
    assert!(personas::flush_registry(), "the list is written in time");
    let stored = napas_core::personas::Registry::load(&crate::chat_worker::profile()).unwrap();
    assert_eq!(stored.persona(&person).unwrap().1.passport, passport);
}

#[test]
fn a_failed_pin_is_loaded_again_with_the_chat_list() {
    let mut s = Stage::new();
    s.fake.refuse("messages.search", 400, "PEER_ID_INVALID");
    s.open(FRIEND);
    s.called("messages.search", 1);
    assert!(s.app.chat.pinned.is_none());
    s.fake.restore("messages.search");
    s.send(Request::PinDialog(id(FRIEND), None, true));
    s.wait("the pin", |app, _| app.chat.pinned.is_some());
}

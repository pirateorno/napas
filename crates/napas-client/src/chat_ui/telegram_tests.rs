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
    s.wait("the profile", |app, cx| app.ui.label(cx, ids!(profile_about)).text().contains("о себе"));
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

//! What an account typed or attached but has not delivered yet. Switching between Telegram and
//! Discord replaces the chat state; this part is put aside and comes back with the same account.

use super::*;

#[derive(Default)]
pub(crate) struct Unsent {
    drafts: HashMap<EntityId, String>,
    pending: HashMap<EntityId, ChatMessage>,
    #[cfg(feature = "telegram")]
    stored_drafts: HashMap<EntityId, String>,
    #[cfg(feature = "telegram")]
    media: Media,
    #[cfg(feature = "telegram")]
    pending_media: HashMap<EntityId, MediaDraft>,
    #[cfg(feature = "telegram")]
    scheduled: HashMap<EntityId, schedule::Pending>,
    #[cfg(feature = "telegram")]
    polls: polls::Polls,
}

/// Files staged per chat. What does not fit into one album waits for the next message.
#[cfg(feature = "telegram")]
#[derive(Default)]
pub(crate) struct Media {
    staged: HashMap<EntityId, MediaDraft>,
    waiting: HashMap<EntityId, Vec<MediaDraft>>,
    /// Edited texts the server has not confirmed, by message.
    pub(super) edits: HashMap<EntityId, String>,
}

#[cfg(feature = "telegram")]
impl Media {
    pub(super) fn get(&self, channel: &EntityId) -> Option<&MediaDraft> {
        self.staged.get(channel)
    }

    pub(super) fn get_mut(&mut self, channel: &EntityId) -> Option<&mut MediaDraft> {
        self.staged.get_mut(channel)
    }

    pub(super) fn contains_key(&self, channel: &EntityId) -> bool {
        self.staged.contains_key(channel)
    }

    pub(super) fn insert(&mut self, channel: EntityId, draft: MediaDraft) {
        self.staged.insert(channel, draft);
    }

    /// The staged files were sent or dropped: the next waiting ones take their place.
    pub(super) fn remove(&mut self, channel: &EntityId) {
        self.staged.remove(channel);
        if let Some(waiting) = self.waiting.get_mut(channel) {
            if !waiting.is_empty() {
                self.staged.insert(channel.clone(), waiting.remove(0));
            }
            if waiting.is_empty() {
                self.waiting.remove(channel);
            }
        }
    }

    /// Files that were not delivered come back next to what is staged since.
    pub(super) fn give_back(&mut self, channel: &EntityId, draft: MediaDraft) {
        let refused = match self.staged.get_mut(channel) {
            Some(staged) => staged.append(draft).err(),
            None => {
                self.staged.insert(channel.clone(), draft);
                None
            }
        };
        if let Some(draft) = refused {
            self.waiting.entry(channel.clone()).or_default().push(draft);
        }
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.staged.is_empty() && self.waiting.is_empty()
    }
}

/// The text the user typed in a row; a sticker or a recording only has a placeholder.
pub(super) fn typed_text(row: &ChatMessage) -> Option<&str> {
    let body = row.message.body.as_str();
    (sticker_id(&row.message).is_none() && !body.is_empty() && !matches!(body, VOICE_BODY | ROUND_BODY)).then_some(body)
}

pub(super) const VOICE_BODY: &str = "[Голосовое]";
pub(super) const ROUND_BODY: &str = "[Кружок]";

/// Text given back goes under what is typed since.
pub(super) fn add_text(draft: &mut String, text: &str) {
    if !draft.is_empty() {
        draft.push('\n');
    }
    draft.push_str(text);
}

impl Unsent {
    /// The server's answer to one of these messages; returns whether it was one.
    fn settle(&mut self, id: &EntityId, channel: &EntityId, failed: bool) -> bool {
        #[cfg(feature = "telegram")]
        if let Some(pending) = self.scheduled.remove(id) {
            if !failed {
                if self.drafts.get(channel) == Some(&pending.text) {
                    self.drafts.remove(channel);
                }
                if self.media.get(channel) == pending.attachment.as_ref() {
                    self.media.remove(channel);
                }
            }
            return true;
        }
        #[cfg(feature = "telegram")]
        if let Some(text) = self.media.edits.remove(id) {
            if failed {
                add_text(self.drafts.entry(channel.clone()).or_default(), &text);
            }
            return true;
        }
        let Some(row) = self.pending.remove(id) else { return false };
        #[cfg(feature = "telegram")]
        if self.polls.settle(id, channel, failed) {
            return true;
        }
        #[cfg(feature = "telegram")]
        if let Some(media) = self.pending_media.remove(id)
            && failed
        {
            self.media.give_back(channel, media);
        }
        if failed && let Some(text) = typed_text(&row) {
            add_text(self.drafts.entry(channel.clone()).or_default(), text);
        }
        true
    }
}

impl ChatUi {
    fn own_id(&self) -> Option<EntityId> {
        self.snapshot.users.first().map(|user| user.id.clone())
    }

    /// Puts the account's unsent work aside before the chat state is replaced.
    pub(super) fn stash_unsent(&mut self) {
        let unsent = Unsent {
            drafts: std::mem::take(&mut self.drafts),
            pending: std::mem::take(&mut self.pending),
            #[cfg(feature = "telegram")]
            stored_drafts: std::mem::take(&mut self.stored_drafts),
            #[cfg(feature = "telegram")]
            media: std::mem::take(&mut self.attachment_drafts),
            #[cfg(feature = "telegram")]
            pending_media: std::mem::take(&mut self.pending_media),
            #[cfg(feature = "telegram")]
            scheduled: std::mem::take(&mut self.scheduled),
            #[cfg(feature = "telegram")]
            polls: std::mem::take(&mut self.polls),
        };
        if let Some(own) = self.own_id() {
            self.unsent.insert(own, unsent);
        }
    }

    /// Brings back the unsent work of the account in the new snapshot, and forgets that of
    /// another account of the same service.
    pub(super) fn restore_unsent(&mut self) {
        let Some(own) = self.own_id() else { return };
        let unsent = self.unsent.remove(&own);
        self.unsent.retain(|other, _| other.service != own.service);
        let Some(unsent) = unsent else { return };
        self.drafts = unsent.drafts;
        self.pending = unsent.pending;
        #[cfg(feature = "telegram")]
        {
            self.stored_drafts = unsent.stored_drafts;
            self.attachment_drafts = unsent.media;
            self.pending_media = unsent.pending_media;
            self.scheduled = unsent.scheduled;
            self.polls = unsent.polls;
            // Drafts settled while the other service was open: the worker could not take them then.
            if self.is_telegram() {
                let channels: HashSet<_> = self.drafts.keys().chain(self.stored_drafts.keys()).cloned().collect();
                for channel in channels {
                    let text = self.drafts.get(&channel).cloned().unwrap_or_default();
                    if self.stored_drafts.get(&channel).map_or("", String::as_str) != text
                        && self.send(Request::SaveDraft(channel.clone(), text.clone()))
                    {
                        self.stored_drafts.insert(channel, text);
                    }
                }
            }
        }
    }
}

impl App {
    /// An answer to a message sent before its service was left.
    pub(super) fn settle_unsent(&mut self, cx: &mut Cx, response: &Response) -> bool {
        let Response::Saved(id, channel, result) = response else { return false };
        let failed = result.is_err();
        if !self.chat.unsent.values_mut().any(|unsent| unsent.settle(id, channel, failed)) {
            return false;
        }
        if let Err(error) = result {
            self.status(cx, &format!("{error}. Неотправленное возвращено в черновик чата"));
        }
        true
    }

    /// A Telegram answer that arrived while Discord is open.
    #[cfg(feature = "telegram")]
    pub(super) fn away_response(&mut self, cx: &mut Cx, response: Response) {
        let response = match response {
            Response::Unread(unread) => return self.show_away_unread(cx, unread),
            response => response,
        };
        if self.settle_unsent(cx, &response) {
            return;
        }
        let Some((_, unsent)) = self.chat.unsent.iter_mut().find(|(own, _)| own.service.0 == "telegram") else { return };
        match response {
            Response::Unsent(channel, draft) => unsent.media.give_back(&channel, draft),
            Response::Forwarded(outcome) => {
                if !outcome.comment.is_empty()
                    && let Some(channel) = outcome.failed.first().or(outcome.uncommented.first())
                {
                    add_text(unsent.drafts.entry(channel.clone()).or_default(), &outcome.comment);
                }
                self.status(cx, &outcome.status);
            }
            _ => {}
        }
    }

    /// Puts undelivered text into the chat's draft.
    pub(super) fn return_text(&mut self, cx: &mut Cx, channel: &EntityId, text: &str) {
        if self.chat.channel.as_ref() != Some(channel) {
            let draft = self.chat.drafts.entry(channel.clone()).or_default();
            add_text(draft, text);
            #[cfg(feature = "telegram")]
            {
                let draft = draft.clone();
                self.store_draft(channel, &draft);
            }
            return;
        }
        if matches!(self.chat.compose, Some(Compose::Edit(_))) {
            add_text(&mut self.chat.draft_before_edit, text);
        } else {
            let input = self.ui.text_input(cx, ids!(draft));
            let mut draft = input.text();
            add_text(&mut draft, text);
            input.set_text(cx, &draft);
        }
        #[cfg(feature = "telegram")]
        self.save_open_draft(cx);
    }
}

#[cfg(all(test, windows, feature = "fixture-preview", feature = "telegram"))]
mod tests {
    use super::*;
    use napas_core::model::{ServiceId, StateSnapshot, UnifiedUser};

    fn id(service: &str, remote: &str) -> EntityId {
        EntityId { service: ServiceId(service.into()), remote: remote.into() }
    }

    fn state(service: &str, user: &str) -> Response {
        let user = UnifiedUser { id: id(service, user), display_name: user.into(), avatar_url: None };
        Response::Ready(Box::new(StateSnapshot { users: vec![user], ..Default::default() }))
    }

    fn file(name: &str) -> MediaDraft {
        MediaDraft {
            extra: vec![],
            size_bytes: 1,
            source: napas_telegram::MediaSource::Path(name.into()),
            filename: name.into(),
            as_photo: false,
            can_send_as_photo: false,
        }
    }

    fn row(channel: &EntityId, remote: &str, body: &str) -> ChatMessage {
        UnifiedMessage {
            id: id("telegram", remote),
            channel: channel.clone(),
            author: id("telegram", "me"),
            sent_at_unix_ms: 1,
            body: body.into(),
            attachments: vec![],
        }
        .into()
    }

    #[test]
    fn unsent_work_survives_a_visit_to_the_other_service() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        let (discord, telegram) = (id("discord", "c"), id("telegram", "c"));
        app.chat.service = Service::Discord;
        app.chat_response(&mut cx, state("discord", "me"));
        app.chat.drafts.insert(discord.clone(), "discord draft".into());

        app.chat.service = Service::Telegram;
        app.chat_response(&mut cx, Response::Ready(Box::default()));
        app.chat_response(&mut cx, state("telegram", "me"));
        assert!(app.chat.drafts.is_empty());
        let failed = row(&telegram, "m", "text");
        app.chat.pending.insert(failed.message.id.clone(), failed.clone());
        app.chat.pending_media.insert(failed.message.id.clone(), file("a"));
        app.chat.attachment_drafts.insert(telegram.clone(), file("b"));

        app.chat.service = Service::Discord;
        app.chat_response(&mut cx, Response::Ready(Box::default()));
        app.chat_response(&mut cx, state("discord", "me"));
        assert_eq!(app.chat.drafts.get(&discord).map(String::as_str), Some("discord draft"));
        app.away_response(&mut cx, Response::Saved(failed.message.id, telegram.clone(), Err("нет сети".into())));
        app.away_response(&mut cx, Response::Unsent(telegram.clone(), file("voice")));

        app.chat.service = Service::Telegram;
        app.chat_response(&mut cx, Response::Ready(Box::default()));
        app.chat_response(&mut cx, state("telegram", "me"));
        assert_eq!(app.chat.drafts.get(&telegram).map(String::as_str), Some("text"));
        assert_eq!(app.chat.attachment_drafts.get(&telegram).unwrap().len(), 3);

        // Another account of the same service never sees them.
        app.chat_response(&mut cx, state("telegram", "other"));
        assert!(app.chat.drafts.is_empty() && app.chat.attachment_drafts.is_empty());
        assert!(app.chat.unsent.keys().all(|own| own.service != telegram.service));
    }

    #[test]
    fn a_draft_put_aside_by_an_edit_is_stored() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        let (send, receive) = std::sync::mpsc::sync_channel(8);
        app.chat.outgoing = Some(send);
        app.chat.service = Service::Telegram;
        app.chat.channel = Some(id("telegram", "c"));
        app.ui.text_input(&cx, ids!(draft)).set_text(&mut cx, "draft");
        app.begin_edit(&mut cx, id("telegram", "m"), "edited");
        let saved = receive.try_iter().any(|request| matches!(request, Request::SaveDraft(_, body) if body == "draft"));
        assert!(saved);
        app.save_open_draft(&mut cx);
        assert_eq!(receive.try_iter().count(), 0, "the edit buffer is not a draft");
    }

    #[test]
    fn a_recording_the_queue_refused_comes_back_as_a_file() {
        let output = ToUIReceiver::default();
        let samples = vec![0.1; 48_000];
        let request = Request::SendVoice(row(&id("telegram", "c"), "m", VOICE_BODY), samples, 48_000.0);
        chat_worker::hand_back(request, output.sender());
        for _ in 0..500 {
            if let Ok(Response::Telegram(response)) = output.try_recv() {
                assert!(matches!(*response, Response::Unsent(_, file) if file.size_bytes > 0));
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("no recording");
    }

    #[test]
    fn a_refused_poll_is_kept_and_never_becomes_a_draft() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        app.chat.service = Service::Telegram;
        app.chat_response(&mut cx, state("telegram", "me"));
        let channel = id("telegram", "c");
        let sent = row(&channel, "m", "question");
        app.chat.polls.add(sent.message.id.clone(), Default::default());
        app.chat.pending.insert(sent.message.id.clone(), sent.clone());
        app.chat_response(&mut cx, Response::Saved(sent.message.id, channel.clone(), Err("нет сети".into())));
        assert!(app.chat.polls.refused(&channel) && app.chat.drafts.is_empty());
    }

    #[test]
    fn undelivered_text_joins_what_was_typed_since() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        app.chat.service = Service::Telegram;
        app.chat_response(&mut cx, state("telegram", "me"));
        let channel = id("telegram", "c");
        let sent = row(&channel, "m", "первое");
        app.chat.pending.insert(sent.message.id.clone(), sent.clone());
        app.chat.drafts.insert(channel.clone(), "второе".into());
        app.chat_response(&mut cx, Response::Saved(sent.message.id, channel.clone(), Err("нет сети".into())));
        assert_eq!(app.chat.drafts.get(&channel).map(String::as_str), Some("второе\nпервое"));
    }

    /// Telegram with the chat "c" open and a queue to read requests from.
    fn open_app(cx: &mut Cx) -> (App, std::sync::mpsc::Receiver<Request>, EntityId) {
        let mut app = crate::test_app(cx);
        app.chat.service = Service::Telegram;
        app.chat_response(cx, state("telegram", "me"));
        let (send, receive) = std::sync::mpsc::sync_channel(32);
        app.chat.outgoing = Some(send);
        let channel = id("telegram", "c");
        app.chat.channel = Some(channel.clone());
        (app, receive, channel)
    }

    #[test]
    fn every_failed_message_comes_back_in_the_open_chat() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let (mut app, _receive, channel) = open_app(&mut cx);
        for text in ["один", "два", "три"] {
            let sent = row(&channel, text, text);
            app.chat.pending.insert(sent.message.id.clone(), sent.clone());
            app.chat_response(&mut cx, Response::Saved(sent.message.id, channel.clone(), Err("нет сети".into())));
        }
        assert_eq!(app.ui.text_input(&cx, ids!(draft)).text(), "один\nдва\nтри");
    }

    #[test]
    fn a_failed_file_returns_its_caption_once() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let (mut app, _receive, _) = open_app(&mut cx);
        let closed = id("telegram", "closed");
        let sent = row(&closed, "m", "подпись");
        app.chat.pending.insert(sent.message.id.clone(), sent.clone());
        app.chat.pending_media.insert(sent.message.id.clone(), file("a"));
        app.chat_response(&mut cx, Response::Saved(sent.message.id, closed.clone(), Err("нет сети".into())));
        assert_eq!(app.chat.drafts.get(&closed).map(String::as_str), Some("подпись"));
        assert!(app.chat.attachment_drafts.contains_key(&closed));
    }

    #[test]
    fn a_refused_edit_goes_to_its_own_chat() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let (mut app, _receive, channel) = open_app(&mut cx);
        let message = id("telegram", "m");
        app.begin_edit(&mut cx, message.clone(), "старое");
        app.submit(&mut cx, "новое");
        // Still being edited here: the composer has the text already.
        app.ui.text_input(&cx, ids!(draft)).set_text(&mut cx, "новое");
        app.chat_response(&mut cx, Response::Saved(message.clone(), channel.clone(), Err("отказ".into())));
        assert_eq!(app.ui.text_input(&cx, ids!(draft)).text(), "новое");
        assert!(app.chat.draft_before_edit.is_empty());

        app.submit(&mut cx, "новое");
        app.cancel_compose(&mut cx);
        app.switch_draft(&mut cx, Some(&id("telegram", "other")));
        app.chat.channel = Some(id("telegram", "other"));
        app.chat_response(&mut cx, Response::Saved(message, channel.clone(), Err("отказ".into())));
        assert_eq!(app.chat.drafts.get(&channel).map(String::as_str), Some("новое"));
        assert!(app.ui.text_input(&cx, ids!(draft)).text().is_empty());
    }

    #[test]
    fn a_bot_button_leaves_the_composer_alone() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let (mut app, receive, channel) = open_app(&mut cx);
        app.ui.text_input(&cx, ids!(draft)).set_text(&mut cx, "черновик");
        app.chat.attachment_drafts.insert(channel.clone(), file("a"));
        let target = id("telegram", "m");
        for edit in [false, true] {
            app.chat.compose = Some(if edit { Compose::Edit(target.clone()) } else { Compose::Reply(target.clone()) });
            app.send_button_text(&mut cx, channel.clone(), "Меню");
            let sent: Vec<_> = receive.try_iter().collect();
            assert!(matches!(&sent[..], [Request::Send(row)] if row.message.body == "Меню" && row.reply_to.is_none()));
            assert_eq!(matches!(&app.chat.compose, Some(Compose::Edit(id)) if *id == target), edit);
            assert_eq!(matches!(&app.chat.compose, Some(Compose::Reply(id)) if *id == target), !edit);
        }
        assert_eq!(app.ui.text_input(&cx, ids!(draft)).text(), "черновик");
        assert!(app.chat.attachment_drafts.contains_key(&channel));
    }

    #[test]
    fn sending_clears_the_stored_draft() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let (mut app, receive, channel) = open_app(&mut cx);
        app.ui.text_input(&cx, ids!(draft)).set_text(&mut cx, "привет");
        app.save_open_draft(&mut cx);
        app.submit(&mut cx, "привет");
        assert!(receive.try_iter().any(|request| matches!(request, Request::SaveDraft(at, body) if at == channel && body.is_empty())));
    }

    #[test]
    fn a_jump_keeps_the_edit_and_another_chat_ends_it() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let (mut app, _receive, channel) = open_app(&mut cx);
        let other = id("telegram", "other");
        for id in [&channel, &other] {
            app.chat.snapshot.channels.push(napas_core::model::UnifiedChannel {
                id: id.clone(),
                guild: None,
                parent: None,
                name: id.remote.clone(),
                kind: ChannelKind::Direct,
                participants: Vec::new(),
                position: None,
                topic: None,
            });
        }
        app.ui.text_input(&cx, ids!(draft)).set_text(&mut cx, "черновик");
        app.begin_edit(&mut cx, id("telegram", "m"), "правка");
        app.open_chat(&mut cx, channel.clone(), Some(id("telegram", "old")));
        assert!(matches!(app.chat.compose, Some(Compose::Edit(_))));
        assert_eq!(app.ui.text_input(&cx, ids!(draft)).text(), "правка");
        app.open_chat(&mut cx, other, None);
        assert!(app.chat.compose.is_none());
        assert_eq!(app.chat.drafts.get(&channel).map(String::as_str), Some("черновик"));
    }

    #[test]
    fn a_text_scheduled_before_leaving_telegram_leaves_the_stored_draft() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let (mut app, receive, channel) = open_app(&mut cx);
        app.chat.stored_drafts.insert(channel.clone(), "завтра".into());
        // What is left after `settle` took the confirmed text out of the drafts.
        app.chat.stash_unsent();
        app.chat.restore_unsent();
        assert!(receive.try_iter().any(|request| matches!(request, Request::SaveDraft(at, body) if at == channel && body.is_empty())));
    }

    #[test]
    fn a_refused_vote_is_forgotten() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        app.chat.service = Service::Telegram;
        app.chat.voting.insert(id("telegram", "m"), (vec![], vec![vec![1]]));
        app.chat_response(&mut cx, Response::VoteFailed("опрос закрыт".into()));
        assert!(app.chat.voting.is_empty(), "the next click starts from the server's answer");
        assert_eq!(app.ui.label(&cx, ids!(status)).text(), "опрос закрыт");
    }

    #[test]
    fn a_refused_account_change_is_shown_on_its_page() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        app.chat.service = Service::Telegram;
        app.chat_response(&mut cx, Response::AccountFailed("Не удалось завершить сеанс".into()));
        assert_eq!(app.ui.label(&cx, ids!(sessions_status)).text(), "Не удалось завершить сеанс");
    }

    #[test]
    fn files_over_one_album_wait_for_the_next_message() {
        let channel = id("telegram", "c");
        let mut media = Media::default();
        for n in 0..11 {
            media.give_back(&channel, file(&n.to_string()));
        }
        assert_eq!(media.get(&channel).unwrap().len(), 10);
        media.remove(&channel);
        assert_eq!(media.get(&channel).unwrap().filename, "10");
        media.remove(&channel);
        assert!(media.is_empty());
    }
}

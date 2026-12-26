//! Search, drafts, typing notifications and message submission.

use super::*;

/// Seconds of typing pause before a draft is saved.
#[cfg(feature = "telegram")]
const DRAFT_SAVE_DELAY: f64 = 2.0;

/// What goes out instead of the draft: its text and attachment stay untouched.
#[cfg(feature = "telegram")]
pub(crate) enum Special {
    Sticker(napas_telegram::PackSticker),
    Suggestion(napas_telegram::PackSticker),
    Shared(napas_telegram::SharedMedia),
}

impl App {
    pub(crate) fn search(&mut self, cx: &mut Cx, query: String) {
        let query: String = query.trim().chars().take(256).collect();
        if query.is_empty() {
            self.clear_search(cx);
        } else {
            self.clear_message_pointer(cx);
            self.chat.query_revision += 1;
            self.chat.hits.clear();
            #[cfg(feature = "telegram")]
            self.chat.global_hits.clear();
            self.chat.query = query.clone();
            if self.chat.is_telegram() {
                cx.stop_timer(self.chat.search_timer);
                self.chat.search_timer = cx.start_timeout(0.3);
            } else {
                self.queue_search(cx);
            }
        }
        self.chat.rebuild_navigation();
        self.ui
            .portal_list(cx, ids!(nav_list))
            .set_first_id_and_scroll(0, 0.0);
        self.refresh_chat(cx);
    }

    pub(crate) fn queue_search(&self, cx: &mut Cx) {
        // The chat list searches chats by name: the dialogs locally and
        // public chats on the server. Only the header search reads messages.
        #[cfg(feature = "telegram")]
        if self.chat.is_telegram() && self.chat.search_scope.is_none() {
            self.chat.send(Request::SearchGlobal(
                self.chat.query_revision,
                self.chat.query.clone(),
            ));
            return;
        }
        let queued = self.chat.send(Request::Search(
            self.chat.query_revision,
            self.chat.query.clone(),
            self.chat.search_scope.clone(),
        ));
        self.status(
            cx,
            if queued {
                "Ищу…"
            } else {
                "Поиск недоступен"
            },
        );
    }

    pub(crate) fn clear_search(&mut self, cx: &mut Cx) {
        self.chat.search_scope = None;
        #[cfg(feature = "telegram")]
        self.chat.global_hits.clear();
        cx.stop_timer(self.chat.search_timer);
        self.chat.search_timer = Timer::default();
        self.chat.query_revision += 1;
        if !self.chat.query.is_empty() {
            self.chat.query.clear();
            self.chat.rebuild_navigation();
            self.chat.hits.clear();
            self.ui.text_input(cx, ids!(search)).set_text(cx, "");
            self.ui.text_input(cx, ids!(chat_search)).set_text(cx, "");
            let list = self.ui.portal_list(cx, ids!(chat));
            list.set_tail_range(self.chat.anchor.is_none());
            let index = self.chat.anchor.as_ref().and_then(|anchor| {
                self.chat
                    .rows
                    .iter()
                    .position(|row| &row.message.id == anchor)
            });
            list.set_first_id_and_scroll(
                index.unwrap_or_else(|| self.chat.rows.len().saturating_sub(1)),
                self.chat.chat_insets.anchor_offset(index),
            );
            self.status(cx, "");
        }
    }

    pub(crate) fn stop_typing(&mut self, cx: &mut Cx) {
        cx.stop_timer(self.chat.typing_timer);
        self.chat.typing_timer = Timer::default();
        if let Some(channel) = self.chat.typing.take() {
            self.chat.send(Request::Typing(channel, false));
        }
        self.refresh_chat(cx);
    }

    pub(crate) fn draft_changed(&mut self, cx: &mut Cx, text: &str) {
        // Typing pauses save the draft, so closing Napas keeps it. Editing a sent message is not one.
        #[cfg(feature = "telegram")]
        if self.chat.is_telegram() && !matches!(self.chat.compose, Some(Compose::Edit(_))) {
            cx.stop_timer(self.chat.draft_timer);
            self.chat.draft_timer = cx.start_timeout(DRAFT_SAVE_DELAY);
        }
        if self.chat.read_only() || text.trim().is_empty() {
            self.stop_typing(cx);
        } else if let Some(channel) = self.chat.channel.clone() {
            #[cfg(feature = "telegram")]
            let refresh_typing = self.chat.is_telegram()
                && unix_millis().saturating_sub(self.chat.telegram_typing_at) >= 4_000;
            #[cfg(not(feature = "telegram"))]
            let refresh_typing = false;
            if (self.chat.typing.is_none() || refresh_typing)
                && self.chat.send(Request::Typing(channel.clone(), true))
            {
                self.chat.typing = Some(channel);
                #[cfg(feature = "telegram")]
                {
                    self.chat.telegram_typing_at = unix_millis();
                }
            }
            cx.stop_timer(self.chat.typing_timer);
            self.chat.typing_timer = cx.start_timeout(3.0);
            self.refresh_chat(cx);
        }
    }

    pub(crate) fn cancel_compose(&mut self, cx: &mut Cx) {
        #[cfg(feature = "telegram")]
        {
            self.chat.edit_loading = None;
        }
        self.chat.quote = None;
        if self.chat.quote_source.take().is_some() {
            self.ui.view(cx, ids!(quote_picker)).set_visible(cx, false);
            self.ui.text_input(cx, ids!(quote_source)).set_text(cx, "");
        }
        if matches!(self.chat.compose.take(), Some(Compose::Edit(_))) {
            // The draft put aside by `begin_edit` comes back.
            let draft = std::mem::take(&mut self.chat.draft_before_edit);
            self.ui.text_input(cx, ids!(draft)).set_text(cx, &draft);
        }
        self.ui
            .view(cx, ids!(compose_context))
            .set_visible(cx, false);
    }

    pub(crate) fn switch_draft(&mut self, cx: &mut Cx, next: Option<&EntityId>) {
        if self.chat.channel.as_ref() == next {
            return;
        }
        cx.stop_timer(self.chat.peer_timer);
        self.chat.peer_typing = None;
        let draft = self.ui.text_input(cx, ids!(draft));
        if let Some(previous) = self.chat.channel.clone() {
            // Leaving mid-edit: the chat's draft is the one put aside, not the edit buffer.
            let text = if matches!(self.chat.compose, Some(Compose::Edit(_))) {
                std::mem::take(&mut self.chat.draft_before_edit)
            } else {
                draft.text()
            };
            #[cfg(feature = "telegram")]
            self.store_draft(&previous, &text);
            if text.is_empty() {
                self.chat.drafts.remove(&previous);
            } else {
                self.chat.drafts.insert(previous, text);
            }
        }
        let text = next
            .and_then(|channel| self.chat.drafts.remove(channel))
            .unwrap_or_default();
        draft.set_text(cx, &text);
    }

    /// Saves the open chat's draft after a typing pause.
    #[cfg(feature = "telegram")]
    pub(crate) fn save_open_draft(&mut self, cx: &mut Cx) {
        self.chat.draft_timer = Timer::default();
        if let Some(channel) = self.chat.channel.clone() {
            // Mid-edit the draft is the text put aside, not the edit buffer.
            let text = if matches!(self.chat.compose, Some(Compose::Edit(_))) {
                self.chat.draft_before_edit.clone()
            } else {
                self.ui.text_input(cx, ids!(draft)).text()
            };
            self.store_draft(&channel, &text);
        }
    }

    /// Hands a changed Telegram draft to the worker, which keeps and shares it.
    #[cfg(feature = "telegram")]
    pub(super) fn store_draft(&mut self, channel: &EntityId, text: &str) {
        let stored = self
            .chat
            .stored_drafts
            .get(channel)
            .map_or("", String::as_str);
        if !self.chat.is_telegram() || stored == text {
            return;
        }
        if self
            .chat
            .send(Request::SaveDraft(channel.clone(), text.to_owned()))
        {
            self.chat
                .stored_drafts
                .insert(channel.clone(), text.to_owned());
        }
    }

    /// The account's drafts as the worker stores them. Text being typed is kept:
    /// the open chat takes a new draft only while its input still shows the old one.
    #[cfg(feature = "telegram")]
    pub(super) fn apply_drafts(&mut self, cx: &mut Cx, drafts: Vec<napas_core::storage::Draft>) {
        let mut next: HashMap<EntityId, String> = drafts
            .into_iter()
            .map(|draft| (draft.channel, draft.body))
            .collect();
        for channel in self.chat.stored_drafts.keys() {
            next.entry(channel.clone()).or_default();
        }
        let input = self.ui.text_input(cx, ids!(draft));
        for (channel, body) in next {
            let old = self.chat.stored_drafts.remove(&channel).unwrap_or_default();
            if self.chat.channel.as_ref() == Some(&channel) {
                if input.text() == old && body != old {
                    input.set_text(cx, &body);
                }
            } else if self.chat.drafts.get(&channel).map_or("", String::as_str) == old {
                if body.is_empty() {
                    self.chat.drafts.remove(&channel);
                } else {
                    self.chat.drafts.insert(channel.clone(), body.clone());
                }
            }
            if !body.is_empty() {
                self.chat.stored_drafts.insert(channel, body);
            }
        }
        self.chat.rebuild_navigation();
        self.ui.redraw(cx);
    }

    pub(crate) fn submit(&mut self, cx: &mut Cx, text: &str) {
        self.submit_message(
            cx,
            text,
            #[cfg(feature = "telegram")]
            None,
        );
    }

    pub(crate) fn submit_message(
        &mut self,
        cx: &mut Cx,
        text: &str,
        #[cfg(feature = "telegram")] special: Option<Special>,
    ) {
        if self.chat.quote_source.is_some() {
            self.status(cx, "Выберите цитату или отмените выбор");
            return;
        }
        if self.chat.read_only() {
            return;
        }
        let (Some(channel), Some(author)) =
            (self.chat.channel.clone(), self.chat.snapshot.users.first().map(|user| user.id.clone()))
        else {
            return;
        };
        #[cfg(feature = "telegram")]
        let sending_sticker = special.is_some();
        #[cfg(feature = "telegram")]
        let suggestion = matches!(&special, Some(Special::Suggestion(_)));
        #[cfg(feature = "telegram")]
        if self
            .chat
            .scheduled
            .values()
            .any(|item| item.channel == channel)
        {
            self.status(cx, "Дождитесь подтверждения отложенной отправки");
            return;
        }
        #[cfg(not(feature = "telegram"))]
        let sending_sticker = false;
        let body = text.trim();
        #[cfg(feature = "telegram")]
        let attachment = self
            .chat
            .attachment_drafts
            .get(&channel)
            .cloned()
            .filter(|_| {
                !sending_sticker
                    && self.chat.is_telegram()
                    && !matches!(self.chat.compose, Some(Compose::Edit(_)))
            });
        #[cfg(feature = "telegram")]
        let has_attachment = attachment.is_some();
        #[cfg(feature = "telegram")]
        if self.chat.quote.is_some()
            && (has_attachment || sending_sticker || self.chat.schedule_open)
        {
            self.status(
                cx,
                "Для цитаты отправьте текст без вложений и отложенной отправки",
            );
            return;
        }
        #[cfg(feature = "telegram")]
        if attachment.as_ref().is_some_and(|a| !a.extra.is_empty())
            && (self.chat.quiet || self.chat.schedule_open)
        {
            self.status(cx, "Для альбома выберите обычную отправку");
            return;
        }
        #[cfg(not(feature = "telegram"))]
        let has_attachment = false;
        if body.is_empty() && !has_attachment {
            return;
        }
        let limit = self.chat.message_limit();
        if body.chars().take(limit + 1).count() > limit {
            self.status(cx, &format!("Максимум {limit} символов"));
            return;
        }
        if let Some(Compose::Edit(id)) = &self.chat.compose {
            let id = id.clone();
            if self.chat.saving.contains(&id) {
                return;
            }
            if !self
                .chat
                .send(Request::Edit(id.clone(), channel, body.into()))
            {
                self.status(cx, "Не удалось поставить изменение в очередь");
                return;
            }
            #[cfg(feature = "telegram")]
            self.chat.attachment_drafts.edits.insert(id.clone(), body.into());
            self.chat.saving.insert(id);
            self.stop_typing(cx);
            self.ui.redraw(cx);
            return;
        } else {
            #[cfg(feature = "telegram")]
            if !self.chat.schedule_open && self.legend_asleep(cx, &channel) {
                return;
            }
            let time = unix_millis();
            let id = local_message_id(&channel, time);
            let mut row: ChatMessage = UnifiedMessage {
                id: id.clone(),
                channel,
                author,
                sent_at_unix_ms: time,
                body: body.into(),
                attachments: Vec::new(),
            }
            .into();
            if let Some(Compose::Reply(target)) = &self.chat.compose {
                row.reply_to = Some(target.clone());
                if let Some(quote) = &self.chat.quote {
                    row.reply_preview = Some(quote.0.clone());
                    row.extras.quote = Some(quote.clone());
                } else {
                    row.reply_preview = self
                        .chat
                        .rows
                        .iter()
                        .find(|item| &item.message.id == target)
                        .map(|item| preview(&item.message.body));
                }
            }
            #[cfg(feature = "telegram")]
            if self.chat.schedule_open && self.chat.is_telegram() && !sending_sticker {
                self.schedule(cx, row, attachment);
                return;
            }
            #[cfg(feature = "telegram")]
            if let Some(attachment) = &attachment
                && !attachment.as_photo
            {
                let size_bytes = attachment.size_bytes;
                row.message
                    .attachments
                    .push(napas_core::model::UnifiedAttachment {
                        id: EntityId {
                            service: id.service.clone(),
                            remote: format!("{}:document", id.remote),
                        },
                        filename: attachment.filename.clone(),
                        url: String::new(),
                        content_type: None,
                        size_bytes,
                    });
            }
            let request = Request::Send(row.clone());
            #[cfg(feature = "telegram")]
            let request = if self.chat.quiet {
                Request::Quiet(row.clone(), attachment.clone())
            } else if let Some(Special::Sticker(sticker) | Special::Suggestion(sticker)) = special {
                row.message.attachments.push(sticker.attachment());
                Request::SendSticker(row.clone(), sticker)
            } else if let Some(Special::Shared(media)) = special {
                Request::SendShared(row.clone(), media)
            } else if let Some(attachment) = &attachment {
                Request::SendMedia(row.clone(), attachment.clone())
            } else {
                request
            };
            if !self.chat.send(request) {
                self.status(cx, "Не удалось поставить сообщение в очередь");
                return;
            }
            #[cfg(feature = "telegram")]
            if let Some(attachment) = attachment {
                self.chat.attachment_drafts.remove(&row.message.channel);
                self.chat.pending_media.insert(id.clone(), attachment);
            }
            self.chat.pending.insert(id, row.clone());
            self.chat.rows.push(row);
            let list = self.ui.portal_list(cx, ids!(chat));
            list.set_tail_range(true);
            list.set_first_id_and_scroll(self.chat.rows.len() - 1, 0.0);
        }
        self.stop_typing(cx);
        self.cancel_compose(cx);
        if !sending_sticker {
            self.ui.text_input(cx, ids!(draft)).set_text(cx, "");
        }
        #[cfg(feature = "telegram")]
        {
            self.close_stickers(cx);
            if suggestion {
                self.ui.text_input(cx, ids!(draft)).set_text(cx, "");
            }
            if suggestion || !sending_sticker {
                // The stored copy goes too, or the sent text comes back after a restart.
                self.save_open_draft(cx);
            }
            self.sync_suggestions(cx);
        }
        if has_attachment {
            self.refresh_chat(cx);
        } else {
            self.ui.redraw(cx);
        }
        self.leave_anchor(cx);
    }

    /// Writing in a chat opened at an old message returns to its end, or the answer stays unseen.
    pub(super) fn leave_anchor(&mut self, cx: &mut Cx) {
        if self.chat.anchor.is_some()
            && !self.chat.pending.is_empty()
            && let Some(channel) = self.chat.channel.clone()
        {
            self.open_latest(cx, channel);
        }
    }

    pub(crate) fn begin_edit(&mut self, cx: &mut Cx, id: EntityId, text: &str) {
        #[cfg(feature = "telegram")]
        {
            self.chat.schedule_open = false;
        }
        // The edit buffer is not the draft: keep the draft aside and stop its pending save.
        if !matches!(self.chat.compose, Some(Compose::Edit(_))) {
            #[cfg(feature = "telegram")]
            self.save_open_draft(cx);
            self.chat.draft_before_edit = self.ui.text_input(cx, ids!(draft)).text();
        }
        #[cfg(feature = "telegram")]
        cx.stop_timer(self.chat.draft_timer);
        self.chat.compose = Some(Compose::Edit(id));
        self.ui
            .label(cx, ids!(compose_title))
            .set_text(cx, "Редактирование сообщения");
        self.ui.text_input(cx, ids!(draft)).set_text(cx, text);
    }

    pub(crate) fn edit_body_matches(&self, cx: &Cx, body: &str) -> bool {
        let draft = self.ui.text_input(cx, ids!(draft)).text();
        #[cfg(feature = "telegram")]
        if self.chat.is_telegram() {
            return napas_telegram::composer_to_markdown(draft.trim()) == body;
        }
        draft.trim() == body
    }
}

/// Unique ID of a message that exists only until Telegram confirms it.
pub(crate) fn local_message_id(channel: &EntityId, time: i64) -> EntityId {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    EntityId {
        service: channel.service.clone(),
        remote: format!(
            "local:{time}:{}:{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ),
    }
}

#[cfg(all(test, feature = "telegram"))]
#[test]
fn cloud_drafts_fill_chats_without_overwriting_typed_text() {
    use napas_core::{
        model::{ChannelKind, ServiceId, UnifiedChannel},
        storage::Draft,
    };

    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    app.chat.service = Service::Telegram;
    let id = |remote: &str| EntityId {
        service: ServiceId("telegram".into()),
        remote: remote.into(),
    };
    for remote in ["1", "2"] {
        app.chat.snapshot.channels.push(UnifiedChannel {
            id: id(remote),
            guild: None,
            parent: None,
            name: format!("chat {remote}"),
            kind: ChannelKind::Direct,
            participants: Vec::new(),
            position: None,
            topic: None,
        });
    }
    let draft = |remote: &str, body: &str| Draft {
        channel: id(remote),
        body: body.into(),
        updated_at_ms: 1,
        synced: true,
    };
    app.chat.channel = Some(id("1"));
    let input = app.ui.text_input(&cx, ids!(draft));
    app.apply_drafts(&mut cx, vec![draft("1", "hello"), draft("2", "bye")]);
    assert_eq!(input.text(), "hello");
    assert_eq!(
        app.chat.drafts.get(&id("2")).map(String::as_str),
        Some("bye")
    );
    let other = app
        .chat
        .nav
        .iter()
        .find(|entry| entry.target == Destination::Channel(id("2")));
    assert_eq!(
        other.map(|entry| entry.preview.as_str()),
        Some("Черновик: bye")
    );

    // Typed text wins over a draft from another device; a draft cleared there goes.
    input.set_text(&mut cx, "my text");
    app.apply_drafts(&mut cx, vec![draft("1", "remote")]);
    assert_eq!(input.text(), "my text");
    assert!(!app.chat.drafts.contains_key(&id("2")));

    // Leaving the chat hands the typed text to the worker once.
    let (sender, requests) = std::sync::mpsc::sync_channel(8);
    app.chat.outgoing = Some(sender);
    app.switch_draft(&mut cx, Some(&id("2")));
    assert_eq!(
        app.chat.stored_drafts.get(&id("1")).map(String::as_str),
        Some("my text")
    );
    assert_eq!(
        app.chat.drafts.get(&id("1")).map(String::as_str),
        Some("my text")
    );
    let saved: Vec<_> = requests
        .try_iter()
        .filter_map(|request| match request {
            Request::SaveDraft(channel, text) => Some((channel, text)),
            _ => None,
        })
        .collect();
    assert_eq!(saved, [(id("1"), "my text".to_string())]);
    // open_chat moves the channel after switching drafts; coming back changes nothing.
    app.chat.channel = Some(id("2"));
    app.switch_draft(&mut cx, Some(&id("1")));
    app.chat.channel = Some(id("1"));
    assert_eq!(input.text(), "my text");
    app.switch_draft(&mut cx, Some(&id("2")));
    assert!(
        !requests
            .try_iter()
            .any(|request| matches!(request, Request::SaveDraft(..)))
    );
}

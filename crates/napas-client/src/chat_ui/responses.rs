//! Applies worker responses to the chat state and keeps the scroll position stable.

use super::*;
use napas_core::model::ReadState;

impl ChatUi {
    fn first_unread_index(&self, rows: &[ChatMessage], read: &ReadState) -> Option<usize> {
        let count = read.unread_count.filter(|&n| n > 0)? as usize;
        let incoming = |row: &ChatMessage| {
            row.deleted_at_ms.is_none() && !self.owned(&row.message.author)
        };
        // Telegram IDs may include the dialog ID, and the read message may be missing.
        let number = |id: &EntityId| id.remote.rsplit(':').next()?.parse::<u64>().ok();
        if let Some(last) = read.last_read_message.as_ref().and_then(number) {
            return rows.iter().position(|row| {
                incoming(row) && number(&row.message.id).is_some_and(|id| id > last)
            });
        }
        // A page can contain fewer incoming messages than the dialog's unread count.
        rows.iter()
            .enumerate()
            .rev()
            .filter(|(_, row)| incoming(row))
            .take(count)
            .last()
            .map(|(index, _)| index)
    }
}

#[test]
fn first_unread_index() {
    let chat = ChatUi::default();
    let id = |remote: &str| EntityId {
        service: napas_core::model::ServiceId("telegram".into()),
        remote: remote.into(),
    };
    let mut rows = [7, 9, 10, 11].map(|n| ChatMessage::from(UnifiedMessage {
        id: id(&format!("message:42:{n}")), channel: id("42"), author: id("1"),
        body: String::new(), sent_at_unix_ms: n, attachments: vec![],
    }));
    rows[1].deleted_at_ms = Some(12);
    let mut read = ReadState {
        channel: id("42"), last_read_message: Some(id("message:42:8")),
        unread_count: Some(1), mention_count: 0,
    };
    assert_eq!(chat.first_unread_index(&rows, &read), Some(2));
    assert_eq!(chat.first_unread_index(&rows[..2], &read), None);
    read.last_read_message = None;
    assert_eq!(chat.first_unread_index(&rows, &read), Some(3));
    read.unread_count = Some(20);
    assert_eq!(chat.first_unread_index(&rows, &read), Some(0));
    read.unread_count = Some(0);
    assert_eq!(chat.first_unread_index(&rows, &read), None);
}

/// Rows of one open chat kept in memory while scrolling up.
#[cfg(feature = "telegram")]
const MAX_LOADED_ROWS: usize = 5000;

impl App {
    pub(crate) fn drain_chat_responses(&mut self, cx: &mut Cx) {
        self.show_persona_report(cx);
        let start = Instant::now();
        #[cfg(all(windows, feature = "spotify"))]
        self.drain_music(cx);
        #[cfg(all(windows, feature = "link-inspector"))]
        self.drain_link_inspector(cx);
        #[cfg(all(windows, feature = "link-inspector"))]
        self.drain_map(cx);
        #[cfg(all(windows, feature = "telegram"))]
        self.drain_notifications(cx);
        self.chat.deferred_refresh = Some(false);
        #[cfg(all(feature = "telegram", not(target_os = "android")))]
        if let Ok((revision, result)) = self.chat.desktop_results.try_recv() {
            self.finish_desktop_job(cx, revision, result);
        }
        for index in 0..MAX_CHAT_RESPONSES_PER_SIGNAL {
            let Ok(response) = self.chat.incoming.try_recv() else {
                break;
            };
            #[cfg(feature = "telegram")]
            if self.storage_response(cx, &response) {
                continue;
            }
            if self.board_response(cx, &response) {
                continue;
            }
            match response {
                #[cfg(feature = "telegram")]
                Response::Telegram(response)
                    if self.chat.enabled(Service::Telegram)
                        // The board shows its people whichever service is open.
                        && (self.chat.is_telegram()
                            || matches!(*response, Response::DialogPhoto(..) | Response::TelegramMediaReset)) =>
                {
                    self.chat_response(cx, *response);
                }
                #[cfg(feature = "telegram")]
                Response::Telegram(response) => self.away_response(cx, *response),
                #[cfg(feature = "telegram")]
                Response::Unread(unread) if self.chat.is_telegram() => self.show_away_unread(cx, unread),
                #[cfg(feature = "telegram")]
                response @ (Response::Reminder(..) | Response::Reminders(_)) => self.chat_response(cx, response),
                response @ (Response::Cache(_) | Response::ModuleStatus(_)) => {
                    self.chat_response(cx, response);
                }
                response if !self.chat.is_telegram() && self.chat.enabled(Service::Discord) => {
                    self.chat_response(cx, response);
                }
                response => {
                    self.settle_unsent(cx, &response);
                }
            }
            if index + 1 == MAX_CHAT_RESPONSES_PER_SIGNAL || start.elapsed() >= CHAT_SIGNAL_BUDGET {
                SignalToUI::set_ui_signal();
                break;
            }
        }
        if self.chat.deferred_refresh.take() == Some(true) {
            self.refresh_chat(cx);
        }
        #[cfg(all(windows, feature = "telegram"))]
        self.chat.update_badge(false);
    }

    pub(crate) fn chat_response(&mut self, cx: &mut Cx, response: Response) {
        match response {
            #[cfg(feature = "telegram")]
            Response::Deleted(_) => {} // the board only, see `board_response`
            #[cfg(feature = "telegram")]
            Response::Unread(_) => return, // sent just before its service opened
            #[cfg(feature = "telegram")]
            Response::Reminders(reminders) => {
                self.chat.reminders = reminders;
                if self.chat.home {
                    self.render_home(cx);
                    self.ui.redraw(cx);
                }
                return;
            }
            #[cfg(feature = "telegram")]
            Response::Reminder(due, channel, id, text) => {
                if !self.vault_locked() && self.chat.enabled(Service::Telegram) {
                    #[cfg(feature = "telegram")]
                    self.chat.send(Request::ReminderShown(due, channel.clone(), id.clone()));
                    #[cfg(not(feature = "telegram"))]
                    let _ = due;
                    self.show_reminder(cx, channel, id, text);
                }
                return;
            }
            Response::Cache(result) => {
                self.chat.cache_pending = false;
                self.ui.button(cx, ids!(clear_cache)).set_enabled(cx, true);
                let text = match result {
                    Ok(bytes) if bytes < 1024 => format!("{bytes} Б"),
                    Ok(bytes) if bytes < 1024 * 1024 => format!("{:.1} КиБ", bytes as f64 / 1024.0),
                    Ok(bytes) => format!("{:.1} МиБ", bytes as f64 / (1024.0 * 1024.0)),
                    Err(error) => format!("Кэш недоступен · {error}"),
                };
                self.ui.label(cx, ids!(cache_size)).set_text(cx, &text);
            }
            Response::ModuleStatus(text) => {
                self.ui.label(cx, ids!(home_status)).set_text(cx, &text)
            }
            #[cfg(feature = "telegram")]
            Response::DialogFilters(folders, bots) => {
                self.chat.folders = folders;
                self.chat.bots = bots;
                if !self
                    .chat
                    .rail_folders()
                    .iter()
                    .any(|(folder, _)| *folder == self.chat.folder)
                {
                    self.chat.folder = TelegramFolder::All;
                }
                self.chat.rebuild_navigation();
                self.refresh_chat(cx);
            }
            #[cfg(feature = "telegram")]
            Response::TelegramDialogStates(dialogs, presence) => {
                self.chat.load_notify_defaults();
                let changed = |id: &EntityId| {
                    dialogs.get(id).and_then(|state| state.photo_id)
                        != self
                            .chat
                            .telegram_dialogs
                            .get(id)
                            .and_then(|state| state.photo_id)
                };
                self.chat.photos.retain(|id, _| !changed(id));
                self.chat.loaded_photos.retain(|id| !changed(id));
                if self.chat.pending_photos.iter().any(changed) {
                    self.chat.photo_generation += 1;
                    self.chat.pending_photos.clear();
                    self.chat.pending_previews.clear();
                }
                self.chat.telegram_dialogs = dialogs;
                self.chat.presence = presence;
                self.chat.rebuild_navigation();
                self.board_photos(cx);
            }
            #[cfg(feature = "telegram")]
            Response::TelegramDialogChanged(channel, dialog) => {
                let previous = self.chat.dialog_state(&channel);
                self.chat.telegram_dialogs.insert(channel.clone(), dialog);
                if previous.folder_id != dialog.folder_id {
                    self.chat.rebuild_navigation();
                } else if previous.mute_until == dialog.mute_until
                    && previous.read_outbox_max_id == dialog.read_outbox_max_id
                    && self.chat.channel.as_ref() != Some(&channel)
                {
                    return;
                }
            }
            #[cfg(feature = "telegram")]
            Response::TelegramPresence(user, presence) => {
                let current = self.chat.channel.as_ref() == Some(&user);
                let previous = self.chat.presence.insert(user, presence);
                if !current || previous == Some(presence) {
                    return;
                }
            }
            Response::Ready(state) => {
                #[cfg(feature = "telegram")]
                {
                    self.chat.telegram_connecting = false;
                    self.chat.pending_read = None;
                }
                self.stop_typing(cx);
                // The open chat's text joins the drafts put aside.
                self.switch_draft(cx, None);
                self.chat.stash_unsent();
                self.cancel_compose(cx);
                self.clear_search(cx);
                self.chat.channel = None;
                #[cfg(feature = "telegram")]
                {
                    self.chat.pinned = None;
                    // Possibly another account: its phone and username must not show here.
                    #[cfg(windows)]
                    self.chat.notifications.clear();
                    self.chat.voting.clear();
                    self.chat.creating_chat = false;
                    self.chat.own_profile = None;
                    self.chat.own_shown = Default::default();
                    for id in profile::OWN_FIELDS {
                        self.ui.text_input(cx, id).set_text(cx, "");
                    }
                    self.chat.contacts.clear();
                    self.chat.sessions.clear();
                    self.chat.profile = None;
                    self.chat.profile_card = None;
                    self.chat.story_feed.clear();
                    self.chat.story_feed_open = false;
                    self.chat.story_peer = None;
                    self.reload_stories(cx, 0.5);
                    self.chat.account = Default::default();
                    self.chat.inline = Default::default();
                    self.close_stickers(cx);
                    self.chat.picker = Default::default();
                    cx.stop_timer(self.chat.suggestions.timer);
                    self.chat.suggestions = Default::default();
                    self.ui.view(cx, ids!(suggestions)).set_visible(cx, false);
                    self.chat.gallery = Default::default();
                    self.chat.links = Default::default();
                    self.chat.upload_progress.clear();
                }
                self.chat.guild = None;
                self.chat.anchor = None;
                self.chat.rows.clear();
                self.clear_message_pointer(cx);
                #[cfg(feature = "telegram")]
                self.chat.pending_reactions.clear();
                self.chat.saving.clear();
                self.chat.formatted.clear();
                self.chat.revealed.clear();
                self.chat.page_revision += 1;
                self.ui.text_input(cx, ids!(draft)).set_text(cx, "");
                self.chat.snapshot = *state;
                self.chat.restore_unsent();
                self.chat.media_reveals.clear();
                self.chat.post_previews.clear();
                #[cfg(feature = "telegram")]
                self.chat.reset_originals();
                #[cfg(feature = "telegram")]
                {
                    self.chat.photo_generation += 1;
                    self.chat.older_history = OlderHistory::default();
                    self.chat.pending_photos.clear();
                    self.chat.photos.clear();
                    self.chat.loaded_photos.clear();
                    self.chat.pending_previews.clear();
                    self.chat.failed_previews.clear();
                    self.chat.preview_order.clear();
                    self.board_photos(cx);
                }
                #[cfg(feature = "telegram")]
                if self.chat.is_telegram() {
                    self.chat.tab = Tab::All;
                    self.chat.folder = TelegramFolder::All;
                    self.chat.folders.clear();
                    self.chat.reset_forums();
                    self.chat.bots.clear();
                    self.chat.telegram_dialogs.clear();
                    self.chat.presence.clear();
                    self.chat.telegram_name = self
                        .chat
                        .snapshot
                        .users
                        .first()
                        .map(|user| user.display_name.clone());
                    if !self.chat.snapshot.users.is_empty() {
                        self.show_telegram(cx, false);
                        self.status(cx, "");
                    }
                }
                self.chat.rebuild_navigation();
                let initial =
                    if self.chat.is_telegram() && !self.chat.snapshot.recent_messages.is_empty() {
                        self.chat.nav.first().and_then(|entry| match &entry.target {
                            Destination::Channel(id) => Some(id.clone()),
                            _ => None,
                        })
                    } else {
                        self.chat
                            .snapshot
                            .channels
                            .iter()
                            .find(|channel| channel.kind == ChannelKind::Direct)
                            .or_else(|| self.chat.snapshot.channels.first())
                            .map(|channel| channel.id.clone())
                    };
                #[cfg(feature = "telegram")]
                if let Some((channel, id)) = self.chat.reminder_target.take()
                    && self.chat.is_telegram() == (channel.service.0 == "telegram")
                {
                    self.open_chat(cx, channel, id);
                    self.refresh_chat(cx);
                    return;
                }
                if let Some(initial) = initial {
                    // Shown, not chosen: no read receipt until the user opens a chat.
                    self.chat.auto_opened = true;
                    self.open_chat(cx, initial, None);
                    self.chat.auto_opened = false;
                }
            }
            #[cfg(feature = "telegram")]
            Response::DialogRemoved(id) => {
                self.chat.snapshot.channels.retain(|item| item.id != id);
                self.chat
                    .snapshot
                    .read_states
                    .retain(|read| read.channel != id);
                self.chat
                    .snapshot
                    .recent_messages
                    .retain(|item| item.channel != id);
                self.chat.telegram_dialogs.remove(&id);
                self.chat.hits.retain(|hit| hit.channel != id);
                if self.chat.channel.as_ref() == Some(&id) {
                    self.close_stickers(cx);
                    self.chat.pinned = None;
                    self.chat.reset_originals();
                    self.switch_tab(cx, Tab::All);
                }
                self.chat.drafts.remove(&id);
                self.chat.rebuild_navigation();
            }
            #[cfg(any(feature = "telegram", feature = "discord-login"))]
            Response::Dialogs(state) => {
                self.chat.snapshot = *state;
                #[cfg(feature = "telegram")]
                {
                    let channels = &self.chat.snapshot.channels;
                    self.chat.comment_posts.retain(|thread, _| channels.iter().any(|c| &c.id == thread));
                    self.chat.relist_open_forums();
                }
                self.chat.rebuild_navigation();
                #[cfg(feature = "telegram")]
                if self.chat.is_telegram() && !self.chat.snapshot.users.is_empty() {
                    self.show_telegram(cx, false);
                }
                if self.chat.channel.is_none()
                    && let Some(entry) = self.chat.nav.first()
                    && let Destination::Channel(channel) = &entry.target
                {
                    self.chat.auto_opened = true;
                    self.open_chat(cx, channel.clone(), None);
                    self.chat.auto_opened = false;
                }
            }
            Response::Opened(revision, anchor, result) => match result {
                _ if revision != self.chat.page_revision => return,
                Ok((mut rows, read)) => {
                    let first_page = self.chat.opened_revision != Some(revision);
                    self.chat.opened_revision = Some(revision);
                    #[cfg(feature = "telegram")]
                    if read.unread_count == Some(0) {
                        self.chat_was_read(cx, &read.channel);
                    }
                    let entries = &mut self.chat.snapshot.read_states;
                    if let Some(existing) = entries
                        .iter_mut()
                        .find(|existing| existing.channel == read.channel)
                    {
                        *existing = read;
                    } else {
                        entries.push(read);
                    }
                    self.chat.rebuild_navigation();
                    rows.extend(
                        self.chat
                            .pending
                            .values()
                            .filter(|row| {
                                Some(&row.message.channel) == self.chat.channel.as_ref()
                                    && !rows
                                        .iter()
                                        .any(|existing| existing.message.id == row.message.id)
                            })
                            .cloned()
                            .collect::<Vec<_>>(),
                    );
                    if self.chat.query.is_empty() {
                        self.position_opened_page(cx, &rows, anchor.as_ref(), first_page);
                        self.status(cx, "");
                    }
                    self.chat.replace_page(rows);
                }
                Err(error) if self.chat.query.is_empty() => self.status(cx, &error.to_string()),
                Err(_) => {}
            },
            #[cfg(feature = "telegram")]
            Response::HistorySynced(revision) if revision == self.chat.page_revision => {
                self.chat.older_history.synced = true;
                // A chat Napas opened by itself is still unread: seeing its end reads it.
                if self.chat.pending_read.is_none() && self.chat.open_unread_count() > 0 {
                    self.chat.pending_read = self.chat.rows.iter().rev()
                        .find(|row| row.deleted_at_ms.is_none() && !self.chat.pending.contains_key(&row.message.id))
                        .map(|row| row.message.id.clone());
                    self.ui.portal_list(cx, ids!(chat)).redraw(cx);
                }
                if self.chat.older_history.near_start {
                    let list = self.ui.portal_list(cx, ids!(chat));
                    self.maybe_load_older_history(cx, &list);
                }
            }
            #[cfg(feature = "telegram")]
            Response::OlderHistory(revision, before, result)
                if revision == self.chat.page_revision
                    && self.chat.older_history.pending.as_ref() == Some(&before) =>
            {
                self.chat.older_history.pending = None;
                match result {
                    Ok((rows, has_more)) => self.prepend_history(cx, rows, has_more),
                    Err(error) if self.chat.query.is_empty() => self.status(cx, &error.to_string()),
                    Err(_) => {}
                }
            }
            Response::Search(revision, result) if revision == self.chat.query_revision => {
                match result {
                    Ok(hits) => {
                        self.status(
                            cx,
                            if hits.is_empty() {
                                "Ничего не найдено"
                            } else {
                                ""
                            },
                        );
                        self.chat.hits = hits;
                        let list = self.ui.portal_list(cx, ids!(chat));
                        list.set_tail_range(false);
                        list.set_first_id_and_scroll(0, 0.0);
                    }
                    Err(error) => self.status(cx, &error.to_string()),
                }
            }
            #[cfg(feature = "telegram")]
            Response::GlobalSearch(revision, found) if revision == self.chat.query_revision => {
                // A failed global lookup leaves the local chat matches alone.
                self.chat.global_hits = found.unwrap_or_default();
                self.chat.rebuild_navigation();
                self.refresh_chat(cx);
            }
            #[cfg(feature = "telegram")]
            Response::StoryFeed(feed) => self.story_feed_response(cx, feed.map_err(|error| error.to_string())),
            #[cfg(feature = "telegram")]
            Response::StoriesChanged => self.reload_stories(cx, 2.0),
            #[cfg(feature = "telegram")]
            Response::PeerStories(channel, found) => {
                self.peer_stories_response(cx, channel, found.map_err(|error| error.to_string()));
            }
            #[cfg(feature = "telegram")]
            Response::Profile(channel, card) => self.profile_response(cx, channel, card),
            #[cfg(feature = "telegram")]
            Response::PersonLogs(..) => {} // the board only, see `board_response`
            #[cfg(feature = "telegram")]
            Response::Presence(user, watched, spans) => self.presence_response(cx, user, watched, spans),
            #[cfg(feature = "telegram")]
            Response::OwnProfile(result) => self.own_profile_response(cx, result),
            #[cfg(feature = "telegram")]
            Response::Contacts(result) => self.contacts_response(cx, result),
            #[cfg(feature = "telegram")]
            Response::ContactSet(user, added) => self.contact_set_response(cx, user, added),
            #[cfg(feature = "telegram")]
            Response::ContactOpened(id) => self.contact_opened(cx, id),
            #[cfg(feature = "telegram")]
            Response::ChatCreated(result) => self.chat_created(cx, result.map_err(|error| error.to_string())),
            #[cfg(feature = "telegram")]
            Response::Sessions(result) => self.sessions_response(cx, result),
            #[cfg(feature = "telegram")]
            Response::SessionEnded(hash) => self.session_ended(cx, hash),
            #[cfg(feature = "telegram")]
            Response::AccountSettings(result) => self.account_settings_response(cx, result),
            #[cfg(feature = "telegram")]
            Response::InlineResults(revision, results) => self.inline_results(cx, revision, results),
            #[cfg(feature = "telegram")]
            Response::InlineSent(channel, result) => self.inline_sent(cx, channel, result),
            #[cfg(feature = "telegram")]
            Response::ProfilePhotos(channel, images) => {
                self.profile_photos_response(cx, channel, images)
            }
            #[cfg(feature = "telegram")]
            Response::Translation(revision, result)
                if revision == self.chat.edit_history_revision =>
            {
                self.ui.label(cx, ids!(edit_history_body)).set_text(
                    cx,
                    result
                        .as_deref()
                        .unwrap_or("Перевод недоступен. Попробуйте позже."),
                );
            }
            Response::MessageEdits(revision, result)
                if revision == self.chat.edit_history_revision =>
            {
                let text = match result {
                    Ok(edits) if edits.is_empty() => "Предыдущих версий нет".into(),
                    Ok(edits) => edits
                        .into_iter()
                        .rev()
                        .map(|(time, body)| {
                            let time = local_time(time).map_or_else(String::new, |date| {
                                date.strftime("%d.%m.%Y %H:%M:%S").to_string()
                            });
                            let body = if body.is_empty() {
                                "(пустой текст)"
                            } else {
                                &body
                            };
                            format!("{time}\n{body}")
                        })
                        .collect::<Vec<_>>()
                        .join("\n\n"),
                    Err(error) => error.to_string(),
                };
                self.ui
                    .label(cx, ids!(edit_history_body))
                    .set_text(cx, &text);
            }
            #[cfg(feature = "telegram")]
            Response::Pinned(revision, channel, row)
                if revision == self.chat.page_revision
                    && self.chat.channel.as_ref() == Some(&channel) =>
            {
                if self.chat.pinned.as_ref().map(|row| &row.message.id)
                    != row.as_ref().map(|row| &row.message.id)
                {
                    self.dismiss_message_menu(cx);
                }
                self.chat.confirm_unpin_all = false;
                self.chat.pinned = row;
            }
            #[cfg(feature = "telegram")]
            Response::ReactionsChanged(channel, id, reactions) => {
                self.show_reactions(&channel, &id, reactions);
            }
            #[cfg(feature = "telegram")]
            Response::ReactionToggled(channel, id, result) => {
                self.chat.pending_reactions.remove(&id);
                match result {
                    Ok(reactions) => self.show_reactions(&channel, &id, reactions),
                    Err(error) => self.status(cx, &format!("Не удалось изменить реакцию: {error}")),
                }
            }
            #[cfg(feature = "telegram")]
            Response::Incoming(row) => {
                if self.chat.channel.as_ref() == Some(&row.message.channel) {
                    self.chat.pending_read = Some(row.message.id);
                } else {
                    self.show_island(cx, row);
                }
            }
            #[cfg(feature = "telegram")]
            Response::UploadProgress(id, percent) => {
                if self.chat.pending.contains_key(&id) {
                    self.chat.upload_progress.insert(id, percent);
                    self.show_upload(cx);
                }
            }
            // Sent before the last service switch, and its account is not back yet.
            response @ Response::Saved(..) if self.settle_unsent(cx, &response) => {}
            Response::Saved(id, channel, result) => {
                #[cfg(feature = "telegram")]
                if self.chat.upload_progress.remove(&id).is_some() {
                    self.show_upload(cx);
                }
                #[cfg(feature = "telegram")]
                if let Some(pending) = self.chat.scheduled.remove(&id) {
                    match result {
                        Ok(_) => self.schedule_complete(cx, pending),
                        Err(error) => {
                            self.status(cx, &format!("Не удалось запланировать отправку. {error}"))
                        }
                    }
                    self.refresh_chat(cx);
                    return;
                }
                #[cfg(feature = "telegram")]
                if self.chat.polls.settle(&id, &channel, result.is_err()) {
                    self.chat.pending.remove(&id);
                    self.chat.rows.retain(|row| row.message.id != id);
                    if let Err(error) = result {
                        self.status(cx, &format!("{error}. Опрос сохранён: откройте «Опрос» в этом чате ещё раз"));
                    }
                    self.refresh_chat(cx);
                    return;
                }
                #[cfg(feature = "telegram")]
                if let Some(attachment) = self.chat.pending_media.remove(&id)
                    && result.is_err()
                {
                    self.chat.attachment_drafts.give_back(&channel, attachment);
                }
                #[cfg(feature = "telegram")]
                if let Ok(Some(row)) = &result
                    && row.edited_at_ms.is_some()
                    && self.chat.rows.iter().find(|old| old.message.id == id).is_none_or(|old| old.edited_at_ms != row.edited_at_ms)
                {
                    // The edit may have replaced the picture: the next draw asks for it again.
                    self.chat.post_previews.remove(&id);
                    self.chat.preview_order.retain(|item| *item != id);
                }
                #[cfg(feature = "telegram")]
                if let Ok(row) = &result {
                    let available = row.as_ref().filter(|row| row.deleted_at_ms.is_none());
                    self.chat.comment_posts.retain(|_, post| {
                        if post.id != id || post.channel != channel {
                            return true;
                        }
                        let Some(row) = available else { return false };
                        post.clone_from(&row.message);
                        true
                    });
                    if self.chat.pinned.as_ref().is_some_and(|pinned| {
                        pinned.message.id == id && pinned.message.channel == channel
                    }) {
                        self.chat.pinned = available.cloned();
                    }
                    if available.is_none()
                        && matches!(&self.chat.modal, Some(super::overlays::Modal::Forward(picker))
                            if picker.messages.contains(&id) && picker.source == channel)
                    {
                        self.close_forward_picker(cx);
                    }
                }
                let pending = self.chat.pending.remove(&id);
                self.chat.saving.remove(&id);
                #[cfg(feature = "telegram")]
                let edited = self.chat.attachment_drafts.edits.remove(&id);
                #[cfg(not(feature = "telegram"))]
                let edited: Option<String> = None;
                // What to give back on failure; an edit still open has its text in the composer.
                let typed = match &pending {
                    Some(row) => unsent::typed_text(row).map(str::to_owned),
                    None => edited.filter(|_| !matches!(&self.chat.compose, Some(Compose::Edit(target)) if *target == id)),
                };
                if let Ok(row) = &result {
                    let telegram = self.chat.is_telegram();
                    let recent = &mut self.chat.snapshot.recent_messages;
                    recent.retain(|message| {
                        message.id != id
                            && row.as_ref().is_none_or(|row| message.id != row.message.id)
                    });
                    if let Some(row) = row {
                        if !telegram {
                            recent.push(row.message.clone());
                            recent.sort_by_key(|message| message.sent_at_unix_ms);
                            recent.drain(..recent.len().saturating_sub(100));
                        } else if !recent.iter().any(|message| {
                            message.channel == channel
                                && message.sent_at_unix_ms > row.message.sent_at_unix_ms
                        }) {
                            recent.retain(|message| message.channel != channel);
                            recent.push(row.message.clone());
                        }
                    }
                    self.chat.rebuild_navigation();
                }
                if self.chat.channel.as_ref() == Some(&channel) {
                    self.chat.formatted.remove(&id);
                    self.chat.revealed.remove(&id);
                    match result {
                        Ok(row) => {
                            if row.as_ref().is_some_and(|row| row.deleted_at_ms.is_some()) {
                                #[cfg(feature = "telegram")]
                                if self.chat.edit_loading.as_ref() == Some(&id) {
                                    self.chat.edit_loading = None;
                                }
                                if matches!(&self.chat.compose, Some(Compose::Edit(target) | Compose::Reply(target)) if *target == id)
                                {
                                    self.cancel_compose(cx);
                                }
                                if self
                                    .chat
                                    .message_menu
                                    .as_ref()
                                    .is_some_and(|menu| menu.message == id)
                                {
                                    self.dismiss_message_menu(cx);
                                }
                            }
                            if let Some(updated) = &row
                                && matches!(&self.chat.compose, Some(Compose::Edit(target)) if *target == id)
                                && self.edit_body_matches(cx, &updated.message.body)
                            {
                                self.cancel_compose(cx);
                            }
                            if let Some(row) = &row
                                && row.message.id != id
                            {
                                self.chat.formatted.remove(&row.message.id);
                                self.chat.revealed.remove(&row.message.id);
                                self.chat
                                    .rows
                                    .retain(|existing| existing.message.id != row.message.id);
                            }
                            if let Some(index) = self
                                .chat
                                .rows
                                .iter()
                                .position(|existing| existing.message.id == id)
                            {
                                if let Some(row) = &row {
                                    self.chat.rows[index] = row.clone();
                                } else {
                                    self.chat.rows.remove(index);
                                }
                            } else if let Some(row) = &row
                                && (!self.chat.is_telegram()
                                    || self.chat.anchor.is_none()
                                    || pending.is_some())
                            {
                                self.chat.rows.push(row.clone());
                            }
                            self.chat
                                .rows
                                .sort_by_key(row_order);
                            for reply in self.chat.rows.iter_mut().filter(|reply| {
                                reply.extras.quote.is_none() && reply.reply_to.as_ref() == Some(&id)
                            }) {
                                reply.reply_preview =
                                    row.as_ref().map(|row| preview(&row.message.body));
                            }
                            if row.is_none() {
                                self.chat.hits.retain(|hit| hit.id != id);
                            }
                            self.status(cx, "");
                        }
                        Err(error) => {
                            if pending.is_some() {
                                self.chat.rows.retain(|row| row.message.id != id);
                            }
                            if let Some(text) = typed {
                                self.return_text(cx, &channel, &text);
                                self.status(cx, &format!("{error}. Неотправленный текст возвращён в черновик чата"));
                            } else {
                                self.status(cx, &error.to_string());
                            }
                        }
                    }
                } else if let Err(error) = result {
                    // The chat is closed: its own draft gets the text back.
                    if let Some(text) = typed {
                        self.return_text(cx, &channel, &text);
                        self.status(cx, &format!("{error}. Неотправленный текст возвращён в черновик чата"));
                    } else {
                        self.status(cx, &error.to_string());
                    }
                }
                if !self.chat.query.is_empty() {
                    self.search(cx, self.chat.query.clone());
                }
            }
            Response::Typing(channel, user, active)
                if self.chat.channel.as_ref() == Some(&channel) && !self.chat.owned(&user) =>
            {
                if active || self.chat.peer_typing.as_ref() == Some(&user) {
                    cx.stop_timer(self.chat.peer_timer);
                    self.chat.peer_typing = active.then_some(user);
                    self.chat.peer_timer = if active {
                        cx.start_timeout(if self.chat.is_telegram() { 6.0 } else { 8.0 })
                    } else {
                        Timer::default()
                    };
                }
            }
            Response::Status(status) => self.status(cx, &status),
            #[cfg(any(feature = "discord-login", feature = "telegram"))]
            Response::Users(users) => {
                for user in users {
                    if let Some(existing) = self
                        .chat
                        .snapshot
                        .users
                        .iter_mut()
                        .find(|item| item.id == user.id)
                    {
                        *existing = user;
                    } else {
                        self.chat.snapshot.users.push(user);
                    }
                }
            }
            #[cfg(feature = "telegram")]
            Response::TelegramLogin(update) => self.telegram_login(cx, update),
            #[cfg(feature = "telegram")]
            Response::EditText(id, channel, result) => {
                if self.chat.channel.as_ref() == Some(&channel)
                    && self.chat.edit_loading.as_ref() == Some(&id)
                {
                    self.chat.edit_loading = None;
                    match result {
                        Ok(text) => {
                            self.begin_edit(cx, id, &text);
                            self.status(cx, "");
                        }
                        Err(error) => self.status(cx, &error.to_string()),
                    }
                }
            }
            #[cfg(any(feature = "telegram", feature = "discord-login"))]
            Response::Read(read) => {
                #[cfg(feature = "telegram")]
                if read.unread_count == Some(0) {
                    self.chat_was_read(cx, &read.channel);
                }
                let entries = &mut self.chat.snapshot.read_states;
                if let Some(existing) = entries
                    .iter_mut()
                    .find(|entry| entry.channel == read.channel)
                {
                    *existing = read;
                } else {
                    entries.push(read);
                }
                self.chat.rebuild_navigation();
            }
            #[cfg(feature = "telegram")]
            Response::DialogPreview(channel, message) => {
                let recent = &mut self.chat.snapshot.recent_messages;
                recent.retain(|last| last.channel != channel);
                recent.extend(message);
                self.chat.rebuild_navigation();
            }
            #[cfg(feature = "telegram")]
            reply @ (Response::ForumTopicsFailed(..)
            | Response::TopicCreated(_)
            | Response::CommentsOpened(..)) => {
                self.forum_response(cx, reply);
                return;
            }
            #[cfg(feature = "telegram")]
            Response::InstalledStickers(result) => {
                match result {
                    Ok(index) => self.chat.suggestions.installed = index,
                    Err(_) => self.chat.suggestions.requested_packs = false,
                }
                self.render_suggestions(cx);
                return;
            }
            #[cfg(feature = "telegram")]
            Response::Suggested(emoji, result) => {
                self.chat.suggestions.pending.remove(&emoji);
                if let Ok(items) = result {
                    self.chat.suggestions.cache.insert(emoji, items);
                }
                self.render_suggestions(cx);
                return;
            }
            #[cfg(feature = "telegram")]
            Response::Gallery(rev, page) => {
                self.gallery_response(cx, rev, page.ok());
                return;
            }
            #[cfg(feature = "telegram")]
            Response::AccountFailed(text) => {
                self.account_status(cx, &text);
                self.status(cx, &text);
            }
            #[cfg(feature = "telegram")]
            Response::VoteFailed(text) => {
                self.chat.voting.clear();
                self.status(cx, &text);
            }
            #[cfg(feature = "telegram")]
            Response::CustomEmoji(pictures) => {
                custom_emoji::store(cx, pictures);
                self.ui.redraw(cx);
                return;
            }
            #[cfg(feature = "telegram")]
            reply @ (Response::StickerPacks(..)
            | Response::PackStickers(..)
            | Response::PackPreview(..)) => {
                self.sticker_response(cx, reply);
                return;
            }
            #[cfg(feature = "telegram")]
            Response::TelegramConnecting(connecting) => self.chat.telegram_connecting = connecting,
            #[cfg(feature = "telegram")]
            Response::TelegramMediaReset => {
                self.chat.forget_topic_requests();
                self.chat.photo_generation += 1;
                self.chat.pending_photos.clear();
                self.chat.pending_previews.clear();
                self.chat.failed_previews.clear();
                self.chat.photos.retain(|_, photo| photo.is_some());
                self.chat
                    .loaded_photos
                    .retain(|id| self.chat.photos.contains_key(id));
                self.chat
                    .post_previews
                    .retain(|_, preview| preview.is_some());
                self.chat
                    .preview_order
                    .retain(|id| self.chat.post_previews.contains_key(id));
                self.board_photos(cx);
            }
            #[cfg(feature = "telegram")]
            Response::ReplyOriginal(rev, id, original) if rev == self.chat.page_revision => {
                if self.chat.pending_originals.remove(&id) {
                    let original = original.filter(|message| {
                        message.id == id && Some(&message.channel) == self.chat.channel.as_ref()
                    });
                    cache_preview(
                        &mut self.chat.originals,
                        &mut self.chat.original_order,
                        128,
                        id,
                        original,
                    );
                    self.ui.portal_list(cx, ids!(chat)).redraw(cx);
                }
            }
            #[cfg(feature = "telegram")]
            Response::PostPreview(generation, id, revealed, preview)
                if generation == self.chat.photo_generation =>
            {
                self.chat.pending_previews.remove(&id);
                if revealed != self.chat.media_reveals.get(&id).copied() {
                    self.ui.portal_list(cx, ids!(chat)).redraw(cx);
                    return;
                }
                // PortalList owns tail tracking during row height changes. A late
                // thumbnail must never override a wheel gesture or an active fling.
                let failed = preview.as_ref().and_then(|preview| preview.failed.clone());
                let preview = preview.filter(|preview| failed.is_none() || preview.image.is_some()).map(|preview| PostPreview {
                    photo: preview
                        .image
                        .filter(|image| image.width > 0 && image.height > 0)
                        .map(|image| PostPhoto {
                            aspect: media_aspect(
                                (image.width, image.height),
                                image
                                    .animation
                                    .as_ref()
                                    .map(|frame| (frame.width, frame.height)),
                            ),
                            texture: image.into_new_texture(cx),
                        }),
                    link: preview.link.map(|link| PostLink {
                        url: link.url,
                        site: link.site,
                        title: link.title,
                        description: link.description,
                    }),
                });
                self.chat.preview_came(cx, &id, preview.is_some() && failed.is_none(), failed);
                if preview.is_none() && matches!(self.chat.post_previews.get(&id), Some(Some(_))) {
                    return; // the blurred picture stays
                }
                cache_preview(
                    &mut self.chat.post_previews,
                    &mut self.chat.preview_order,
                    48,
                    id,
                    preview,
                );
                if self.chat.gallery.tab.is_some() && self.profile_channel().is_some() {
                    self.ui.portal_list(cx, ids!(gallery_list)).redraw(cx);
                }
                self.ui.portal_list(cx, ids!(chat)).redraw(cx);
                return;
            }
            #[cfg(feature = "telegram")]
            Response::Drafts(drafts) => self.apply_drafts(cx, drafts),
            #[cfg(feature = "telegram")]
            Response::DraftUnsaved(channel, body, reason) => {
                // Forget the "stored" mark so the same text is sent again on the next change.
                if self.chat.stored_drafts.get(&channel) == Some(&body) {
                    self.chat.stored_drafts.remove(&channel);
                }
                self.status(cx, &reason);
            }
            #[cfg(feature = "telegram")]
            Response::Link(url, result) => {
                self.link_resolved(cx, url, result.map_err(|error| error.to_string()));
            }
            #[cfg(feature = "telegram")]
            Response::Forwarded(outcome) => self.forwarded(cx, *outcome),
            #[cfg(feature = "telegram")]
            Response::Unsent(channel, draft) => {
                self.chat.attachment_drafts.give_back(&channel, draft);
                self.refresh_chat(cx);
            }
            #[cfg(feature = "telegram")]
            Response::Voice(id, result) => {
                self.voice_loaded(cx, id, result.map_err(|error| error.to_string()));
            }
            #[cfg(feature = "telegram")]
            Response::Video(revision, result) => {
                self.video_loaded(cx, revision, result.map_err(|error| error.to_string()));
            }
            #[cfg(feature = "telegram")]
            Response::FullPhoto(revision, result)
                if revision == self.chat.lightbox_revision && self.chat.lightbox.is_some() =>
            {
                match result {
                    Ok(buffer) => {
                        let texture = buffer.into_new_texture(cx);
                        self.ui
                            .image(cx, ids!(lightbox_image))
                            .set_texture(cx, Some(texture));
                        self.lightbox_status(cx, "");
                    }
                    Err(error) => self
                        .lightbox_status(cx, &format!("Фото в полном размере недоступно: {error}")),
                }
            }
            #[cfg(all(feature = "telegram", not(target_os = "android")))]
            Response::FileSaved(id, result) => {
                let status = match result {
                    Ok(path) => format!("Файл сохранён: {}", path.display()),
                    Err(error) => format!("Не удалось сохранить файл: {error}"),
                };
                self.status(cx, &status);
                if self
                    .chat
                    .lightbox
                    .as_ref()
                    .is_some_and(|photo| photo.message == id)
                {
                    self.lightbox_status(cx, &status);
                }
            }
            #[cfg(feature = "telegram")]
            Response::DialogPhoto(generation, channel, image)
                if generation == self.chat.photo_generation =>
            {
                self.chat.pending_photos.remove(&channel);
                let photo = image.map(|image| image.into_new_texture(cx));
                self.island_photo(cx, &channel, photo.clone());
                self.ui.portal_list(cx, ids!(share_contacts)).redraw(cx);
                self.ui.flat_list(cx, ids!(member_list)).redraw(cx);
                cache_preview(
                    &mut self.chat.photos,
                    &mut self.chat.loaded_photos,
                    128,
                    channel,
                    photo,
                );
                self.board_photos(cx);
            }
            _ => return,
        }
        self.refresh_chat(cx);
    }

    #[cfg(feature = "telegram")]
    pub(crate) fn maybe_load_older_history(&mut self, cx: &mut Cx, list: &PortalListRef) {
        // Preload about one viewport before reaching the first loaded row.
        // Scroll actions can arrive before PortalList updates first_id during draw.
        self.chat.older_history.near_start = near_history_start(list);
        if !self.chat.older_history.synced
            || !self.chat.older_history.near_start
            || !self.chat.is_telegram()
            || !self.ui.view(cx, ids!(chat_root)).visible()
            || !self.chat.query.is_empty()
            || !self.chat.older_history.has_more
            || self.chat.older_history.pending.is_some()
        {
            return;
        }
        let (Some(channel), Some(first)) = (&self.chat.channel, self.chat.rows.first()) else {
            return;
        };
        let before = first.message.id.clone();
        if !self.chat.pending.contains_key(&before)
            && self.chat.send(Request::OlderHistory(
                self.chat.page_revision,
                channel.clone(),
                before.clone(),
            ))
        {
            self.chat.older_history.pending = Some(before);
            self.status(cx, "");
        }
    }

    #[cfg(feature = "telegram")]
    pub(crate) fn prepend_history(
        &mut self,
        cx: &mut Cx,
        mut older: Vec<ChatMessage>,
        has_more: bool,
    ) {
        {
            // An older page can only overlap the start of the loaded rows: checking just that
            // edge keeps each page linear instead of re-hashing the whole history.
            let mut known: HashSet<_> = self
                .chat
                .rows
                .iter()
                .take(older.len() + 64)
                .map(|row| row.message.id.clone())
                .collect();
            older.retain(|row| known.insert(row.message.id.clone()));
        }
        // shortcut: a hard cap instead of a sliding window (that needs "load newer" paging);
        // reopening the chat at a message reaches anything older.
        let full = self.chat.rows.len() + older.len() >= MAX_LOADED_ROWS;
        self.chat.older_history.has_more = has_more && !older.is_empty() && !full;
        if full && has_more {
            self.status(cx, "Загружено слишком много сообщений: откройте поиск, чтобы перейти к более старым");
        }
        let added = older.len();
        if added == 0 {
            return;
        }
        let list = self.ui.portal_list(cx, ids!(chat));
        if self.chat.query.is_empty() && !self.chat.rows.is_empty() {
            let first = list.first_id().min(self.chat.rows.len() - 1);
            let mut offset = list.scroll_position();
            if first == 0 {
                // The old first row loses its header spacer. It can also lose its
                // date divider and author when the boundary joins a message group.
                offset += self.chat.chat_insets.top;
                let row = &self.chat.rows[0].message;
                let previous = &older[added - 1].message;
                let date = local_time(row.sent_at_unix_ms).map(|time| time.date());
                if date.is_some()
                    && date == local_time(previous.sent_at_unix_ms).map(|time| time.date())
                    && let Some((_, item)) = list.get_item(0)
                {
                    offset += drawn_height(cx, item.view(cx, ids!(date_line)).area());
                    if grouped_rows(&older[added - 1], &self.chat.rows[0]) {
                        offset += 3.0 + drawn_height(cx, item.view(cx, ids!(author_header)).area());
                    }
                }
            }
            list.set_tail_range(false);
            list.set_first_id_and_scroll_in_place(first + added, offset);
            self.chat.older_history.near_start = false;
        }
        // Moves the loaded rows once per page: at the 5000-row cap that is one memmove of a few
        // MB, far below a frame, so no deque.
        older.append(&mut self.chat.rows);
        self.chat.rows = older;
        list.redraw(cx);
    }

    pub(crate) fn position_opened_page(
        &mut self,
        cx: &mut Cx,
        rows: &[ChatMessage],
        anchor: Option<&EntityId>,
        first_page: bool,
    ) {
        let list = self.ui.portal_list(cx, ids!(chat));
        let index =
            |rows: &[ChatMessage], id: &EntityId| rows.iter().position(|row| &row.message.id == id);
        let anchor_index = anchor.and_then(|id| index(rows, id));
        let found_anchor =
            anchor_index.is_some() && anchor.and_then(|id| index(&self.chat.rows, id)).is_none();
        let unread = self.chat.opening_read.as_ref()
            .and_then(|read| self.chat.first_unread_index(rows, read));
        if first_page || found_anchor || unread.is_some() {
            if unread.is_some() {
                self.chat.opening_read = None;
            }
            if anchor_index.is_some() {
                self.chat.highlight = Some(cx.start_timeout(1.5));
            }
            let target = anchor_index.or(unread).map(|i| albums::span(rows, i).start);
            list.set_tail_range(target.is_none());
            list.set_first_id_and_scroll(
                target.unwrap_or_else(|| rows.len().saturating_sub(1)),
                self.chat.chat_insets.anchor_offset(target),
            );
        } else if anchor.is_none() && list.is_at_end() {
            if self.chat.rows.last().map(|row| &row.message.id)
                != rows.last().map(|row| &row.message.id)
            {
                list.set_tail_range(true);
                list.set_first_id_and_scroll(rows.len().saturating_sub(1), 0.0);
            }
        } else if let Some(first) = self.chat.rows.get(list.first_id())
            && let Some(first_index) = index(rows, &first.message.id)
        {
            list.set_first_id_and_scroll_in_place(first_index, list.scroll_position());
        }
        list.redraw(cx);
    }
}

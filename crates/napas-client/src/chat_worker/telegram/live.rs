//! The connected account: cache projection, request handling and update events.

use super::*;
use napas_core::storage::MediaKind;

/// The number Telegram gave a message, without its dialog.
fn message_number(id: &EntityId) -> Option<i32> {
    id.remote.rsplit(':').next()?.parse().ok()
}

impl Live {
    pub(super) async fn open(profile: &Path, session: TelegramSession, ghost: bool, archivist: &Archivist) -> ChatResult<Self> {
        let (client, events) = rpc(session.start()).await?;
        let account = client.account();
        let folder = profile.join("accounts").join(&account.id.remote);
        let store = StorageEngine::open(&folder, MEDIA_BUDGET)?;
        let now = napas_discord::local::unix_millis() / 1000;
        const DAY: i64 = 24 * 60 * 60;
        // Sessions left open by the last run ended when Napas stopped watching them.
        if let Err(error) = store.close_stale_presence() {
            eprintln!("presence log: {error}");
        }
        if let Err(error) = store.prune_presence(now - 30 * DAY, now - 90 * DAY) {
            eprintln!("presence log: {error}");
        }
        let mut snapshot = store.read_client_state(&account.id.service)?;
        let saved = client.saved_messages().await;
        if let Some(channel) = snapshot
            .channels
            .iter_mut()
            .find(|channel| channel.id == saved.id)
        {
            channel.name = saved.name;
        } else {
            snapshot.channels.push(saved);
        }
        let dialog_states = client.cached_dialog_states()?;
        snapshot.users.retain(|user| user.id != account.id);
        snapshot.users.insert(0, account);
        Ok(Self {
            ghost,
            client,
            events: Some(events),
            autoload: store.autoload()?,
            store,
            jobs: archivist.jobs(folder),
            snapshot,
            folders: Vec::new(),
            bots: HashSet::new(),
            dialog_states,
            presence: HashMap::new(),
            cards: mpsc::unbounded_channel(),
            dialog_updates_during_refresh: None,
            presence_during_refresh: HashMap::new(),
            channel: None,
            reads_during_refresh: HashSet::new(),
            picker_revision: 0,
            picker_tasks: Vec::new(),
            chat_slots: Arc::new(Semaphore::new(6)),
            previews_during_refresh: HashSet::new(),
            drafts_during_refresh: Default::default(),
            link_chats: Vec::new(),
            deleted_during_history: None,
            reactions_during_history: None,
            topics: HashMap::new(),
            comments: HashMap::new(),
        })
    }

    pub(super) fn dialog_states_response(&self) -> Response {
        Response::TelegramDialogStates(self.dialog_states.clone(), self.presence.clone())
    }

    pub(super) fn apply_dialog_changes(
        &mut self,
        changes: Vec<(EntityId, DialogChange)>,
        output: Option<&ToUISender<Response>>,
    ) -> ChatResult<()> {
        if let Some(pending) = &mut self.dialog_updates_during_refresh {
            pending.extend(changes.iter().cloned());
        }
        let mut changed = false;
        for (id, change) in changes {
            let state = self.dialog_states.entry(id.clone()).or_default();
            let before = *state;
            state.apply(change);
            if *state != before {
                changed = true;
                if let Some(output) = output {
                    publish(output, Response::TelegramDialogChanged(id, *state));
                }
            }
        }
        if changed {
            self.client.save_dialog_states(&self.dialog_states)?;
        }
        Ok(())
    }

    pub(super) fn apply_snapshot(&mut self, mut snapshot: StateSnapshot) -> ChatResult<()> {
        let reads = std::mem::take(&mut self.reads_during_refresh);
        let previews = std::mem::take(&mut self.previews_during_refresh);
        let channels: HashSet<_> = snapshot
            .channels
            .iter()
            .map(|channel| &channel.id)
            .collect();
        snapshot
            .recent_messages
            .retain(|message| !previews.contains(&message.channel));
        snapshot.recent_messages.extend(
            self.snapshot
                .recent_messages
                .iter()
                .filter(|message| {
                    previews.contains(&message.channel) && channels.contains(&message.channel)
                })
                .cloned(),
        );
        let recent: HashMap<_, _> = snapshot
            .recent_messages
            .iter()
            .enumerate()
            .map(|(index, message)| (message.channel.clone(), index))
            .collect();
        for cached in &self.snapshot.recent_messages {
            let index = recent.get(&cached.channel).copied();
            if channels.contains(&cached.channel)
                && index.is_none_or(|index| {
                    let remote = &snapshot.recent_messages[index];
                    remote.id != cached.id && remote.sent_at_unix_ms <= cached.sent_at_unix_ms
                })
                && let Some(saved) = self.store.chat_message(&cached.id)?
                && saved.deleted_at_ms.is_some()
            {
                if let Some(index) = index {
                    snapshot.recent_messages[index] = saved.message;
                } else {
                    snapshot.recent_messages.push(saved.message);
                }
            }
        }
        snapshot
            .read_states
            .retain(|read| !reads.contains(&read.channel));
        snapshot.read_states.extend(
            self.snapshot
                .read_states
                .iter()
                .filter(|read| reads.contains(&read.channel) && channels.contains(&read.channel))
                .cloned(),
        );
        for user in &self.snapshot.users {
            if !snapshot.users.iter().any(|entry| entry.id == user.id) {
                snapshot.users.push(user.clone());
            }
        }
        self.store.insert_missing_messages(&snapshot.recent_messages)?;
        self.snapshot = snapshot;
        self.relist_topics()?;
        self.list_comments();
        self.store
            .replace_client_state(&service(), &self.snapshot)?;
        // Joined link chats are dialogs now; the rest stay listed but are not cached.
        let links = std::mem::take(&mut self.link_chats);
        for channel in links {
            self.add_link_chat(channel);
        }
        Ok(())
    }

    /// Lists a chat opened from a link so it can be opened like a dialog.
    pub(super) fn add_link_chat(&mut self, channel: napas_core::model::UnifiedChannel) {
        if self.has_channel(&channel.id) {
            return;
        }
        self.snapshot.read_states.push(ReadState {
            channel: channel.id.clone(),
            last_read_message: None,
            unread_count: None,
            mention_count: 0,
        });
        self.snapshot.channels.push(channel.clone());
        self.link_chats.push(channel);
    }

    async fn open_link(
        &mut self,
        link: String,
        join: bool,
        output: &ToUISender<Response>,
    ) -> Response {
        let Some(parsed) = napas_telegram::TelegramLink::parse(&link) else {
            return Response::Link(link, Err("Ссылка не ведёт в Telegram-чат".into()));
        };
        let result = if join {
            rpc(self.client.join_link(parsed)).await
        } else {
            rpc(self.client.resolve_link(parsed)).await
        };
        if let Ok(napas_telegram::LinkTarget::Chat { channel, .. }) = &result
            && !self.has_channel(&channel.id)
        {
            self.add_link_chat(channel.clone());
            publish(output, Response::Dialogs(Box::new(self.snapshot.clone())));
        }
        Response::Link(link, result)
    }

    pub(super) async fn request(
        &mut self,
        request: Request,
        output: &ToUISender<Response>,
        photo_slots: &Arc<Semaphore>,
        previews: &mut JoinSet<Option<(u128, Vec<u8>)>>,
    ) {
        let picker_revision = match &request {
            Request::SavedGifs(rev)
            | Request::StickerPacks(rev)
            | Request::PackStickers(rev, _)
            | Request::PackPreview(rev, _) => Some(*rev),
            _ => None,
        };
        if let Some(rev) = picker_revision
            && self.picker_revision != rev
        {
            self.picker_revision = rev;
            for task in self.picker_tasks.drain(..) {
                task.abort();
            }
        }
        let response = match request {
            Request::Typing(_, _) if self.ghost => return,
            Request::Typing(channel, active) => {
                let _ = tokio::time::timeout(
                    Duration::from_secs(2),
                    self.client.set_typing(&channel, active),
                )
                .await;
                return;
            }
            Request::SaveDraft(channel, body) => match self.store_local_draft(channel.clone(), body.clone()) {
                // Disk failed: nothing is kept, the UI must not think it is.
                Err(error) => Response::DraftUnsaved(channel, body, format!("Черновик не сохранён: {error}")),
                Ok(draft) => match self.push_draft(draft).await {
                    // A list sent before this save must not erase it in the UI.
                    Ok(()) => self.drafts_response(),
                    Err(error) => Response::Status(format!(
                        "Черновик сохранён только на этом устройстве: {error}"
                    )),
                },
            },
            Request::OpenComments(channel, post) => self.open_comments(channel, post, output).await,
            request @ (Request::ForumTopics(_) | Request::CreateTopic(..)) => {
                match self.forum_request(request, output).await {
                    Some(response) => response,
                    None => return,
                }
            }
            Request::OpenLink(link) => self.open_link(link, false, output).await,
            Request::JoinLink(link) => self.open_link(link, true, output).await,
            Request::CreateChat(new) => {
                let result = rpc(self.client.create_chat(new)).await;
                if let Ok((channel, _)) = &result {
                    self.add_link_chat(channel.clone());
                    publish(output, Response::Dialogs(Box::new(self.snapshot.clone())));
                }
                Response::ChatCreated(result)
            }
            Request::Presence(user, watch) => {
                let now = napas_discord::local::unix_millis() / 1000;
                let result = (|| {
                    if let Some(watch) = watch {
                        self.store.set_presence_watched(&user, watch)?;
                        if !watch {
                            self.store.forget_presence(&user)?;
                        }
                    }
                    let watched = self.store.presence_watched(&user.service)?.contains(&user);
                    Ok::<_, napas_core::storage::StorageError>((watched, self.store.presence_log(&user, crate::online_chart::since(&jiff::ZonedDateTime::now()), now)?))
                })();
                match result {
                    Ok((watched, spans)) => Response::Presence(user, watched, spans),
                    Err(error) => Response::Status(format!("Журнал онлайна: {error}")),
                }
            }
            Request::PersonLogs(users, watch) => {
                let now = napas_discord::local::unix_millis() / 1000;
                // All that is kept: the chart draws less, its comparison needs three weeks.
                let since = now - 90 * 24 * 60 * 60;
                let result = (|| {
                    let mut logs = Vec::new();
                    for user in users {
                        if let Some(watch) = watch {
                            self.store.set_presence_watched(&user, watch)?;
                            if !watch {
                                self.store.forget_presence(&user)?;
                            }
                        }
                        logs.push(crate::chat_worker::PersonLog {
                            watched: self.store.is_presence_watched(&user)?,
                            spans: self.store.presence_log(&user, since, now)?,
                            events: self.store.person_events(&user)?,
                            user,
                        });
                    }
                    Ok::<_, napas_core::storage::StorageError>((logs, self.store.napas_away(&service(), since, now)?))
                })();
                Response::PersonLogs(result.map_err(Into::into))
            }
            Request::ReadThrough(channel, id, count) => {
                if self.ghost || self.channel.as_ref() != Some(&channel) {
                    return;
                }
                let mut read = self.read_state(&channel);
                // A newer arrival queues its own receipt when it reaches the viewport.
                if read.unread_count != Some(count) {
                    return;
                }
                let result: ChatResult<ReadState> = async {
                    tokio::time::timeout(Duration::from_secs(2), self.client.read_through(&channel, &id)).await??;
                    self.topic_read(&channel, count, output)?;
                    read.last_read_message = Some(id);
                    read.unread_count = Some(0);
                    self.record_read(read.clone())?;
                    Ok(read)
                }.await;
                match result {
                    Ok(read) => Response::Read(read),
                    Err(error) => action_error("отметить прочитанным", error.as_ref()),
                }
            }
            Request::MarkRead(channel) => match rpc(self.client.mark_as_read(&channel)).await {
                Ok(()) => {
                    let mut read = self.read_state(&channel);
                    read.unread_count = Some(0);
                    read.mention_count = 0;
                    match self.record_read(read.clone()) {
                        Ok(()) => Response::Read(read),
                        Err(error) => Response::Status(format!("Прочитано. Ошибка кэша: {error}")),
                    }
                }
                Err(error) => action_error("отметить прочитанным", error.as_ref()),
            },
            Request::MarkFolderRead(channels) => {
                let mut failed = 0;
                for channel in channels {
                    match rpc(self.client.mark_as_read(&channel)).await {
                        Ok(()) => {
                            let mut read = self.read_state(&channel);
                            read.unread_count = Some(0);
                            read.mention_count = 0;
                            if self.record_read(read.clone()).is_err() {
                                failed += 1;
                            }
                            publish(output, Response::Read(read));
                        }
                        Err(_) => failed += 1,
                    }
                }
                Response::Status(if failed == 0 { "Папка прочитана".into() } else { format!("Не удалось отметить чатов: {failed}") })
            }
            Request::MarkUnread(channel) => match rpc(self.client.mark_unread(&channel)).await {
                Ok(()) => {
                    let mut read = self.read_state(&channel);
                    // The mark shows as one unread, as dialog_model reads unread_mark.
                    read.unread_count = Some(read.unread_count.unwrap_or_default().max(1));
                    match self.record_read(read.clone()) {
                        Ok(()) => Response::Read(read),
                        Err(error) => Response::Status(format!("Отмечено. Ошибка кэша: {error}")),
                    }
                }
                Err(error) => action_error("отметить непрочитанным", error.as_ref()),
            },
            Request::ClearMentions(channel) => {
                match rpc(self.client.clear_mentions(&channel)).await {
                    Ok(()) => {
                        let mut read = self.read_state(&channel);
                        read.mention_count = 0;
                        match self.record_read(read.clone()) {
                            Ok(()) => Response::Read(read),
                            Err(error) => Response::Status(format!(
                                "Упоминания прочитаны. Ошибка кэша: {error}"
                            )),
                        }
                    }
                    Err(error) => action_error("прочитать упоминания", error.as_ref()),
                }
            }
            Request::MuteChat(channel, until) => {
                let result = rpc(self.client.set_muted(&channel, until)).await;
                match result {
                    Ok(until) => {
                        if let Err(error) = self.apply_dialog_changes(
                            vec![(channel, DialogChange::MuteUntil(until))],
                            Some(output),
                        ) {
                            Response::Status(format!("Настройки изменены. Ошибка кэша: {error}"))
                        } else {
                            Response::Status(
                                if until != 0 {
                                    "Уведомления выключены"
                                } else {
                                    "Уведомления включены"
                                }
                                .into(),
                            )
                        }
                    }
                    Err(error) => action_error("изменить уведомления", error.as_ref()),
                }
            }
            Request::ArchiveChat(channel, archived) => {
                let result = rpc(self.client.set_archived(&channel, archived)).await;
                match result {
                    Ok(folder) => {
                        if let Err(error) = self.apply_dialog_changes(
                            vec![(channel, DialogChange::Folder(folder))],
                            Some(output),
                        ) {
                            Response::Status(format!("Чат перемещён. Ошибка кэша: {error}"))
                        } else {
                            Response::Status(
                                if archived {
                                    "Чат перемещён в архив"
                                } else {
                                    "Чат возвращён из архива"
                                }
                                .into(),
                            )
                        }
                    }
                    Err(error) => action_error("переместить чат", error.as_ref()),
                }
            }
            Request::Search(revision, query, channel) => Response::Search(
                revision,
                self.search(&query, channel.as_ref(), output).await,
            ),
            Request::MessageEdits(revision, id) => {
                Response::MessageEdits(revision, self.store.message_edits(&id).map_err(Into::into))
            }
            Request::Quiet(row, None) => {
                let result = self.send(&row, output, true).await.map(Some);
                Response::Saved(row.message.id, row.message.channel, result)
            }
            Request::Send(row) => {
                let result = self.send(&row, output, false).await.map(Some);
                Response::Saved(row.message.id, row.message.channel, result)
            }
            Request::Edit(id, channel, text) => {
                let result = self.edit(&channel, &id, &text, output).await.map(Some);
                Response::Saved(id, channel, result)
            }
            Request::Delete(id, channel) => {
                let result = self.delete(&channel, &id).await.map(|()| None);
                if result.is_ok() {
                    if let Some(deleted) = &mut self.deleted_during_history {
                        deleted.insert(id.clone());
                    }
                    self.update_dialog_preview(&channel, Some(output));
                }
                Response::Saved(id, channel, result)
            }
            Request::Forward {
                from_channel,
                messages,
                to_channels,
                comment,
                drop_author,
            } => {
                let (mut failed, mut uncommented, mut reason) = (Vec::new(), Vec::new(), None);
                for to in &to_channels {
                    match self.forward(&from_channel, &messages, to, &comment, drop_author, output).await {
                        Ok(None) => {}
                        Ok(Some(warning)) => {
                            uncommented.push(to.clone());
                            reason = reason.or(Some(warning));
                        }
                        Err(error) => {
                            failed.push(to.clone());
                            reason = reason.or(Some(error));
                        }
                    }
                }
                let status = forward_summary(to_channels.len() - failed.len(), to_channels.len(), reason);
                Response::Forwarded(Box::new(Forwarded {
                    from: from_channel,
                    messages,
                    comment,
                    drop_author,
                    failed,
                    uncommented,
                    status,
                }))
            }
            Request::ToggleReaction {
                channel,
                message,
                emoji,
                add,
            } => {
                let result = self
                    .toggle_reaction(&channel, &message, &emoji, add, output)
                    .await;
                Response::ReactionToggled(channel, message, result)
            }
            Request::EditText(id, channel) => {
                let result = rpc(self.client.message(&channel, &id))
                    .await
                    .map(|message| message.text);
                Response::EditText(id, channel, result)
            }
            Request::Moderate(chat, member, action) => {
                let done = self.client.moderate(&chat, &member, action);
                let output = output.clone();
                previews.spawn(async move {
                    publish(
                        &output,
                        match rpc(done).await {
                            Ok(()) => Response::Status(action.done().into()),
                            Err(error) => action_error("изменить права участника", error.as_ref()),
                        },
                    );
                    None
                });
                return;
            }
            Request::SearchGlobal(revision, query) => {
                let found = self.client.search_global(&query);
                let output = output.clone();
                previews.spawn(async move {
                    let found = rpc(found).await.map_err(|error| error.to_string());
                    publish(&output, Response::GlobalSearch(revision, found));
                    None
                });
                return;
            }
            Request::InlineQuery(revision, channel, bot, query) => {
                let job = self.client.inline_query(&channel, bot, query);
                let output = output.clone();
                previews.spawn(async move {
                    let result = rpc(job).await.map_err(|e| e.to_string()).map(|results| {
                        let thumbs = results
                            .items
                            .iter()
                            .map(|item| {
                                item.thumb.as_deref().and_then(|b| crate::telegram_media::image_buffer(b, 320))
                            })
                            .collect();
                        (results, thumbs)
                    });
                    publish(&output, Response::InlineResults(revision, result));
                    None
                });
                return;
            }
            Request::SendInline(channel, query_id, id) => {
                let job = self.client.send_inline(&channel, query_id, id);
                let output = output.clone();
                previews.spawn(async move {
                    let result = rpc(job).await.map_err(|e| e.to_string());
                    publish(&output, Response::InlineSent(channel, result));
                    None
                });
                return;
            }
            Request::BotButton(channel, id, data) => {
                let press = self.client.bot_callback(&channel, &id, data);
                let output = output.clone();
                previews.spawn(async move {
                    let status = match rpc(press).await {
                        Ok(answer) => answer.unwrap_or_default(),
                        Err(error) => format!("Бот не ответил: {error}"),
                    };
                    if !status.is_empty() {
                        publish(&output, Response::Status(status));
                    }
                    None
                });
                return;
            }
            Request::AccountSettings(edit) => {
                use crate::chat_worker::{AccountSettings, AccountSettingsEdit as Edit};
                let output = output.clone();
                let send = move |result: crate::chat_worker::ChatResult<AccountSettings>| {
                    publish(
                        &output,
                        Response::AccountSettings(result.map_err(|e| e.to_string())),
                    );
                };
                match edit {
                    Edit::LoadAutoload => send(Ok(AccountSettings::Autoload(self.autoload))),
                    Edit::SetAutoload(rules) => {
                        send(
                            self.store
                                .save_autoload(&rules)
                                .map(|()| {
                                    self.autoload = rules;
                                    AccountSettings::Autoload(rules)
                                })
                                .map_err(Into::into),
                        );
                    }
                    Edit::LoadPrivacy => {
                        let job = self.client.privacy();
                        previews.spawn(async move {
                            send(rpc(job).await.map(AccountSettings::Privacy));
                            None
                        });
                    }
                    Edit::SetPrivacy(key, option) => {
                        let job = self.client.set_privacy(key, option);
                        previews.spawn(async move {
                            send(rpc(job).await.map(|rule| AccountSettings::Privacy(vec![(key, rule)])));
                            None
                        });
                    }
                    Edit::LoadNotify => {
                        let job = self.client.notify_defaults();
                        previews.spawn(async move {
                            send(rpc(job).await.map(AccountSettings::Notify));
                            None
                        });
                    }
                    Edit::SetNotify(scope, value) => {
                        let job = self.client.set_notify_default(scope, value);
                        previews.spawn(async move {
                            send(rpc(job).await.map(|()| AccountSettings::Notify(vec![(scope, value)])));
                            None
                        });
                    }
                }
                return;
            }
            Request::OwnProfile(edit) => {
                let output = output.clone();
                let send = move |result: Result<Option<napas_telegram::OwnProfile>, String>| {
                    publish(&output, Response::OwnProfile(result));
                };
                match edit {
                    crate::chat_worker::OwnProfileEdit::Load => {
                        let job = self.client.own_profile();
                        previews.spawn(async move {
                            send(rpc(job).await.map(Some).map_err(|error| {
                                match error.downcast_ref::<napas_telegram::TelegramError>() {
                                    Some(napas_telegram::TelegramError::Request(rpc))
                                        if napas_telegram::server_failure(rpc) =>
                                    {
                                        "сбой на стороне Telegram, откройте раздел позже".into()
                                    }
                                    _ => error.to_string(),
                                }
                            }));
                            None
                        });
                    }
                    crate::chat_worker::OwnProfileEdit::Save(profile, old) => {
                        // The server's profile afterwards, success or not: a half-applied save
                        // (name changed, username refused) must not look applied in the UI.
                        let job = self.client.update_own_profile(profile, old);
                        let reload = self.client.own_profile();
                        previews.spawn(async move {
                            let saved = rpc(job).await;
                            let current = rpc(reload).await.ok();
                            match (saved, current) {
                                (Ok(()), current) => {
                                    if current.is_some() {
                                        send(Ok(current));
                                    }
                                    send(Ok(None));
                                }
                                (Err(error), current) => {
                                    if let Some(current) = current {
                                        send(Ok(Some(current)));
                                    }
                                    send(Err(error.to_string()));
                                }
                            }
                            None
                        });
                    }
                    crate::chat_worker::OwnProfileEdit::Photo(path) => {
                        let job = self.client.set_own_photo(path);
                        previews.spawn(async move {
                            send(rpc(job).await.map(|()| None).map_err(|e| e.to_string()));
                            None
                        });
                    }
                }
                return;
            }
            Request::Account(request) => {
                use crate::chat_worker::AccountRequest;
                let output = output.clone();
                let error = |action: &str, error: Box<dyn std::error::Error + Send + Sync>| {
                    Response::AccountFailed(format!("Не удалось {action}: {error}"))
                };
                match request {
                    AccountRequest::OpenContact(channel) => {
                        let id = channel.id.clone();
                        if !self.has_channel(&id) {
                            self.add_link_chat(channel);
                            publish(&output, Response::Dialogs(Box::new(self.snapshot.clone())));
                        }
                        Response::ContactOpened(id)
                    }
                    AccountRequest::Contacts => {
                        let job = self.client.contacts();
                        previews.spawn(async move {
                            publish(&output, Response::Contacts(rpc(job).await.map_err(|e| e.to_string())));
                            None
                        });
                        return;
                    }
                    AccountRequest::Sessions => {
                        let job = self.client.sessions();
                        previews.spawn(async move {
                            publish(&output, Response::Sessions(rpc(job).await.map_err(|e| e.to_string())));
                            None
                        });
                        return;
                    }
                    AccountRequest::SetContact(user, name, add) => {
                        let job = self.client.set_contact(&user, name, add);
                        previews.spawn(async move {
                            publish(&output, match rpc(job).await {
                                Ok(()) => Response::ContactSet(user, add),
                                Err(e) => error(if add { "добавить контакт" } else { "удалить контакт" }, e),
                            });
                            None
                        });
                        return;
                    }
                    AccountRequest::EndSession(hash) => {
                        let job = self.client.end_session(hash);
                        previews.spawn(async move {
                            publish(&output, match rpc(job).await {
                                Ok(()) => Response::SessionEnded(hash),
                                Err(e) => error("завершить сеанс", e),
                            });
                            None
                        });
                        return;
                    }
                }
            }
            Request::Profile(channel) => {
                let seen = self.cards.0.clone();
                let photos = self.client.profile_photos(&channel, 10);
                let slots = photo_slots.clone();
                let photo_output = output.clone();
                let photo_channel = channel.clone();
                previews.spawn(async move {
                    let bytes = rpc(photos).await.unwrap_or_default();
                    let mut images = Vec::new();
                    for bytes in bytes {
                        let Ok(slot) = slots.clone().acquire_owned().await else { break };
                        if let Some((Some(image), _)) = decode_image(slot, bytes, 640).await {
                            images.push(image);
                        }
                    }
                    publish(&photo_output, Response::ProfilePhotos(photo_channel, images));
                    None
                });
                let card = self.client.profile(&channel);
                let output = output.clone();
                previews.spawn(async move {
                    let card = rpc(card)
                        .await
                        .map(Box::new)
                        .map_err(|error| error.to_string());
                    if let Ok(card) = &card {
                        let _ = seen.send((**card).clone());
                    }
                    publish(&output, Response::Profile(channel, card));
                    None
                });
                return;
            }
            Request::StoryFeed => {
                let feed = self.client.story_feed();
                let output = output.clone();
                previews.spawn(async move {
                    publish(&output, Response::StoryFeed(rpc(feed).await));
                    None
                });
                return;
            }
            Request::PeerStories(channel) => {
                let stories = self.client.peer_stories(&channel);
                let output = output.clone();
                previews.spawn(async move {
                    publish(&output, Response::PeerStories(channel, rpc(stories).await));
                    None
                });
                return;
            }
            Request::Gallery(rev, channel, tab, offset) => {
                let page = self.client.gallery(channel, tab, offset);
                let output = output.clone();
                previews.spawn(async move {
                    publish(&output, Response::Gallery(rev, rpc(page).await));
                    None
                });
                return;
            }
            Request::InstalledStickers => {
                let index = self.client.installed_stickers();
                let output = output.clone();
                previews.spawn(async move {
                    publish(&output, Response::InstalledStickers(transfer(index).await));
                    None
                });
                return;
            }
            Request::Suggest(emoji) => {
                let items = self.client.suggested_stickers(emoji.clone());
                let output = output.clone();
                previews.spawn(async move {
                    publish(&output, Response::Suggested(emoji, rpc(items).await));
                    None
                });
                return;
            }
            Request::StickerPacks(rev) => {
                let sets = self.client.sticker_packs();
                let output = output.clone();
                self.picker_tasks.push(previews.spawn(async move {
                    publish(&output, Response::StickerPacks(rev, rpc(sets).await));
                    None
                }));
                return;
            }
            Request::SavedGifs(rev) => {
                let gifs = self.client.saved_gifs();
                let output = output.clone();
                self.picker_tasks.push(previews.spawn(async move {
                    publish(&output, Response::PackStickers(rev, rpc(gifs).await));
                    None
                }));
                return;
            }
            Request::PackStickers(rev, name) => {
                let pack = self.client.pack_stickers(name);
                let output = output.clone();
                self.picker_tasks.push(previews.spawn(async move {
                    publish(&output, Response::PackStickers(rev, rpc(pack).await));
                    None
                }));
                return;
            }
            // shortcut: pictures live for the session only (UI memory), add a MediaCache key if refetching shows up.
            Request::CustomEmoji(ids) => {
                let fetch = self.client.custom_emoji(ids.clone());
                let output = output.clone();
                previews.spawn(async move {
                    let pictures = match tokio::time::timeout(RPC_TIMEOUT, fetch).await {
                        Ok(Ok(pictures)) => pictures,
                        // Not marked missing: the UI asks again later.
                        _ => return None,
                    };
                    let decoded = tokio::task::spawn_blocking(move || {
                        pictures
                            .into_iter()
                            .map(|(id, bytes)| (id, crate::telegram_media::sticker_thumbnail(&bytes)))
                            .collect::<HashMap<_, _>>()
                    })
                    .await
                    .unwrap_or_default();
                    let mut decoded = decoded;
                    let reply = ids.into_iter().map(|id| (id, decoded.remove(&id).flatten())).collect();
                    publish(&output, Response::CustomEmoji(reply));
                    None
                });
                return;
            }
            request @ (Request::PostPreview(_, _, _, Some(_), _, _) | Request::PackPreview(..)) => {
                let gif = matches!(&request, Request::PackPreview(_,item) if item.is_gif());
                // What comes after the first picture: the moving GIF, or a still for a sticker
                // that could not be drawn.
                let after = match &request {
                    Request::PackPreview(_, item) if gif => Box::pin(self.client.pack_gif(item.clone())) as StickerDownload,
                    Request::PackPreview(_, item) => Box::pin(self.client.pack_still(item.clone())) as _,
                    Request::PostPreview(_, channel, id, ..) => {
                        Box::pin(self.client.sticker_still(channel.clone(), id.clone())) as _
                    }
                    _ => unreachable!(),
                };
                let (generation, document_id, message, remote) = match request {
                    Request::PostPreview(rev, channel, id, Some(doc), _, _) => {
                        let remote = self.client.sticker_bytes(channel, id.clone(), doc);
                        (rev, doc, Some(id), Box::pin(remote) as StickerDownload)
                    }
                    Request::PackPreview(rev, sticker) => (
                        rev,
                        sticker.id(),
                        None,
                        Box::pin(self.client.pack_preview(sticker)) as _,
                    ),
                    _ => unreachable!(),
                };
                let key = (u128::from(u64::from_be_bytes(if gif {
                    *b"tggifpic"
                } else {
                    *b"tgstickr"
                })) << 64)
                    | u128::from(document_id as u64);
                let cached = self.store.media().get(key).ok().flatten();
                let movie_key = gif_key(document_id);
                let movie = gif.then(|| self.store.media().get(movie_key).ok().flatten()).flatten();
                let slots = if message.is_some() {
                    self.chat_slots.clone()
                } else {
                    photo_slots.clone()
                };
                let output = output.clone();
                let handle = previews.spawn(async move {
                    if let Some(image) = cached_gif(movie, slots.clone(), true).await {
                        publish(&output, Response::PackPreview(generation, document_id, Some(image)));
                        return None;
                    }
                    let load = load_cached_image(
                        cached,
                        remote,
                        slots.clone(),
                        napas_telegram::MAX_STICKER_BYTES,
                        if gif {
                            |bytes| crate::telegram_media::image_buffer(bytes, 160)
                        } else if message.is_none() {
                            crate::telegram_media::sticker_thumbnail
                        } else {
                            crate::telegram_media::sticker_buffer
                        },
                    );
                    let (preview, write) = match tokio::time::timeout(RPC_TIMEOUT, load).await {
                        Ok(Ok((image, bytes))) => (Some(image), bytes.map(|bytes| (key, bytes))),
                        _ if !gif => {
                            let still = load_cached_image(None::<std::io::Empty>, after, slots, napas_telegram::MAX_STICKER_BYTES, |bytes| {
                                crate::telegram_media::image_buffer(bytes, 160)
                            });
                            let still = tokio::time::timeout(RPC_TIMEOUT, still).await;
                            // Not cached: the next look tries the real sticker again.
                            let image = still.ok().and_then(Result::ok).map(|(image, _)| image);
                            publish(&output, sticker_reply(generation, document_id, message, image));
                            return None;
                        }
                        _ => (None, None),
                    };
                    publish(&output, sticker_reply(generation, document_id, message, preview));
                    if gif && let Some((image, bytes)) = load_gif(after, slots, true).await {
                        publish(&output, Response::PackPreview(generation, document_id, Some(image)));
                        return Some((movie_key, bytes));
                    }
                    write
                });
                if picker_revision.is_some() {
                    self.picker_tasks.push(handle);
                }
                return;
            }
            Request::Translate(rev, channel, id) => {
                let task = self.client.translate_message(channel, id);
                let output = output.clone();
                previews.spawn(async move {
                    publish(&output, Response::Translation(rev, rpc(task).await));
                    None
                });
                return;
            }
            Request::ReplyOriginal(rev, channel, source, id) => {
                if let Some(original) = cached_original(&self.store, &channel, &id) {
                    Response::ReplyOriginal(rev, id, Some(original))
                } else {
                    let original = self.client.reply_original(channel, source, id.clone());
                    let slots = photo_slots.clone();
                    let output = output.clone();
                    previews.spawn(async move {
                        let result = tokio::time::timeout(HISTORY_TIMEOUT, async {
                            let _slot = slots.acquire_owned().await.ok()?;
                            original.await.ok().flatten()
                        })
                        .await
                        .ok()
                        .flatten();
                        let message = result.map(|item| {
                            if let Some(author) = item.author {
                                publish(&output, Response::Users(vec![author]));
                            }
                            item.chat.message
                        });
                        publish(&output, Response::ReplyOriginal(rev, id, message));
                        None
                    });
                    return;
                }
            }
            Request::PostPreview(generation, channel, id, None, revealed, automatic) => {
                let permits = |whole: bool| revealed.is_some()
                    || automatic.is_none_or(|(kind, size)| {
                        let chat = self
                            .snapshot
                            .channels
                            .iter()
                            .find(|item| item.id == channel)
                            .map_or(&napas_core::model::ChannelKind::GroupDirect, |item| {
                                &item.kind
                            });
                        self.autoload.allows(chat, kind, if whole { size } else { 1 })
                    });
                let allowed = permits(true);
                // The size limit is about whole files; a small picture weighs a few kilobytes.
                let still = allowed
                    || match automatic {
                        Some((MediaKind::Video | MediaKind::Voice, _)) => true,
                        Some((MediaKind::Photo, _)) => permits(false),
                        _ => false,
                    };
                // Spoilers opened for one view stay out of the cache, like full photos; an edit
                // changes the key, so a stale preview is never shown.
                let key = revealed.is_none().then(|| {
                    let edited_at = self
                        .store
                        .chat_message(&id)
                        .ok()
                        .flatten()
                        .and_then(|row| row.edited_at_ms);
                    preview_key(&channel, &id, edited_at)
                });
                let cached = key.and_then(|key| self.store.media().get(key).ok().flatten());
                let slots = self.chat_slots.clone();
                let output = output.clone();
                let gif = self.store.chat_message(&id).ok().flatten().and_then(|row| gif_document(&row.message)).map(|document| {
                    let key = gif_key(document);
                    let cached = self.store.media().get(key).ok().flatten();
                    (key, cached, self.client.gif_bytes(&channel, &id, revealed))
                });
                let film = self.store.chat_message(&id).ok().flatten().filter(|row| {
                    let small = |size| (1..=MAX_FRAME_VIDEO).contains(&size);
                    allowed
                        && crate::chat_ui::video_kind(&row.message).is_some()
                        && row.message.attachments.iter().all(|file| small(file.size_bytes))
                }).map(|row| {
                    let key = video_key(&channel, &id, row.edited_at_ms);
                    let cached = revealed.is_none().then(|| self.store.media().get(key).ok().flatten()).flatten();
                    (key, load_video(cached, self.client.video_bytes(&channel, &id, revealed), revealed), slots.clone())
                });
                let preview = self.client.post_preview(channel, id.clone(), revealed, still);
                previews.spawn(async move {
                    let moving = |image| {
                        let preview = DecodedPostPreview { image: Some(image), link: None, failed: None };
                        Response::PostPreview(generation, id.clone(), revealed, Some(preview))
                    };
                    let mut movie = None;
                    if let Some((key, cached, remote)) = gif {
                        if let Some(image) = cached_gif(cached, slots.clone(), false).await {
                            publish(&output, moving(image));
                            return None;
                        }
                        movie = allowed.then_some((key, remote, slots.clone()));
                    }
                    // Waiting for a free slot is not the picture's failure.
                    let slot = slots.acquire_owned().await.ok();
                    let without = |failed: String| Some((DecodedPostPreview { image: None, link: None, failed: Some(failed) }, None));
                    // Two tries with a fresh message between them.
                    let result = tokio::time::timeout(RPC_TIMEOUT * 2, async {
                        let slot = slot?;
                        let hit = match cached {
                            Some(file) => tokio::task::spawn_blocking(move || {
                                let mut bytes = Vec::new();
                                file.take(MAX_CACHED_POST_PREVIEW as u64 + 1)
                                    .read_to_end(&mut bytes)
                                    .ok()?;
                                decode_post_preview(&bytes)
                            })
                            .await
                            .ok()
                            .flatten(),
                            None => None,
                        };
                        let (preview, write) = match hit {
                            Some(preview) => (preview, None),
                            None => {
                                let preview = match preview.await {
                                    Ok(preview) => preview?,
                                    Err(error) => return without(error.to_string()),
                                };
                                let write = key.filter(|_| preview.failed.is_none()).zip(encode_post_preview(&preview));
                                (preview, write)
                            }
                        };
                        let image = match preview.image {
                            Some(bytes) => match decode_image(slot, bytes, 640).await?.0 {
                                None if preview.link.is_none() => return without("картинка повреждена".into()),
                                image => image,
                            },
                            None => None,
                        };
                        Some((DecodedPostPreview { image, link: preview.link, failed: preview.failed }, write))
                    })
                    .await
                    .unwrap_or_else(|_| without("Telegram не ответил".into()));
                    let (mut result, mut write) = result.map_or((None, None), |(preview, write)| (Some(preview), write));
                    if result.as_ref().is_none_or(|preview| preview.failed.is_some())
                        && let Some((video_key, video, slots)) = film
                    {
                        let (frame, bytes) = first_frame(video, slots).await;
                        if let Some((image, jpeg)) = frame {
                            write = key.zip(encode_post_preview(&napas_telegram::PostPreview { image: Some(jpeg), link: None, failed: None }));
                            result = Some(DecodedPostPreview { image: Some(image), link: None, failed: None });
                        } else {
                            // Kept, so that the next try and the player do not download it again.
                            write = bytes.map(|bytes| (video_key, bytes));
                        }
                    }
                    publish(
                        &output,
                        Response::PostPreview(generation, id.clone(), revealed, result),
                    );
                    if let Some((key, remote, slots)) = movie
                        && let Some((image, bytes)) = load_gif(remote, slots, false).await
                    {
                        publish(&output, moving(image));
                        // Opened spoilers stay out of the cache.
                        return revealed.is_none().then_some((key, bytes));
                    }
                    write
                });
                return;
            }
            Request::DialogPhoto(generation, channel) => {
                let slots = photo_slots.clone();
                let output = output.clone();
                let photo_id = self
                    .dialog_states
                    .get(&channel)
                    .and_then(|state| state.photo_id);
                let key = photo_id
                    .filter(|id| *id != 0)
                    .map(avatar_key);
                let cached = key.and_then(|key| self.store.media().get(key).ok().flatten());
                let photo = self.client.dialog_photo_by_id(channel.clone(), photo_id);
                previews.spawn(async move {
                    let result = async {
                        let slot = slots.clone().acquire_owned().await.ok()?;
                        if let Some(file) = cached {
                            let cached = tokio::task::spawn_blocking(move || {
                                let mut bytes = Vec::new();
                                file.take(128 * 1024 + 1).read_to_end(&mut bytes).ok()?;
                                if bytes.len() > 128 * 1024 {
                                    return None;
                                }
                                crate::telegram_media::image_buffer(&bytes, 256)
                            })
                            .await
                            .ok()
                            .flatten();
                            if let Some(image) = cached {
                                return Some((image, None));
                            }
                        }
                        let bytes = tokio::time::timeout(PHOTO_TIMEOUT, photo)
                            .await
                            .ok()?
                            .ok()??;
                        let (image, bytes) = decode_image(slot, bytes, 256).await?;
                        Some((image?, key.map(|key| (key, bytes))))
                    }
                    .await;
                    let (image, write) =
                        result.map_or((None, None), |(image, write)| (Some(image), write));
                    publish(&output, Response::DialogPhoto(generation, channel, image));
                    write
                });
                return;
            }
            _ => return,
        };
        publish(output, response);
    }

    pub(super) fn check_message_action(&self, channel: &EntityId, id: &EntityId) -> ChatResult<()> {
        if self
            .store
            .chat_message(id)?
            .is_some_and(|row| &row.message.channel != channel || row.deleted_at_ms.is_some())
        {
            return Err("Сообщение удалено или недоступно".into());
        }
        Ok(())
    }

    pub(super) async fn toggle_reaction(
        &mut self,
        channel: &EntityId,
        id: &EntityId,
        emoji: &str,
        add: bool,
        output: &ToUISender<Response>,
    ) -> ChatResult<Vec<MessageReaction>> {
        self.check_message_action(channel, id)?;
        let reactions = rpc(self.client.toggle_reaction(channel, id, emoji, add)).await.map_err(|error| {
            match error.downcast_ref::<napas_telegram::TelegramError>() {
                Some(napas_telegram::TelegramError::Request(rpc)) if rpc.is("PREMIUM_ACCOUNT_REQUIRED") => {
                    "такие эмодзи доступны только с Telegram Premium".into()
                }
                _ => error,
            }
        })?;
        if let Err(error) = self.apply_reactions(channel, id, reactions.clone(), false, None) {
            publish(
                output,
                Response::Status(format!("Реакция отправлена. Ошибка кэша: {error}")),
            );
        }
        Ok(reactions)
    }

    pub(super) fn apply_reactions(
        &mut self,
        channel: &EntityId,
        id: &EntityId,
        mut reactions: Vec<MessageReaction>,
        mut partial: bool,
        output: Option<&ToUISender<Response>>,
    ) -> ChatResult<()> {
        let row = self.store.chat_message(id)?;
        // A forum's update names the forum; the message is filed under its topic.
        let channel = match &row {
            Some(row) if same_dialog(channel, &row.message.channel) => row.message.channel.clone(),
            Some(_) => return Ok(()),
            None => channel.clone(),
        };
        let channel = &channel;
        if let Some(row) = row {
            if row.deleted_at_ms.is_some() {
                return Ok(());
            }
            if partial {
                MessageReaction::preserve_chosen(&mut reactions, &row.reactions);
                partial = false;
            }
            if row.reactions != reactions {
                self.store.update_message_reactions(id, &reactions)?;
                if let Some(output) = output {
                    publish(
                        output,
                        Response::ReactionsChanged(channel.clone(), id.clone(), reactions.clone()),
                    );
                }
            }
        }
        if self.channel.as_ref() == Some(channel)
            && let Some(updates) = &mut self.reactions_during_history
        {
            if partial && let Some((previous, previous_partial)) = updates.get(id) {
                MessageReaction::preserve_chosen(&mut reactions, previous);
                partial = *previous_partial;
            }
            updates.insert(id.clone(), (reactions, partial));
        }
        Ok(())
    }

    /// The comment follows the messages, so a refused forward leaves no stray comment behind.
    /// An error means `to` did not get the messages; a warning, that it did but without the comment.
    async fn forward(
        &mut self,
        from: &EntityId,
        messages: &[EntityId],
        to: &EntityId,
        comment: &str,
        drop_author: bool,
        output: &ToUISender<Response>,
    ) -> Result<Option<String>, String> {
        let result = async {
            for id in messages {
                self.check_message_action(from, id)?;
            }
            rpc(self.client.forward_messages(from, messages, to, drop_author)).await
        }
        .await;
        let forwarded = result.map_err(|error| action_error_text("переслать сообщение", error.as_ref()))?;
        let mut rows: Vec<_> = forwarded.iter().map(|message| message.chat.clone()).collect();
        let cached = self.cache_messages(forwarded, Some(output));
        let warning = if comment.is_empty() {
            None
        } else {
            match rpc(self.client.send_text(to, comment, None, false)).await {
                Ok(saved) => {
                    self.cache_after_mutation(&saved, output);
                    rows.push(saved);
                    None
                }
                Err(error) => Some(action_error_text("отправить комментарий", error.as_ref())),
            }
        };
        if cached.is_ok() {
            self.update_dialog_preview(to, Some(output));
            for row in rows {
                publish(output, Response::Saved(row.message.id.clone(), to.clone(), Ok(Some(row))));
            }
        }
        // Delivered already: a cache failure here only delays the rows until the next refresh.
        Ok(warning)
    }

    /// Cached matches in listed chats only: more are read than shown, so matches in chats that
    /// left the list do not push the others out.
    pub(super) fn search_cached(&self, query: &str, deleted_only: bool, channel: Option<&EntityId>) -> ChatResult<Vec<MessageHit>> {
        let mut hits = self.store.search_messages(query, 100, deleted_only, channel)?;
        hits.retain(|hit| self.has_channel(&hit.channel));
        hits.truncate(PAGE);
        Ok(hits)
    }

    pub(super) async fn search(
        &mut self,
        query: &str,
        channel: Option<&EntityId>,
        output: &ToUISender<Response>,
    ) -> ChatResult<Vec<MessageHit>> {
        let result = match channel {
            Some(id) => rpc(self.client.search_chat(id, query, PAGE)).await,
            None => rpc(self.client.search(query, PAGE)).await,
        };
        match result {
            Ok(mut messages) => {
                messages.retain(|hit| self.has_channel(&hit.chat.message.channel));
                let mut hits = self.search_cached(query, true, channel)?;
                let deleted: HashSet<_> = hits.iter().map(|hit| hit.id.clone()).collect();
                hits.extend(
                    messages
                        .iter()
                        .filter(|hit| !deleted.contains(&hit.chat.message.id))
                        .map(|hit| MessageHit {
                            id: hit.chat.message.id.clone(),
                            channel: hit.chat.message.channel.clone(),
                            sent_at_unix_ms: hit.chat.message.sent_at_unix_ms,
                            snippet: hit.text.chars().take(160).collect(),
                        }),
                );
                self.cache_messages(messages.into_iter().rev(), Some(output))?;
                Ok(hits)
            }
            Err(error) => {
                let hits = self.search_cached(query, false, channel)?;
                if hits.is_empty() {
                    return Err(error);
                }
                Ok(hits)
            }
        }
    }

    pub(super) async fn send(
        &mut self,
        row: &ChatMessage,
        output: &ToUISender<Response>,
        silent: bool,
    ) -> ChatResult<ChatMessage> {
        let mut saved = if let (Some(target), Some(quote)) = (&row.reply_to, &row.extras.quote) {
            rpc(self.client.send_quote(
                &row.message.channel,
                &row.message.body,
                target,
                quote,
                silent,
            ))
            .await?
        } else {
            rpc(self.client.send_text(
                &row.message.channel,
                &row.message.body,
                row.reply_to.as_ref(),
                silent,
            ))
            .await?
        };
        saved.reply_preview.clone_from(&row.reply_preview);
        saved.extras.quote.clone_from(&row.extras.quote);
        self.cache_after_mutation(&saved, output);
        Ok(saved)
    }

    pub(super) async fn edit(
        &mut self,
        channel: &EntityId,
        id: &EntityId,
        text: &str,
        output: &ToUISender<Response>,
    ) -> ChatResult<ChatMessage> {
        let mut row = self.store.chat_message(id)?.ok_or("Сообщение недоступно")?;
        rpc(self.client.edit_message(channel, id, text)).await?;
        let (body, edited_at_ms) =
            match tokio::time::timeout(Duration::from_secs(2), self.client.message(channel, id))
                .await
            {
                // Telegram may normalise the text; an answer that is still the old message is not used.
                Ok(Ok(updated)) if updated.text == text || updated.chat.edited_at_ms != row.edited_at_ms => {
                    (updated.chat.message.body, updated.chat.edited_at_ms)
                }
                _ => (
                    napas_telegram::composer_to_markdown(text),
                    Some(napas_discord::local::unix_millis() / 1000 * 1000),
                ),
            };
        row.has_edits |= row.message.body != body;
        row.message.body = body;
        row.edited_at_ms = edited_at_ms;
        self.cache_after_mutation(&row, output);
        Ok(row)
    }

    pub(super) async fn delete(&self, channel: &EntityId, id: &EntityId) -> ChatResult<()> {
        let already_deleted = self
            .store
            .chat_message(id)?
            .is_some_and(|row| &row.message.channel == channel && row.deleted_at_ms.is_some());
        if !already_deleted {
            rpc(self.client.delete_message(channel, id)).await?;
        }
        self.store.remove_message(id)?;
        Ok(())
    }

    pub(super) fn cache_after_mutation(
        &mut self,
        row: &ChatMessage,
        output: &ToUISender<Response>,
    ) {
        if let Err(error) = self.store.save_chat_message(row) {
            publish(
                output,
                Response::Status(format!(
                    "Изменение отправлено. Ошибка кэша Telegram: {error}"
                )),
            );
        } else {
            self.update_dialog_preview(&row.message.channel, Some(output));
        }
    }

    pub(super) fn update_dialog_preview(
        &mut self,
        channel: &EntityId,
        output: Option<&ToUISender<Response>>,
    ) {
        // An unlisted topic's message still updates its forum's preview.
        let listed = self.has_channel(channel)
            || napas_telegram::split_topic(channel)
                .is_some_and(|(forum, _)| self.has_channel(&forum));
        if !listed {
            return;
        }
        let Ok(messages) = self.store.recent_messages(channel, 1) else {
            return;
        };
        let next = messages.into_iter().next();
        self.remember_topic(channel, Some(next.as_ref()), None);
        let recent = &mut self.snapshot.recent_messages;
        if recent.iter().find(|message| &message.channel == channel) == next.as_ref() {
            return;
        }
        self.previews_during_refresh.insert(channel.clone());
        recent.retain(|message| &message.channel != channel);
        recent.extend(next.clone());
        if let Some(output) = output {
            publish(output, Response::DialogPreview(channel.clone(), next));
        }
    }

    pub(super) fn has_channel(&self, channel: &EntityId) -> bool {
        self.snapshot
            .channels
            .iter()
            .any(|entry| &entry.id == channel)
    }

    /// Writes one of Napas's own markers ("start", "stop", "offline", "online").
    pub(super) fn mark(&self, kind: &str) {
        self.mark_at(kind, napas_discord::local::unix_millis());
    }

    pub(super) fn mark_at(&self, kind: &str, at_ms: i64) {
        if let Err(error) = self.store.log_event(&service(), at_ms, kind, None, "") {
            eprintln!("events log: {error}");
        }
    }

    pub(super) fn prune_events(&self) {
        const KEEP_MS: i64 = 90 * 24 * 60 * 60 * 1000;
        if let Err(error) = self.store.prune_events(napas_discord::local::unix_millis() - KEEP_MS) {
            eprintln!("events log: {error}");
        }
    }

    fn observe(&mut self, user: &EntityId, field: &str, value: &str) {
        if *user == self.client.account().id {
            return;
        }
        let now = napas_discord::local::unix_millis();
        match self.store.record_profile(user, field, value.trim(), now) {
            Ok(true) => self.jobs.publish(Response::PersonChanged(user.clone())),
            Ok(false) => {}
            Err(error) => eprintln!("events log: {error}"),
        }
    }

    /// Profile fields of everyone with a private chat, as a dialog refresh brought them.
    pub(super) fn observe_dialogs(&mut self, dialogs: &TelegramDialogs) {
        for user in &dialogs.snapshot.users {
            let Some(username) = dialogs.usernames.get(&user.id) else { continue };
            self.observe(&user.id, "name", &user.display_name);
            self.observe(&user.id, "username", username);
            if let Some(state) = dialogs.states.get(&user.id) {
                let photo = state.photo_id.map(|id| id.to_string()).unwrap_or_default();
                self.observe(&user.id, "photo", &photo);
            }
        }
    }

    /// Profile cards loaded in the background since the last call: the only source of bios.
    pub(super) fn observe_cards(&mut self) {
        while let Ok(card) = self.cards.1.try_recv() {
            if card.kind == ProfileKind::Group && !card.participants.is_empty() {
                let people: Vec<_> = card.participants.iter().map(|member| member.user.id.clone()).collect();
                // The list stops at 50 people and on an error: only the full count proves nobody is missing.
                let complete = card.members.is_some_and(|count| people.len() as i64 >= i64::from(count));
                let now = napas_discord::local::unix_millis();
                if let Err(error) = self.store.record_members(&card.channel, &people, complete, now) {
                    eprintln!("group members: {error}");
                }
            }
            // Groups and channels are not people.
            if !matches!(card.kind, ProfileKind::Person | ProfileKind::Bot) {
                continue;
            }
            if !card.title.is_empty() {
                self.observe(&card.channel, "name", &card.title);
            }
            // The card lacks collectible usernames, so a missing one proves nothing.
            if let Some(username) = &card.username {
                self.observe(&card.channel, "username", username);
            }
            self.observe(&card.channel, "bio", card.about.as_deref().unwrap_or_default());
        }
    }

    /// Presence tracker: every status Telegram pushes (it pushes them for the accounts this
    /// one talks to) lands in presence_log as online intervals.
    pub(super) fn record_presence(&self, user: &EntityId, presence: UserPresence) {
        // Only accounts the user chose to watch are logged; statuses Telegram pushes for
        // everyone else are shown but never kept.
        if !self.store.is_presence_watched(user).unwrap_or(false) {
            return;
        }
        let now = napas_discord::local::unix_millis() / 1000;
        let result = match presence {
            UserPresence::OnlineUntil(_) => {
                // The previous "online" expired unrefreshed: that session ended at its expiry.
                if let Some(UserPresence::OnlineUntil(until)) = self.presence.get(user)
                    && i64::from(*until) < now
                    && let Err(error) = self.store.presence_offline(user, i64::from(*until))
                {
                    eprintln!("presence log: {error}");
                }
                self.store.presence_online(user, now)
            }
            UserPresence::OfflineSince(at) => self.store.presence_offline(user, i64::from(at).min(now)).map(drop),
            // Hidden last seen: only "went offline" is known, and only now.
            _ if self.presence.get(user).is_some_and(|old| matches!(old, UserPresence::OnlineUntil(_))) => {
                self.store.presence_offline(user, now).map(drop)
            }
            _ => Ok(()),
        };
        if let Err(error) = result {
            eprintln!("presence log: {error}");
        }
    }

    /// "Online until" that passed without a refresh is a session that ended at that time:
    /// Telegram sends no event for it, so without this the log keeps it open ("и сейчас").
    fn expire_presence(&mut self) {
        let now = napas_discord::local::unix_millis() / 1000;
        for (user, presence) in &mut self.presence {
            if let UserPresence::OnlineUntil(until) = *presence
                && i64::from(until) < now
            {
                if self.store.is_presence_watched(user).unwrap_or(false)
                    && let Err(error) = self.store.presence_offline(user, i64::from(until))
                {
                    eprintln!("presence log: {error}");
                }
                *presence = UserPresence::OfflineSince(until);
            }
        }
    }

    /// Polls the statuses of the open chat and of the watched accounts: Telegram pushes them
    /// only for some contacts.
    pub(super) async fn poll_presence(&mut self, output: &ToUISender<Response>) {
        self.expire_presence();
        let mut users = self.store.presence_watched(&ServiceId("telegram".into())).unwrap_or_default();
        if let Some(open) = &self.channel
            && !users.contains(open)
            && self.snapshot.channels.iter().any(|channel| channel.id == *open && channel.kind == napas_core::model::ChannelKind::Direct)
        {
            users.push(open.clone());
        }
        if users.is_empty() {
            return;
        }
        let poll = self.client.presences(users);
        // The worker waits for this, so not for long.
        if let Ok(Ok(statuses)) = tokio::time::timeout(Duration::from_secs(3), poll).await {
            for (user, presence) in statuses {
                self.record_presence(&user, presence);
                // "Recently" says less than the activity just seen here (`seen_active`).
                let now = napas_discord::local::unix_millis() / 1000;
                let active = matches!(self.presence.get(&user), Some(UserPresence::OnlineUntil(until)) if i64::from(*until) > now);
                if !(active && presence == UserPresence::Recently) {
                    self.show_presence(user, presence, Some(output));
                }
            }
        }
    }

    fn show_presence(&mut self, user: EntityId, presence: UserPresence, output: Option<&ToUISender<Response>>) {
        self.presence.insert(user.clone(), presence);
        if self.dialog_updates_during_refresh.is_some() {
            self.presence_during_refresh.insert(user.clone(), presence);
        }
        if self.channel.as_ref() == Some(&user)
            && let Some(output) = output
        {
            publish(output, Response::TelegramPresence(user, presence));
        }
    }

    /// Whoever writes or types is online for 30 seconds, also with a hidden "last seen", as in
    /// the official clients. Only shown: presence_log keeps what Telegram itself says.
    fn seen_active(&mut self, user: &EntityId, at: i64, output: Option<&ToUISender<Response>>) {
        let now = napas_discord::local::unix_millis() / 1000;
        let until = at.min(now) + 30;
        let online = matches!(self.presence.get(user), Some(UserPresence::OnlineUntil(known)) if i64::from(*known) >= until);
        // Bots and groups have no status at all.
        if until > now && !online && *user != self.client.account().id && self.presence.contains_key(user) {
            self.show_presence(user.clone(), UserPresence::OnlineUntil(until as i32), output);
        }
    }

    pub(super) fn read_state(&self, channel: &EntityId) -> ReadState {
        self.snapshot
            .read_states
            .iter()
            .find(|entry| &entry.channel == channel)
            .cloned()
            .unwrap_or_else(|| ReadState {
                channel: channel.clone(),
                last_read_message: None,
                unread_count: None,
                mention_count: 0,
            })
    }

    pub(super) fn record_read(&mut self, read: ReadState) -> ChatResult<()> {
        self.store.upsert_read_state(&read)?;
        self.remember_topic(&read.channel.clone(), None, Some(&read));
        self.reads_during_refresh.insert(read.channel.clone());
        if let Some(entry) = self
            .snapshot
            .read_states
            .iter_mut()
            .find(|entry| entry.channel == read.channel)
        {
            *entry = read;
        } else {
            self.snapshot.read_states.push(read);
        }
        Ok(())
    }

    pub(super) fn cache_history(
        &mut self,
        messages: impl IntoIterator<Item = TelegramMessage>,
        output: Option<&ToUISender<Response>>,
    ) -> ChatResult<()> {
        let updates = self.reactions_during_history.take().unwrap_or_default();
        let messages = messages.into_iter().map(|mut message| {
            if let Some((reactions, partial)) = updates.get(&message.chat.message.id) {
                let mut latest = reactions.clone();
                if *partial {
                    MessageReaction::preserve_chosen(&mut latest, &message.chat.reactions);
                }
                message.chat.reactions = latest;
                message.reactions_partial &= *partial;
            }
            message
        });
        self.cache_messages(messages, output)
    }

    pub(super) fn cache_messages(
        &mut self,
        messages: impl IntoIterator<Item = TelegramMessage>,
        output: Option<&ToUISender<Response>>,
    ) -> ChatResult<()> {
        let messages: Vec<_> = messages.into_iter().collect();
        for new in messages.iter().map(|message| &message.chat).filter(|new| new.edited_at_ms.is_some()) {
            if let Ok(Some(old)) = self.store.chat_message(&new.message.id)
                && old.edited_at_ms != new.edited_at_ms
                && old.deleted_at_ms.is_none()
            {
                self.archive_copy(&old, "edited");
            }
        }
        let mut users = Vec::new();
        self.store
            .cache_remote_chat_messages(messages.into_iter().map(|message| {
                users.extend(message.author);
                (message.chat, message.reactions_partial)
            }))?;
        merge_users(&mut self.snapshot, &mut users);
        if !users.is_empty() {
            self.store
                .replace_client_state(&service(), &self.snapshot)?;
            if let Some(output) = output {
                publish(output, Response::Users(users));
            }
        }
        Ok(())
    }

    pub(super) fn apply_event(
        &mut self,
        event: TelegramEvent,
        output: Option<&ToUISender<Response>>,
    ) -> ChatResult<()> {
        let new_message = matches!(&event, TelegramEvent::NewMessage(_));
        match event {
            TelegramEvent::NewMessage(mut message) | TelegramEvent::MessageEdited(mut message) => {
                if message.thread.is_some() {
                    let mut routed = (*message).clone();
                    self.route_comment(&mut routed.chat, routed.thread);
                    message = Arc::new(routed);
                }
                let row = &message.chat;
                let id = &row.message.id;
                let channel = &row.message.channel;
                let existing = self.store.chat_message(id)?;
                if new_message {
                    self.seen_active(&row.message.author, row.message.sent_at_unix_ms / 1000, output);
                }
                if new_message && let Some(output) = output {
                    publish(
                        output,
                        Response::Typing(channel.clone(), row.message.author.clone(), false),
                    );
                }
                self.cache_messages([(*message).clone()], output)?;
                self.update_dialog_preview(channel, output);
                let mut saved = self.store.chat_message(id)?.unwrap_or_else(|| row.clone());
                if saved.reply_preview.is_none() {
                    saved.reply_preview.clone_from(&row.reply_preview);
                }
                if let Some(output) = output
                    && existing.as_ref().is_none_or(|existing| {
                        existing.message != saved.message
                            || existing.reply_to != saved.reply_to
                            || existing.edited_at_ms != saved.edited_at_ms
                            || existing.reactions != saved.reactions
                            || existing.extras != saved.extras
                    })
                {
                    publish(
                        output,
                        Response::Saved(id.clone(), channel.clone(), Ok(Some(saved.clone()))),
                    );
                }
                // Read on another device before it came here: neither unread nor announced.
                let seen = self.read_state(channel).last_read_message.as_ref().and_then(message_number)
                    .zip(message_number(id))
                    .is_some_and(|(read, new)| read >= new);
                if new_message && existing.is_none() && !seen
                    && (row.edited_at_ms.is_none() || row.extras.edit_hidden)
                    && row.message.author != self.client.account().id
                {
                    // A topic's message also counts for its forum in the chat list.
                    let forum = napas_telegram::split_topic(channel)
                        .filter(|_| !self.is_comments(channel))
                        .map(|(forum, _)| forum);
                    for unread in std::iter::once(channel).chain(forum.as_ref()) {
                        if !self.has_channel(unread) {
                            continue;
                        }
                        let mut read = self.read_state(unread);
                        read.unread_count = Some(read.unread_count.unwrap_or(0).saturating_add(1));
                        self.record_read(read.clone())?;
                        if let Some(output) = output {
                            publish(output, Response::Read(read));
                        }
                    }
                    if let Some(output) = output {
                        publish(output, Response::Incoming(saved));
                    }
                }
            }
            TelegramEvent::MessageDeleted { channel, messages } => {
                for id in messages {
                    let Some(row) = self.store.chat_message(&id)? else {
                        if let Some(deleted) = &mut self.deleted_during_history {
                            deleted.insert(id);
                        }
                        continue;
                    };
                    if channel
                        .as_ref()
                        .is_some_and(|channel| !same_dialog(channel, &row.message.channel))
                    {
                        continue;
                    }
                    if row.deleted_at_ms.is_some() {
                        continue;
                    }
                    self.archive_copy(&row, "deleted");
                    self.store
                        .mark_message_deleted(&id, napas_discord::local::unix_millis())?;
                    self.update_dialog_preview(&row.message.channel, output);
                    if let Some(output) = output
                        && let Some(saved) = self.store.chat_message(&id)?
                    {
                        publish(
                            output,
                            Response::Saved(id, row.message.channel, Ok(Some(saved))),
                        );
                    }
                }
            }
            TelegramEvent::ReactionsChanged {
                channel,
                message,
                reactions,
                partial,
            } => {
                self.apply_reactions(&channel, &message, reactions, partial, output)?;
            }
            TelegramEvent::DialogStateChanged(changes) => {
                self.apply_dialog_changes(changes, output)?
            }
            TelegramEvent::Typing {
                channel,
                user,
                active,
            } => {
                if active
                    && user != self.client.account().id
                    && let Err(error) = self.store.log_typing(&channel, &user, napas_discord::local::unix_millis())
                {
                    eprintln!("events log: {error}");
                }
                if active {
                    self.seen_active(&user, napas_discord::local::unix_millis() / 1000, output);
                }
                if let Some(output) = output {
                    publish(output, Response::Typing(channel, user, active));
                }
            }
            TelegramEvent::InboxRead { channel, last_read, unread } => {
                let mut read = self.read_state(&channel);
                let stale = read.last_read_message.as_ref().is_some_and(|known| message_number(known) > message_number(&last_read));
                if stale || !self.has_channel(&channel) {
                    return Ok(());
                }
                read.last_read_message = Some(last_read);
                read.unread_count = Some(unread);
                self.record_read(read.clone())?;
                if let Some(output) = output {
                    publish(output, Response::Read(read));
                }
            }
            TelegramEvent::UserStatus(user, presence) => {
                self.record_presence(&user, presence);
                self.show_presence(user, presence, output);
            }
            TelegramEvent::UserName { user, name, username } => {
                if !name.is_empty() {
                    self.observe(&user, "name", &name);
                }
                self.observe(&user, "username", &username);
            }
            TelegramEvent::Draft(draft) => {
                if self.remote_draft(draft)?
                    && let Some(output) = output
                {
                    publish(output, self.drafts_response());
                }
            }
            TelegramEvent::StoriesChanged => {
                if let Some(output) = output {
                    publish(output, Response::StoriesChanged);
                }
            }
            TelegramEvent::UpdateStreamFailed(_)
            | TelegramEvent::DialogsChanged
            | TelegramEvent::PinnedChanged(_) => {}
        }
        Ok(())
    }
}

/// Merges `users` into the snapshot; `users` keeps only the new or changed ones. One index for
/// the whole batch instead of a scan per user, and one eviction at the end.
pub(super) fn merge_users(snapshot: &mut StateSnapshot, users: &mut Vec<UnifiedUser>) {
    let mut index: HashMap<EntityId, usize> =
        snapshot.users.iter().enumerate().map(|(at, user)| (user.id.clone(), at)).collect();
    users.retain(|user| match index.get(&user.id) {
        Some(&at) if snapshot.users[at] == *user => false,
        Some(&at) => {
            snapshot.users[at] = user.clone();
            true
        }
        None => {
            index.insert(user.id.clone(), snapshot.users.len());
            snapshot.users.push(user.clone());
            true
        }
    });
    // Oldest first out: big groups would otherwise grow the snapshot toward its 16 MiB cap.
    // The account itself is entry 0 and stays.
    let excess = snapshot.users.len().saturating_sub(MAX_USERS);
    if excess > 0 {
        snapshot.users.drain(1..1 + excess);
    }
}

const MAX_USERS: usize = 5000;

/// Biggest post preview kept on disk: a 2 MiB image document plus the link text.
/// A GIF is far larger than a preview, and a slow one keeps its still picture meanwhile.
const GIF_TIMEOUT: Duration = Duration::from_secs(60);

pub(super) fn gif_key(document: i64) -> u128 {
    (u128::from(u64::from_be_bytes(*b"tggifmp4")) << 64) | u128::from(document as u64)
}

/// The document id of a message's GIF: `gif:<id>`, or `spoiler:<id>:gif`.
pub(super) fn gif_document(message: &napas_core::model::UnifiedMessage) -> Option<i64> {
    message.attachments.iter().find_map(|file| {
        let remote = file.id.remote.as_str();
        let id = remote.strip_prefix("gif:").or_else(|| remote.strip_prefix("spoiler:")?.strip_suffix(":gif"))?;
        id.parse().ok()
    })
}

fn gif_decoder(tile: bool) -> fn(&[u8]) -> Option<ImageBuffer> {
    if tile { crate::telegram_media::gif_thumbnail } else { crate::telegram_media::gif_buffer }
}

async fn cached_gif(file: Option<impl Read + Send + 'static>, slots: Arc<Semaphore>, tile: bool) -> Option<ImageBuffer> {
    let file = file?;
    let missing = std::future::ready(Err(napas_telegram::TelegramError::MediaUnavailable));
    let load = load_cached_image(Some(file), missing, slots, napas_telegram::MAX_GIF_BYTES, gif_decoder(tile));
    load.await.ok().map(|(image, _)| image)
}

async fn load_gif(
    remote: impl Future<Output = napas_telegram::Result<Vec<u8>>>,
    slots: Arc<Semaphore>,
    tile: bool,
) -> Option<(ImageBuffer, Vec<u8>)> {
    // `load_cached_image` gives an RPC 20 seconds, so the file is fetched here.
    let bytes = {
        let _slot = slots.clone().acquire_owned().await.ok()?;
        tokio::time::timeout(GIF_TIMEOUT, remote).await.ok()?.ok()?
    };
    let _slot = slots.acquire_owned().await.ok()?;
    tokio::task::spawn_blocking(move || Some((gif_decoder(tile)(&bytes)?, bytes))).await.ok().flatten()
}

/// Videos up to this size are downloaded for a picture Telegram does not have.
const MAX_FRAME_VIDEO: u64 = 20 * 1024 * 1024;

/// The first frame with its JPEG; without one, the bytes that are worth caching.
#[expect(clippy::type_complexity)]
async fn first_frame(
    video: impl Future<Output = ChatResult<(Vec<u8>, bool)>>,
    slots: Arc<Semaphore>,
) -> (Option<(ImageBuffer, Vec<u8>)>, Option<Vec<u8>>) {
    let Ok(Ok((bytes, cache))) = tokio::time::timeout(GIF_TIMEOUT, video).await else { return (None, None) };
    let _slot = slots.acquire_owned().await;
    tokio::task::spawn_blocking(move || {
        let frame = crate::telegram_media::video_still(&bytes)
            .and_then(|jpeg| Some((crate::telegram_media::image_buffer(&jpeg, 640)?, jpeg)));
        (frame, cache.then_some(bytes))
    })
    .await
    .unwrap_or_default()
}

fn sticker_reply(generation: u64, document: i64, message: Option<EntityId>, image: Option<ImageBuffer>) -> Response {
    match message {
        Some(id) => {
            let preview = image.map(|image| DecodedPostPreview { image: Some(image), link: None, failed: None });
            Response::PostPreview(generation, id, None, preview)
        }
        None => Response::PackPreview(generation, document, image),
    }
}

#[test]
fn gif_ids_come_from_plain_and_spoiler_attachments() {
    let service = napas_core::model::ServiceId("telegram".into());
    let id = |remote: &str| EntityId { service: service.clone(), remote: remote.into() };
    let message = |remote: &str| napas_core::model::UnifiedMessage {
        id: id("message:1"),
        channel: id("user:1"),
        author: id("user:1"),
        sent_at_unix_ms: 0,
        body: String::new(),
        attachments: vec![napas_core::model::UnifiedAttachment {
            id: id(remote),
            filename: String::new(),
            url: String::new(),
            content_type: None,
            size_bytes: 1,
        }],
    };
    assert_eq!(gif_document(&message("gif:-7")), Some(-7));
    assert_eq!(gif_document(&message("spoiler:42:gif")), Some(42));
    assert_eq!(gif_document(&message("spoiler:42:photo")), None);
}

const MAX_CACHED_POST_PREVIEW: usize = 2 * 1024 * 1024 + 64 * 1024;

/// A post preview as one `MediaCache` entry: a flags byte (1 = link, 2 = image), the link's four
/// fields as u32-length-prefixed UTF-8, then the raw image bytes. None when it would not fit.
fn encode_post_preview(preview: &napas_telegram::PostPreview) -> Option<Vec<u8>> {
    let mut out = vec![u8::from(preview.link.is_some()) | (u8::from(preview.image.is_some()) << 1)];
    if let Some(link) = &preview.link {
        for field in [&link.url, &link.site, &link.title, &link.description] {
            out.extend_from_slice(&u32::try_from(field.len()).ok()?.to_le_bytes());
            out.extend_from_slice(field.as_bytes());
        }
    }
    out.extend_from_slice(preview.image.as_deref().unwrap_or_default());
    (out.len() <= MAX_CACHED_POST_PREVIEW).then_some(out)
}

pub(super) fn decode_post_preview(mut bytes: &[u8]) -> Option<napas_telegram::PostPreview> {
    if bytes.len() > MAX_CACHED_POST_PREVIEW {
        return None;
    }
    let (&flags, rest) = bytes.split_first()?;
    bytes = rest;
    if flags > 3 {
        return None;
    }
    let link = if flags & 1 != 0 {
        let mut field = || {
            let (length, rest) = bytes.split_first_chunk::<4>()?;
            let length = u32::from_le_bytes(*length) as usize;
            let text = std::str::from_utf8(rest.get(..length)?).ok()?.to_owned();
            bytes = &rest[length..];
            Some(text)
        };
        Some(napas_telegram::LinkPreview { url: field()?, site: field()?, title: field()?, description: field()? })
    } else {
        None
    };
    let image = (flags & 2 != 0).then(|| bytes.to_vec());
    if image.is_none() && !bytes.is_empty() {
        return None;
    }
    Some(napas_telegram::PostPreview { image, link, failed: None })
}

#[test]
fn post_preview_cache_round_trips_and_rejects_junk() {
    let link = napas_telegram::LinkPreview {
        url: "https://example.com".into(),
        site: "Пример".into(),
        title: "Заголовок".into(),
        description: String::new(),
    };
    let both = napas_telegram::PostPreview { image: Some(vec![1, 2, 3]), link: Some(link), failed: None };
    let decoded = decode_post_preview(&encode_post_preview(&both).unwrap()).unwrap();
    assert_eq!(decoded.image.as_deref(), Some(&[1, 2, 3][..]));
    let decoded_link = decoded.link.unwrap();
    assert_eq!((decoded_link.site.as_str(), decoded_link.description.as_str()), ("Пример", ""));
    let photo = napas_telegram::PostPreview { image: Some(Vec::new()), link: None, failed: None };
    assert_eq!(decode_post_preview(&encode_post_preview(&photo).unwrap()).unwrap().image, Some(Vec::new()));
    let empty = napas_telegram::PostPreview { image: None, link: None, failed: None };
    let decoded = decode_post_preview(&encode_post_preview(&empty).unwrap()).unwrap();
    assert!(decoded.image.is_none() && decoded.link.is_none());
    // Truncated link text, unknown flags and trailing bytes without an image are refused.
    let mut encoded = encode_post_preview(&both).unwrap();
    encoded.truncate(10);
    assert!(decode_post_preview(&encoded).is_none());
    assert!(decode_post_preview(&[4]).is_none());
    assert!(decode_post_preview(&[0, 9]).is_none());
    assert!(decode_post_preview(&[]).is_none());
    let huge = napas_telegram::PostPreview { image: Some(vec![0; MAX_CACHED_POST_PREVIEW]), link: None, failed: None };
    assert!(encode_post_preview(&huge).is_none());
}

#[test]
fn merging_users_updates_in_place_and_evicts_the_oldest_but_the_account() {
    let user = |remote: usize, name: &str| UnifiedUser {
        id: EntityId { service: ServiceId("telegram".into()), remote: remote.to_string() },
        display_name: name.into(),
        avatar_url: None,
    };
    let mut snapshot = StateSnapshot { users: (0..MAX_USERS).map(|at| user(at, "a")).collect(), ..Default::default() };
    let mut batch = vec![user(3, "a"), user(4, "b"), user(MAX_USERS, "new"), user(MAX_USERS + 1, "new")];
    merge_users(&mut snapshot, &mut batch);
    assert_eq!(batch.len(), 3, "the unchanged user is dropped from the batch");
    assert_eq!(snapshot.users.len(), MAX_USERS);
    assert_eq!(snapshot.users[0].id.remote, "0", "the account stays first");
    assert_eq!(snapshot.users[1].id.remote, "3", "users 1 and 2 were the oldest");
    assert_eq!(snapshot.users[2].display_name, "b");
    assert_eq!(snapshot.users.last().unwrap().id.remote, (MAX_USERS + 1).to_string());
}

/// A 1000-user batch from a big group merged into a full 5000-user snapshot: the old linear
/// scan per user against the one-pass index.
/// `cargo test --release -p napas-client --all-features measure_merge_users -- --ignored --nocapture`
#[test]
#[ignore]
fn measure_merge_users() {
    let user = |remote: usize| UnifiedUser {
        id: EntityId { service: ServiceId("telegram".into()), remote: remote.to_string() },
        display_name: format!("user {remote}"),
        avatar_url: None,
    };
    let full = StateSnapshot { users: (0..MAX_USERS).map(user).collect(), ..Default::default() };
    let batch: Vec<_> = (MAX_USERS - 500..MAX_USERS + 500).map(user).collect();
    let runs = 20;
    let started = std::time::Instant::now();
    for _ in 0..runs {
        let mut snapshot = full.clone();
        for user in &batch {
            match snapshot.users.iter_mut().find(|entry| entry.id == user.id) {
                Some(existing) => *existing = user.clone(),
                None => {
                    if snapshot.users.len() >= MAX_USERS {
                        snapshot.users.remove(1);
                    }
                    snapshot.users.push(user.clone());
                }
            }
        }
    }
    let before = started.elapsed() / runs;
    let started = std::time::Instant::now();
    for _ in 0..runs {
        let mut snapshot = full.clone();
        merge_users(&mut snapshot, &mut batch.clone());
    }
    let after = started.elapsed() / runs;
    println!("MEASURE merge 1000 users into 5000: before {before:?}, after {after:?}");
}

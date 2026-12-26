//! Opening chats and loading their history pages.

use super::*;

/// Drops the rows before `oldest`, the start of the page Telegram just returned: whatever the
/// cache holds there may have a hole after it, and scrolling up loads it properly.
fn hide_gap(rows: &mut Vec<ChatMessage>, oldest: &EntityId) {
    if let Some(start) = rows.iter().position(|row| &row.message.id == oldest) {
        rows.drain(..start);
    }
}

impl Actor {
    pub(super) fn cancel_history(&mut self) {
        if let Some(history) = self.history.take() {
            history.task.abort();
            if let Some(before) = history.before {
                self.emit(Response::OlderHistory(
                    history.revision,
                    before,
                    Err("Загрузка истории прервана".into()),
                ));
            }
        }
        if let Some(live) = &mut self.live {
            live.deleted_during_history = None;
            live.reactions_during_history = None;
        }
    }

    pub(super) fn open_channel(
        &mut self,
        revision: u64,
        channel: EntityId,
        anchor: Option<EntityId>,
        mark_read: bool,
    ) {
        self.cancel_history();
        self.cancel_full_photo();
        self.cancel_pinned_load();
        self.pinned_chat = Some((revision, channel.clone()));
        let Some(live) = &mut self.live else {
            reply_disconnected(Request::Open(revision, channel, anchor, mark_read), None, &self.output);
            return;
        };
        if live.events.is_none() {
            reply_disconnected(
                Request::Open(revision, channel, anchor, mark_read),
                Some(live),
                &self.output,
            );
            return;
        }
        if !live.has_channel(&channel) {
            self.emit(Response::Opened(
                revision,
                anchor,
                Err("Канал недоступен".into()),
            ));
            return;
        }

        live.channel = Some(channel.clone());
        if let Some(presence) = live.presence.get(&channel) {
            publish(
                &self.output,
                Response::TelegramPresence(channel.clone(), *presence),
            );
        }
        let read = live.read_state(&channel);
        if let Ok(rows) = live.store.chat_page(&channel, anchor.as_ref())
            && !rows.is_empty()
        {
            publish(
                &self.output,
                Response::Opened(revision, anchor.clone(), Ok((rows, read.clone()))),
            );
        }

        let history = live
            .client
            .history_with_authors(&channel, anchor.as_ref(), PAGE);
        let original = anchor
            .as_ref()
            .filter(|id| {
                !live
                    .store
                    .chat_message(id)
                    .ok()
                    .flatten()
                    .is_some_and(|row| {
                        row.message.channel == channel && row.deleted_at_ms.is_some()
                    })
            })
            .map(|id| live.client.message(&channel, id));
        let mark_read = (mark_read && anchor.is_none() && read.unread_count != Some(0) && !live.ghost)
            .then(|| live.client.mark_as_read(&channel));
        live.deleted_during_history = Some(HashSet::new());
        live.reactions_during_history = Some(HashMap::new());
        let task = tokio::spawn(async move {
            let result = async {
                let messages = tokio::time::timeout(HISTORY_TIMEOUT, async {
                    let mut messages = history.await?;
                    if let Some(original) = original {
                        messages.insert(0, original.await?);
                    }
                    Ok::<_, napas_telegram::TelegramError>(messages)
                })
                .await
                .map_err(|_| "Telegram не ответил вовремя")??;
                let marked = if let Some(mark_read) = mark_read {
                    matches!(
                        tokio::time::timeout(Duration::from_secs(2), mark_read).await,
                        Ok(Ok(()))
                    )
                } else {
                    false
                };
                Ok((messages, marked))
            }
            .await;
            HistoryResult::Open {
                revision,
                channel,
                anchor,
                result,
            }
        });
        self.history = Some(HistoryTask {
            revision,
            before: None,
            task,
        });
        self.start_pinned_load();
    }

    pub(super) fn cancel_pinned_load(&mut self) {
        if let Some(task) = self.pinned_load.take() {
            task.abort();
        }
    }

    pub(super) fn start_pinned_load(&mut self) {
        self.cancel_pinned_load();
        if let Some((_, channel)) = &self.pinned_chat
            && let Some(live) = &self.live
            && self.active
            && live.events.is_some()
            && live.channel.as_ref() == Some(channel)
        {
            self.pinned_load = Some(tokio::spawn(rpc(live.client.pinned_message(channel))));
        }
    }

    pub(super) fn finish_pinned(&mut self, result: ChatResult<Option<ChatMessage>>) {
        let failed_before = std::mem::replace(&mut self.pinned_failed, result.is_err());
        let Some((revision, channel)) = &self.pinned_chat else {
            return;
        };
        let Some(live) = &self.live else { return };
        match result {
            Ok(row) => {
                // A topic shows only pins of its own; Telegram reports the forum's.
                let row = row.filter(|row| {
                    napas_telegram::split_topic(channel).is_none()
                        || &row.message.channel == channel
                });
                let row = row.filter(|row| {
                    live.store
                        .chat_message(&row.message.id)
                        .ok()
                        .flatten()
                        .is_none_or(|cached| cached.deleted_at_ms.is_none())
                });
                self.emit(Response::Pinned(*revision, channel.clone(), row));
                if failed_before {
                    self.emit(Response::Status(String::new()));
                }
            }
            // The refresh under way tries again.
            Err(_) if self.refresh.is_some() => {}
            Err(error) => self.emit(Response::Status(format!(
                "Не удалось загрузить закреп: {error}"
            ))),
        }
    }

    pub(super) fn load_older(&mut self, revision: u64, channel: EntityId, before: EntityId) {
        let Some(live) = self
            .live
            .as_mut()
            .filter(|live| live.events.is_some() && live.channel.as_ref() == Some(&channel))
        else {
            reply_disconnected(
                Request::OlderHistory(revision, channel, before),
                None,
                &self.output,
            );
            return;
        };
        if self.history.is_some() {
            self.emit(Response::OlderHistory(
                revision,
                before,
                Err("История уже загружается".into()),
            ));
            return;
        }
        let history = live.client.earlier_history(&channel, &before, PAGE);
        live.deleted_during_history = Some(HashSet::new());
        live.reactions_during_history = Some(HashMap::new());
        let boundary = before.clone();
        let task = tokio::spawn(async move {
            let result = tokio::time::timeout(HISTORY_TIMEOUT, history)
                .await
                .map_err(|_| "Telegram не ответил вовремя".into())
                .and_then(|result| result.map_err(Into::into));
            HistoryResult::Older {
                revision,
                channel,
                before: boundary,
                result,
            }
        });
        self.history = Some(HistoryTask {
            revision,
            before: Some(before),
            task,
        });
    }

    pub(super) fn finish_history(&mut self, history: HistoryResult) {
        let (revision, channel, before) = match &history {
            HistoryResult::Open {
                revision, channel, ..
            } => (*revision, channel, None),
            HistoryResult::Older {
                revision,
                channel,
                before,
                ..
            } => (*revision, channel, Some(before)),
        };
        if self
            .history
            .as_ref()
            .is_none_or(|current| current.revision != revision || current.before.as_ref() != before)
        {
            return;
        }
        self.history = None;
        let Some(live) = &mut self.live else { return };
        let deleted = live.deleted_during_history.take().unwrap_or_default();
        if !self.active || live.channel.as_ref() != Some(channel) {
            live.reactions_during_history = None;
            return;
        }
        match history {
            HistoryResult::Open {
                revision,
                channel,
                anchor,
                result,
            } => {
                self.finish_open(revision, channel, anchor, deleted, result);
            }
            HistoryResult::Older {
                revision,
                channel,
                before,
                result,
            } => {
                let page = result.and_then(|(mut messages, has_more)| {
                    let mut seen = HashSet::new();
                    messages.retain(|message| {
                        let id = &message.chat.message.id;
                        id != &before && !deleted.contains(id) && seen.insert(id.clone())
                    });
                    messages.reverse();
                    let ids: Vec<_> = messages
                        .iter()
                        .map(|message| message.chat.message.id.clone())
                        .collect();
                    live.cache_history(messages, Some(&self.output))?;
                    let mut rows = live.store.chat_messages(&ids)?;
                    // Telegram no longer lists deleted messages: those of this stretch come from
                    // the cache. The last page reaches back to the start of the chat.
                    let oldest = ids.first().filter(|_| has_more);
                    if oldest.is_some() || !has_more {
                        let known: HashSet<_> = ids.iter().collect();
                        let mut deleted = live.store.deleted_between(&channel, oldest, &before)?;
                        deleted.retain(|row| !known.contains(&row.message.id));
                        rows.append(&mut deleted);
                        rows.sort_by(|a, b| {
                            let key = |row: &ChatMessage| (row.message.sent_at_unix_ms, row.message.id.remote.len());
                            key(a).cmp(&key(b)).then_with(|| a.message.id.remote.cmp(&b.message.id.remote))
                        });
                    }
                    Ok((rows, has_more))
                });
                self.emit(Response::OlderHistory(revision, before, page));
            }
        }
        if let Some(live) = &mut self.live {
            live.reactions_during_history = None;
        }
    }

    pub(super) fn finish_open(
        &mut self,
        revision: u64,
        channel: EntityId,
        anchor: Option<EntityId>,
        deleted: HashSet<EntityId>,
        result: ChatResult<(Vec<TelegramMessage>, bool)>,
    ) {
        let Some(live) = &mut self.live else { return };
        let mut oldest = None;
        let fresh = result.and_then(|(messages, marked)| {
            // Newest first. A short page is the whole chat: nothing is missing before it. A topic's
            // page can be short anyway, its empty messages are not made up for.
            if messages.len() >= PAGE || napas_telegram::split_topic(&channel).is_some() {
                let mut ids = messages.iter().rev().map(|message| &message.chat.message.id);
                oldest = ids.find(|id| !deleted.contains(id)).cloned();
            }
            let messages = messages
                .into_iter()
                .rev()
                .filter(|message| !deleted.contains(&message.chat.message.id));
            live.cache_history(messages, Some(&self.output))?;
            if anchor.is_none() {
                live.update_dialog_preview(&channel, Some(&self.output));
            }
            if marked {
                let unread_before = live.read_state(&channel).unread_count.unwrap_or(0);
                live.topic_read(&channel, unread_before, &self.output)?;
                let latest = live.store.recent_messages(&channel, 1)?.into_iter().next();
                live.record_read(ReadState {
                    channel: channel.clone(),
                    last_read_message: latest.map(|message| message.id),
                    unread_count: Some(0),
                    // Reading history does not acknowledge mentions in Telegram.
                    mention_count: live.read_state(&channel).mention_count,
                })?;
            }
            Ok(())
        });
        let page = live
            .store
            .chat_page(&channel, anchor.as_ref())
            .map_err(Into::into);
        let (response, warning) = match page {
            Ok(mut rows) => match fresh {
                Ok(()) => {
                    if let Some(oldest) = &oldest {
                        hide_gap(&mut rows, oldest);
                    }
                    (Ok((rows, live.read_state(&channel))), None)
                }
                Err(error) if rows.is_empty() => (Err(error), None),
                Err(error) => (
                    Ok((rows, live.read_state(&channel))),
                    Some(format!("Показана история из кэша. Telegram: {error}")),
                ),
            },
            Err(error) => (Err(error), None),
        };
        self.emit(Response::Opened(revision, anchor, response));
        self.emit(Response::HistorySynced(revision));
        if let Some(warning) = warning {
            self.emit(Response::Status(warning));
        }
    }
}

pub(super) async fn wait_for_history(
    history: &mut Option<HistoryTask>,
) -> Result<HistoryResult, tokio::task::JoinError> {
    match history {
        Some(history) => (&mut history.task).await,
        None => future::pending().await,
    }
}

#[cfg(test)]
#[test]
fn an_opened_page_hides_only_what_may_follow_a_gap() {
    let id = |remote: &str| EntityId { service: service(), remote: remote.into() };
    let page = ["old hit", "50", "51"].map(|remote| {
        ChatMessage::from(napas_core::model::UnifiedMessage {
            id: id(remote),
            channel: id("chat"),
            author: id("author"),
            body: String::new(),
            sent_at_unix_ms: 1,
            attachments: Vec::new(),
        })
    });
    let left = |oldest: &str| {
        let mut rows = page.to_vec();
        hide_gap(&mut rows, &id(oldest));
        rows.len()
    };
    assert_eq!(left("50"), 2);
    // The page is older than everything cached here: there is no gap to hide.
    assert_eq!(left("10"), 3);
}

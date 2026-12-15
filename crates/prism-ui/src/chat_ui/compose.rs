//! Search, drafts, typing notifications and message submission.

use super::*;

impl App {
    pub(crate) fn search(&mut self, cx: &mut Cx, query: String) {
        let query: String = query.trim().chars().take(256).collect();
        if query.is_empty() {
            self.clear_search(cx);
        } else {
            self.clear_message_pointer(cx);
            self.chat.query_revision += 1;
            self.chat.hits.clear();
            self.chat.query = query.clone();
            if self.chat.is_telegram() {
                cx.stop_timer(self.chat.search_timer);
                self.chat.search_timer = cx.start_timeout(0.3);
                self.status(cx, "Ищу…");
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
        cx.stop_timer(self.chat.search_timer);
        self.chat.search_timer = Timer::default();
        self.chat.query_revision += 1;
        if !self.chat.query.is_empty() {
            self.chat.query.clear();
            self.chat.rebuild_navigation();
            self.chat.hits.clear();
            self.ui.text_input(cx, ids!(search)).set_text(cx, "");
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
        if matches!(self.chat.compose.take(), Some(Compose::Edit(_))) {
            self.ui.text_input(cx, ids!(draft)).set_text(cx, "");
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
        if let Some(previous) = &self.chat.channel {
            let text = draft.text();
            if text.is_empty() {
                self.chat.drafts.remove(previous);
            } else {
                self.chat.drafts.insert(previous.clone(), text);
            }
        }
        let text = next
            .and_then(|channel| self.chat.drafts.remove(channel))
            .unwrap_or_default();
        draft.set_text(cx, &text);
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
        #[cfg(feature = "telegram")] sticker: Option<prism_telegram::PackSticker>,
    ) {
        if self.chat.read_only() {
            return;
        }
        let (Some(channel), Some(user)) =
            (self.chat.channel.clone(), self.chat.snapshot.users.first())
        else {
            return;
        };
        #[cfg(feature = "telegram")]
        let sending_sticker = sticker.is_some();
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
            self.chat.saving.insert(id);
            self.stop_typing(cx);
            self.ui.redraw(cx);
            return;
        } else {
            let time = unix_millis();
            let id = local_message_id(&channel, time);
            let mut row: ChatMessage = UnifiedMessage {
                id: id.clone(),
                channel,
                author: user.id.clone(),
                sent_at_unix_ms: time,
                body: body.into(),
                attachments: Vec::new(),
            }
            .into();
            if let Some(Compose::Reply(target)) = &self.chat.compose {
                row.reply_to = Some(target.clone());
                row.reply_preview = self
                    .chat
                    .rows
                    .iter()
                    .find(|item| &item.message.id == target)
                    .map(|item| preview(&item.message.body));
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
                    .push(prism_core::model::UnifiedAttachment {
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
            } else if let Some(sticker) = sticker {
                row.message.attachments.push(sticker.attachment());
                Request::SendSticker(row.clone(), sticker)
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
        self.close_stickers(cx);
        if has_attachment {
            self.refresh_chat(cx);
        } else {
            self.ui.redraw(cx);
        }
    }

    pub(crate) fn begin_edit(&mut self, cx: &mut Cx, id: EntityId, text: &str) {
        #[cfg(feature = "telegram")]
        {
            self.chat.schedule_open = false;
        }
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
            return prism_telegram::entities_to_markdown(draft.trim(), &[]) == body;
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

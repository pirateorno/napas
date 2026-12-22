//! Widget action routing: navigation, dialog options and per-row actions.

use super::*;

impl App {
    pub(crate) fn open_chat(&mut self, cx: &mut Cx, id: EntityId, anchor: Option<EntityId>) {
        let Some(channel) = self
            .chat
            .snapshot
            .channels
            .iter()
            .find(|channel| channel.id == id)
        else {
            return;
        };
        // A forum has no history of its own: it lists its topics instead.
        #[cfg(feature = "telegram")]
        if self.chat.is_forum(&id) {
            self.show_forum(cx, id, false);
            return;
        }
        let tab = if self.chat.is_telegram() {
            Tab::All
        } else {
            match channel.kind {
                ChannelKind::Direct => Tab::Direct,
                ChannelKind::GroupDirect => Tab::Groups,
                _ => Tab::Guilds,
            }
        };
        let guild = channel.guild.clone();
        let revision = self.chat.page_revision + 1;
        if !self
            .chat
            .send(Request::Open(revision, id.clone(), anchor.clone(), !self.chat.auto_opened))
        {
            self.status(cx, "Не удалось поставить загрузку в очередь");
            return;
        }
        self.stop_typing(cx);
        self.cancel_compose(cx);
        #[cfg(feature = "telegram")]
        self.close_stickers(cx);
        self.switch_draft(cx, Some(&id));
        self.clear_search(cx);
        self.chat.page_revision = revision;
        #[cfg(feature = "telegram")]
        {
            self.chat.pending_read = None;
            self.chat.schedule_open = false;
            self.chat.share = None;
        }
        self.chat.media_reveals.clear();
        #[cfg(feature = "telegram")]
        {
            self.chat.reset_originals();
            self.chat.older_history = OlderHistory::default();
            if self.chat.channel.as_ref() != Some(&id) {
                self.chat.pinned = None;
            }
        }
        // The worker may mark the dialog read before returning the first page.
        self.chat.opening_read = self.chat.snapshot.read_states.iter()
            .find(|read| anchor.is_none() && read.channel == id && read.unread_count.unwrap_or(0) > 0)
            .cloned();
        if let Some(timer) = self.chat.highlight.take() {
            cx.stop_timer(timer);
        }
        self.chat.channel = Some(id);
        self.chat.tab = tab;
        if tab == Tab::Guilds {
            self.chat.guild = guild;
        }
        self.chat.anchor = anchor;
        self.chat.nav_open = false;
        self.chat.rows.clear();
        self.clear_message_pointer(cx);
        self.chat.formatted.clear();
        self.chat.revealed.clear();
        self.chat.rebuild_navigation();
        self.status(cx, "Загружаю сообщения…");
        self.refresh_chat(cx);
    }

    pub(super) fn open_latest(&mut self, cx: &mut Cx, channel: EntityId) {
        self.open_chat(cx, channel, None);
        self.chat.opening_read = None;
    }

    pub(super) fn switch_tab(&mut self, cx: &mut Cx, tab: Tab) {
        let first = self
            .chat
            .snapshot
            .channels
            .iter()
            .find(|channel| match tab {
                Tab::Direct => channel.kind == ChannelKind::Direct,
                Tab::Groups => channel.kind == ChannelKind::GroupDirect,
                Tab::All | Tab::Guilds | Tab::Friends => false,
            });
        if let Some(first) = first {
            self.open_chat(cx, first.id.clone(), None);
            return;
        }
        self.stop_typing(cx);
        self.cancel_compose(cx);
        self.switch_draft(cx, None);
        self.clear_search(cx);
        self.chat.page_revision += 1;
        self.chat.channel = None;
        self.chat.anchor = None;
        self.chat.tab = tab;
        self.chat.nav_open = tab != Tab::Friends;
        self.chat.rows.clear();
        self.clear_message_pointer(cx);
        self.chat.rebuild_navigation();
        let list = self.ui.portal_list(cx, ids!(chat));
        list.set_tail_range(false);
        list.set_first_id_and_scroll(0, 0.0);
        if !self.chat.snapshot.users.is_empty() {
            self.status(cx, "");
        }
        self.refresh_chat(cx);
    }

    pub(super) fn navigate(&mut self, cx: &mut Cx, destination: Destination) {
        match destination {
            Destination::Folder(folder) => {
                if !self.chat.folders_closed.remove(&folder) {
                    self.chat.folders_closed.insert(folder);
                }
                self.chat.rebuild_navigation();
                self.refresh_chat(cx);
            }
            Destination::Guild(guild) => {
                self.chat.guild = Some(guild.clone());
                let channel = self
                    .chat
                    .snapshot
                    .channels
                    .iter()
                    .filter(|channel| {
                        channel.guild.as_ref() == Some(&guild)
                            && !matches!(
                                channel.kind,
                                ChannelKind::Category | ChannelKind::Voice | ChannelKind::Stage
                            )
                    })
                    .min_by_key(|channel| channel.position.unwrap_or(0));
                if let Some(channel) = channel {
                    self.open_chat(cx, channel.id.clone(), None);
                } else {
                    self.switch_tab(cx, Tab::Guilds);
                    self.status(cx, "В сервере нет доступных текстовых каналов");
                }
            }
            #[cfg(feature = "telegram")]
            Destination::Channel(channel) if self.chat.is_forum(&channel) => {
                self.show_forum(cx, channel, true);
            }
            Destination::Channel(channel) => self.open_chat(cx, channel, None),
            #[cfg(feature = "telegram")]
            Destination::Public(username) => {
                self.follow_link(cx, &format!("https://t.me/{username}"));
            }
        }
    }

    pub(crate) fn chat_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.persona_actions(cx, actions) {
            return;
        }
        #[cfg(feature = "telegram")]
        if self.chat.lightbox.is_some() {
            self.lightbox_actions(cx, actions);
            return;
        }
        if self
            .ui
            .button(cx, ids!(close_edit_history))
            .clicked(actions)
        {
            self.close_edit_history(cx);
            return;
        }
        if self.selection_actions(cx, actions) || self.message_menu_action(cx, actions) {
            return;
        }
        #[cfg(all(windows, feature = "spotify"))]
        if self.music_actions(cx, actions) {
            return;
        }
        if self.settings_actions(cx, actions) {
            return;
        }
        #[cfg(feature = "telegram")]
        if self.island_actions(cx, actions)
            || self.modal_actions(cx, actions)
            || self.dialog_menu_actions(cx, actions)
        {
            return;
        }
        if self.ui.button(cx, ids!(home_service)).clicked(actions)
            || self.ui.button(cx, ids!(telegram_profile)).clicked(actions)
        {
            self.show_home(cx, true);
            return;
        }
        if self.chat.home {
            if self.ui.button(cx, ids!(clear_cache)).clicked(actions) {
                self.request_cache(cx, true);
            }
            if let Some(enabled) = self
                .ui
                .check_box(cx, ids!(discord_enabled))
                .changed(actions)
            {
                self.toggle_module(cx, Service::Discord, enabled);
            }
            #[cfg(feature = "telegram")]
            if let Some(enabled) = self
                .ui
                .check_box(cx, ids!(telegram_enabled))
                .changed(actions)
            {
                self.toggle_module(cx, Service::Telegram, enabled);
            }
        }
        #[cfg(feature = "telegram")]
        if self.composer_menu_actions(cx, actions)
            || self.schedule_actions(cx, actions)
            || self.share_actions(cx, actions)
            || self.voice_actions(cx, actions)
            || self.camera_actions(cx, actions)
            || self.link_actions(cx, actions)
            || self.sticker_actions(cx, actions)
            || self.telegram_attachment_actions(cx, actions)
        {
            return;
        }
        #[cfg(not(feature = "telegram"))]
        if self.ui.button(cx, ids!(discord_service)).clicked(actions)
            && self.chat.enabled(Service::Discord)
        {
            self.show_home(cx, false);
            self.chat.reopen_service = false;
        }
        #[cfg(feature = "telegram")]
        if self.telegram_actions(cx, actions) {
            return;
        }
        if self.chat.home {
            return;
        }
        #[cfg(feature = "telegram")]
        if self.chat.is_telegram()
            && (self.telegram_dialog_actions(cx, actions)
                || self.telegram_message_actions(cx, actions))
        {
            return;
        }
        #[cfg(feature = "telegram")]
        if self.chat.is_telegram() {
            let list = self.ui.portal_list(cx, ids!(folder_list));
            for (_, item) in list.items_with_actions(actions) {
                if let Some(folder) = item
                    .widget(cx, ids!(folder_pick))
                    .filter_actions(actions)
                    .find(|action| {
                        matches!(action.cast::<ButtonAction>(), ButtonAction::Clicked(_))
                    })
                    .and_then(|action| action.data.as_ref())
                    .and_then(|data| data.downcast_ref::<TelegramFolder>())
                    .copied()
                {
                    self.clear_search(cx);
                    self.chat.folder = folder;
                    self.chat.rebuild_navigation();
                    self.ui
                        .portal_list(cx, ids!(nav_list))
                        .set_first_id_and_scroll(0, 0.0);
                    self.refresh_chat(cx);
                    return;
                }
            }
        }
        if let Some(query) = self.ui.text_input(cx, ids!(chat_search)).changed(actions) {
            self.chat.search_scope = self.chat.channel.clone();
            self.search(cx, query);
            return;
        }
        if self.ui.button(cx, ids!(focus_search)).clicked(actions) {
            // In a Telegram chat the header search reads this chat's messages.
            if self.chat.is_telegram() && self.chat.channel.is_some() {
                self.clear_search(cx);
                self.chat.search_scope = self.chat.channel.clone();
                self.refresh_chat(cx);
                self.chat.chat_search_focus = cx.new_next_frame();
                return;
            }
            if self.chat.compact && !self.chat.nav_open {
                self.chat.nav_open = true;
                self.chat.focus_search = true;
                self.refresh_chat(cx);
            } else {
                self.ui.widget(cx, ids!(search)).set_key_focus(cx);
            }
            return;
        }
        for (button, tab) in service_tabs(self.chat.is_telegram()) {
            if self.ui.button(cx, button).clicked(actions) {
                self.switch_tab(cx, *tab);
                return;
            }
        }
        if self.ui.button(cx, ids!(nav_toggle)).clicked(actions) {
            self.chat.nav_open = !self.chat.nav_open;
            self.refresh_chat(cx);
        }
        for (index, item) in self
            .ui
            .portal_list(cx, ids!(nav_list))
            .items_with_actions(actions)
        {
            let pick = item.widget(cx, ids!(nav_pick));
            if let Some(action) = pick
                .filter_actions(actions)
                .find(|action| matches!(action.cast::<ButtonAction>(), ButtonAction::Clicked(_)))
            {
                let target = action
                    .data
                    .as_ref()
                    .and_then(|data| data.downcast_ref::<Destination>())
                    .or_else(|| self.chat.nav.get(index).map(|entry| &entry.target));
                if let Some(target) = target.cloned() {
                    self.navigate(cx, target);
                }
                return;
            }
        }
        if let Some(query) = self.ui.text_input(cx, ids!(search)).changed(actions) {
            self.chat.search_scope = None;
            self.search(cx, query);
        }
        if self.ui.button(cx, ids!(clear_search)).clicked(actions) {
            self.clear_search(cx);
            self.refresh_chat(cx);
            return;
        }
        let list = self.ui.portal_list(cx, ids!(chat));
        if self.ui.button(cx, ids!(scroll_down)).clicked(actions)
            && let Some(channel) = &self.chat.channel
        {
            if self.chat.anchor.is_some() {
                self.open_latest(cx, channel.clone());
            } else {
                self.chat.opening_read = None;
                list.set_tail_range(true);
                list.set_first_id_and_scroll(self.chat.rows.len().saturating_sub(1), 0.0);
                list.redraw(cx);
            }
            return;
        }
        #[cfg(feature = "telegram")]
        if (list.scrolled(actions) || list.reached_start(actions))
            && self.chat.is_telegram()
            && self.chat.query.is_empty()
        {
            self.maybe_load_older_history(cx, &list);
        }
        for (index, item) in list.items_with_actions(actions) {
            if !self.chat.query.is_empty() {
                if item.button(cx, ids!(result)).clicked(actions)
                    && let Some(hit) = self.chat.hits.get(index)
                {
                    self.open_chat(cx, hit.channel.clone(), Some(hit.id.clone()));
                    return;
                }
                continue;
            }
            if self.chat.tab == Tab::Friends {
                continue;
            }
            if let Some(row) = self.chat.rows.get(index).cloned()
                && self.row_action(cx, actions, &item, row)
            {
                return;
            }
        }
        if self.ui.button(cx, ids!(cancel_compose)).clicked(actions) {
            self.cancel_compose(cx);
        }
        if self.chat.channel.is_some() && self.chat.query.is_empty() {
            let draft = self.ui.text_input(cx, ids!(draft));
            if let Some(text) = draft.changed(actions) {
                self.draft_changed(cx, &text);
                #[cfg(feature = "telegram")]
                self.inline_draft_changed(cx, &text);
            }
            #[cfg(feature = "telegram")]
            if self.suggestion_actions(cx, actions) || self.inline_actions(cx, actions) {
                return;
            }
            if let Some((text, _)) = draft.returned(actions) {
                self.submit(cx, &text);
            } else if self.ui.button(cx, ids!(send)).clicked(actions) {
                self.submit(cx, &draft.text());
                draft.set_key_focus(cx);
            }
        }
    }

    #[cfg(feature = "telegram")]
    pub(crate) fn telegram_dialog_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        self.ui.button(cx, ids!(saved_messages)).clicked(actions) && self.open_saved_messages(cx)
    }

    #[cfg(feature = "telegram")]
    pub(crate) fn open_saved_messages(&mut self, cx: &mut Cx) -> bool {
        let Some(channel) = self.chat.saved_messages_id().cloned() else { return false };
        self.chat.folder = if self.chat.dialog_state(&channel).archived() {
            TelegramFolder::Archive
        } else {
            TelegramFolder::All
        };
        self.open_chat(cx, channel, None);
        true
    }

    pub(crate) fn row_action(
        &mut self,
        cx: &mut Cx,
        actions: &Actions,
        widget: &WidgetRef,
        row: ChatMessage,
    ) -> bool {
        #[cfg(feature = "telegram")]
        if self.chat.is_telegram()
            && widget.button(cx, ids!(share_post)).clicked(actions)
            && row.deleted_at_ms.is_none()
        {
            self.open_forward_picker(cx, row.message.channel, vec![row.message.id]);
            return true;
        }
        #[cfg(feature = "telegram")]
        if self.chat.is_telegram()
            && row.comments.is_some()
            && widget.button(cx, ids!(post_comments)).clicked(actions)
        {
            if self.queue_telegram_action(
                cx,
                Request::OpenComments(row.message.channel, row.message.id),
            ) {
                self.status(cx, "Открываю комментарии…");
            }
            return true;
        }
        #[cfg(feature = "telegram")]
        if self.telegram_media_row_action(cx, actions, widget, &row) {
            return true;
        }
        #[cfg(feature = "telegram")]
        if self.chat.is_telegram() && self.extras_action(cx, actions, widget, &row) {
            return true;
        }
        #[cfg(feature = "telegram")]
        if self.chat.is_telegram()
            && let Some(strip) = widget.widget(cx, ids!(reactions)).borrow::<ReactionStrip>()
            && let Some(emoji) = strip.clicked(actions)
        {
            self.toggle_reaction(cx, &row, emoji);
            return true;
        }
        let id = row.message.id;
        if widget.button(cx, ids!(original)).clicked(actions)
            && let Some(target) = row.reply_to
        {
            if row.reply_preview.is_some() || self.chat.is_telegram() {
                self.open_chat(cx, row.message.channel, Some(target));
            } else {
                self.status(cx, "Исходное сообщение удалено или отсутствует в истории");
            }
            return true;
        }
        if widget.button(cx, ids!(post_link_title)).clicked(actions)
            && let Some(link) = self
                .chat
                .post_previews
                .get(&id)
                .and_then(Option::as_ref)
                .and_then(|preview| preview.link.as_ref())
            && markdown::is_web_link(&link.url)
        {
            let url = link.url.clone();
            #[cfg(feature = "telegram")]
            if self.follow_link(cx, &url) {
                return true;
            }
            self.open_web_link(cx, &url);
            return true;
        }
        self.markdown_actions(cx, actions, widget, &id)
    }

    #[cfg(feature = "telegram")]
    pub(crate) fn queue_telegram_action(&self, cx: &mut Cx, request: Request) -> bool {
        // Success needs no status: the answer updates the screen or says what went wrong.
        if self.chat.send(request) {
            true
        } else {
            self.status(cx, "Не удалось поставить запрос в очередь");
            false
        }
    }

    #[cfg(feature = "telegram")]
    pub(crate) fn telegram_message_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.ui.button(cx, ids!(comment_post)).clicked(actions)
            && let Some(thread) = &self.chat.channel
            && let Some(post) = self.chat.comment_posts.get(thread)
        {
            self.open_chat(cx, post.channel.clone(), Some(post.id.clone()));
            return true;
        }
        if let Some(pinned) = &self.chat.pinned {
            if self.ui.button(cx, ids!(pinned_unpin)).clicked(actions) {
                self.queue_telegram_action(
                    cx,
                    Request::Unpin {
                        channel: pinned.message.channel.clone(),
                        message: pinned.message.id.clone(),
                    },
                );
                return true;
            }
            if self.ui.button(cx, ids!(pinned_next)).clicked(actions) {
                self.chat.send(Request::NextPin(
                    pinned.message.channel.clone(),
                    pinned.message.id.clone(),
                ));
                return true;
            }
            if self.ui.button(cx, ids!(pinned_jump)).clicked(actions) {
                self.open_chat(
                    cx,
                    pinned.message.channel.clone(),
                    Some(pinned.message.id.clone()),
                );
                return true;
            }
        }
        if self.chat.forward_picker.is_none() {
            return false;
        }
        if self.ui.button(cx, ids!(cancel_forward)).clicked(actions) {
            self.close_forward_picker(cx);
            return true;
        }
        if let Some(query) = self.ui.text_input(cx, ids!(forward_search)).changed(actions)
            && let Some(picker) = &mut self.chat.forward_picker
        {
            picker.search(&query);
            // The picked chat may no longer be on the list: pick again.
            picker.picked = None;
            self.ui.button(cx, ids!(forward_send)).set_enabled(cx, false);
            self.ui.portal_list(cx, ids!(forward_dialogs)).set_first_id_and_scroll(0, 0.0);
            self.ui.redraw(cx);
            return true;
        }
        let list = self.ui.portal_list(cx, ids!(forward_dialogs));
        for (index, item) in list.items_with_actions(actions) {
            if item.button(cx, ids!(forward_to)).clicked(actions)
                && let Some(picker) = &mut self.chat.forward_picker
                && let Some((destination, _)) = picker.dialogs.get(index)
            {
                picker.picked = Some(destination.clone());
                self.ui.button(cx, ids!(forward_send)).set_enabled(cx, true);
                list.redraw(cx);
                return true;
            }
        }
        if !self.ui.button(cx, ids!(forward_send)).clicked(actions) {
            return false;
        }
        let Some(picker) = &self.chat.forward_picker else { return false };
        let Some(destination) = &picker.picked else { return true };
        if !self
            .chat
            .snapshot
            .channels
            .iter()
            .any(|channel| &channel.id == destination && self.chat.can_write(channel))
        {
            self.status(cx, "Нет прав на отправку в этот чат");
            return true;
        }
        let request = Request::Forward {
            from_channel: picker.source.clone(),
            messages: picker.messages.clone(),
            to_channel: destination.clone(),
            drop_author: self.ui.check_box(cx, ids!(forward_drop_author)).active(cx),
        };
        if self.queue_telegram_action(cx, request) {
            self.close_forward_picker(cx);
            self.clear_selection(cx);
        }
        true
    }

    pub(crate) fn markdown_actions(
        &mut self,
        cx: &mut Cx,
        actions: &Actions,
        widget: &WidgetRef,
        id: &EntityId,
    ) -> bool {
        for action in actions
            .iter()
            .filter_map(|action| action.as_widget_action())
        {
            if action
                .group
                .as_ref()
                .is_none_or(|group| group.item_uid != widget.widget_uid())
            {
                continue;
            }
            if let HtmlLinkAction::Clicked { url, .. } = action.cast::<HtmlLinkAction>() {
                if let Some(index) = url
                    .strip_prefix("napas-spoiler:")
                    .and_then(|value| value.parse().ok())
                {
                    let revealed = self.chat.revealed.entry(id.clone()).or_default();
                    if !revealed.insert(index) {
                        revealed.remove(&index);
                    }
                    self.chat.formatted.remove(id);
                    self.ui.redraw(cx);
                } else if markdown::is_web_link(&url) {
                    #[cfg(feature = "telegram")]
                    if self.follow_link(cx, &url) {
                        return true;
                    }
                    self.open_web_link(cx, &url);
                }
                return true;
            }
        }
        false
    }
}

#[cfg(feature = "telegram")]
impl App {
    /// Poll votes and bot buttons of a message.
    fn extras_action(
        &mut self,
        cx: &mut Cx,
        actions: &Actions,
        widget: &WidgetRef,
        row: &ChatMessage,
    ) -> bool {
        use napas_core::model::ButtonAction;
        let message = &row.message;
        if let Some(poll) = &row.extras.poll {
            for (index, id) in super::rows::POLL_OPTIONS.into_iter().enumerate() {
                let option = widget.button(cx, id);
                let Some(answer) = poll.answers.get(index) else { break };
                if poll.closed || !option.clicked(actions) {
                    continue;
                }
                // Clicking your own answer again takes the vote back; quizzes are final.
                let options: Vec<Vec<u8>> = if !poll.answered() {
                    vec![answer.option.clone()]
                } else if poll.multiple && !poll.quiz {
                    let mut chosen: Vec<_> =
                        poll.answers.iter().filter(|a| a.chosen).map(|a| a.option.clone()).collect();
                    match chosen.iter().position(|o| o == &answer.option) {
                        Some(at) => drop(chosen.remove(at)),
                        None => chosen.push(answer.option.clone()),
                    }
                    chosen
                } else if answer.chosen && !poll.quiz {
                    Vec::new()
                } else {
                    return true;
                };
                let request = Request::Vote(message.channel.clone(), message.id.clone(), options);
                if self.queue_telegram_action(cx, request) {
                    self.status(cx, "Голосую…");
                }
                return true;
            }
        }
        for (r, buttons) in row.extras.buttons.iter().enumerate().take(6) {
            for (c, button) in buttons.iter().enumerate().take(4) {
                if !widget.button(cx, super::rows::BOT_BUTTONS[r][c]).clicked(actions) {
                    continue;
                }
                match &button.action {
                    ButtonAction::Callback(data) => {
                        let request = Request::BotButton(
                            message.channel.clone(),
                            message.id.clone(),
                            data.clone(),
                        );
                        self.queue_telegram_action(cx, request);
                    }
                    ButtonAction::Url(url) => {
                        if !self.follow_link(cx, url) && markdown::is_web_link(url) {
                            let url = url.clone();
                            self.open_web_link(cx, &url);
                        }
                    }
                    ButtonAction::Text(text) => {
                        let text = text.clone();
                        self.submit(cx, &text);
                    }
                    ButtonAction::Copy(text) => {
                        cx.copy_to_clipboard(text);
                        self.status(cx, "Скопировано");
                    }
                    ButtonAction::Other => self.status(cx, "Эта кнопка пока не поддерживается"),
                }
                return true;
            }
        }
        false
    }
}

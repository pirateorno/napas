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
            .send(Request::Open(revision, id.clone(), anchor.clone()))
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
            self.chat.schedule_open = false;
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
        }
    }

    pub(crate) fn chat_actions(&mut self, cx: &mut Cx, actions: &Actions) {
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
        if self.message_menu_action(cx, actions) {
            return;
        }
        if self.ui.button(cx, ids!(home_service)).clicked(actions)
            || self.ui.button(cx, ids!(rail_settings)).clicked(actions)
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
        if self.schedule_actions(cx, actions)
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
                    self.chat.folder_editor = None;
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
        let toggle = self.ui.button(cx, ids!(scope_toggle)).clicked(actions);
        if toggle || self.ui.button(cx, ids!(focus_search)).clicked(actions) {
            if self.chat.is_telegram() && self.chat.channel.is_some() {
                let scope = if toggle && self.chat.search_scope.is_some() {
                    None
                } else {
                    self.chat.channel.clone()
                };
                if self.chat.search_scope != scope {
                    self.chat.search_scope = scope;
                    if !self.chat.query.is_empty() {
                        cx.stop_timer(self.chat.search_timer);
                        self.chat.search_timer = Timer::default();
                        self.chat.query_revision += 1;
                        self.chat.hits.clear();
                        self.chat.rebuild_navigation();
                        self.queue_search(cx);
                    }
                    self.refresh_chat(cx);
                }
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
            self.search(cx, query);
        }
        if self.ui.button(cx, ids!(clear_search)).clicked(actions) {
            self.clear_search(cx);
            self.refresh_chat(cx);
            return;
        }
        if self.ui.button(cx, ids!(latest)).clicked(actions)
            && let Some(channel) = self.chat.channel.clone()
        {
            self.open_chat(cx, channel, None);
            return;
        }
        let list = self.ui.portal_list(cx, ids!(chat));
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
            }
            if let Some((text, _)) = draft.returned(actions) {
                self.submit(cx, &text);
            } else if self.ui.button(cx, ids!(send)).clicked(actions) {
                self.submit(cx, &draft.text());
            }
        }
    }

    #[cfg(feature = "telegram")]
    pub(crate) fn telegram_dialog_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.folder_actions(cx, actions) || self.profile_actions(cx, actions) {
            return true;
        }
        for (button, up) in [(ids!(folder_up), true), (ids!(folder_down), false)] {
            if self.ui.button(cx, button).clicked(actions)
                && self.chat.query.is_empty()
                && let Some((a, b)) = self.chat.folder_neighbor(up)
            {
                self.queue_telegram_action(cx, Request::SwapFolders(a, b));
                return true;
            }
        }
        if self.ui.button(cx, ids!(saved_messages)).clicked(actions)
            && let Some(channel) = self.chat.saved_messages_id().cloned()
        {
            self.chat.folder = if self.chat.dialog_state(&channel).archived() {
                TelegramFolder::Archive
            } else {
                TelegramFolder::All
            };
            self.open_chat(cx, channel, None);
            return true;
        }
        let Some(channel) = self
            .chat
            .channel
            .clone()
            .filter(|_| self.chat.query.is_empty())
        else {
            return false;
        };
        if self
            .ui
            .button(cx, ids!(dialog_options_toggle))
            .clicked(actions)
        {
            self.chat.remove_dialog = None;
            self.chat.confirm_unpin_all = false;
            self.chat.dialog_options = !self.chat.dialog_options;
            self.refresh_chat(cx);
            return true;
        }
        if !self.chat.dialog_options {
            return false;
        }
        if prism_telegram::split_topic(&channel).is_some() {
            return self.topic_actions(cx, actions, &channel);
        }
        let state = self.chat.dialog_state(&channel);
        let request = if self.chat.remove_dialog.as_ref() == Some(&channel) {
            if self.ui.button(cx, ids!(cancel_remove)).clicked(actions) {
                self.chat.remove_dialog = None;
                self.refresh_chat(cx);
                return true;
            }
            if !self.ui.button(cx, ids!(confirm_remove)).clicked(actions)
                || self.chat.owned(&channel)
            {
                return false;
            }
            Request::DeleteDialog(channel)
        } else if self.ui.button(cx, ids!(remove_dialog)).clicked(actions)
            && !self.chat.owned(&channel)
        {
            self.chat.confirm_unpin_all = false;
            self.chat.remove_dialog = Some(channel);
            self.refresh_chat(cx);
            return true;
        } else if self.ui.button(cx, ids!(mute_dialog)).clicked(actions) {
            Request::MuteChat(channel, !state.muted(unix_millis() / 1000))
        } else if self.ui.button(cx, ids!(pin_dialog)).clicked(actions)
            && let Some((folder, pinned)) = self.chat.dialog_pin(&channel)
        {
            Request::PinDialog(channel, folder, !pinned)
        } else if self.ui.button(cx, ids!(archive_dialog)).clicked(actions) {
            Request::ArchiveChat(channel, !state.archived())
        } else if self.ui.button(cx, ids!(clear_mentions)).clicked(actions)
            && self.chat.has_mentions(&channel)
        {
            Request::ClearMentions(channel)
        } else if self.ui.button(cx, ids!(unpin_all)).clicked(actions) && self.chat.pinned.is_some()
        {
            if !self.chat.confirm_unpin_all {
                self.chat.confirm_unpin_all = true;
                self.refresh_chat(cx);
                return true;
            }
            Request::UnpinAll(channel)
        } else {
            return false;
        };
        if self.queue_telegram_action(cx, request) {
            self.chat.dialog_options = false;
            self.refresh_chat(cx);
        }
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
            self.open_forward_picker(cx, row.message.channel, row.message.id);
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
            open_link(cx, &url);
            return true;
        }
        self.markdown_actions(cx, actions, widget, &id)
    }

    #[cfg(feature = "telegram")]
    pub(crate) fn queue_telegram_action(&self, cx: &mut Cx, request: Request) -> bool {
        if self.chat.send(request) {
            self.status(cx, "Выполняю…");
            true
        } else {
            self.status(cx, "Не удалось поставить запрос в очередь");
            false
        }
    }

    #[cfg(feature = "telegram")]
    pub(crate) fn telegram_message_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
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
        let Some(picker) = &self.chat.forward_picker else {
            return false;
        };
        if self.ui.button(cx, ids!(cancel_forward)).clicked(actions) {
            self.close_forward_picker(cx);
            return true;
        }
        let list = self.ui.portal_list(cx, ids!(forward_dialogs));
        for (index, item) in list.items_with_actions(actions) {
            if item.button(cx, ids!(forward_to)).clicked(actions)
                && let Some((destination, _)) = picker.dialogs.get(index)
            {
                if !self
                    .chat
                    .snapshot
                    .channels
                    .iter()
                    .any(|channel| &channel.id == destination && self.chat.can_write(channel))
                {
                    self.close_forward_picker(cx);
                    self.status(cx, "Публикация в этом чате недоступна");
                    return true;
                }
                if self.queue_telegram_action(
                    cx,
                    Request::Forward {
                        from_channel: picker.source.clone(),
                        messages: vec![picker.message.clone()],
                        to_channel: destination.clone(),
                    },
                ) {
                    self.close_forward_picker(cx);
                }
                return true;
            }
        }
        false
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
                    .strip_prefix("prism-spoiler:")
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
                    open_link(cx, &url);
                }
                return true;
            }
        }
        false
    }
}

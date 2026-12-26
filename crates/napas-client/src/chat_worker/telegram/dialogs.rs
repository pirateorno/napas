//! Dialog list refreshes and dialog-level actions: folders, pins and removal.

use super::*;

impl Actor {
    pub(super) fn restart_refresh(&mut self) {
        if let Some(stale) = self.refresh.take() {
            stale.abort();
        }
        self.start_refresh();
    }

    pub(super) async fn edit_folder(&mut self, edit: napas_telegram::FolderEdit) {
        let Some(live) = self.live.as_ref().filter(|live| live.events.is_some()) else {
            self.emit(Response::Status("Telegram переподключается".into()));
            return;
        };
        match rpc(live.client.edit_folder(edit)).await {
            Ok(()) => self.emit(Response::Status("Папки обновлены".into())),
            Err(error) => self.emit(action_error("изменить папку", error.as_ref())),
        }
        self.restart_refresh();
    }

    pub(super) async fn swap_folders(&mut self, first: i32, second: i32) {
        let Some(live) = self.live.as_ref().filter(|live| live.events.is_some()) else {
            self.emit(Response::Status("Telegram переподключается".into()));
            return;
        };
        match rpc(live.client.swap_folders(first, second)).await {
            Ok(()) => self.emit(Response::Status("Порядок папок изменён".into())),
            Err(error) => self.emit(action_error("изменить порядок папок", error.as_ref())),
        }
        self.restart_refresh();
    }

    pub(super) async fn pin_dialog(
        &mut self,
        channel: EntityId,
        folder: Option<i32>,
        pinned: bool,
    ) {
        let Some(live) = self
            .live
            .as_ref()
            .filter(|live| live.events.is_some() && live.has_channel(&channel))
        else {
            self.emit(Response::Status("Диалог недоступен".into()));
            return;
        };
        let result = match folder {
            Some(id) => rpc(live.client.set_folder_pin(id, &channel, pinned)).await,
            None => rpc(live.client.set_dialog_pinned(&channel, pinned)).await,
        };
        match result {
            Ok(()) => {
                // A refresh started before this RPC can carry the previous pin order.
                self.restart_refresh();
                let status = if pinned {
                    "Чат закреплён"
                } else {
                    "Чат откреплён"
                };
                self.emit(Response::Status(status.into()));
            }
            Err(error) => self.emit(action_error("изменить закрепление чата", error.as_ref())),
        }
    }

    pub(super) async fn delete_dialog(&mut self, channel: EntityId) {
        let Some(live) = self.live.as_mut().filter(|live| {
            live.events.is_some()
                && live.channel.as_ref() == Some(&channel)
                && live.has_channel(&channel)
        }) else {
            self.emit(Response::Status("Диалог недоступен".into()));
            return;
        };
        if self.uploads.values().any(|id| id == &channel) {
            self.emit(Response::Status(
                "Сначала дождитесь отправки вложений".into(),
            ));
            return;
        }
        if let Err(error) = rpc(live.client.delete_dialog(&channel)).await {
            self.emit(action_error(
                "удалить диалог или выйти из чата",
                error.as_ref(),
            ));
            return;
        }
        // Keep anti-delete history separate from the navigation projection.
        live.channel = None;
        live.snapshot.channels.retain(|item| item.id != channel);
        live.snapshot
            .read_states
            .retain(|read| read.channel != channel);
        live.snapshot
            .recent_messages
            .retain(|item| item.channel != channel);
        live.dialog_states.remove(&channel);
        let state = live.store.replace_client_state(&service(), &live.snapshot);
        let dialogs = live.client.save_dialog_states(&live.dialog_states);
        if state.is_err() || dialogs.is_err() {
            publish(
                &self.output,
                Response::Status("Диалог удалён, но не удалось обновить кэш".into()),
            );
        }
        self.cancel_history();
        self.cancel_full_photo();
        self.cancel_pinned_load();
        self.pinned_chat = None;
        if let Some(stale) = self.refresh.take() {
            stale.abort();
        }
        self.emit(Response::DialogRemoved(channel));
        self.start_refresh();
    }

    pub(super) async fn change_pin(&mut self, channel: EntityId, change: PinChange) {
        let result = async {
            let live = self
                .live
                .as_ref()
                .filter(|live| live.events.is_some())
                .ok_or("Telegram переподключается")?;
            match &change {
                PinChange::Pin(message, notify) => {
                    live.check_message_action(&channel, message)?;
                    rpc(live.client.pin_message(&channel, message, *notify)).await
                }
                PinChange::Unpin(message) => {
                    rpc(live.client.unpin_message(&channel, message)).await
                }
                PinChange::UnpinAll => rpc(live.client.unpin_all_messages(&channel)).await,
            }
        }
        .await;
        match result {
            Ok(()) => {
                self.emit(Response::Status(String::new()));
                if self
                    .pinned_chat
                    .as_ref()
                    .is_some_and(|(_, current)| current == &channel)
                {
                    self.start_pinned_load();
                }
            }
            Err(error) => self.emit(action_error(
                match change {
                    PinChange::Pin(..) => "закрепить сообщение",
                    PinChange::Unpin(_) => "открепить сообщение",
                    PinChange::UnpinAll => "открепить все сообщения",
                },
                error.as_ref(),
            )),
        }
    }

    pub(super) fn start_refresh(&mut self) {
        if self.refresh.is_none()
            && let Some(live) = &mut self.live
            && live.events.is_some()
        {
            live.reads_during_refresh.clear();
            live.previews_during_refresh.clear();
            live.drafts_during_refresh.get_mut().unwrap_or_else(|poison| poison.into_inner()).clear();
            live.dialog_updates_during_refresh = Some(Vec::new());
            live.presence_during_refresh.clear();
            self.refresh = Some(tokio::spawn(rpc(live.client.load_dialogs())));
        }
    }

    /// Applies a dialog refresh and returns the cloud drafts it brought.
    pub(super) fn finish_refresh(
        &mut self,
        mut result: ChatResult<TelegramDialogs>,
    ) -> Option<Vec<napas_core::storage::Draft>> {
        let drafts = result
            .as_mut()
            .ok()
            .and_then(|dialogs| dialogs.drafts.take());
        let Some(live) = &mut self.live else {
            return None;
        };
        let changes = live
            .dialog_updates_during_refresh
            .take()
            .unwrap_or_default();
        let presence_changes = std::mem::take(&mut live.presence_during_refresh);
        match result.and_then(|dialogs| {
            live.observe_dialogs(&dialogs);
            live.apply_snapshot(dialogs.snapshot)?;
            if let Some(folders) = dialogs.folders {
                live.folders = folders;
            }
            live.bots = dialogs.bots;
            let mut states = dialogs.states;
            for (channel, state) in &mut states {
                if let Some(old) = live.dialog_states.get(channel) {
                    state.apply(DialogChange::Outbox(old.read_outbox_max_id));
                }
            }
            for (channel, change) in changes {
                states.entry(channel).or_default().apply(change);
            }
            live.archive_avatars(&states);
            live.dialog_states = states;
            live.presence = dialogs.presence;
            live.presence.extend(presence_changes);
            if let Err(error) = live.client.save_dialog_states(&live.dialog_states) {
                publish(
                    &self.output,
                    Response::Status(format!("Не удалось сохранить настройки чатов: {error}")),
                );
            }
            Ok(())
        }) {
            Ok(()) => {
                let snapshot = live.snapshot.clone();
                let filters = Response::DialogFilters(live.folders.clone(), live.bots.clone());
                let states = live.dialog_states_response();
                if snapshot.channels.is_empty() {
                    self.emit(Response::Status("В Telegram пока нет чатов".into()));
                }
                self.emit(Response::Dialogs(Box::new(snapshot)));
                self.emit(states);
                self.emit(filters);
                // Right after sign-in the open chat is known to the server only now.
                if self.pinned_failed || self.pinned_load.is_some() {
                    self.start_pinned_load();
                }
            }
            Err(error) => self.emit(Response::Status(format!(
                "Не удалось обновить список чатов Telegram: {error}"
            ))),
        }
        drafts
    }
}

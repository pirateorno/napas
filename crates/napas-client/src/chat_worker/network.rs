use std::{path::{Path, PathBuf}, time::Duration};

use makepad_widgets::ToUISender;
use napas_core::{
    events::EventBus,
    model::{ChatMessage, EntityId, ServiceId},
};
use napas_discord::{
    DiscordClient, GatewayEvent, Ready,
    local::{LocalError, LocalSession, validate_body},
};
use tokio::{runtime::Runtime, sync::mpsc};

use super::{Request, Response};

pub(super) struct Live {
    pub(super) cache: LocalSession,
    /// `accounts/<endpoint>/<user>`: the store `cache` owns.
    pub(super) path: PathBuf,
    client: DiscordClient,
    runtime: Runtime,
    incoming: mpsc::Receiver<GatewayEvent>,
    gateway: Option<tokio::task::JoinHandle<Result<(), napas_discord::DiscordError>>>,
}

impl Live {
    pub(super) fn open(
        profile: &Path,
        client: DiscordClient,
        ready: Ready,
        bus: EventBus,
    ) -> Result<Self, String> {
        let user = ready
            .user
            .id
            .parse::<u64>()
            .map_err(|_| "Некорректный ID аккаунта Discord")?;
        let path = profile
            .join("accounts")
            .join(client.endpoint_profile())
            .join(user.to_string());
        let cache = LocalSession::open_remote(&path, ready.to_snapshot(), bus)
            .map_err(|error| error.to_string())?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| error.to_string())?;
        let (send, incoming) = mpsc::channel(128);
        let gateway = client.clone();
        let gateway = runtime.spawn(async move { gateway.run_gateway(send).await });
        Ok(Self {
            cache,
            path,
            client,
            runtime,
            incoming,
            gateway: Some(gateway),
        })
    }

    pub(super) fn request(
        &mut self,
        request: Request,
        output: &ToUISender<Response>,
    ) -> Result<(), ()> {
        let response = match request {
            Request::Open(revision, channel, anchor, _) => {
                if !self
                    .cache
                    .state()
                    .channels
                    .iter()
                    .any(|entry| entry.id == channel)
                {
                    return output
                        .send(Response::Opened(
                            revision,
                            anchor,
                            Err(LocalError::Missing.into()),
                        ))
                        .map_err(|_| ());
                }
                let warning = if anchor.is_none() {
                    self.history(&channel, output).err()
                } else {
                    None
                };
                let mut result = self.cache.open_channel(&channel, anchor.as_ref());
                if let Some(error) = warning {
                    match &result {
                        Ok((rows, _)) if !rows.is_empty() => {
                            output
                                .send(Response::Opened(
                                    revision,
                                    anchor,
                                    result.map_err(Into::into),
                                ))
                                .map_err(|_| ())?;
                            return output
                                .send(Response::Status(format!(
                                    "Показана история из кэша. Discord: {error}"
                                )))
                                .map_err(|_| ());
                        }
                        _ => result = Err(error),
                    }
                }
                Response::Opened(revision, anchor, result.map_err(Into::into))
            }
            Request::Search(revision, query, _) => {
                Response::Search(revision, self.cache.search(&query).map_err(Into::into))
            }
            Request::MessageEdits(revision, id) => {
                Response::MessageEdits(revision, self.cache.message_edits(&id).map_err(Into::into))
            }
            Request::Send(row) => Response::Saved(
                row.message.id.clone(),
                row.message.channel.clone(),
                self.send(&row).map(Some).map_err(Into::into),
            ),
            Request::Edit(id, channel, body) => {
                let result = self.edit(&id, &channel, &body).map(Some);
                Response::Saved(id, channel, result.map_err(Into::into))
            }
            Request::Delete(id, channel) => {
                let result = self.delete(&id, &channel).map(|()| None);
                Response::Saved(id, channel, result.map_err(Into::into))
            }
            Request::Typing(..) => return Ok(()),
            Request::Session(_) | Request::SetModule(..) | Request::Cache(_) => unreachable!(),
            #[cfg(all(feature = "telegram", not(target_os = "android")))]
            Request::DownloadFile(..) => unreachable!(),
            #[cfg(feature = "telegram")]
            Request::Select(_)
            | Request::Telegram(_)
            | Request::EditText(..)
            | Request::DialogPhoto(..)
            | Request::Translate(..)
            | Request::OpenLink(..)
            | Request::JoinLink(..)
            | Request::SaveDraft(..)
            | Request::ReplyOriginal(..)
            | Request::PostPreview(..)
            | Request::OlderHistory(..)
            | Request::Pin { .. }
            | Request::Unpin { .. }
            | Request::Forward { .. }
            | Request::ToggleReaction { .. }
            | Request::SavedGifs(..)
            | Request::StickerPacks(..)
            | Request::PackStickers(..)
            | Request::PackPreview(..)
            | Request::SendSticker(..)
            | Request::Schedule(..)
            | Request::Quiet(..)
            | Request::NextPin(..)
            | Request::SendMedia(..)
            | Request::FullPhoto(..)
            | Request::Video(..)
            | Request::Voice(..)
            | Request::SendVoice(..)
            | Request::SendRound(..)
            | Request::EditFolder(..)
            | Request::SwapFolders(..)
            | Request::PinDialog(..)
            | Request::DeleteDialog(..)
            | Request::UnpinAll(..)
            | Request::ClearMentions(..)
            | Request::MarkRead(..)
            | Request::ReadThrough(..)
            | Request::MarkUnread(..)
            | Request::MarkFolderRead(..)
            | Request::ClearHistory(..)
            | Request::Presence(..)
            | Request::MuteChat(..)
            | Request::ArchiveChat(..)
            | Request::ForumTopics(..)
            | Request::CreateTopic(..)
            | Request::OpenComments(..)
            | Request::Profile(..)
            | Request::OwnProfile(..)
            | Request::Vote(..)
            | Request::BotButton(..)
            | Request::InlineQuery(..)
            | Request::SendInline(..)
            | Request::SearchGlobal(..)
            | Request::Moderate(..) => unreachable!(),
        };
        output.send(response).map_err(|_| ())
    }

    fn history(
        &mut self,
        channel: &EntityId,
        output: &ToUISender<Response>,
    ) -> Result<(), LocalError> {
        let messages = self
            .runtime
            .block_on(self.client.messages(remote(channel)?, None, 50))?;
        self.cache
            .cache_remote(messages.iter().map(|message| message.to_chat()))?;
        let _ = output.send(Response::Users(
            messages
                .iter()
                .map(|message| message.author.to_unified())
                .collect(),
        ));
        Ok(())
    }

    fn send(&mut self, row: &ChatMessage) -> Result<ChatMessage, LocalError> {
        let message = self.runtime.block_on(self.client.send_chat_message(
            remote(&row.message.channel)?,
            validate_body(&row.message.body)?,
            row.reply_to.as_ref().map(remote).transpose()?,
        ))?;
        let mut saved = message.to_chat();
        saved.reply_preview.clone_from(&row.reply_preview);
        // Already delivered: a local cache failure must not look like a failed send (a retry
        // would post it twice). The next history load caches it.
        if let Err(error) = self.cache.cache_remote([saved.clone()]) {
            eprintln!("Discord cache: {error}");
        }
        Ok(saved)
    }

    fn edit(
        &mut self,
        id: &EntityId,
        channel: &EntityId,
        body: &str,
    ) -> Result<ChatMessage, LocalError> {
        let row = self
            .runtime
            .block_on(self.client.edit_message(
                remote(channel)?,
                remote(id)?,
                validate_body(body)?,
            ))?
            .to_chat();
        // Edited on the server already: show the server's row even if caching it failed.
        if let Err(error) = self.cache.cache_remote([row.clone()]) {
            eprintln!("Discord cache: {error}");
            return Ok(row);
        }
        Ok(self.cache.remote_message(id)?.unwrap_or(row))
    }

    fn delete(&mut self, id: &EntityId, channel: &EntityId) -> Result<(), LocalError> {
        self.runtime
            .block_on(self.client.delete_message(remote(channel)?, remote(id)?))?;
        self.cache.remove_remote(id)
    }

    pub(super) fn drain(&mut self, output: &ToUISender<Response>) {
        if self.gateway.is_none() {
            return;
        }
        let first = self.runtime.block_on(async {
            tokio::time::timeout(Duration::from_millis(1), self.incoming.recv()).await
        });
        if let Ok(Some(event)) = first {
            if let Some(response) = self.event(event, output) {
                let _ = output.send(response);
            }
            while let Ok(event) = self.incoming.try_recv() {
                if let Some(response) = self.event(event, output) {
                    let _ = output.send(response);
                }
            }
        }
        if self.gateway.as_ref().is_some_and(|task| task.is_finished())
            && let Some(task) = self.gateway.take()
        {
            let status = match self.runtime.block_on(task) {
                Ok(Err(error)) => format!("Discord Gateway: {error}"),
                _ => "Discord Gateway отключён".into(),
            };
            let _ = output.send(Response::Status(status));
        }
    }

    fn event(&mut self, event: GatewayEvent, output: &ToUISender<Response>) -> Option<Response> {
        match event {
            GatewayEvent::Message { data, .. } => {
                let row = data.to_chat();
                let id = row.message.id.clone();
                let channel = row.message.channel.clone();
                let _ = output.send(Response::Users(vec![data.author.to_unified()]));
                let result = match self.cache.remote_message(&id) {
                    Ok(Some(_)) => return None,
                    Ok(None) => self.cache.cache_remote([row.clone()]).map(|()| Some(row)),
                    Err(error) => Err(error),
                };
                Some(Response::Saved(id, channel, result.map_err(Into::into)))
            }
            GatewayEvent::MessageUpdate { data, .. } => {
                let id = entity(data.id.clone());
                let channel = entity(data.channel_id.clone());
                let result = match self.cache.remote_message(&id) {
                    Ok(Some(mut row)) if row.message.channel == channel => {
                        data.apply(&mut row);
                        self.cache
                            .cache_remote([row])
                            .and_then(|()| self.cache.remote_message(&id))
                    }
                    Ok(_) => return None,
                    Err(error) => Err(error),
                };
                Some(Response::Saved(id, channel, result.map_err(Into::into)))
            }
            GatewayEvent::MessageDelete { data, .. } => {
                let id = entity(data.id);
                let channel = entity(data.channel_id);
                let result = self.cache.mark_remote_deleted(&id).and_then(|()| self.cache.remote_message(&id));
                Some(Response::Saved(id, channel, result.map_err(Into::into)))
            }
            _ => None,
        }
    }
}

fn remote(id: &EntityId) -> Result<u64, LocalError> {
    id.remote.parse().map_err(|_| LocalError::Missing)
}

fn entity(remote: String) -> EntityId {
    EntityId {
        service: ServiceId("discord".into()),
        remote,
    }
}

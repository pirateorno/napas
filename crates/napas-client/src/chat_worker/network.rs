use std::{path::{Path, PathBuf}, time::Duration};

use makepad_widgets::ToUISender;
use napas_core::{
    events::EventBus,
    model::{ChatMessage, EntityId, ServiceId},
};
use napas_discord::{
    DiscordClient, DiscordError, DiscordMessage, GatewayEvent, Ready,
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
    /// REST calls run on the runtime's own thread; their results come back here, so a slow
    /// Discord never holds the shared command dispatcher (Telegram's commands go on meanwhile).
    done: mpsc::UnboundedReceiver<Done>,
    finished: mpsc::UnboundedSender<Done>,
    /// The running history request.
    history: Option<tokio::task::JoinHandle<()>>,
    /// The chat the user has open; its new messages are read at once.
    open: Option<EntityId>,
}

/// A finished REST call, applied to the cache and the UI by `drain`.
enum Done {
    /// The bool: the user opened the chat, so it becomes read.
    History(u64, EntityId, bool, Result<Vec<DiscordMessage>, DiscordError>),
    Sent(ChatMessage, Result<DiscordMessage, DiscordError>),
    Edited(EntityId, EntityId, Result<DiscordMessage, DiscordError>),
    Deleted(EntityId, EntityId, Result<(), DiscordError>),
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
        // One worker thread: REST and the Gateway run there between the dispatcher's calls.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|error| error.to_string())?;
        let (send, incoming) = mpsc::channel(128);
        let (finished, done) = mpsc::unbounded_channel();
        let gateway = client.clone();
        let gateway = runtime.spawn(async move { gateway.run_gateway(send).await });
        Ok(Self {
            cache,
            path,
            client,
            runtime,
            incoming,
            gateway: Some(gateway),
            done,
            finished,
            history: None,
            open: None,
        })
    }

    pub(super) fn request(
        &mut self,
        request: Request,
        output: &ToUISender<Response>,
    ) -> Result<(), ()> {
        let response = match request {
            Request::Open(revision, channel, anchor, mark_read) => {
                // Only the last chosen chat matters: a slow page of the previous one is dropped.
                if let Some(history) = self.history.take() {
                    history.abort();
                }
                self.open = mark_read.then(|| channel.clone());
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
                if anchor.is_none() {
                    // The latest page comes from Discord first; `drain` opens the chat then.
                    let channel_id = match remote(&channel) {
                        Ok(id) => id,
                        Err(error) => {
                            return output.send(Response::Opened(revision, anchor, Err(error.into()))).map_err(|_| ());
                        }
                    };
                    let (client, finished) = (self.client.clone(), self.finished.clone());
                    self.history = Some(self.runtime.spawn(async move {
                        let _ = finished.send(Done::History(revision, channel, mark_read, client.messages(channel_id, None, 50).await));
                    }));
                    return Ok(());
                }
                Response::Opened(revision, anchor.clone(), self.cache.open_channel(&channel, anchor.as_ref(), mark_read).map_err(Into::into))
            }
            Request::Search(revision, query, _) => {
                Response::Search(revision, self.cache.search(&query).map_err(Into::into))
            }
            Request::MessageEdits(revision, id) => {
                Response::MessageEdits(revision, self.cache.message_edits(&id).map_err(Into::into))
            }
            Request::Send(row) => match self.send(&row) {
                Ok(()) => return Ok(()),
                Err(error) => Response::Saved(row.message.id, row.message.channel, Err(error.into())),
            },
            Request::Edit(id, channel, body) => match self.edit(&id, &channel, &body) {
                Ok(()) => return Ok(()),
                Err(error) => Response::Saved(id, channel, Err(error.into())),
            },
            Request::Delete(id, channel) => match self.delete(&id, &channel) {
                Ok(()) => return Ok(()),
                Err(error) => Response::Saved(id, channel, Err(error.into())),
            },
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
            | Request::CreateChat(..)
            | Request::ReminderShown(..)
            | Request::Remind(..)
            | Request::SaveDraft(..)
            | Request::ReplyOriginal(..)
            | Request::PostPreview(..)
            | Request::OlderHistory(..)
            | Request::Pin { .. }
            | Request::Unpin { .. }
            | Request::Forward { .. }
            | Request::ToggleReaction { .. }
            | Request::SavedGifs(..)
            | Request::Gallery(..)
            | Request::Suggest(..)
            | Request::InstalledStickers
            | Request::StickerPacks(..)
            | Request::PackStickers(..)
            | Request::PackPreview(..)
            | Request::CustomEmoji(..)
            | Request::SendSticker(..)
            | Request::SendPoll(..)
            | Request::SendShared(..)
            | Request::Schedule(..)
            | Request::Quiet(..)
            | Request::NextPin(..)
            | Request::SendMedia(..)
            | Request::CancelUpload(_)
            | Request::FullPhoto(..)
            | Request::Video(..)
            | Request::Story(..)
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
            | Request::PersonLogs(..)
            | Request::Intersections(..)
            | Request::Timeline(..)
            | Request::ArchiveFile(..)
            | Request::ArchiveMedia(..)
            | Request::ArchiveRead(..)
            | Request::Vacuum
            | Request::ArchiveSize
            | Request::MuteChat(..)
            | Request::ArchiveChat(..)
            | Request::ForumTopics(..)
            | Request::CreateTopic(..)
            | Request::OpenComments(..)
            | Request::Profile(..)
            | Request::StoryFeed
            | Request::PeerStories(..)
            | Request::OwnProfile(..)
            | Request::Account(..)
            | Request::AccountSettings(..)
            | Request::Vote(..)
            | Request::BotButton(..)
            | Request::InlineQuery(..)
            | Request::SendInline(..)
            | Request::SearchGlobal(..)
            | Request::Moderate(..) => unreachable!(),
        };
        output.send(response).map_err(|_| ())
    }

    /// Starts the send; `drain` reports it. Bad input fails here, before any network.
    fn send(&mut self, row: &ChatMessage) -> Result<(), LocalError> {
        let channel = remote(&row.message.channel)?;
        let body = validate_body(&row.message.body)?.to_owned();
        let reply = row.reply_to.as_ref().map(remote).transpose()?;
        let (client, finished, row) = (self.client.clone(), self.finished.clone(), row.clone());
        self.runtime.spawn(async move {
            let result = client.send_chat_message(channel, &body, reply).await;
            let _ = finished.send(Done::Sent(row, result));
        });
        Ok(())
    }

    fn edit(&mut self, id: &EntityId, channel: &EntityId, body: &str) -> Result<(), LocalError> {
        let (channel_id, message) = (remote(channel)?, remote(id)?);
        let body = validate_body(body)?.to_owned();
        let (client, finished, id, channel) = (self.client.clone(), self.finished.clone(), id.clone(), channel.clone());
        self.runtime.spawn(async move {
            let result = client.edit_message(channel_id, message, &body).await;
            let _ = finished.send(Done::Edited(id, channel, result));
        });
        Ok(())
    }

    fn delete(&mut self, id: &EntityId, channel: &EntityId) -> Result<(), LocalError> {
        let (channel_id, message) = (remote(channel)?, remote(id)?);
        let (client, finished, id, channel) = (self.client.clone(), self.finished.clone(), id.clone(), channel.clone());
        self.runtime.spawn(async move {
            let result = client.delete_message(channel_id, message).await;
            let _ = finished.send(Done::Deleted(id, channel, result));
        });
        Ok(())
    }

    /// Applies a finished REST call to the cache and tells the UI, as the blocking calls did.
    fn finish(&mut self, done: Done, output: &ToUISender<Response>) {
        let response = match done {
            Done::History(revision, channel, mark_read, fetched) => {
                let warning = fetched.map_err(LocalError::from).and_then(|messages| {
                    self.cache.cache_fetched(messages.iter().map(|message| message.to_chat()))?;
                    let _ = output.send(Response::Users(messages.iter().map(|message| message.author.to_unified()).collect()));
                    Ok(())
                });
                let result = self.cache.open_channel(&channel, None, mark_read);
                match (warning, result) {
                    (Ok(()), result) => Response::Opened(revision, None, result.map_err(Into::into)),
                    // Offline but cached: show what is here and say so.
                    (Err(error), Ok((rows, more))) if !rows.is_empty() => {
                        let _ = output.send(Response::Opened(revision, None, Ok((rows, more))));
                        Response::Status(format!("Показана история из кэша. Discord: {error}"))
                    }
                    (Err(error), _) => Response::Opened(revision, None, Err(error.into())),
                }
            }
            Done::Sent(row, result) => {
                let result = result.map(|message| {
                    let mut saved = message.to_chat();
                    saved.reply_preview.clone_from(&row.reply_preview);
                    // Already delivered: a local cache failure must not look like a failed send
                    // (a retry would post it twice). The next history load caches it.
                    if let Err(error) = self.cache.cache_remote([saved.clone()]) {
                        eprintln!("Discord cache: {error}");
                    }
                    Some(saved)
                });
                Response::Saved(row.message.id, row.message.channel, result.map_err(Into::into))
            }
            Done::Edited(id, channel, result) => {
                let result = result.map(|message| {
                    let row = message.to_chat();
                    // Edited on the server already: show the server's row even if caching failed.
                    match self.cache.cache_fetched([row.clone()]) {
                        Ok(()) => self.cache.remote_message(&id).ok().flatten().unwrap_or(row),
                        Err(error) => {
                            eprintln!("Discord cache: {error}");
                            row
                        }
                    }
                });
                Response::Saved(id, channel, result.map(Some).map_err(Into::into))
            }
            Done::Deleted(id, channel, result) => {
                let result = result.map_err(LocalError::from).and_then(|()| self.cache.remove_remote(&id));
                Response::Saved(id, channel, result.map(|()| None).map_err(Into::into))
            }
        };
        let _ = output.send(response);
    }

    pub(super) fn drain(&mut self, output: &ToUISender<Response>) {
        while let Ok(done) = self.done.try_recv() {
            self.finish(done, output);
        }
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

    /// No chat is on screen while Telegram is open: new messages count as unread.
    pub(super) fn left(&mut self) {
        self.open = None;
    }

    fn event(&mut self, event: GatewayEvent, output: &ToUISender<Response>) -> Option<Response> {
        match event {
            // The Gateway had to start over: servers and channels may have changed meanwhile.
            GatewayEvent::Ready { data, .. } => Some(match self.cache.resync(data.to_snapshot()) {
                Ok(()) => Response::Dialogs(Box::new(self.cache.state().clone())),
                Err(error) => Response::Status(format!("Список каналов Discord не обновлён: {error}")),
            }),
            GatewayEvent::Message { data, .. } => {
                let row = data.to_chat();
                let id = row.message.id.clone();
                let channel = row.message.channel.clone();
                let _ = output.send(Response::Users(vec![data.author.to_unified()]));
                let result = match self.cache.remote_message(&id) {
                    Ok(Some(_)) => return None,
                    Ok(None) => self.cache.receive(row.clone(), self.open.as_ref()).map(|read| {
                        if let Some(read) = read {
                            let _ = output.send(Response::Read(read));
                        }
                        Some(row)
                    }),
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

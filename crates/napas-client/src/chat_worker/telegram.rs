use napas_core::personas::Passport;
use std::{
    collections::{HashMap, HashSet},
    future,
    hash::{DefaultHasher, Hash, Hasher},
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use makepad_widgets::ToUISender;
use napas_core::{
    model::{
        ChatMessage, EntityId, MessageReaction, ReadState, ServiceId, StateSnapshot, UnifiedUser,
    },
    storage::{MessageHit, StorageEngine},
};
use napas_telegram::{
    DialogChange, DialogFolder, DialogState, LoginState, MAX_PHOTO_BYTES, TelegramClient,
    ProfileCard, ProfileKind, TelegramConfig, TelegramDialogs, TelegramEvent, TelegramMessage, TelegramSession, UserPresence,
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, broadcast, mpsc, oneshot},
    task::{AbortHandle, JoinHandle, JoinSet},
    time::Instant,
};
use zeroize::Zeroizing;

use super::{ChatResult, DecodedPostPreview, Forwarded, MediaDraft, Request, Response};
use makepad_widgets::image_cache::ImageBuffer;

mod dialogs;
mod drafts;
mod history;
use history::*;
mod archive;
mod comments;
mod live;
mod media;
mod replies;
mod topics;
use archive::{Archivist, Jobs};
use media::*;
use replies::*;
use topics::same_dialog;
pub(crate) use media::hand_back;
pub(super) use replies::refuse;

const PAGE: usize = 50;
/// Size of an account's media cache, for every connection to its store.
const MEDIA_BUDGET: u64 = 64 * 1024 * 1024;
const HISTORY_TIMEOUT: Duration = Duration::from_secs(8);
const PHOTO_TIMEOUT: Duration = Duration::from_secs(3);
const RPC_TIMEOUT: Duration = Duration::from_secs(20);
const FIRST_RETRY: Duration = Duration::from_secs(2);
const MAX_RETRY: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginStep {
    Connecting,
    Credentials,
    Retry,
    Phone,
    Code,
    Password,
    Qr,
}

#[derive(Clone)]
pub struct LoginUpdate {
    pub step: LoginStep,
    pub text: String,
    /// `tg://login?token=…` while the QR step waits for a scan.
    pub qr: Option<String>,
}

pub enum LoginCommand {
    Retry,
    Credentials(String, Zeroizing<String>),
    Phone(String),
    Code(Zeroizing<String>),
    Password(Zeroizing<String>),
    /// `true` shows (or refreshes) the QR code, `false` goes back to the phone number.
    Qr(bool),
    Logout,
}

pub(super) enum Command {
    WarmUp,
    Activate,
    Deactivate,
    Login(LoginCommand),
    Chat(Box<Request>, OwnedSemaphorePermit),
}

enum PinChange {
    Pin(EntityId, bool),
    Unpin(EntityId),
    UnpinAll,
}

enum HistoryResult {
    Open {
        revision: u64,
        channel: EntityId,
        anchor: Option<EntityId>,
        result: ChatResult<(Vec<TelegramMessage>, bool)>,
    },
    Older {
        revision: u64,
        channel: EntityId,
        before: EntityId,
        result: ChatResult<(Vec<TelegramMessage>, bool)>,
    },
}

struct HistoryTask {
    revision: u64,
    before: Option<EntityId>,
    task: JoinHandle<HistoryResult>,
}

/// How often the presence tracker asks Telegram about the open chat and the accounts it watches.
const PRESENCE_POLL: Duration = Duration::from_secs(60);
/// How often the worker compares the wall clock with its own timers to notice a PC sleep.
pub(super) const WAKE_POLL: Duration = Duration::from_secs(5);
/// A wall-clock jump this large between two polls means the PC slept (or the clock moved).
const WAKE_GAP: Duration = Duration::from_secs(30);

/// After a sleep the socket is dead without an error until the next ping times out (up to
/// ~75 s): the wall clock jumping past the poll interval is the sign to reconnect right away.
fn woke_up(last: std::time::SystemTime, now: std::time::SystemTime) -> bool {
    now.duration_since(last).is_ok_and(|gap| gap >= WAKE_GAP)
}

type StickerDownload =
    std::pin::Pin<Box<dyn Future<Output = napas_telegram::Result<Vec<u8>>> + Send>>;
type LoadedPhoto = (ImageBuffer, Option<Vec<u8>>);

/// An outgoing message whose files are ready for upload.
struct Upload {
    row: ChatMessage,
    files: Vec<(napas_telegram::MediaSource, String)>,
    as_photo: bool,
    schedule: Option<i64>,
    silent: bool,
}

/// The `uploads` or `downloads` entry a media task keeps busy.
enum Owner {
    Upload(EntityId),
    #[cfg_attr(target_os = "android", allow(dead_code))]
    Download(PathBuf),
}

enum MediaResult {
    /// Photos re-encoded off the actor thread, ready to upload.
    Prepared(Box<(Upload, Result<(), String>)>),
    Album(Box<(ChatMessage, ChatResult<Vec<ChatMessage>>)>),
    Scheduled(EntityId, EntityId, ChatResult<()>),
    Sent(Box<(ChatMessage, ChatResult<ChatMessage>)>),
    Photo(u64, u128, ChatResult<LoadedPhoto>),
    /// A Lightbox video and whether its file should enter the media cache.
    Video(u64, u128, ChatResult<(Vec<u8>, bool)>),
    /// A decoded voice note and the downloaded file to cache.
    Voice(EntityId, u128, ChatResult<(Arc<[f32]>, Option<Vec<u8>>)>),
    /// A recording encoded off the actor thread, ready to upload.
    VoiceEncoded(Box<(ChatMessage, Result<napas_telegram::VoiceNote, String>)>),
    /// A round video finished by its encoder thread, ready to upload.
    RoundEncoded(Box<(ChatMessage, Result<napas_telegram::RoundVideo, String>)>),
    #[cfg(not(target_os = "android"))]
    Downloaded(EntityId, PathBuf, ChatResult<()>),
    /// A message fetched again after a vote.
    Refreshed(ChatResult<napas_telegram::TelegramMessage>),
}

pub(super) struct Worker {
    commands: mpsc::UnboundedSender<Command>,
    queue_slots: Arc<Semaphore>,
    stop: Option<oneshot::Sender<()>>,
    output: ToUISender<Response>,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// Dropping the worker waits for its connection to close, so the profile's session lock is free
/// before anyone opens the same profile again.
impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Worker {
    pub(super) fn send_chat(&self, request: Request) {
        match self.queue_slots.clone().try_acquire_owned() {
            Ok(slot) => {
                if let Err(mpsc::error::SendError(Command::Chat(request, _))) =
                    self.commands.send(Command::Chat(Box::new(request), slot))
                {
                    reply_disconnected(*request, None, &self.output);
                }
            }
            Err(_) => reply_unavailable(
                request,
                None,
                &self.output,
                "Очередь Telegram заполнена. Повторите действие.",
            ),
        }
    }

    pub(super) fn send(&self, command: Command) {
        if self.commands.send(command).is_err() {
            publish(
                &self.output,
                Response::TelegramLogin(LoginUpdate {
                    step: LoginStep::Retry,
                    text: "Воркер Telegram недоступен".into(),
                    qr: None,
                }),
            );
        }
    }

    pub(super) fn shutdown(self) {
        drop(self);
    }

    pub(super) fn is_closed(&self) -> bool {
        self.commands.is_closed()
    }
}

/// Requests that change something on the server; previews, lists and lookups are the rest.
fn is_action(request: &Request) -> bool {
    matches!(
        request,
        Request::Moderate(..)
            | Request::OwnProfile(crate::chat_worker::OwnProfileEdit::Save(..) | crate::chat_worker::OwnProfileEdit::Photo(_))
            | Request::AccountSettings(
                crate::chat_worker::AccountSettingsEdit::SetPrivacy(..)
                    | crate::chat_worker::AccountSettingsEdit::SetNotify(..)
                    | crate::chat_worker::AccountSettingsEdit::SetAutoload(..)
            )
            | Request::SendInline(..)
            | Request::BotButton(..)
            | Request::Vote(..)
            | Request::CreateChat(..)
            | Request::Account(
                crate::chat_worker::AccountRequest::SetContact(..) | crate::chat_worker::AccountRequest::EndSession(_)
            )
    )
}

pub(super) fn start(profile: PathBuf, passport: Passport, output: ToUISender<Response>) -> Worker {
    let (commands, incoming) = mpsc::unbounded_channel();
    let (stop, stopped) = oneshot::channel();
    let actor_output = output.clone();
    let thread = std::thread::spawn(move || {
        let output = actor_output;
        match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime.block_on(Actor::new(profile, passport, output).run(incoming, stopped)),
            Err(error) => publish(
                &output,
                Response::TelegramLogin(LoginUpdate {
                    step: LoginStep::Retry,
                    text: error.to_string(),
                    qr: None,
                }),
            ),
        }
    });
    Worker {
        commands,
        queue_slots: Arc::new(Semaphore::new(32)),
        stop: Some(stop),
        output,
        thread: Some(thread),
    }
}

#[cfg(windows)]
struct NetworkWatch(i64);

#[cfg(windows)]
impl NetworkWatch {
    fn start(changes: Arc<tokio::sync::Notify>) -> Option<Self> {
        use windows::Networking::Connectivity::{NetworkInformation, NetworkStatusChangedEventHandler};
        let handler = NetworkStatusChangedEventHandler::new(move |_| {
            changes.notify_one();
            Ok(())
        });
        NetworkInformation::NetworkStatusChanged(&handler)
            .ok()
            .map(Self)
    }
}

#[cfg(windows)]
impl Drop for NetworkWatch {
    fn drop(&mut self) {
        let _ = windows::Networking::Connectivity::NetworkInformation::RemoveNetworkStatusChanged(self.0);
    }
}

struct Actor {
    profile: PathBuf,
    /// The Persona's passport: SOCKS5 proxy for every connection, ghost mode.
    passport: Passport,
    output: ToUISender<Response>,
    session: Option<TelegramSession>,
    live: Option<Live>,
    login: LoginUpdate,
    /// When the shown QR token expires; `None` outside the QR step.
    qr_refresh: Option<Instant>,
    retry_config: Option<TelegramConfig>,
    active: bool,
    refresh: Option<JoinHandle<ChatResult<TelegramDialogs>>>,
    history: Option<HistoryTask>,
    pinned_chat: Option<(u64, EntityId)>,
    pinned_load: Option<JoinHandle<ChatResult<Option<ChatMessage>>>>,
    /// The last pinned load failed; the next dialog refresh tries it again.
    pinned_failed: bool,
    media: JoinSet<MediaResult>,
    /// What each `media` task holds in `uploads`/`downloads`, by task.
    media_owners: HashMap<tokio::task::Id, (Owner, AbortHandle)>,
    /// Byte counters of running uploads and the percent last sent to the UI.
    upload_progress: HashMap<EntityId, (Arc<napas_telegram::UploadProgress>, Option<u8>)>,
    previews: JoinSet<Option<(u128, Vec<u8>)>>,
    /// Changes the user asked for (moderation, profile, bot buttons, inline sends): leaving the
    /// tab must not cancel them the way it cancels previews.
    actions: JoinSet<Option<(u128, Vec<u8>)>>,
    uploads: HashMap<EntityId, EntityId>,
    /// Encoded recordings being uploaded. They exist only here: any failure hands them back.
    recordings: HashMap<EntityId, MediaDraft>,
    /// Reminders sent to the UI and not confirmed by it yet.
    reminding: HashSet<(i64, EntityId, EntityId)>,
    /// What the home page last got while Discord is open; `None` sends the next list in any case.
    unread_sent: Option<Vec<super::Unread>>,
    full_photo: Option<(u64, AbortHandle)>,
    #[cfg(not(target_os = "android"))]
    downloads: HashMap<PathBuf, EntityId>,
    photo_slots: Arc<Semaphore>,
    reconnect_at: Option<Instant>,
    /// Events log markers: "start" was written; "offline" was written and not yet closed.
    collecting: bool,
    offline: bool,
    probe: Option<JoinHandle<ChatResult<()>>>,
    reconnect_delay: Duration,
    reconnect_channel: Option<EntityId>,
    /// Ends when the running compaction does.
    vacuum: Option<oneshot::Receiver<()>>,
    archivist: Archivist,
}

impl Actor {
    fn new(profile: PathBuf, passport: Passport, output: ToUISender<Response>) -> Self {
        Self {
            vacuum: None,
            archivist: Archivist::new(output.clone()),
            profile,
            passport,
            output,
            session: None,
            live: None,
            active: false,
            login: LoginUpdate {
                step: LoginStep::Connecting,
                text: String::new(),
                qr: None,
            },
            qr_refresh: None,
            retry_config: None,
            refresh: None,
            history: None,
            pinned_chat: None,
            pinned_load: None,
            pinned_failed: false,
            media: JoinSet::new(),
            media_owners: HashMap::new(),
            upload_progress: HashMap::new(),
            previews: JoinSet::new(),
            actions: JoinSet::new(),
            uploads: HashMap::new(),
            recordings: HashMap::new(),
            reminding: HashSet::new(),
            unread_sent: Some(Vec::new()),
            full_photo: None,
            #[cfg(not(target_os = "android"))]
            downloads: HashMap::new(),
            photo_slots: Arc::new(Semaphore::new(6)),
            reconnect_at: None,
            collecting: false,
            offline: false,
            probe: None,
            reconnect_delay: FIRST_RETRY,
            reconnect_channel: None,
        }
    }

    async fn run(
        mut self,
        mut commands: mpsc::UnboundedReceiver<Command>,
        stop: oneshot::Receiver<()>,
    ) {
        tokio::select! {
            biased;
            _ = stop => {}
            _ = self.run_commands(&mut commands) => {}
        }
        // Writes to the store fail while it is being compacted.
        self.finish_vacuum().await;
        // Stop wins over the queue: drafts saved just before it (lock, Persona switch, exit)
        // still reach SQLite, unsynced, and go to Telegram with the next session's sync.
        while let Ok(command) = commands.try_recv() {
            let Command::Chat(request, _) = command else { continue };
            match (*request, &self.live) {
                (Request::SaveDraft(channel, body), Some(live)) => {
                    let _ = live.store_local_draft(channel, body);
                }
                // The settings wait for these two.
                (request @ (Request::Vacuum | Request::ArchiveSize), _) => refuse(request, &self.output),
                _ => {}
            }
        }
        self.mark_stop();
        self.stop_live().await;
        if let Some(session) = self.session.take() {
            let _ = session.close().await;
        }
    }

    async fn run_commands(&mut self, commands: &mut mpsc::UnboundedReceiver<Command>) {
        let changes = Arc::new(tokio::sync::Notify::new());
        #[cfg(windows)]
        let _watch = NetworkWatch::start(changes.clone());
        let mut presence_tick = tokio::time::interval(PRESENCE_POLL);
        presence_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut wake_tick = tokio::time::interval(WAKE_POLL);
        wake_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut wall = std::time::SystemTime::now();
        // At most 10 progress updates a second reach the UI.
        let mut progress_tick = tokio::time::interval(Duration::from_millis(100));
        progress_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            // Nearly everything below writes to the store, and such a write would fail now. Updates
            // wait in their channel; if it overflows, the chats are loaded again.
            if self.vacuum.is_some() {
                self.finish_vacuum().await;
                // That pause was not a sleep.
                wall = std::time::SystemTime::now();
            }
            tokio::select! {
                _ = changes.notified() => {
                    // A route change can leave MTProto healthy. Avoid interrupting transfers.
                    if self.probe.is_none() && self.reconnect_at.is_none()
                        && let Some(live) = &self.live
                    {
                        self.emit(Response::TelegramConnecting(true));
                        let check = live.client.check_connection();
                        self.probe = Some(tokio::spawn(async move {
                            tokio::time::timeout(Duration::from_secs(5), check).await??;
                            Ok(())
                        }));
                    }
                }
                result = wait_for_task(&mut self.probe) => {
                    self.probe = None;
                    if self.reconnect_at.is_none() {
                        if result.is_ok() {
                            self.emit(Response::TelegramConnecting(false));
                        } else {
                            self.reconnect().await;
                        }
                    }
                }
                _ = wake_tick.tick() => {
                    self.send_unread();
                    let now = std::time::SystemTime::now();
                    if let Some(live) = &mut self.live {
                        live.observe_cards();
                    }
                    if let Some(live) = &self.live {
                        // One at a time, so simultaneous reminders get separate turns on the island.
                        let now = napas_discord::local::unix_millis();
                        match live.store.reminders() {
                            Ok(waiting) => {
                                let due = waiting.into_iter().find(|(due, channel, id, _)| {
                                    *due <= now && !self.reminding.contains(&(*due, channel.clone(), id.clone()))
                                });
                                if let Some((due, channel, id, text)) = due {
                                    self.reminding.insert((due, channel.clone(), id.clone()));
                                    // Reminders also fire while Discord is selected.
                                    let _ = self.output.send(Response::Reminder(due, channel, id, text));
                                }
                            }
                            Err(error) => self.emit(Response::Status(format!("Ошибка напоминаний: {error}"))),
                        }
                    }
                    if woke_up(wall, now) && (self.live.is_some() || self.reconnect_at.is_some()) {
                        self.emit(Response::Status("Восстанавливаю соединение после сна…".into()));
                        self.reconnect_at = None;
                        self.reconnect_delay = FIRST_RETRY;
                        // Nobody was watched since the last tick before the sleep.
                        if !self.offline && let Some(live) = &self.live {
                            let slept = wall.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                            live.mark_at("offline", slept.as_millis() as i64);
                            self.offline = true;
                        }
                        self.reconnect().await;
                    }
                    wall = now;
                }
                _ = presence_tick.tick() => {
                    if let Some(live) = &mut self.live && live.events.is_some() {
                        live.poll_presence(&self.output).await;
                    }
                }
                command = commands.recv() => match command {
                    Some(Command::WarmUp) => self.connect(None).await,
                    Some(Command::Activate) => {
                        self.active = true;
                        if let Some(live) = &self.live {
                            self.emit(Response::Ready(Box::new(live.snapshot.clone())));
                            self.emit(Response::TelegramConnecting(
                                self.probe.is_some() || self.reconnect_at.is_some(),
                            ));
                            self.emit(live.dialog_states_response());
                            self.emit(Response::DialogFilters(live.folders.clone(), live.bots.clone()));
                            self.emit(live.drafts_response());
                        } else if self.reconnect_at.is_some() {
                            self.emit(Response::TelegramConnecting(true));
                            self.emit(Response::Status("Восстанавливаю соединение с Telegram…".into()));
                        } else if self.session.is_some() || self.login.step != LoginStep::Connecting {
                            self.emit(Response::TelegramLogin(self.login.clone()));
                        } else {
                            self.connect(None).await;
                        }
                    }
                    Some(Command::Deactivate) => {
                        self.active = false;
                        self.cancel_history();
                        self.pinned_chat = None;
                        self.cancel_pinned_load();
                        self.previews.abort_all();
                        self.cancel_full_photo();
                        if let Some(live) = &mut self.live { live.channel = None; }
                        self.reconnect_channel = None;
                        self.unread_sent = None;
                        self.send_unread();
                    }
                    Some(Command::Login(command)) => self.login(command).await,
                    Some(Command::Chat(request, _slot)) => match *request {
                        Request::ReminderShown(due, channel, id) => {
                            if let Some(live) = &self.live {
                                match live.store.remove_reminder(due, &channel, &id) {
                                    Ok(()) => {
                                        self.reminding.remove(&(due, channel, id));
                                    }
                                    Err(error) => self.emit(Response::Status(format!("Ошибка напоминаний: {error}"))),
                                }
                            }
                            self.send_reminders();
                        }
                        Request::Remind(channel, id, due, text) => {
                            let status = match &self.live {
                                Some(live) => match live.store.save_reminder(&channel, &id, due, &text) {
                                    Ok(()) => "Напоминание сохранено".into(),
                                    Err(error) => format!("Не удалось сохранить напоминание: {error}"),
                                },
                                None => "Хранилище Telegram недоступно".into(),
                            };
                            self.emit(Response::Status(status));
                            self.send_reminders();
                        }
                        Request::Open(revision, channel, anchor, mark_read) => {
                            self.open_channel(revision, channel, anchor, mark_read);
                            // The status known here may be hours old: ask for the current one.
                            presence_tick.reset_immediately();
                        }
                        Request::OlderHistory(revision, channel, before) => {
                            self.load_older(revision, channel, before);
                        }
                        Request::Pin { channel, message, notify } => {
                            self.change_pin(channel, PinChange::Pin(message, notify)).await;
                        }
                        Request::Unpin { channel, message } => {
                            self.change_pin(channel, PinChange::Unpin(message)).await;
                        }
                        Request::EditFolder(edit) => self.edit_folder(edit).await,
                        Request::SwapFolders(first, second) => self.swap_folders(first, second).await,
                        Request::PinDialog(channel, folder, pinned) => self.pin_dialog(channel, folder, pinned).await,
                        Request::DeleteDialog(channel) => self.delete_dialog(channel).await,
                        Request::ClearHistory(channel) => {
                            let Some(live) = self.live.as_ref().filter(|live| live.events.is_some()) else {
                                self.emit(Response::Status("Диалог недоступен".into()));
                                continue;
                            };
                            let status = match rpc(live.client.clear_history(&channel)).await {
                                Ok(()) => "История очищена".to_owned(),
                                Err(error) => format!("Не удалось очистить историю: {error}"),
                            };
                            self.emit(Response::Status(status));
                        }
                        Request::NextPin(channel, current) => {
                            if self.pinned_chat.as_ref().is_some_and(|(_,id)| id==&channel)
                                && let Some(live)=self.live.as_ref().filter(|live|live.events.is_some()) {
                                let next=live.client.next_pin(channel,current);
                                self.cancel_pinned_load();
                                self.pinned_load=Some(tokio::spawn(rpc(next)));
                            }
                        }
                        Request::UnpinAll(channel) => {
                            self.change_pin(channel, PinChange::UnpinAll).await;
                        }
                        #[cfg(not(target_os = "android"))]
                        request @ Request::DownloadFile(..) => self.start_media(request),
                        Request::CancelUpload(id) => self.cancel_upload(id),
                        request @ (Request::Quiet(_,Some(_)) | Request::Schedule(..) | Request::SendSticker(..) | Request::SendPoll(..) | Request::SendShared(..) | Request::SendMedia(..) | Request::FullPhoto(..) | Request::Video(..) | Request::Story(..) | Request::Voice(..) | Request::SendVoice(..) | Request::SendRound(..) | Request::Vote(..)) => {
                            self.start_media(request);
                        }
                        request @ (Request::Intersections(..)
                        | Request::Timeline(..)
                        | Request::ArchiveFile(..)
                        | Request::ArchiveMedia(..)
                        | Request::ArchiveRead(..)
                        | Request::Vacuum
                        | Request::ArchiveSize) => self.archive_request(request),
                        request => {
                            let refresh = matches!(&request, Request::ArchiveChat(..) | Request::MuteChat(..) | Request::JoinLink(..) | Request::CreateChat(..));
                            if let Some(live) = &mut self.live {
                                if live.events.is_some() {
                                    let tasks = if is_action(&request) { &mut self.actions } else { &mut self.previews };
                                    live.request(request, &self.output, &self.photo_slots, tasks).await;
                                } else {
                                    reply_disconnected(request, Some(live), &self.output);
                                }
                            } else {
                                reply_disconnected(request, None, &self.output);
                            }
                            if refresh {
                                self.start_refresh();
                            }
                        }
                    },
                    None => break,
                },
                history = wait_for_history(&mut self.history) => match history {
                    Ok(result) => self.finish_history(result),
                    Err(error) => {
                        self.cancel_history();
                        self.emit(Response::Status(format!("Не удалось загрузить историю: {error}")));
                    }
                },
                event = next_event(&mut self.live) => self.event(event).await,
                result = wait_for_task(&mut self.refresh) => {
                    self.refresh = None;
                    let drafts = self.finish_refresh(result);
                    self.sync_drafts(drafts).await;
                }
                result = wait_for_task(&mut self.pinned_load) => {
                    self.pinned_load = None;
                    self.finish_pinned(result);
                }
                result = self.media.join_next_with_id(), if !self.media.is_empty() => {
                    match result {
                        Some(Ok((task, result))) => {
                            self.media_owners.remove(&task);
                            self.finish_media(result);
                        }
                        Some(Err(error)) if error.is_panic() => self.media_panicked(error.id()),
                        Some(Err(error)) => {
                            self.media_owners.remove(&error.id());
                        }
                        None => {}
                    }
                }
                _ = progress_tick.tick(), if !self.upload_progress.is_empty() => self.report_progress(),
                _ = self.actions.join_next(), if !self.actions.is_empty() => {}
                result = self.previews.join_next(), if !self.previews.is_empty() => {
                    if let Some(Ok(Some((key, bytes)))) = result && let Some(live) = &mut self.live {
                        let _ = live.store.media().put(key, &bytes);
                    }
                }
                _ = wait_for_qr(&mut self.session, self.qr_refresh) => self.refresh_qr().await,
                _ = wait_for_retry(self.reconnect_at) => {
                    self.reconnect_at = None;
                    self.reconnect().await;
                }
            }
        }
    }

    /// The home page lists them while Discord is selected too.
    fn send_reminders(&self) {
        let Some(live) = &self.live else { return };
        match live.store.reminders() {
            Ok(reminders) => {
                let _ = self.output.send(Response::Reminders(reminders));
            }
            Err(error) => self.emit(Response::Status(format!("Ошибка напоминаний: {error}"))),
        }
    }

    /// Unread chats for the home page while Discord is open.
    fn send_unread(&mut self) {
        if self.active {
            return;
        }
        let mut unread = self.live.as_ref().map_or_else(Vec::new, |live| super::unread_chats(&live.snapshot));
        if let Some(live) = &self.live {
            for chat in &mut unread {
                chat.mute_until = live.dialog_states.get(&chat.channel).map(|state| state.mute_until);
            }
        }
        if self.unread_sent.as_ref() != Some(&unread) {
            self.unread_sent = Some(unread.clone());
            publish(&self.output, Response::Unread(unread));
        }
    }

    /// While Discord is open only the fate of messages already sent and what the board shows still matter.
    fn emit(&self, response: Response) {
        if self.active || matches!(response, Response::Saved(..) | Response::Unsent(..) | Response::Forwarded(..) | Response::PersonLogs(..) | Response::TelegramMediaReset) {
            publish(&self.output, response);
        }
    }

    fn step(&mut self, step: LoginStep, text: impl Into<String>) {
        self.qr_refresh = None;
        self.login = LoginUpdate {
            step,
            text: text.into(),
            qr: None,
        };
        self.emit(Response::TelegramLogin(self.login.clone()));
    }

    /// Exports a QR token again: on expiry, after a scan (it then returns the authorization)
    /// and on request.
    async fn refresh_qr(&mut self) {
        let Some(session) = &mut self.session else { return };
        match rpc(session.qr_login()).await {
            Ok(Some(qr)) => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| since.as_secs() as i64);
                let wait = napas_telegram::qr_refresh_in(qr.expires, now);
                self.login = LoginUpdate {
                    step: LoginStep::Qr,
                    text: "Отсканируйте в Telegram: Настройки → Устройства".into(),
                    qr: Some(qr.url),
                };
                self.emit(Response::TelegramLogin(self.login.clone()));
                self.qr_refresh = Some(Instant::now() + Duration::from_secs(wait));
            }
            Ok(None) => self.advance_login().await,
            Err(error) => self.step(LoginStep::Qr, error.to_string()),
        }
    }

    async fn connect(&mut self, direct: Option<TelegramConfig>) {
        if let Some(session) = self.session.take() {
            let _ = session.close().await;
        }
        self.step(LoginStep::Connecting, "Подключаюсь к Telegram…");
        let config = direct.map_or_else(TelegramConfig::from_env, Ok);
        let can_request_code = config.is_ok();
        let result = match config {
            Ok(config) => rpc(TelegramSession::with_config(&self.profile, config, self.passport.proxy.as_deref())).await,
            Err(_) if self.profile.join("telegram.session").is_file() => {
                rpc(TelegramSession::resume(&self.profile, self.passport.proxy.as_deref())).await
            }
            Err(error) => {
                self.step(
                    LoginStep::Credentials,
                    format!("Настройки Telegram недоступны: {error}"),
                );
                return;
            }
        };
        match result {
            Ok(session) if session.login_state() == LoginState::Authorized || can_request_code => {
                self.session = Some(session);
                self.advance_login().await;
            }
            Ok(session) => {
                let _ = session.close().await;
                self.step(
                    LoginStep::Credentials,
                    "Введите API ID и API hash для повторного входа",
                );
            }
            Err(error)
                if !can_request_code
                    && error
                        .downcast_ref::<napas_telegram::TelegramError>()
                        .is_some_and(|error| {
                            matches!(error, napas_telegram::TelegramError::MissingConfig(_))
                        }) =>
            {
                self.step(
                    LoginStep::Credentials,
                    "Введите API ID и API hash с my.telegram.org",
                );
            }
            Err(error) => self.step(LoginStep::Retry, error.to_string()),
        }
    }

    async fn login(&mut self, command: LoginCommand) {
        match command {
            LoginCommand::Retry => self.connect(self.retry_config.clone()).await,
            LoginCommand::Credentials(id, hash) => {
                let config = id
                    .trim()
                    .parse()
                    .ok()
                    .and_then(|id| TelegramConfig::new(id, hash.as_str()).ok());
                if let Some(config) = config {
                    self.retry_config = Some(config.clone());
                    self.connect(Some(config)).await;
                } else {
                    self.step(LoginStep::Credentials, "Проверьте API ID и API hash");
                }
            }
            LoginCommand::Logout => self.logout().await,
            LoginCommand::Qr(true) => self.refresh_qr().await,
            LoginCommand::Qr(false) => self.advance_login().await,
            command => {
                let Some(session) = &mut self.session else {
                    return;
                };
                let result = match command {
                    LoginCommand::Phone(phone) => rpc(session.request_code(&phone)).await,
                    LoginCommand::Code(code) => rpc(session.submit_code(&code)).await.map(|_| ()),
                    LoginCommand::Password(password) => {
                        rpc(session.submit_password(&password)).await
                    }
                    _ => unreachable!(),
                };
                match result {
                    Ok(()) => self.advance_login().await,
                    Err(error) => self.step(self.login.step, error.to_string()),
                }
            }
        }
    }

    async fn advance_login(&mut self) {
        let Some(session) = &self.session else { return };
        match session.login_state() {
            LoginState::PhoneRequired => {
                self.step(LoginStep::Phone, "Введите номер в международном формате")
            }
            LoginState::CodeRequired => {
                self.step(LoginStep::Code, "Введите код, полученный от Telegram")
            }
            LoginState::PasswordRequired { hint } => self.step(
                LoginStep::Password,
                hint.map_or_else(
                    || "Введите облачный пароль Telegram".into(),
                    |hint| format!("Подсказка: {hint}"),
                ),
            ),
            LoginState::Authorized => {
                self.step(LoginStep::Connecting, "Загружаю чаты Telegram…");
                let session = self.session.take().unwrap();
                match Live::open(&self.profile, session, self.passport.ghost, &self.archivist).await {
                    Ok(live) => {
                        self.retry_config = None;
                        self.emit(Response::Ready(Box::new(live.snapshot.clone())));
                        self.emit(live.dialog_states_response());
                        self.emit(live.drafts_response());
                        if live.snapshot.channels.is_empty() {
                            self.emit(Response::Status("Загружаю список чатов Telegram…".into()));
                        }
                        if !self.active {
                            // `Ready` is not sent then, and the board's photos were refused until now.
                            self.emit(Response::TelegramMediaReset);
                        }
                        self.live = Some(live);
                        self.send_reminders();
                        self.mark_live();
                        self.start_refresh();
                    }
                    Err(error) => self.step(LoginStep::Retry, error.to_string()),
                }
            }
        }
    }

    async fn logout(&mut self) {
        self.cancel_history();
        self.pinned_chat = None;
        self.cancel_pinned_load();
        self.retry_config = None;
        self.reconnect_at = None;
        self.reconnect_channel = None;
        self.reconnect_delay = FIRST_RETRY;
        self.step(LoginStep::Connecting, "Выхожу из Telegram…");
        // The local session always goes; whether the server revoked it is reported separately.
        let revoked = match &self.live {
            Some(live) => matches!(tokio::time::timeout(Duration::from_secs(5), live.client.sign_out()).await, Ok(Ok(()))),
            None => false,
        };
        self.mark_stop();
        self.stop_live().await;
        let _ = self.output.send(Response::Reminders(Vec::new()));
        if let Some(session) = self.session.take() {
            let _ = session.close().await;
        }
        match TelegramSession::forget(&self.profile) {
            Ok(()) if revoked => self.step(LoginStep::Retry, "Вы вышли из Telegram"),
            Ok(()) => self.step(
                LoginStep::Retry,
                "Сессия удалена с этого ПК, но Telegram не подтвердил выход. \
                 Проверьте «Устройства» в Telegram и завершите сеанс Napas там",
            ),
            Err(error) => self.step(
                LoginStep::Retry,
                format!("Не удалось очистить сессию Telegram: {error}"),
            ),
        }
    }

    async fn stop_live(&mut self) {
        if let Some(probe) = self.probe.take() {
            probe.abort();
        }
        self.previews.abort_all();
        while let Some(result) = self.media.try_join_next() {
            if let Ok(result) = result {
                self.finish_media(result);
            }
        }
        self.media = JoinSet::new();
        self.media_owners.clear();
        for (id, channel) in std::mem::take(&mut self.uploads) {
            if let Some(recording) = self.recordings.remove(&id) {
                self.emit(Response::Unsent(channel.clone(), recording));
            }
            self.emit(Response::Saved(
                id,
                channel,
                Err("Передача файла прервана".into()),
            ));
        }
        if let Some((revision, task)) = self.full_photo.take() {
            task.abort();
            self.emit(Response::FullPhoto(
                revision,
                Err("Загрузка прервана".into()),
            ));
        }
        #[cfg(not(target_os = "android"))]
        for (_, id) in std::mem::take(&mut self.downloads) {
            self.emit(Response::FileSaved(id, Err("Скачивание прервано".into())));
        }
        self.cancel_history();
        self.cancel_pinned_load();
        if let Some(refresh) = self.refresh.take() {
            refresh.abort();
        }
        if let Some(live) = self.live.take() {
            let _ = live.client.shutdown().await;
        }
    }

    fn mark_live(&mut self) {
        let Some(live) = &self.live else { return };
        publish(&self.output, Response::TelegramAccount(live.client.account().id.remote));
        if !self.collecting {
            live.prune_events();
            live.mark("start");
        } else if self.offline {
            live.mark("online");
        }
        self.collecting = true;
        self.offline = false;
    }

    fn mark_offline(&mut self) {
        if !self.offline && let Some(live) = &self.live {
            live.mark("offline");
            self.offline = true;
        }
    }

    // shortcut: no database is open while reconnects fail, so a stop then is not written (the
    // "offline" row stands); keep the account's storage open across reconnects if that matters.
    fn mark_stop(&mut self) {
        if let Some(live) = &self.live {
            live.mark("stop");
        }
        self.collecting = false;
        self.offline = false;
    }

    fn schedule_reconnect(&mut self) {
        self.mark_offline();
        self.emit(Response::TelegramConnecting(true));
        self.reconnect_at = Some(Instant::now() + self.reconnect_delay);
        self.reconnect_delay = (self.reconnect_delay * 2).min(MAX_RETRY);
    }

    async fn reconnect(&mut self) {
        self.emit(Response::TelegramConnecting(true));
        if let Some(live) = &self.live {
            self.reconnect_channel.clone_from(&live.channel);
        }
        self.mark_offline();
        self.stop_live().await;
        let result = match rpc(TelegramSession::resume(&self.profile, self.passport.proxy.as_deref())).await {
            Ok(session) if session.login_state() == LoginState::Authorized => {
                Live::open(&self.profile, session, self.passport.ghost, &self.archivist).await
            }
            Ok(session) => {
                let _ = session.close().await;
                self.reconnect_delay = FIRST_RETRY;
                self.connect(None).await;
                return;
            }
            Err(error) => Err(error),
        };
        match result {
            Ok(mut live) => {
                live.channel = self.reconnect_channel.take();
                self.reconnect_delay = FIRST_RETRY;
                self.emit(Response::TelegramMediaReset);
                self.emit(Response::TelegramConnecting(false));
                self.emit(Response::Dialogs(Box::new(live.snapshot.clone())));
                self.emit(live.dialog_states_response());
                self.emit(Response::Status(String::new()));
                self.live = Some(live);
                self.send_reminders();
                self.mark_live();
                self.start_refresh();
                self.start_pinned_load();
            }
            Err(error) => {
                self.schedule_reconnect();
                self.emit(Response::Status(format!(
                    "Telegram недоступен, повторю подключение: {error}"
                )));
            }
        }
    }

    async fn event(&mut self, event: Result<TelegramEvent, broadcast::error::RecvError>) {
        let Some(live) = &mut self.live else { return };
        if let Ok(TelegramEvent::MessageDeleted { messages, .. }) = &event {
            let _ = self.output.send(Response::Deleted(messages.clone()));
        }
        match event {
            Ok(TelegramEvent::UpdateStreamFailed(error)) => {
                live.events = None;
                self.schedule_reconnect();
                self.emit(Response::Status(format!("Переподключаю Telegram: {error}")));
            }
            Ok(TelegramEvent::DialogsChanged) => {
                self.start_refresh();
                self.start_pinned_load();
            }
            // Events were dropped: the open chat may miss edits, deletes and new messages, so
            // its newest page is fetched again (without a read receipt).
            // shortcut: reloads the latest page, losing a scrolled-up position; anchor on the
            // first visible row if that matters.
            Err(broadcast::error::RecvError::Lagged(_)) => {
                self.start_refresh();
                if let Some((revision, channel)) = self.pinned_chat.clone() {
                    self.open_channel(revision, channel, None, false);
                } else {
                    self.start_pinned_load();
                }
            }
            Ok(TelegramEvent::PinnedChanged(channel)) => {
                if self
                    .pinned_chat
                    .as_ref()
                    .is_some_and(|(_, current)| *current == channel)
                {
                    self.start_pinned_load();
                }
            }
            Ok(event) => {
                let refresh = matches!(&event, TelegramEvent::DialogStateChanged(changes)
                    if changes.iter().any(|(_, change)| !matches!(change, DialogChange::Outbox(_))));
                // The board follows edits also while Discord is open.
                let edited = match &event {
                    TelegramEvent::MessageEdited(message) if !self.active => Some(message.chat.message.id.clone()),
                    _ => None,
                };
                if let Err(error) = live.apply_event(event, self.active.then_some(&self.output)) {
                    self.emit(Response::Status(error.to_string()));
                } else if let Some(id) = edited
                    && let Ok(Some(row)) = live.store.chat_message(&id)
                {
                    self.emit(Response::Saved(id, row.message.channel.clone(), Ok(Some(row))));
                }
                if refresh {
                    self.start_refresh();
                }
            }
            Err(broadcast::error::RecvError::Closed) => {
                live.events = None;
                self.schedule_reconnect();
                self.emit(Response::Status("Переподключаю Telegram…".into()));
            }
        }
    }
}

async fn wait_for_task<T>(task: &mut Option<JoinHandle<ChatResult<T>>>) -> ChatResult<T> {
    match task {
        Some(task) => task.await?,
        None => future::pending().await,
    }
}

/// Wakes the QR step when the token is scanned or expires.
async fn wait_for_qr(session: &mut Option<TelegramSession>, refresh: Option<Instant>) {
    match (session, refresh) {
        (Some(session), Some(at)) => tokio::select! {
            _ = session.qr_scanned() => {}
            _ = tokio::time::sleep_until(at) => {}
        },
        _ => future::pending().await,
    }
}

async fn wait_for_retry(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => future::pending().await,
    }
}

async fn next_event(live: &mut Option<Live>) -> Result<TelegramEvent, broadcast::error::RecvError> {
    match live.as_mut().and_then(|live| live.events.as_mut()) {
        Some(events) => events.recv().await,
        None => future::pending().await,
    }
}

struct Live {
    autoload: napas_core::storage::Autoload,
    client: TelegramClient,
    /// Ghost mode: no read receipts on open, no typing status.
    ghost: bool,
    events: Option<broadcast::Receiver<TelegramEvent>>,
    store: StorageEngine,
    /// Slow work on the same store, off this thread.
    jobs: Jobs,
    snapshot: StateSnapshot,
    folders: Vec<DialogFolder>,
    bots: HashSet<EntityId>,
    dialog_states: HashMap<EntityId, DialogState>,
    presence: HashMap<EntityId, UserPresence>,
    /// Loaded profile cards, on their way from the request task to the events log.
    cards: (mpsc::UnboundedSender<ProfileCard>, mpsc::UnboundedReceiver<ProfileCard>),
    dialog_updates_during_refresh: Option<Vec<(EntityId, DialogChange)>>,
    presence_during_refresh: HashMap<EntityId, UserPresence>,
    channel: Option<EntityId>,
    reads_during_refresh: HashSet<EntityId>,
    picker_revision: u64,
    picker_tasks: Vec<AbortHandle>,
    chat_slots: Arc<Semaphore>,
    previews_during_refresh: HashSet<EntityId>,
    /// Chats whose draft changed while the dialogs load: the list on its way is older.
    drafts_during_refresh: std::sync::Mutex<HashSet<EntityId>>,
    /// Chats opened from links that are not dialogs (yet): kept in the list across refreshes.
    link_chats: Vec<napas_core::model::UnifiedChannel>,
    deleted_during_history: Option<HashSet<EntityId>>,
    reactions_during_history: Option<HashMap<EntityId, (Vec<MessageReaction>, bool)>>,
    /// Listed forum topics by forum: dialog refreshes only bring the forums.
    topics: HashMap<EntityId, Vec<napas_telegram::ForumTopic>>,
    /// Opened comment threads of channel posts, by thread chat.
    comments: HashMap<EntityId, (napas_core::model::UnifiedChannel, ReadState)>,
}

fn publish(output: &ToUISender<Response>, response: Response) {
    let _ = output.send(Response::Telegram(Box::new(response)));
}

fn action_error(action: &str, error: &(dyn std::error::Error + 'static)) -> Response {
    Response::Status(action_error_text(action, error))
}

fn action_error_text(action: &str, error: &(dyn std::error::Error + 'static)) -> String {
    if let Some(napas_telegram::TelegramError::Request(rpc)) =
        error.downcast_ref::<napas_telegram::TelegramError>()
    {
        if rpc.is("CHAT_FORWARDS_RESTRICTED") {
            return "В исходном чате запрещена пересылка".into();
        }
        if [
            "CHAT_ADMIN_REQUIRED",
            "CHAT_WRITE_FORBIDDEN",
            "CHAT_SEND_*",
            "CHANNEL_PRIVATE",
            "USER_BANNED_IN_CHANNEL",
            "CHAT_RESTRICTED",
            "PIN_RESTRICTED",
            "RIGHT_FORBIDDEN",
        ]
        .iter()
        .any(|name| rpc.is(name))
        {
            return format!("Не удалось {action}: недостаточно прав в чате");
        }
    }
    format!("Не удалось {action}: {error}")
}

/// `failed` is the first chat's reason; the other chats are still served.
fn forward_summary(done: usize, chats: usize, failed: Option<String>) -> String {
    match failed {
        Some(reason) if chats > 1 => format!("Переслано в чаты: {done} из {chats}. {reason}"),
        Some(reason) => reason,
        None if chats > 1 => format!("Переслано в чаты: {chats}"),
        None => "Переслано".into(),
    }
}

#[cfg(test)]
#[test]
fn a_partly_failed_forward_says_how_many_chats_got_it() {
    assert_eq!(forward_summary(1, 1, None), "Переслано");
    assert_eq!(forward_summary(3, 3, None), "Переслано в чаты: 3");
    assert_eq!(forward_summary(0, 1, Some("Нет прав".into())), "Нет прав");
    assert_eq!(forward_summary(2, 3, Some("Нет прав".into())), "Переслано в чаты: 2 из 3. Нет прав");
}

fn service() -> ServiceId {
    ServiceId("telegram".into())
}

async fn rpc<T>(operation: impl Future<Output = napas_telegram::Result<T>>) -> ChatResult<T> {
    tokio::time::timeout(RPC_TIMEOUT, operation)
        .await
        .map_err(|_| "Telegram не ответил вовремя")?
        .map_err(Into::into)
}

async fn transfer<T>(operation: impl Future<Output = napas_telegram::Result<T>>) -> ChatResult<T> {
    tokio::time::timeout(Duration::from_secs(900), operation)
        .await
        .map_err(|_| "Превышено время передачи файла")?
        .map_err(Into::into)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_wall_clock_jump_is_a_wake_up() {
        let start = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        assert!(!super::woke_up(start, start + super::WAKE_POLL));
        assert!(super::woke_up(start, start + Duration::from_secs(3600)));
        // The clock moved back: not a sleep.
        assert!(!super::woke_up(start, start - Duration::from_secs(3600)));
    }

    use super::*;
    use makepad_widgets::ToUIReceiver;

    #[test]
    fn saturated_queue_reports_failed_photo_request_and_still_accepts_deactivation() {
        let (commands, mut incoming) = mpsc::unbounded_channel();
        let (stop, _) = oneshot::channel();
        let output = ToUIReceiver::default();
        let worker = Worker {
            commands,
            queue_slots: Arc::new(Semaphore::new(1)),
            output: output.sender(),
            stop: Some(stop),
            thread: Some(std::thread::spawn(|| ())),
        };
        let id = EntityId {
            service: service(),
            remote: "123".into(),
        };
        worker.send_chat(Request::DialogPhoto(1, id.clone()));
        worker.send_chat(Request::FullPhoto(7, id.clone(), id, None));
        worker.send_chat(Request::PersonLogs(Vec::new(), None));
        worker.send(Command::Deactivate);
        let Response::Telegram(reply) = output.try_recv().unwrap() else {
            panic!()
        };
        assert!(matches!(*reply, Response::FullPhoto(7, Err(_))));
        let Response::Telegram(reply) = output.try_recv().unwrap() else { panic!() };
        assert!(matches!(*reply, Response::PersonLogs(Err(_))));
        assert!(matches!(incoming.try_recv(), Ok(Command::Chat(..))));
        assert!(matches!(incoming.try_recv(), Ok(Command::Deactivate)));
        assert_eq!(worker.queue_slots.available_permits(), 1);
        worker.shutdown();
    }

    #[tokio::test]
    async fn a_panicked_upload_frees_its_row_and_reports_it() {
        let output = ToUIReceiver::default();
        let mut actor = Actor::new(PathBuf::new(), Passport::default(), output.sender());
        actor.active = true;
        let entity = |remote: &str| EntityId { service: service(), remote: remote.into() };
        actor.uploads.insert(entity("m"), entity("chat"));
        actor.spawn_owned(Owner::Upload(entity("m")), async { panic!("encoder") });
        let Some(Err(error)) = actor.media.join_next_with_id().await else { panic!("the task must panic") };
        actor.media_panicked(error.id());
        assert!(actor.uploads.is_empty() && actor.media_owners.is_empty());
        let Response::Telegram(reply) = output.try_recv().unwrap() else { panic!() };
        assert!(matches!(*reply, Response::Saved(id, _, Err(_)) if id == entity("m")));
    }

    #[tokio::test]
    async fn completed_history_cannot_satisfy_a_retry_with_the_same_boundary() {
        let output = ToUIReceiver::default();
        let mut actor = Actor::new(PathBuf::new(), Passport::default(), output.sender());
        let attempt = |marked| {
            let before = EntityId {
                service: service(),
                remote: "42".into(),
            };
            HistoryTask {
                revision: 1,
                before: Some(before.clone()),
                task: tokio::spawn(async move {
                    HistoryResult::Older {
                        revision: 1,
                        channel: EntityId {
                            service: service(),
                            remote: "chat".into(),
                        },
                        before,
                        result: Ok((Vec::new(), marked)),
                    }
                }),
            }
        };
        actor.history = Some(attempt(false));
        while !actor.history.as_ref().unwrap().task.is_finished() {
            tokio::task::yield_now().await;
        }
        actor.cancel_history();
        actor.history = Some(attempt(true));
        assert!(matches!(
            wait_for_history(&mut actor.history).await.unwrap(),
            HistoryResult::Older {
                result: Ok((_, true)),
                ..
            }
        ));
    }

    #[tokio::test]
    async fn sticker_cache_preserves_alpha_and_rejects_invalid_images() {
        use crate::telegram_media::sticker_buffer;
        use image::{ExtendedColorType, codecs::webp::WebPEncoder};
        let mut bytes = Vec::new();
        WebPEncoder::new_lossless(&mut bytes)
            .encode(
                &[255, 20, 30, 128, 0, 0, 0, 0],
                2,
                1,
                ExtendedColorType::Rgba8,
            )
            .unwrap();
        let slots = Arc::new(Semaphore::new(1));
        let (image, write) = load_cached_image(
            Some(&b"broken"[..]),
            async { Ok(bytes.clone()) },
            slots.clone(),
            napas_telegram::MAX_STICKER_BYTES,
            sticker_buffer,
        )
        .await
        .unwrap();
        assert_eq!(image.data, [0x80ff141e, 0]);
        assert_eq!(write.as_ref(), Some(&bytes));
        let (cached, write) = load_cached_image(
            Some(std::io::Cursor::new(bytes)),
            async { panic!("cache hit") },
            slots,
            napas_telegram::MAX_STICKER_BYTES,
            sticker_buffer,
        )
        .await
        .unwrap();
        assert_eq!(cached.data, image.data);
        assert!(write.is_none());
        let mut wide = Vec::new();
        WebPEncoder::new_lossless(&mut wide)
            .encode(&[0; 513 * 4], 513, 1, ExtendedColorType::Rgba8)
            .unwrap();
        assert!(sticker_buffer(&wide).is_none());
    }

    #[tokio::test]
    async fn corrupt_cached_photo_is_reloaded_and_valid_cache_skips_network() {
        use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(&[1, 2, 3, 255], 1, 1, ExtendedColorType::Rgba8)
            .unwrap();
        let slots = Arc::new(Semaphore::new(1));
        let (image, replacement) = load_cached_image(
            Some(&b"corrupt"[..]),
            async { Ok(png.clone()) },
            slots.clone(),
            MAX_PHOTO_BYTES,
            full_photo_buffer,
        )
        .await
        .unwrap();
        assert_eq!(image.width, 1);
        assert_eq!(replacement.as_ref(), Some(&png));
        let (cached, replacement) = load_cached_image(
            Some(std::io::Cursor::new(png)),
            async { panic!("unexpected download") },
            slots,
            MAX_PHOTO_BYTES,
            full_photo_buffer,
        )
        .await
        .unwrap();
        assert_eq!(image.data, cached.data);
        assert!(replacement.is_none());
    }
}

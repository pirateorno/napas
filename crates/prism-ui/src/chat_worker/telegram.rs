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
use prism_core::{
    model::{
        ChatMessage, EntityId, MessageReaction, ReadState, ServiceId, StateSnapshot, UnifiedUser,
    },
    storage::{MessageHit, StorageEngine},
};
use prism_telegram::{
    DialogChange, DialogFolder, DialogState, LoginState, MAX_PHOTO_BYTES, TelegramClient,
    TelegramConfig, TelegramDialogs, TelegramEvent, TelegramMessage, TelegramSession, UserPresence,
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, broadcast, mpsc, oneshot},
    task::{AbortHandle, JoinHandle, JoinSet},
    time::Instant,
};
use zeroize::Zeroizing;

use super::{ChatResult, DecodedPostPreview, Request, Response};
use makepad_widgets::image_cache::ImageBuffer;

const PAGE: usize = 50;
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
}

#[derive(Clone)]
pub struct LoginUpdate {
    pub step: LoginStep,
    pub text: String,
}

pub enum LoginCommand {
    Retry,
    Credentials(String, Zeroizing<String>),
    Phone(String),
    Code(Zeroizing<String>),
    Password(Zeroizing<String>),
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

type StickerDownload =
    std::pin::Pin<Box<dyn Future<Output = prism_telegram::Result<Vec<u8>>> + Send>>;
type LoadedPhoto = (ImageBuffer, Option<Vec<u8>>);

enum MediaResult {
    Album(Box<(ChatMessage, ChatResult<Vec<ChatMessage>>)>),
    Scheduled(EntityId, EntityId, ChatResult<()>),
    Sent(Box<(ChatMessage, ChatResult<ChatMessage>)>),
    Photo(u64, u128, ChatResult<LoadedPhoto>),
    #[cfg(not(target_os = "android"))]
    Downloaded(EntityId, PathBuf, ChatResult<()>),
}

pub(super) struct Worker {
    commands: mpsc::UnboundedSender<Command>,
    queue_slots: Arc<Semaphore>,
    stop: oneshot::Sender<()>,
    output: ToUISender<Response>,
    thread: std::thread::JoinHandle<()>,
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
                }),
            );
        }
    }

    pub(super) fn shutdown(self) {
        let _ = self.stop.send(());
        let _ = self.thread.join();
    }

    pub(super) fn is_closed(&self) -> bool {
        self.commands.is_closed()
    }
}

pub(super) fn start(profile: PathBuf, output: ToUISender<Response>) -> Worker {
    let (commands, incoming) = mpsc::unbounded_channel();
    let (stop, stopped) = oneshot::channel();
    let actor_output = output.clone();
    let thread = std::thread::spawn(move || {
        let output = actor_output;
        match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime.block_on(Actor::new(profile, output).run(incoming, stopped)),
            Err(error) => publish(
                &output,
                Response::TelegramLogin(LoginUpdate {
                    step: LoginStep::Retry,
                    text: error.to_string(),
                }),
            ),
        }
    });
    Worker {
        commands,
        queue_slots: Arc::new(Semaphore::new(32)),
        stop,
        output,
        thread,
    }
}

struct Actor {
    profile: PathBuf,
    output: ToUISender<Response>,
    session: Option<TelegramSession>,
    live: Option<Live>,
    login: LoginUpdate,
    retry_config: Option<TelegramConfig>,
    active: bool,
    refresh: Option<JoinHandle<ChatResult<TelegramDialogs>>>,
    history: Option<HistoryTask>,
    pinned_chat: Option<(u64, EntityId)>,
    pinned_load: Option<JoinHandle<ChatResult<Option<ChatMessage>>>>,
    media: JoinSet<MediaResult>,
    previews: JoinSet<Option<(u128, Vec<u8>)>>,
    uploads: HashMap<EntityId, EntityId>,
    full_photo: Option<(u64, AbortHandle)>,
    #[cfg(not(target_os = "android"))]
    downloads: HashMap<PathBuf, EntityId>,
    photo_slots: Arc<Semaphore>,
    reconnect_at: Option<Instant>,
    reconnect_delay: Duration,
    reconnect_channel: Option<EntityId>,
}

impl Actor {
    fn new(profile: PathBuf, output: ToUISender<Response>) -> Self {
        Self {
            profile,
            output,
            session: None,
            live: None,
            active: false,
            login: LoginUpdate {
                step: LoginStep::Connecting,
                text: String::new(),
            },
            retry_config: None,
            refresh: None,
            history: None,
            pinned_chat: None,
            pinned_load: None,
            media: JoinSet::new(),
            previews: JoinSet::new(),
            uploads: HashMap::new(),
            full_photo: None,
            #[cfg(not(target_os = "android"))]
            downloads: HashMap::new(),
            photo_slots: Arc::new(Semaphore::new(6)),
            reconnect_at: None,
            reconnect_delay: FIRST_RETRY,
            reconnect_channel: None,
        }
    }

    async fn run(
        mut self,
        commands: mpsc::UnboundedReceiver<Command>,
        stop: oneshot::Receiver<()>,
    ) {
        tokio::select! {
            biased;
            _ = stop => {}
            _ = self.run_commands(commands) => {}
        }
        self.stop_live().await;
        if let Some(session) = self.session.take() {
            let _ = session.close().await;
        }
    }

    async fn run_commands(&mut self, mut commands: mpsc::UnboundedReceiver<Command>) {
        loop {
            tokio::select! {
                command = commands.recv() => match command {
                    Some(Command::WarmUp) => self.connect(None).await,
                    Some(Command::Activate) => {
                        self.active = true;
                        if let Some(live) = &self.live {
                            self.emit(Response::Ready(Box::new(live.snapshot.clone())));
                            self.emit(live.dialog_states_response());
                            self.emit(Response::DialogFilters(live.folders.clone(), live.bots.clone()));
                        } else if self.reconnect_at.is_some() {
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
                    }
                    Some(Command::Login(command)) => self.login(command).await,
                    Some(Command::Chat(request, _slot)) => match *request {
                        Request::Open(revision, channel, anchor) => {
                            self.open_channel(revision, channel, anchor);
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
                        request @ (Request::Quiet(_,Some(_)) | Request::Schedule(..) | Request::SendSticker(..) | Request::SendMedia(..) | Request::FullPhoto(..)) => {
                            self.start_media(request);
                        }
                        request => {
                            let refresh = matches!(&request, Request::ArchiveChat(..) | Request::MuteChat(..));
                            if let Some(live) = &mut self.live {
                                if live.events.is_some() {
                                    live.request(request, &self.output, &self.photo_slots, &mut self.previews).await;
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
                    self.finish_refresh(result);
                }
                result = wait_for_task(&mut self.pinned_load) => {
                    self.pinned_load = None;
                    self.finish_pinned(result);
                }
                result = self.media.join_next(), if !self.media.is_empty() => {
                    if let Some(Ok(result)) = result {
                        self.finish_media(result);
                    }
                }
                result = self.previews.join_next(), if !self.previews.is_empty() => {
                    if let Some(Ok(Some((key, bytes)))) = result && let Some(live) = &mut self.live {
                        let _ = live.store.media().put(key, &bytes);
                    }
                }
                _ = wait_for_retry(self.reconnect_at) => {
                    self.reconnect_at = None;
                    self.reconnect().await;
                }
            }
        }
    }

    fn emit(&self, response: Response) {
        if self.active {
            publish(&self.output, response);
        }
    }

    fn step(&mut self, step: LoginStep, text: impl Into<String>) {
        self.login = LoginUpdate {
            step,
            text: text.into(),
        };
        self.emit(Response::TelegramLogin(self.login.clone()));
    }

    async fn connect(&mut self, direct: Option<TelegramConfig>) {
        if let Some(session) = self.session.take() {
            let _ = session.close().await;
        }
        self.step(LoginStep::Connecting, "Подключаюсь к Telegram…");
        let config = direct.map_or_else(TelegramConfig::from_env, Ok);
        let can_request_code = config.is_ok();
        let result = match config {
            Ok(config) => rpc(TelegramSession::with_config(&self.profile, config)).await,
            Err(_) if self.profile.join("telegram.session").is_file() => {
                rpc(TelegramSession::resume(&self.profile)).await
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
                        .downcast_ref::<prism_telegram::TelegramError>()
                        .is_some_and(|error| {
                            matches!(error, prism_telegram::TelegramError::MissingConfig(_))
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
                match Live::open(&self.profile, session).await {
                    Ok(live) => {
                        self.retry_config = None;
                        self.emit(Response::Ready(Box::new(live.snapshot.clone())));
                        self.emit(live.dialog_states_response());
                        if live.snapshot.channels.is_empty() {
                            self.emit(Response::Status("Загружаю список чатов Telegram…".into()));
                        }
                        self.live = Some(live);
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
        if let Some(live) = &self.live {
            let _ = tokio::time::timeout(Duration::from_secs(5), live.client.sign_out()).await;
        }
        self.stop_live().await;
        if let Some(session) = self.session.take() {
            let _ = session.close().await;
        }
        match TelegramSession::forget(&self.profile) {
            Ok(()) => self.step(LoginStep::Retry, "Вы вышли из Telegram"),
            Err(error) => self.step(
                LoginStep::Retry,
                format!("Не удалось очистить сессию Telegram: {error}"),
            ),
        }
    }

    async fn stop_live(&mut self) {
        self.previews.abort_all();
        while let Some(result) = self.media.try_join_next() {
            if let Ok(result) = result {
                self.finish_media(result);
            }
        }
        self.media = JoinSet::new();
        for (id, channel) in std::mem::take(&mut self.uploads) {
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
                Err("Загрузка фото прервана".into()),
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

    fn start_media(&mut self, request: Request) {
        let Some(live) = self.live.as_mut().filter(|live| live.events.is_some()) else {
            reply_disconnected(request, None, &self.output);
            return;
        };
        match request {
            Request::SendSticker(row, sticker) => {
                let send = live.client.send_sticker(&row, sticker);
                self.uploads
                    .insert(row.message.id.clone(), row.message.channel.clone());
                self.media
                    .spawn(async move { MediaResult::Sent(Box::new((row, rpc(send).await))) });
            }
            Request::Schedule(row, None, at) => {
                let (id, channel) = (row.message.id, row.message.channel);
                let send =
                    live.client
                        .schedule_text(channel.clone(), row.message.body, row.reply_to, at);
                self.uploads.insert(id.clone(), channel.clone());
                self.media
                    .spawn(async move { MediaResult::Scheduled(id, channel, rpc(send).await) });
            }
            request @ (Request::Quiet(_, Some(_))
            | Request::SendMedia(..)
            | Request::Schedule(_, Some(_), _)) => {
                let silent = matches!(&request, Request::Quiet(..));
                let (row, draft, schedule) = match request {
                    Request::Quiet(row, Some(draft)) => (row, draft, None),
                    Request::SendMedia(row, draft) => (row, draft, None),
                    Request::Schedule(row, Some(draft), at) => (row, draft, Some(at)),
                    _ => unreachable!(),
                };
                if !draft.extra.is_empty() {
                    if silent || schedule.is_some() {
                        self.emit(Response::Saved(
                            row.message.id,
                            row.message.channel,
                            Err("Выберите обычную отправку альбома".into()),
                        ));
                        return;
                    }
                    let mut files = Vec::new();
                    for (source, name) in
                        std::iter::once((draft.source, draft.filename)).chain(draft.extra)
                    {
                        if draft.as_photo {
                            match crate::telegram_media::prepare_photo(source, name) {
                                Ok(file) => files.push(file),
                                Err(error) => {
                                    self.emit(Response::Saved(
                                        row.message.id,
                                        row.message.channel,
                                        Err(error.into()),
                                    ));
                                    return;
                                }
                            }
                        } else {
                            files.push((source, name));
                        }
                    }
                    let send = live.client.send_album(&row, files, draft.as_photo);
                    self.uploads
                        .insert(row.message.id.clone(), row.message.channel.clone());
                    self.media.spawn(async move {
                        MediaResult::Album(Box::new((row, transfer(send).await)))
                    });
                    return;
                }
                let source = if draft.as_photo {
                    crate::telegram_media::prepare_photo(draft.source, draft.filename)
                } else {
                    Ok((draft.source, draft.filename))
                };
                let (source, filename) = match source {
                    Ok(source) => source,
                    Err(error) => {
                        self.emit(Response::Saved(
                            row.message.id,
                            row.message.channel,
                            Err(error.into()),
                        ));
                        return;
                    }
                };
                let send = live.client.send_media(
                    &row.message.channel,
                    source,
                    filename,
                    draft.as_photo,
                    row.message.body.clone(),
                    row.reply_to.as_ref(),
                    schedule,
                    silent,
                );
                self.uploads
                    .insert(row.message.id.clone(), row.message.channel.clone());
                self.media.spawn(async move {
                    let result = transfer(send).await;
                    if schedule.is_some() {
                        MediaResult::Scheduled(
                            row.message.id,
                            row.message.channel,
                            result.map(drop),
                        )
                    } else {
                        MediaResult::Sent(Box::new((row, result)))
                    }
                });
            }
            Request::FullPhoto(revision, channel, id, revealed) => {
                let edited_at = live
                    .store
                    .chat_message(&id)
                    .ok()
                    .flatten()
                    .and_then(|row| row.edited_at_ms);
                let mut hash = DefaultHasher::new();
                (&channel, &id, edited_at).hash(&mut hash);
                let key = (0x7467_7068_6f74_6f00_u128 << 64) | u128::from(hash.finish());
                let cached = if revealed.is_none() {
                    live.store.media().get(key).ok().flatten()
                } else {
                    None
                };
                let photo = live.client.full_photo(&channel, &id, revealed);
                self.cancel_full_photo();
                let slots = self.photo_slots.clone();
                let task = self.media.spawn(async move {
                    let result =
                        load_cached_image(cached, photo, slots, MAX_PHOTO_BYTES, full_photo_buffer)
                            .await;
                    let result =
                        result.map(|(image, bytes)| (image, bytes.filter(|_| revealed.is_none())));
                    MediaResult::Photo(revision, key, result)
                });
                self.full_photo = Some((revision, task));
            }
            #[cfg(not(target_os = "android"))]
            Request::DownloadFile(channel, id, path, revealed) => {
                if self.downloads.contains_key(&path) {
                    self.emit(Response::FileSaved(
                        id,
                        Err("Файл уже скачивается по этому пути".into()),
                    ));
                    return;
                }
                self.downloads.insert(path.clone(), id.clone());
                let download = live
                    .client
                    .download_file(&channel, &id, path.clone(), revealed);
                self.media.spawn(async move {
                    MediaResult::Downloaded(id, path, transfer(download).await)
                });
            }
            _ => unreachable!(),
        }
    }

    fn cancel_full_photo(&mut self) {
        if let Some((_, task)) = self.full_photo.take() {
            task.abort();
        }
    }

    fn finish_media(&mut self, result: MediaResult) {
        let Some(live) = &mut self.live else { return };
        match result {
            MediaResult::Scheduled(id, channel, result) => {
                self.uploads.remove(&id);
                // Scheduled IDs live in a separate namespace and must not enter normal history.
                self.emit(Response::Saved(id, channel, result.map(|()| None)));
            }
            MediaResult::Album(sent) => {
                let (local, result) = *sent;
                self.uploads.remove(&local.message.id);
                match result {
                    Err(e) => self.emit(Response::Saved(
                        local.message.id,
                        local.message.channel,
                        Err(e),
                    )),
                    Ok(rows) => {
                        for (i, mut row) in rows.into_iter().enumerate() {
                            let id = if i == 0 {
                                row.reply_preview.clone_from(&local.reply_preview);
                                local.message.id.clone()
                            } else {
                                row.message.id.clone()
                            };
                            live.cache_after_mutation(&row, &self.output);
                            publish(
                                &self.output,
                                Response::Saved(id, local.message.channel.clone(), Ok(Some(row))),
                            );
                        }
                    }
                }
            }
            MediaResult::Sent(sent) => {
                let (local, result) = *sent;
                self.uploads.remove(&local.message.id);
                let result = result.map(|mut row| {
                    row.reply_preview.clone_from(&local.reply_preview);
                    live.cache_after_mutation(&row, &self.output);
                    row
                });
                self.emit(Response::Saved(
                    local.message.id,
                    local.message.channel,
                    result.map(Some),
                ));
            }
            MediaResult::Photo(revision, key, result) => {
                if self
                    .full_photo
                    .as_ref()
                    .is_none_or(|(current, _)| *current != revision)
                {
                    return;
                }
                self.full_photo = None;
                let result = result.map(|(image, bytes)| {
                    if let Some(bytes) = bytes {
                        let _ = live.store.media().put(key, &bytes);
                    }
                    image
                });
                self.emit(Response::FullPhoto(revision, result));
            }
            #[cfg(not(target_os = "android"))]
            MediaResult::Downloaded(id, path, result) => {
                self.downloads.remove(&path);
                self.emit(Response::FileSaved(id, result.map(|()| path)));
            }
        }
    }

    fn cancel_history(&mut self) {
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

    fn open_channel(&mut self, revision: u64, channel: EntityId, anchor: Option<EntityId>) {
        self.cancel_history();
        self.cancel_full_photo();
        self.cancel_pinned_load();
        self.pinned_chat = Some((revision, channel.clone()));
        let Some(live) = &mut self.live else {
            reply_disconnected(Request::Open(revision, channel, anchor), None, &self.output);
            return;
        };
        if live.events.is_none() {
            reply_disconnected(
                Request::Open(revision, channel, anchor),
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
        let mark_read = (anchor.is_none() && read.unread_count != Some(0))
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
                    Ok::<_, prism_telegram::TelegramError>(messages)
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

    fn cancel_pinned_load(&mut self) {
        if let Some(task) = self.pinned_load.take() {
            task.abort();
        }
    }

    fn start_pinned_load(&mut self) {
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

    fn finish_pinned(&self, result: ChatResult<Option<ChatMessage>>) {
        let Some((revision, channel)) = &self.pinned_chat else {
            return;
        };
        let Some(live) = &self.live else { return };
        match result {
            Ok(row) => {
                let row = row.filter(|row| {
                    live.store
                        .chat_message(&row.message.id)
                        .ok()
                        .flatten()
                        .is_none_or(|cached| cached.deleted_at_ms.is_none())
                });
                self.emit(Response::Pinned(*revision, channel.clone(), row));
            }
            Err(error) => self.emit(Response::Status(format!(
                "Не удалось загрузить закреп: {error}"
            ))),
        }
    }

    fn restart_refresh(&mut self) {
        if let Some(stale) = self.refresh.take() {
            stale.abort();
        }
        self.start_refresh();
    }

    async fn edit_folder(&mut self, edit: prism_telegram::FolderEdit) {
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

    async fn swap_folders(&mut self, first: i32, second: i32) {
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

    async fn pin_dialog(&mut self, channel: EntityId, folder: Option<i32>, pinned: bool) {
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

    async fn delete_dialog(&mut self, channel: EntityId) {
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

    async fn change_pin(&mut self, channel: EntityId, change: PinChange) {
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

    fn load_older(&mut self, revision: u64, channel: EntityId, before: EntityId) {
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

    fn finish_history(&mut self, history: HistoryResult) {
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
                before,
                result,
                ..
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
                    let mut rows = Vec::with_capacity(ids.len());
                    for id in ids {
                        if let Some(row) = live.store.chat_message(&id)? {
                            rows.push(row);
                        }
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

    fn finish_open(
        &mut self,
        revision: u64,
        channel: EntityId,
        anchor: Option<EntityId>,
        deleted: HashSet<EntityId>,
        result: ChatResult<(Vec<TelegramMessage>, bool)>,
    ) {
        let Some(live) = &mut self.live else { return };
        let fresh = result.and_then(|(messages, marked)| {
            let messages = messages
                .into_iter()
                .rev()
                .filter(|message| !deleted.contains(&message.chat.message.id));
            live.cache_history(messages, Some(&self.output))?;
            if anchor.is_none() {
                live.update_dialog_preview(&channel, Some(&self.output));
            }
            if marked {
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
            Ok(rows) => match fresh {
                Ok(()) => (Ok((rows, live.read_state(&channel))), None),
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

    fn start_refresh(&mut self) {
        if self.refresh.is_none()
            && let Some(live) = &mut self.live
            && live.events.is_some()
        {
            live.reads_during_refresh.clear();
            live.previews_during_refresh.clear();
            live.dialog_updates_during_refresh = Some(Vec::new());
            live.presence_during_refresh.clear();
            self.refresh = Some(tokio::spawn(rpc(live.client.load_dialogs())));
        }
    }

    fn finish_refresh(&mut self, result: ChatResult<TelegramDialogs>) {
        let Some(live) = &mut self.live else { return };
        let changes = live
            .dialog_updates_during_refresh
            .take()
            .unwrap_or_default();
        let presence_changes = std::mem::take(&mut live.presence_during_refresh);
        match result.and_then(|dialogs| {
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
            }
            Err(error) => self.emit(Response::Status(format!(
                "Не удалось обновить список чатов Telegram: {error}"
            ))),
        }
    }

    fn schedule_reconnect(&mut self) {
        self.reconnect_at = Some(Instant::now() + self.reconnect_delay);
        self.reconnect_delay = (self.reconnect_delay * 2).min(MAX_RETRY);
    }

    async fn reconnect(&mut self) {
        if let Some(live) = &self.live {
            self.reconnect_channel.clone_from(&live.channel);
        }
        self.stop_live().await;
        let result = match rpc(TelegramSession::resume(&self.profile)).await {
            Ok(session) if session.login_state() == LoginState::Authorized => {
                Live::open(&self.profile, session).await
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
                self.emit(Response::Dialogs(Box::new(live.snapshot.clone())));
                self.emit(live.dialog_states_response());
                self.emit(Response::Status(String::new()));
                self.live = Some(live);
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
        match event {
            Ok(TelegramEvent::UpdateStreamFailed(error)) => {
                live.events = None;
                self.schedule_reconnect();
                self.emit(Response::Status(format!("Переподключаю Telegram: {error}")));
            }
            Ok(TelegramEvent::DialogsChanged) | Err(broadcast::error::RecvError::Lagged(_)) => {
                self.start_refresh();
                self.start_pinned_load();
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
                if let Err(error) = live.apply_event(event, self.active.then_some(&self.output)) {
                    self.emit(Response::Status(error.to_string()));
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

async fn wait_for_history(
    history: &mut Option<HistoryTask>,
) -> Result<HistoryResult, tokio::task::JoinError> {
    match history {
        Some(history) => (&mut history.task).await,
        None => future::pending().await,
    }
}

async fn wait_for_task<T>(task: &mut Option<JoinHandle<ChatResult<T>>>) -> ChatResult<T> {
    match task {
        Some(task) => task.await?,
        None => future::pending().await,
    }
}

async fn decode_image(
    slot: OwnedSemaphorePermit,
    bytes: Vec<u8>,
    side: u32,
) -> Option<(Option<ImageBuffer>, Vec<u8>)> {
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        (crate::telegram_media::image_buffer(&bytes, side), bytes)
    })
    .await
    .ok()
}

fn full_photo_buffer(bytes: &[u8]) -> Option<ImageBuffer> {
    crate::telegram_media::image_buffer(bytes, 4096)
}

async fn load_cached_image(
    cached: Option<impl Read + Send + 'static>,
    remote: impl Future<Output = prism_telegram::Result<Vec<u8>>>,
    slots: Arc<Semaphore>,
    limit: usize,
    decode: fn(&[u8]) -> Option<ImageBuffer>,
) -> ChatResult<LoadedPhoto> {
    if let Some(file) = cached {
        let slot = slots.clone().acquire_owned().await?;
        let image = tokio::task::spawn_blocking(move || {
            let _slot = slot;
            let mut bytes = Vec::new();
            file.take(limit as u64 + 1).read_to_end(&mut bytes).ok()?;
            (bytes.len() <= limit).then(|| decode(&bytes)).flatten()
        })
        .await?;
        if let Some(image) = image {
            return Ok((image, None));
        }
    }
    let slot = slots.acquire_owned().await?;
    let bytes = rpc(remote).await?;
    let result = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        let image = (bytes.len() <= limit).then(|| decode(&bytes))??;
        Some((image, Some(bytes)))
    })
    .await?;
    result.ok_or_else(|| "Не удалось открыть изображение".into())
}

async fn wait_for_retry(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => future::pending().await,
    }
}

fn cached_original(
    store: &StorageEngine,
    channel: &EntityId,
    id: &EntityId,
) -> Option<prism_core::model::UnifiedMessage> {
    store
        .chat_message(id)
        .ok()
        .flatten()
        .map(|row| row.message)
        .filter(|message| &message.channel == channel)
}

fn reply_disconnected(request: Request, live: Option<&mut Live>, output: &ToUISender<Response>) {
    reply_unavailable(request, live, output, "Telegram переподключается");
}

fn reply_unavailable(
    request: Request,
    live: Option<&mut Live>,
    output: &ToUISender<Response>,
    reason: &str,
) {
    let response = match request {
        Request::Open(revision, channel, anchor) => {
            let result = match live {
                Some(live) => {
                    live.channel = Some(channel.clone());
                    live.store
                        .chat_page(&channel, anchor.as_ref())
                        .map(|rows| (rows, live.read_state(&channel)))
                        .map_err(Into::into)
                }
                None => Err(reason.into()),
            };
            Response::Opened(revision, anchor, result)
        }
        Request::OlderHistory(revision, _, before) => {
            Response::OlderHistory(revision, before, Err(reason.into()))
        }
        Request::Search(revision, query, channel) => Response::Search(
            revision,
            match live {
                Some(live) => live
                    .store
                    .search_messages(&query, PAGE as u32, false, channel.as_ref())
                    .map_err(Into::into),
                None => Err(reason.into()),
            },
        ),
        Request::MessageEdits(revision, id) => Response::MessageEdits(
            revision,
            match live {
                Some(live) => live.store.message_edits(&id).map_err(Into::into),
                None => Err(reason.into()),
            },
        ),
        Request::StickerPacks(rev) => Response::StickerPacks(rev, Err(reason.into())),
        Request::SavedGifs(rev) | Request::PackStickers(rev, _) => {
            Response::PackStickers(rev, Err(reason.into()))
        }
        Request::PackPreview(rev, sticker) => Response::PackPreview(rev, sticker.id(), None),
        Request::Schedule(row, ..)
        | Request::Send(row)
        | Request::SendSticker(row, _)
        | Request::Quiet(row, _)
        | Request::SendMedia(row, _) => {
            Response::Saved(row.message.id, row.message.channel, Err(reason.into()))
        }
        Request::Edit(id, channel, _) | Request::Delete(id, channel) => {
            Response::Saved(id, channel, Err(reason.into()))
        }
        Request::Forward { .. }
        | Request::Pin { .. }
        | Request::EditFolder(..)
        | Request::SwapFolders(..)
        | Request::PinDialog(..)
        | Request::DeleteDialog(..)
        | Request::NextPin(..)
        | Request::UnpinAll(..)
        | Request::Unpin { .. }
        | Request::MuteChat(..)
        | Request::ClearMentions(..)
        | Request::ArchiveChat(..) => Response::Status(reason.into()),
        Request::FullPhoto(revision, ..) => Response::FullPhoto(revision, Err(reason.into())),
        #[cfg(not(target_os = "android"))]
        Request::DownloadFile(_, id, ..) => Response::FileSaved(id, Err(reason.into())),
        Request::ToggleReaction {
            channel, message, ..
        } => Response::ReactionToggled(channel, message, Err(reason.into())),
        Request::EditText(id, channel) => Response::EditText(id, channel, Err(reason.into())),
        Request::Translate(rev, ..) => Response::Translation(rev, Err(reason.into())),
        Request::ReplyOriginal(rev, channel, _, id) => {
            let original = live.and_then(|live| cached_original(&live.store, &channel, &id));
            Response::ReplyOriginal(rev, id, original)
        }
        Request::PostPreview(generation, _, id, _, revealed) => {
            Response::PostPreview(generation, id, revealed, None)
        }
        Request::DialogPhoto(generation, channel) => {
            Response::DialogPhoto(generation, channel, None)
        }
        _ => return,
    };
    let opened = if let Response::Opened(revision, _, _) = &response {
        Some(*revision)
    } else {
        None
    };
    publish(output, response);
    if let Some(revision) = opened {
        publish(output, Response::HistorySynced(revision));
    }
}

async fn next_event(live: &mut Option<Live>) -> Result<TelegramEvent, broadcast::error::RecvError> {
    match live.as_mut().and_then(|live| live.events.as_mut()) {
        Some(events) => events.recv().await,
        None => future::pending().await,
    }
}

struct Live {
    client: TelegramClient,
    events: Option<broadcast::Receiver<TelegramEvent>>,
    store: StorageEngine,
    snapshot: StateSnapshot,
    folders: Vec<DialogFolder>,
    bots: HashSet<EntityId>,
    dialog_states: HashMap<EntityId, DialogState>,
    presence: HashMap<EntityId, UserPresence>,
    dialog_updates_during_refresh: Option<Vec<(EntityId, DialogChange)>>,
    presence_during_refresh: HashMap<EntityId, UserPresence>,
    channel: Option<EntityId>,
    reads_during_refresh: HashSet<EntityId>,
    picker_revision: u64,
    picker_tasks: Vec<AbortHandle>,
    chat_slots: Arc<Semaphore>,
    previews_during_refresh: HashSet<EntityId>,
    deleted_during_history: Option<HashSet<EntityId>>,
    reactions_during_history: Option<HashMap<EntityId, (Vec<MessageReaction>, bool)>>,
}

impl Live {
    async fn open(profile: &Path, session: TelegramSession) -> ChatResult<Self> {
        let (client, events) = rpc(session.start()).await?;
        let account = client.account();
        let store = StorageEngine::open(
            &profile.join("accounts").join(&account.id.remote),
            64 * 1024 * 1024,
        )?;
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
            client,
            events: Some(events),
            store,
            snapshot,
            folders: Vec::new(),
            bots: HashSet::new(),
            dialog_states,
            presence: HashMap::new(),
            dialog_updates_during_refresh: None,
            presence_during_refresh: HashMap::new(),
            channel: None,
            reads_during_refresh: HashSet::new(),
            picker_revision: 0,
            picker_tasks: Vec::new(),
            chat_slots: Arc::new(Semaphore::new(6)),
            previews_during_refresh: HashSet::new(),
            deleted_during_history: None,
            reactions_during_history: None,
        })
    }

    fn dialog_states_response(&self) -> Response {
        Response::TelegramDialogStates(self.dialog_states.clone(), self.presence.clone())
    }

    fn apply_dialog_changes(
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

    fn apply_snapshot(&mut self, mut snapshot: StateSnapshot) -> ChatResult<()> {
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
        for message in &snapshot.recent_messages {
            if self.store.chat_message(&message.id)?.is_none() {
                self.store.upsert_message(message)?;
            }
        }
        self.store.replace_client_state(&service(), &snapshot)?;
        self.snapshot = snapshot;
        Ok(())
    }

    async fn request(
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
            Request::Typing(channel, active) => {
                let _ = tokio::time::timeout(
                    Duration::from_secs(2),
                    self.client.set_typing(&channel, active),
                )
                .await;
                return;
            }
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
            Request::MuteChat(channel, muted) => {
                let result = rpc(self.client.set_muted(&channel, muted)).await;
                match result {
                    Ok(until) => {
                        if let Err(error) = self.apply_dialog_changes(
                            vec![(channel, DialogChange::MuteUntil(until))],
                            Some(output),
                        ) {
                            Response::Status(format!("Настройки изменены. Ошибка кэша: {error}"))
                        } else {
                            Response::Status(
                                if muted {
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
                to_channel,
            } => {
                self.forward(&from_channel, &messages, &to_channel, output)
                    .await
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
            request @ (Request::PostPreview(_, _, _, Some(_), _) | Request::PackPreview(..)) => {
                let gif = matches!(&request, Request::PackPreview(_,item) if item.is_gif());
                let (generation, document_id, message, remote) = match request {
                    Request::PostPreview(rev, channel, id, Some(doc), _) => {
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
                let slots = if message.is_some() {
                    self.chat_slots.clone()
                } else {
                    photo_slots.clone()
                };
                let output = output.clone();
                let handle = previews.spawn(async move {
                    let load = load_cached_image(
                        cached,
                        remote,
                        slots,
                        prism_telegram::MAX_STICKER_BYTES,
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
                        _ => (None, None),
                    };
                    let reply = match message {
                        Some(id) => Response::PostPreview(
                            generation,
                            id,
                            None,
                            preview.map(|image| DecodedPostPreview {
                                image: Some(image),
                                link: None,
                            }),
                        ),
                        None => Response::PackPreview(generation, document_id, preview),
                    };
                    publish(&output, reply);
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
            Request::PostPreview(generation, channel, id, None, revealed) => {
                let slots = self.chat_slots.clone();
                let output = output.clone();
                let preview = self.client.post_preview(channel, id.clone(), revealed);
                previews.spawn(async move {
                    let result = tokio::time::timeout(RPC_TIMEOUT, async {
                        let slot = slots.acquire_owned().await.ok()?;
                        let preview = preview.await.ok().flatten()?;
                        let image = match preview.image {
                            Some(bytes) => decode_image(slot, bytes, 640).await?.0,
                            None => None,
                        };
                        Some(DecodedPostPreview {
                            image,
                            link: preview.link,
                        })
                    })
                    .await
                    .ok()
                    .flatten();
                    publish(
                        &output,
                        Response::PostPreview(generation, id, revealed, result),
                    );
                    None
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
                    .map(|id| (0x7467_6176_6174_6172_u128 << 64) | u128::from(id as u64));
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

    fn check_message_action(&self, channel: &EntityId, id: &EntityId) -> ChatResult<()> {
        if self
            .store
            .chat_message(id)?
            .is_some_and(|row| &row.message.channel != channel || row.deleted_at_ms.is_some())
        {
            return Err("Сообщение удалено или недоступно".into());
        }
        Ok(())
    }

    async fn toggle_reaction(
        &mut self,
        channel: &EntityId,
        id: &EntityId,
        emoji: &str,
        add: bool,
        output: &ToUISender<Response>,
    ) -> ChatResult<Vec<MessageReaction>> {
        self.check_message_action(channel, id)?;
        let reactions = rpc(self.client.toggle_reaction(channel, id, emoji, add)).await?;
        if let Err(error) = self.apply_reactions(channel, id, reactions.clone(), false, None) {
            publish(
                output,
                Response::Status(format!("Реакция отправлена. Ошибка кэша: {error}")),
            );
        }
        Ok(reactions)
    }

    fn apply_reactions(
        &mut self,
        channel: &EntityId,
        id: &EntityId,
        mut reactions: Vec<MessageReaction>,
        mut partial: bool,
        output: Option<&ToUISender<Response>>,
    ) -> ChatResult<()> {
        if let Some(row) = self.store.chat_message(id)? {
            if &row.message.channel != channel || row.deleted_at_ms.is_some() {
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

    async fn forward(
        &mut self,
        from: &EntityId,
        messages: &[EntityId],
        to: &EntityId,
        output: &ToUISender<Response>,
    ) -> Response {
        let result = async {
            for id in messages {
                self.check_message_action(from, id)?;
            }
            rpc(self.client.forward_messages(from, messages, to)).await
        }
        .await;
        let forwarded = match result {
            Ok(messages) => messages,
            Err(error) => return action_error("переслать сообщение", error.as_ref()),
        };
        let rows: Vec<_> = forwarded
            .iter()
            .map(|message| message.chat.clone())
            .collect();
        if let Err(error) = self.cache_messages(forwarded, Some(output)) {
            return Response::Status(format!("Переслано. Не удалось обновить кэш: {error}"));
        }
        self.update_dialog_preview(to, Some(output));
        for row in rows {
            publish(
                output,
                Response::Saved(row.message.id.clone(), to.clone(), Ok(Some(row))),
            );
        }
        Response::Status("Переслано".into())
    }

    async fn search(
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
                let mut hits = self
                    .store
                    .search_messages(query, PAGE as u32, true, channel)?;
                hits.retain(|hit| self.has_channel(&hit.channel));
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
                let mut hits = self
                    .store
                    .search_messages(query, PAGE as u32, false, channel)?;
                hits.retain(|hit| self.has_channel(&hit.channel));
                if hits.is_empty() {
                    return Err(error);
                }
                Ok(hits)
            }
        }
    }

    async fn send(
        &mut self,
        row: &ChatMessage,
        output: &ToUISender<Response>,
        silent: bool,
    ) -> ChatResult<ChatMessage> {
        let mut saved = rpc(self.client.send_text(
            &row.message.channel,
            &row.message.body,
            row.reply_to.as_ref(),
            silent,
        ))
        .await?;
        saved.reply_preview.clone_from(&row.reply_preview);
        self.cache_after_mutation(&saved, output);
        Ok(saved)
    }

    async fn edit(
        &mut self,
        channel: &EntityId,
        id: &EntityId,
        text: &str,
        output: &ToUISender<Response>,
    ) -> ChatResult<ChatMessage> {
        let mut row = self.store.chat_message(id)?.ok_or("Сообщение недоступно")?;
        rpc(self.client.edit_message(channel, id, text)).await?;
        let body = prism_telegram::entities_to_markdown(text, &[]);
        row.has_edits |= row.message.body != body;
        row.message.body = body;
        row.edited_at_ms =
            match tokio::time::timeout(Duration::from_secs(2), self.client.message(channel, id))
                .await
            {
                Ok(Ok(updated)) if updated.text == text => updated.chat.edited_at_ms,
                _ => Some(prism_discord::local::unix_millis() / 1000 * 1000),
            };
        self.cache_after_mutation(&row, output);
        Ok(row)
    }

    async fn delete(&self, channel: &EntityId, id: &EntityId) -> ChatResult<()> {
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

    fn cache_after_mutation(&mut self, row: &ChatMessage, output: &ToUISender<Response>) {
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

    fn update_dialog_preview(&mut self, channel: &EntityId, output: Option<&ToUISender<Response>>) {
        if !self.has_channel(channel) {
            return;
        }
        let Ok(messages) = self.store.recent_messages(channel, 1) else {
            return;
        };
        let next = messages.into_iter().next();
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

    fn has_channel(&self, channel: &EntityId) -> bool {
        self.snapshot
            .channels
            .iter()
            .any(|entry| &entry.id == channel)
    }

    fn read_state(&self, channel: &EntityId) -> ReadState {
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

    fn record_read(&mut self, read: ReadState) -> ChatResult<()> {
        self.store.upsert_read_state(&read)?;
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

    fn cache_history(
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

    fn cache_messages(
        &mut self,
        messages: impl IntoIterator<Item = TelegramMessage>,
        output: Option<&ToUISender<Response>>,
    ) -> ChatResult<()> {
        let mut users = Vec::new();
        self.store
            .cache_remote_chat_messages(messages.into_iter().map(|message| {
                users.extend(message.author);
                (message.chat, message.reactions_partial)
            }))?;
        users.retain(|user| upsert_user(&mut self.snapshot, user));
        if !users.is_empty() {
            self.store
                .replace_client_state(&service(), &self.snapshot)?;
            if let Some(output) = output {
                publish(output, Response::Users(users));
            }
        }
        Ok(())
    }

    fn apply_event(
        &mut self,
        event: TelegramEvent,
        output: Option<&ToUISender<Response>>,
    ) -> ChatResult<()> {
        let new_message = matches!(&event, TelegramEvent::NewMessage(_));
        match event {
            TelegramEvent::NewMessage(message) | TelegramEvent::MessageEdited(message) => {
                let row = &message.chat;
                let id = &row.message.id;
                let channel = &row.message.channel;
                let existing = self.store.chat_message(id)?;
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
                    })
                {
                    publish(
                        output,
                        Response::Saved(id.clone(), channel.clone(), Ok(Some(saved))),
                    );
                }
                if existing.is_none()
                    && row.edited_at_ms.is_none()
                    && row.message.author != self.client.account().id
                    && self.channel.as_ref() != Some(channel)
                    && self.has_channel(channel)
                {
                    let mut read = self.read_state(channel);
                    read.unread_count = Some(read.unread_count.unwrap_or(0).saturating_add(1));
                    self.record_read(read.clone())?;
                    if let Some(output) = output {
                        publish(output, Response::Read(read));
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
                        .is_some_and(|channel| *channel != row.message.channel)
                    {
                        continue;
                    }
                    if row.deleted_at_ms.is_some() {
                        continue;
                    }
                    self.store
                        .mark_message_deleted(&id, prism_discord::local::unix_millis())?;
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
                if let Some(output) = output {
                    publish(output, Response::Typing(channel, user, active));
                }
            }
            TelegramEvent::UserStatus(user, presence) => {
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
            TelegramEvent::UpdateStreamFailed(_)
            | TelegramEvent::DialogsChanged
            | TelegramEvent::PinnedChanged(_) => {}
        }
        Ok(())
    }
}

fn upsert_user(snapshot: &mut StateSnapshot, user: &UnifiedUser) -> bool {
    if let Some(existing) = snapshot.users.iter_mut().find(|entry| entry.id == user.id) {
        if existing == user {
            return false;
        }
        *existing = user.clone();
    } else {
        snapshot.users.push(user.clone());
    }
    true
}

fn publish(output: &ToUISender<Response>, response: Response) {
    let _ = output.send(Response::Telegram(Box::new(response)));
}

fn action_error(action: &str, error: &(dyn std::error::Error + 'static)) -> Response {
    if let Some(prism_telegram::TelegramError::Request(rpc)) =
        error.downcast_ref::<prism_telegram::TelegramError>()
    {
        if rpc.is("CHAT_FORWARDS_RESTRICTED") {
            return Response::Status("В исходном чате запрещена пересылка".into());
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
            return Response::Status(format!("Не удалось {action}: недостаточно прав в чате"));
        }
    }
    Response::Status(format!("Не удалось {action}: {error}"))
}

fn service() -> ServiceId {
    ServiceId("telegram".into())
}

async fn rpc<T>(operation: impl Future<Output = prism_telegram::Result<T>>) -> ChatResult<T> {
    tokio::time::timeout(RPC_TIMEOUT, operation)
        .await
        .map_err(|_| "Telegram не ответил вовремя")?
        .map_err(Into::into)
}

async fn transfer<T>(operation: impl Future<Output = prism_telegram::Result<T>>) -> ChatResult<T> {
    tokio::time::timeout(Duration::from_secs(900), operation)
        .await
        .map_err(|_| "Превышено время передачи файла")?
        .map_err(Into::into)
}

#[cfg(test)]
mod tests {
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
            stop,
            thread: std::thread::spawn(|| ()),
        };
        let id = EntityId {
            service: service(),
            remote: "123".into(),
        };
        worker.send_chat(Request::DialogPhoto(1, id.clone()));
        worker.send_chat(Request::FullPhoto(7, id.clone(), id, None));
        worker.send(Command::Deactivate);
        let Response::Telegram(reply) = output.try_recv().unwrap() else {
            panic!()
        };
        assert!(matches!(*reply, Response::FullPhoto(7, Err(_))));
        assert!(matches!(incoming.try_recv(), Ok(Command::Chat(..))));
        assert!(matches!(incoming.try_recv(), Ok(Command::Deactivate)));
        assert_eq!(worker.queue_slots.available_permits(), 1);
        worker.shutdown();
    }

    #[tokio::test]
    async fn completed_history_cannot_satisfy_a_retry_with_the_same_boundary() {
        let output = ToUIReceiver::default();
        let mut actor = Actor::new(PathBuf::new(), output.sender());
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
            prism_telegram::MAX_STICKER_BYTES,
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
            prism_telegram::MAX_STICKER_BYTES,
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

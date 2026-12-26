//! A Telegram client for Napas.
//!
//! Open a profile with [`TelegramSession::from_env`] or [`TelegramSession::connect`].
//! Drive authorization with [`TelegramSession::login_state`] and the corresponding sign-in
//! methods, then call [`TelegramSession::start`] to obtain the client and its event receiver.
//! Load the initial model with [`TelegramClient::load_snapshot`]. Use the channel and message IDs
//! in that model for history and message operations. Call [`TelegramClient::shutdown`] when done
//! to persist the update cursor before closing the connection.

mod client;
mod config;
mod convert;
mod dialog_state;
mod file_session;
mod markdown;
mod mp4;
mod session;

use std::{io, path::PathBuf, sync::Arc};

use grammers_client::{InvocationError, SignInError};

pub use client::{
    AccountSession, Contact, DialogFolder, FolderEdit, ForumTopic, GlobalPeer, LinkPreview, LinkTarget, MAX_PHOTO_BYTES,
    MAX_VIDEO_BYTES, MAX_VOICE_BYTES, GalleryPage, GalleryTab, MediaSource, Moderation, PackSticker, PollDraft, PostPreview,
    InlineItem, InlineResults, OwnProfile, ProfileCard, parse_inline, ProfileKind, ProfileMember, RoundVideo, SharedMedia, StickerPack, Story, StoryPeer, TelegramClient, server_failure,
    TelegramDialogs, TelegramEvent, TelegramLink, TelegramMessage, UploadProgress, VoiceNote,
};
pub use client::{NotifyDefault, NotifyScope, PrivacyKey, PrivacyOption, PrivacyRule};
pub use config::TelegramConfig;
pub use convert::split_topic;
pub use client::NewChat;
pub use dialog_state::{DialogChange, DialogState, UserPresence};
pub use markdown::{composer_to_markdown, entities_to_markdown};
pub use session::{LoginState, QrLogin, TelegramSession, qr_refresh_in};

pub const MAX_WEBM_STICKER_BYTES: usize = 256 * 1024;
pub const MAX_TGS_BYTES: usize = 64 * 1024;
pub const MAX_STICKER_BYTES: usize = 512 * 1024;
/// GIFs play from memory; a larger one keeps its still picture.
pub const MAX_GIF_BYTES: usize = 8 * 1024 * 1024;

pub type Result<T> = std::result::Result<T, TelegramError>;

#[derive(Debug, thiserror::Error)]
pub enum TelegramError {
    #[error("missing {0}")]
    MissingConfig(&'static str),
    #[error("invalid {0}")]
    InvalidConfig(&'static str),
    #[error("could not read Telegram configuration from {0}")]
    EnvFile(PathBuf),
    #[error("could not access the Telegram profile")]
    ProfileIo(#[from] io::Error),
    #[error("the Telegram profile is already in use")]
    ProfileInUse,
    #[error("could not open the Telegram session")]
    OpenSession(#[source] io::Error),
    #[error("Telegram session storage failed")]
    SessionStorage(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("this operation is unavailable at the current Telegram login step")]
    LoginStep,
    #[error("invalid Telegram two-factor password")]
    InvalidPassword,
    #[error(transparent)]
    SignIn(#[from] SignInError),
    #[error(transparent)]
    Request(#[from] InvocationError),
    #[error("invalid Telegram channel or message ID")]
    InvalidId,
    #[error("album requires 2 to 10 items")]
    InvalidAlbum,
    #[error("Telegram did not confirm all album items. Check the chat before retrying")]
    IncompleteAlbum,
    #[error("Telegram did not accept the draft")]
    DraftRejected,
    #[error("Telegram peer is unavailable in the session cache. Load the dialog list first")]
    UnknownPeer,
    #[error("Telegram message was not found in this chat")]
    MessageNotFound,
    #[error("this operation requires an outgoing Telegram message")]
    NotOwnMessage,
    #[error("Для отложенной отправки выберите время хотя бы на минуту позже")]
    ScheduleTime,
    #[error("Название темы: от 1 до 128 символов")]
    InvalidTopicTitle,
    #[error("{0}")]
    InvalidPoll(&'static str),
    #[error("Правка затронет код или цитату, и их оформление пропадёт. Правьте такое сообщение в официальном Telegram")]
    EditFormatting,
    #[error("Telegram translation unavailable")]
    TranslationUnavailable,
    #[error("attachment is unavailable")]
    MediaUnavailable,
    #[error("Telegram declined the dialog settings change")]
    SettingsRejected,
    #[error("photo is larger than 16 MiB")]
    PhotoTooLarge,
    #[error("video is larger than 64 MiB. Save it as a file instead")]
    VideoTooLarge,
    #[error("Пользователь или чат с таким именем не найден")]
    UsernameNotFound,
    #[error("Приглашение недействительно или истекло")]
    InviteInvalid,
    #[error("Этот чат недоступен")]
    ChatUnavailable,
    #[error("Слишком много каналов и групп: выйдите из части, чтобы вступить")]
    TooManyChats,
    #[error("file operation failed: {0}")]
    File(#[source] io::Error),
    #[error("Telegram updates stopped")]
    UpdateStream(#[source] Arc<InvocationError>),
    #[error("a background Telegram task failed")]
    Task(#[from] tokio::task::JoinError),
    #[error("Telegram connection did not stop in time")]
    ShutdownTimeout,
}

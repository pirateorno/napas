use napas_core::personas::Passport;
use std::{
    fs,
    num::NonZeroUsize,
    path::{Path, PathBuf},
    sync::mpsc::{self, SyncSender},
    thread::JoinHandle,
};

use makepad_widgets::ToUISender;
#[cfg(feature = "telegram")]
use napas_core::model::MessageReaction;
#[cfg(any(feature = "discord-login", feature = "telegram"))]
use napas_core::model::UnifiedUser;
use napas_core::{
    events::{EventBus, NapasEvent},
    model::{ChatMessage, EntityId, ReadState, StateSnapshot},
    storage::{MessageHit, StorageEngine},
};
use napas_discord::local::LocalSession;

#[cfg(feature = "discord-login")]
mod network;
#[cfg(feature = "telegram")]
mod telegram;
#[cfg(feature = "telegram")]
pub(super) use telegram::{
    LoginCommand as TelegramCommand, LoginStep as TelegramStep, LoginUpdate as TelegramLogin,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Service {
    #[default]
    Discord,
    #[cfg(feature = "telegram")]
    Telegram,
}

impl Service {
    pub fn index(self) -> usize {
        self as usize
    }
}

type ChatResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[cfg(feature = "telegram")]
#[derive(Clone, PartialEq, Eq)]
pub(super) struct MediaDraft {
    pub extra: Vec<(napas_telegram::MediaSource, String)>,
    pub size_bytes: u64,
    pub source: napas_telegram::MediaSource,
    pub filename: String,
    pub as_photo: bool,
    pub can_send_as_photo: bool,
}

/// How a forward ended, with what is needed to try the rest again.
#[cfg(feature = "telegram")]
#[derive(Debug)]
pub(super) struct Forwarded {
    pub from: EntityId,
    pub messages: Vec<EntityId>,
    pub comment: String,
    pub drop_author: bool,
    /// Chats that did not get the messages.
    pub failed: Vec<EntityId>,
    /// Chats that got the messages without the comment.
    pub uncommented: Vec<EntityId>,
    pub status: String,
}

/// Files Telegram groups into one album.
#[cfg(feature = "telegram")]
pub(super) const MAX_ALBUM: usize = 10;

#[cfg(feature = "telegram")]
impl MediaDraft {
    pub(super) fn len(&self) -> usize {
        self.extra.len() + 1
    }

    /// Adds the files of `next` after these ones, so pasting or picking
    /// several times builds one album. Refuses past [`MAX_ALBUM`] files.
    pub(super) fn append(&mut self, next: MediaDraft) -> Result<(), MediaDraft> {
        if self.len() + next.len() > MAX_ALBUM {
            return Err(next);
        }
        self.size_bytes += next.size_bytes;
        self.as_photo &= next.as_photo;
        self.can_send_as_photo &= next.can_send_as_photo;
        self.extra.push((next.source, next.filename));
        self.extra.extend(next.extra);
        Ok(())
    }
}

#[cfg(feature = "telegram")]
#[derive(Debug)]
pub enum OwnProfileEdit {
    Load,
    /// The new profile and the username it had when loaded.
    Save(napas_telegram::OwnProfile, String),
    /// A new photo from disk, or `None` to remove the current one.
    Photo(Option<std::path::PathBuf>),
}

/// The account's contacts and devices, from the settings box and profile cards.
#[cfg(feature = "telegram")]
#[derive(Debug)]
pub enum AccountRequest {
    Contacts,
    /// Adds a person under the name, or removes them (`false`).
    SetContact(EntityId, String, bool),
    /// Lists a contact's private chat if it is not a dialog yet, then opens it.
    OpenContact(napas_core::model::UnifiedChannel),
    Sessions,
    /// Logs out the device with this `hash`.
    EndSession(i64),
}

/// Telegram privacy and default notifications from the settings box.
#[cfg(feature = "telegram")]
#[derive(Debug)]
pub enum AccountSettingsEdit {
    LoadAutoload,
    SetAutoload(napas_core::storage::Autoload),
    LoadPrivacy,
    SetPrivacy(napas_telegram::PrivacyKey, napas_telegram::PrivacyOption),
    LoadNotify,
    SetNotify(napas_telegram::NotifyScope, napas_telegram::NotifyDefault),
}

/// What changed: every key or scope after a load, the one written after a change.
#[cfg(feature = "telegram")]
#[derive(Debug)]
pub enum AccountSettings {
    Autoload(napas_core::storage::Autoload),
    Privacy(Vec<(napas_telegram::PrivacyKey, napas_telegram::PrivacyRule)>),
    Notify(Vec<(napas_telegram::NotifyScope, napas_telegram::NotifyDefault)>),
}

pub enum Request {
    SetModule(Service, bool),
    Cache(bool),
    #[cfg(feature = "telegram")]
    Remind(EntityId, EntityId, i64, String),
    #[cfg(feature = "telegram")]
    Select(Service),
    #[cfg(feature = "telegram")]
    Telegram(TelegramCommand),
    #[cfg(feature = "telegram")]
    EditText(EntityId, EntityId),
    #[cfg(feature = "telegram")]
    DialogPhoto(u64, EntityId),
    #[cfg(feature = "telegram")]
    Translate(u64, EntityId, EntityId),
    #[cfg(feature = "telegram")]
    ReplyOriginal(u64, EntityId, EntityId, EntityId),
    #[cfg(feature = "telegram")]
    PostPreview(
        u64,
        EntityId,
        EntityId,
        Option<i64>,
        Option<i64>,
        Option<(napas_core::storage::MediaKind, u64)>,
    ),
    #[cfg(feature = "telegram")]
    SavedGifs(u64),
    #[cfg(feature = "telegram")]
    Gallery(u64, EntityId, napas_telegram::GalleryTab, i32),
    #[cfg(feature = "telegram")]
    Suggest(String),
    #[cfg(feature = "telegram")]
    InstalledStickers,
    #[cfg(feature = "telegram")]
    StickerPacks(u64),
    #[cfg(feature = "telegram")]
    PackStickers(u64, String),
    #[cfg(feature = "telegram")]
    PackPreview(u64, napas_telegram::PackSticker),
    /// Premium emoji document ids whose pictures the text needs.
    #[cfg(feature = "telegram")]
    CustomEmoji(Vec<i64>),
    #[cfg(feature = "telegram")]
    SendSticker(ChatMessage, napas_telegram::PackSticker),
    /// A typed location or contact.
    #[cfg(feature = "telegram")]
    SendShared(ChatMessage, napas_telegram::SharedMedia),
    #[cfg(feature = "telegram")]
    SendPoll(ChatMessage, napas_telegram::PollDraft),
    #[cfg(feature = "telegram")]
    CreateChat(napas_telegram::NewChat),
    #[cfg(feature = "telegram")]
    ReminderShown(i64, EntityId, EntityId),
    #[cfg(feature = "telegram")]
    Schedule(ChatMessage, Option<MediaDraft>, i64),
    #[cfg(feature = "telegram")]
    Quiet(ChatMessage, Option<MediaDraft>),
    #[cfg(feature = "telegram")]
    NextPin(EntityId, EntityId),
    #[cfg(feature = "telegram")]
    SendMedia(ChatMessage, MediaDraft),
    /// Stop sending an outgoing message's files; the worker answers with a failed `Saved`.
    #[cfg(feature = "telegram")]
    CancelUpload(EntityId),
    #[cfg(feature = "telegram")]
    FullPhoto(u64, EntityId, EntityId, Option<i64>),
    /// Download a video for the Lightbox player: revision, channel, message, spoiler.
    #[cfg(feature = "telegram")]
    Video(u64, EntityId, EntityId, Option<i64>),
    /// A story for the Lightbox: revision, whose, its id, whether it is a video.
    #[cfg(feature = "telegram")]
    Story(u64, EntityId, i32, bool),
    /// Who has active stories, for the row above the chats.
    #[cfg(feature = "telegram")]
    StoryFeed,
    /// The stories of one of them, to open.
    #[cfg(feature = "telegram")]
    PeerStories(EntityId),
    /// Download and decode a voice note: channel, message.
    #[cfg(feature = "telegram")]
    Voice(EntityId, EntityId),
    /// Encode and send a recording: local row, mono samples, their sample rate.
    #[cfg(feature = "telegram")]
    SendVoice(ChatMessage, Vec<f32>, f64),
    /// Finish and send a round video: local row, its encoder, microphone samples, their rate.
    #[cfg(feature = "telegram")]
    SendRound(ChatMessage, Box<crate::round::RoundEncoder>, Vec<f32>, f64),
    /// Resolve a t.me link or username inside Napas.
    #[cfg(feature = "telegram")]
    OpenLink(String),
    /// Join the chat of a t.me link.
    #[cfg(feature = "telegram")]
    JoinLink(String),
    /// Store a chat's unsent text and share it through Telegram.
    #[cfg(feature = "telegram")]
    SaveDraft(EntityId, String),
    /// List a forum's topics as chats under it.
    #[cfg(feature = "telegram")]
    ForumTopics(EntityId),
    /// Open a new topic in a forum: the forum and the title.
    #[cfg(feature = "telegram")]
    CreateTopic(EntityId, String),
    /// The comments of a channel post: (channel, post).
    #[cfg(feature = "telegram")]
    OpenComments(EntityId, EntityId),
    /// The profile card of a chat.
    #[cfg(feature = "telegram")]
    Profile(EntityId),
    /// Loads or changes the account's own profile.
    #[cfg(feature = "telegram")]
    OwnProfile(OwnProfileEdit),
    #[cfg(feature = "telegram")]
    Account(AccountRequest),
    #[cfg(feature = "telegram")]
    AccountSettings(AccountSettingsEdit),
    /// Chosen poll options; empty retracts the vote.
    #[cfg(feature = "telegram")]
    Vote(EntityId, EntityId, Vec<Vec<u8>>),
    /// Data of a pressed inline callback button.
    #[cfg(feature = "telegram")]
    BotButton(EntityId, EntityId, Vec<u8>),
    /// `@bot query` typed in a chat; the revision drops stale answers.
    #[cfg(feature = "telegram")]
    InlineQuery(u64, EntityId, String, String),
    /// Sends an inline result: chat, query id and result id.
    #[cfg(feature = "telegram")]
    SendInline(EntityId, i64, String),
    /// Public chats outside the dialog list whose name matches: (revision, query).
    #[cfg(feature = "telegram")]
    SearchGlobal(u64, String),
    /// An admin action on a group member: (group, member, action).
    #[cfg(feature = "telegram")]
    Moderate(EntityId, EntityId, napas_telegram::Moderation),
    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    DownloadFile(EntityId, EntityId, PathBuf, Option<i64>),
    #[cfg(feature = "discord-login")]
    Session(Option<Box<(napas_discord::DiscordClient, napas_discord::Ready)>>),
    /// Revision, chat, anchor, and whether opening it may mark it read (false when the app
    /// picked it after a list load, not the user).
    Open(u64, EntityId, Option<EntityId>, bool),
    #[cfg(feature = "telegram")]
    OlderHistory(u64, EntityId, EntityId),
    #[cfg(feature = "telegram")]
    Pin {
        channel: EntityId,
        message: EntityId,
        notify: bool,
    },
    #[cfg(feature = "telegram")]
    Unpin {
        channel: EntityId,
        message: EntityId,
    },
    #[cfg(feature = "telegram")]
    Forward {
        from_channel: EntityId,
        messages: Vec<EntityId>,
        to_channels: Vec<EntityId>,
        /// Sent after the messages, unless empty.
        comment: String,
        /// Sent as the sender's own messages, without «Переслано от».
        drop_author: bool,
    },
    #[cfg(feature = "telegram")]
    ToggleReaction {
        channel: EntityId,
        message: EntityId,
        emoji: String,
        add: bool,
    },
    Search(u64, String, Option<EntityId>),
    MessageEdits(u64, EntityId),
    Send(ChatMessage),
    Edit(EntityId, EntityId, String),
    Delete(EntityId, EntityId),
    Typing(EntityId, bool),
    #[cfg(feature = "telegram")]
    EditFolder(napas_telegram::FolderEdit),
    #[cfg(feature = "telegram")]
    SwapFolders(i32, i32),
    #[cfg(feature = "telegram")]
    PinDialog(EntityId, Option<i32>, bool),
    #[cfg(feature = "telegram")]
    DeleteDialog(EntityId),
    /// Clears a private chat's history on this side only.
    #[cfg(feature = "telegram")]
    ClearHistory(EntityId),
    #[cfg(feature = "telegram")]
    UnpinAll(EntityId),
    #[cfg(feature = "telegram")]
    ClearMentions(EntityId),
    /// Ghost mode's manual read receipt.
    #[cfg(feature = "telegram")]
    MarkRead(EntityId),
    /// Only the rendered message and its predecessors, never newer arrivals.
    #[cfg(feature = "telegram")]
    ReadThrough(EntityId, EntityId, u32),
    /// The dialog's «unread» mark, until the chat is read.
    #[cfg(feature = "telegram")]
    MarkUnread(EntityId),
    /// Every unread chat of a folder, one after another.
    #[cfg(feature = "telegram")]
    MarkFolderRead(Vec<EntityId>),
    /// Presence tracker: start/stop watching a person (None only asks), answered with the log.
    #[cfg(feature = "telegram")]
    Presence(EntityId, Option<bool>),
    /// What is known of these people, for the board; also starts or stops watching them (None only asks).
    #[cfg(feature = "telegram")]
    PersonLogs(Vec<EntityId>, Option<bool>),
    /// What at least two of these people share in the stored messages and member lists.
    #[cfg(feature = "telegram")]
    Intersections(Vec<EntityId>),
    /// What these people did since a time in ms.
    #[cfg(feature = "telegram")]
    Timeline(Vec<EntityId>, i64),
    /// Keeps a file from disk in the archive.
    #[cfg(feature = "telegram")]
    ArchiveFile(PathBuf),
    /// Keeps the media of a stored message in the archive, downloading it if needed.
    #[cfg(feature = "telegram")]
    ArchiveMedia(EntityId),
    /// Reads a file of the archive by its blob.
    #[cfg(feature = "telegram")]
    ArchiveRead(String),
    #[cfg(feature = "telegram")]
    Vacuum,
    #[cfg(feature = "telegram")]
    ArchiveSize,
    #[cfg(feature = "telegram")]
    /// Mutes until a unix time: 0 unmutes, `i32::MAX` is forever.
    MuteChat(EntityId, i32),
    #[cfg(feature = "telegram")]
    ArchiveChat(EntityId, bool),
}

/// All of one person that Napas has kept: nothing here is asked from the network.
#[cfg(feature = "telegram")]
pub(crate) struct PersonLog {
    pub(crate) user: EntityId,
    pub(crate) watched: bool,
    /// The last 90 days.
    pub(crate) spans: Vec<napas_core::storage::OnlineSpan>,
    /// Profile changes and typing, up to 90 days, oldest first.
    pub(crate) events: Vec<napas_core::storage::LoggedEvent>,
}

/// A file the archive has just taken in.
#[cfg(feature = "telegram")]
pub(crate) struct ArchivedFile {
    /// The message it belongs to; `None` for a file from disk.
    pub(crate) message: Option<EntityId>,
    pub(crate) name: String,
    pub(crate) size: u64,
    pub(crate) image: bool,
    pub(crate) blob: String,
    /// The Telegram account whose archive holds it.
    pub(crate) account: String,
}

pub enum Response {
    /// Unread chats of the service that is not open, for the home page.
    #[cfg(feature = "telegram")]
    Unread(Vec<Unread>),
    Cache(ChatResult<u64>),
    ModuleStatus(String),
    #[cfg(feature = "telegram")]
    /// `(due, chat, message, text)`; it stays stored until `Request::ReminderShown`.
    Reminder(i64, EntityId, EntityId, String),
    /// Every stored reminder as (due in ms, chat, message, text), soonest first.
    #[cfg(feature = "telegram")]
    Reminders(Vec<(i64, EntityId, EntityId, String)>),
    /// Messages Telegram says are deleted, stored here or not, whichever service is open.
    #[cfg(feature = "telegram")]
    Deleted(Vec<EntityId>),
    Ready(Box<StateSnapshot>),
    Opened(
        u64,
        Option<EntityId>,
        ChatResult<(Vec<ChatMessage>, ReadState)>,
    ),
    #[cfg(feature = "telegram")]
    HistorySynced(u64),
    #[cfg(feature = "telegram")]
    OlderHistory(u64, EntityId, ChatResult<(Vec<ChatMessage>, bool)>),
    #[cfg(feature = "telegram")]
    Pinned(u64, EntityId, Option<ChatMessage>),
    #[cfg(feature = "telegram")]
    ReactionsChanged(EntityId, EntityId, Vec<MessageReaction>),
    #[cfg(feature = "telegram")]
    ReactionToggled(EntityId, EntityId, ChatResult<Vec<MessageReaction>>),
    Search(u64, ChatResult<Vec<MessageHit>>),
    MessageEdits(u64, ChatResult<Vec<(i64, String)>>),
    Saved(EntityId, EntityId, ChatResult<Option<ChatMessage>>),
    /// An incoming message for a notification or a read receipt after drawing.
    #[cfg(feature = "telegram")]
    Incoming(ChatMessage),
    /// Percent of an outgoing message's files uploaded, at most every 100 ms.
    #[cfg(feature = "telegram")]
    UploadProgress(EntityId, u8),
    Typing(EntityId, EntityId, bool),
    Status(String),
    #[cfg(any(feature = "discord-login", feature = "telegram"))]
    Users(Vec<UnifiedUser>),
    #[cfg(feature = "telegram")]
    Telegram(Box<Response>),
    #[cfg(feature = "telegram")]
    TelegramLogin(TelegramLogin),
    #[cfg(feature = "telegram")]
    EditText(EntityId, EntityId, ChatResult<String>),
    #[cfg(feature = "telegram")]
    DialogRemoved(EntityId),
    #[cfg(any(feature = "telegram", feature = "discord-login"))]
    Read(ReadState),
    #[cfg(feature = "telegram")]
    DialogPhoto(
        u64,
        EntityId,
        Option<makepad_widgets::image_cache::ImageBuffer>,
    ),
    #[cfg(feature = "telegram")]
    Translation(u64, ChatResult<String>),
    #[cfg(feature = "telegram")]
    ReplyOriginal(u64, EntityId, Option<napas_core::model::UnifiedMessage>),
    #[cfg(feature = "telegram")]
    PostPreview(u64, EntityId, Option<i64>, Option<DecodedPostPreview>),
    #[cfg(feature = "telegram")]
    FullPhoto(u64, ChatResult<makepad_widgets::image_cache::ImageBuffer>),
    /// The file of a video opened in the Lightbox.
    #[cfg(feature = "telegram")]
    Video(u64, ChatResult<Vec<u8>>),
    /// Every stored draft of the account; empty bodies are cleared drafts.
    #[cfg(feature = "telegram")]
    Drafts(Vec<napas_core::storage::Draft>),
    /// This draft text was not stored at all (full queue, disk error): chat, text, why.
    #[cfg(feature = "telegram")]
    DraftUnsaved(EntityId, String, String),
    /// A forum's topics could not be listed: the forum and why.
    #[cfg(feature = "telegram")]
    ForumTopicsFailed(EntityId, String),
    /// A topic was opened by this account and is listed now.
    #[cfg(feature = "telegram")]
    TopicCreated(EntityId),
    /// A post's comment thread, listed and ready to open.
    #[cfg(feature = "telegram")]
    CommentsOpened(EntityId, EntityId),
    /// A chat's profile card, or why it could not be loaded.
    #[cfg(feature = "telegram")]
    Profile(EntityId, Result<Box<napas_telegram::ProfileCard>, String>),
    /// Whether the person is watched and their online sessions in the last 14 days.
    #[cfg(feature = "telegram")]
    Presence(EntityId, bool, Vec<napas_core::storage::OnlineSpan>),
    /// Also when Napas itself was closed or offline in the last 90 days.
    #[cfg(feature = "telegram")]
    PersonLogs(ChatResult<(Vec<PersonLog>, Vec<napas_core::storage::OnlineSpan>)>),
    #[cfg(feature = "telegram")]
    Intersections(ChatResult<Vec<napas_core::storage::Meeting>>),
    #[cfg(feature = "telegram")]
    Timeline(ChatResult<Vec<(EntityId, Vec<napas_core::storage::TimelineEvent>)>>),
    #[cfg(feature = "telegram")]
    Archived(ChatResult<ArchivedFile>),
    #[cfg(feature = "telegram")]
    ArchiveRead(String, ChatResult<Vec<u8>>),
    #[cfg(feature = "telegram")]
    Vacuumed(ChatResult<()>),
    #[cfg(feature = "telegram")]
    ArchiveSize(ChatResult<u64>),
    /// The log noticed a new name, @username, bio or photo of this person.
    #[cfg(feature = "telegram")]
    PersonChanged(EntityId),
    /// The id of the signed-in account, each time Telegram goes live.
    #[cfg(feature = "telegram")]
    TelegramAccount(String),
    /// Profile photos of a chat, newest first, for the profile header.
    #[cfg(feature = "telegram")]
    ProfilePhotos(EntityId, Vec<makepad_widgets::image_cache::ImageBuffer>),
    /// The own profile after `Load`, `None` after a saved change, or the error.
    #[cfg(feature = "telegram")]
    OwnProfile(Result<Option<napas_telegram::OwnProfile>, String>),
    #[cfg(feature = "telegram")]
    Contacts(Result<Vec<napas_telegram::Contact>, String>),
    /// A person was added to (`true`) or removed from the contacts.
    #[cfg(feature = "telegram")]
    ContactSet(EntityId, bool),
    /// A contact's chat is listed and can be opened.
    #[cfg(feature = "telegram")]
    ContactOpened(EntityId),
    #[cfg(feature = "telegram")]
    Sessions(Result<Vec<napas_telegram::AccountSession>, String>),
    #[cfg(feature = "telegram")]
    SessionEnded(i64),
    #[cfg(feature = "telegram")]
    AccountSettings(Result<AccountSettings, String>),
    #[cfg(feature = "telegram")]
    /// The bot's results and their decoded previews, in the same order.
    InlineResults(u64, Result<(napas_telegram::InlineResults, Vec<Option<makepad_widgets::image_cache::ImageBuffer>>), String>),
    #[cfg(feature = "telegram")]
    InlineSent(EntityId, Result<(), String>),
    #[cfg(feature = "telegram")]
    GlobalSearch(u64, Result<Vec<napas_telegram::GlobalPeer>, String>),
    /// Where a t.me link leads: the link and its target.
    #[cfg(feature = "telegram")]
    Link(String, ChatResult<napas_telegram::LinkTarget>),
    /// The new chat and how many people could not be added.
    #[cfg(feature = "telegram")]
    ChatCreated(ChatResult<(napas_core::model::UnifiedChannel, usize)>),
    #[cfg(feature = "telegram")]
    Forwarded(Box<Forwarded>),
    /// A recording Telegram refused, back to the composer of its chat as an attachment:
    /// kept in RAM only, so the vault never sees it written in the clear.
    #[cfg(feature = "telegram")]
    Unsent(EntityId, MediaDraft),
    /// Decoded voice note samples at 48 kHz.
    #[cfg(feature = "telegram")]
    Voice(EntityId, ChatResult<std::sync::Arc<[f32]>>),
    #[cfg(feature = "telegram")]
    Gallery(u64, ChatResult<napas_telegram::GalleryPage>),
    #[cfg(feature = "telegram")]
    StoryFeed(ChatResult<Vec<napas_telegram::StoryPeer>>),
    #[cfg(feature = "telegram")]
    StoriesChanged,
    /// Whose stories, the stories and the first unseen one.
    #[cfg(feature = "telegram")]
    PeerStories(EntityId, ChatResult<(Vec<napas_telegram::Story>, usize)>),
    #[cfg(feature = "telegram")]
    Suggested(String, ChatResult<Vec<napas_telegram::PackSticker>>),
    #[cfg(feature = "telegram")]
    InstalledStickers(
        ChatResult<std::collections::HashMap<String, Vec<napas_telegram::PackSticker>>>,
    ),
    #[cfg(feature = "telegram")]
    StickerPacks(u64, ChatResult<Vec<napas_telegram::StickerPack>>),
    #[cfg(feature = "telegram")]
    PackStickers(u64, ChatResult<Vec<napas_telegram::PackSticker>>),
    #[cfg(feature = "telegram")]
    PackPreview(u64, i64, Option<makepad_widgets::image_cache::ImageBuffer>),
    /// Asked ids with their decoded picture; `None` keeps the fallback emoji.
    #[cfg(feature = "telegram")]
    /// A contact or session change Telegram refused.
    AccountFailed(String),
    #[cfg(feature = "telegram")]
    VoteFailed(String),
    #[cfg(feature = "telegram")]
    CustomEmoji(Vec<(i64, Option<makepad_widgets::image_cache::ImageBuffer>)>),
    #[cfg(feature = "telegram")]
    TelegramMediaReset,
    #[cfg(feature = "telegram")]
    TelegramConnecting(bool),
    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    FileSaved(EntityId, ChatResult<PathBuf>),
    #[cfg(feature = "telegram")]
    DialogPreview(EntityId, Option<napas_core::model::UnifiedMessage>),
    #[cfg(any(feature = "telegram", feature = "discord-login"))]
    Dialogs(Box<StateSnapshot>),
    #[cfg(feature = "telegram")]
    DialogFilters(
        Vec<napas_telegram::DialogFolder>,
        std::collections::HashSet<EntityId>,
    ),
    #[cfg(feature = "telegram")]
    TelegramDialogStates(
        std::collections::HashMap<EntityId, napas_telegram::DialogState>,
        std::collections::HashMap<EntityId, napas_telegram::UserPresence>,
    ),
    #[cfg(feature = "telegram")]
    TelegramDialogChanged(EntityId, napas_telegram::DialogState),
    #[cfg(feature = "telegram")]
    TelegramPresence(EntityId, napas_telegram::UserPresence),
}

#[cfg(feature = "telegram")]
pub(super) struct DecodedPostPreview {
    pub image: Option<makepad_widgets::image_cache::ImageBuffer>,
    pub link: Option<napas_telegram::LinkPreview>,
    /// Why there is no sharp picture; `image` is then the blurred one or none.
    pub failed: Option<String>,
}

/// A chat with unread messages, for the home page.
#[derive(Clone, PartialEq)]
pub(crate) struct Unread {
    pub channel: EntityId,
    pub name: String,
    pub body: String,
    pub count: u32,
    pub at: i64,
    /// The chat's type and its own mute, sent by the Telegram worker: the UI has no dialogs then.
    #[cfg(feature = "telegram")]
    pub kind: napas_core::model::ChannelKind,
    #[cfg(feature = "telegram")]
    pub mute_until: Option<i32>,
}

/// Unread chats without topics: their forum counts them.
pub(crate) fn unread_chats(snapshot: &StateSnapshot) -> Vec<Unread> {
    snapshot
        .read_states
        .iter()
        .filter_map(|read| {
            let count = read.unread_count.unwrap_or(0).max(read.mention_count);
            #[cfg(feature = "telegram")]
            if read.channel.service.0 == "telegram" && napas_telegram::split_topic(&read.channel).is_some() {
                return None;
            }
            let channel = snapshot.channels.iter().find(|channel| count > 0 && channel.id == read.channel)?;
            let last = snapshot
                .recent_messages
                .iter()
                .filter(|message| message.channel == channel.id)
                .max_by_key(|message| message.sent_at_unix_ms);
            Some(Unread {
                channel: channel.id.clone(),
                name: channel.name.clone(),
                body: last.map(|message| message.body.clone()).unwrap_or_default(),
                count,
                at: last.map_or(0, |message| message.sent_at_unix_ms),
                #[cfg(feature = "telegram")]
                kind: channel.kind.clone(),
                #[cfg(feature = "telegram")]
                mute_until: None,
            })
        })
        .collect()
}

pub(super) fn modules(profile: &Path) -> [bool; 2] {
    let path = profile.join("disabled-modules");
    let disabled = match fs::read(&path).and_then(|bytes| napas_core::vault::unseal(&path, bytes)) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        // Unknown settings: nothing connects on its own until they can be read again.
        Err(_) => return [false; 2],
    };
    ["discord", "telegram"].map(|name| !disabled.lines().any(|line| line == name))
}

/// Starts the worker for one Persona's folder.
pub fn start(
    output: ToUISender<Response>,
    profile: PathBuf,
    passport: Passport,
    enabled: [bool; 2],
) -> SyncSender<Request> {
    let (send, thread) = start_worker(output, profile, passport, enabled);
    *PREVIOUS.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(thread);
    send
}

#[cfg(feature = "telegram")]
pub(crate) use telegram::hand_back;

/// Gives the worker whose queue was just dropped a moment to store what it was sent.
#[cfg(windows)]
pub(super) fn wait_stopped(limit: std::time::Duration) {
    let Some(thread) = PREVIOUS.lock().unwrap_or_else(|poison| poison.into_inner()).take() else { return };
    let start = std::time::Instant::now();
    while !thread.is_finished() && start.elapsed() < limit {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// The last started worker. A restart drops its queue and the next worker joins it before
/// opening anything, so the old Telegram connection has released the profile lock.
static PREVIOUS: std::sync::Mutex<Option<JoinHandle<()>>> = std::sync::Mutex::new(None);

#[cfg(all(test, windows, feature = "fixture-preview"))]
pub(super) fn start_at(
    output: ToUISender<Response>,
    profile: PathBuf,
) -> (SyncSender<Request>, JoinHandle<()>) {
    start_worker(output, profile, Passport::default(), [true; 2])
}

fn start_worker(
    output: ToUISender<Response>,
    profile: PathBuf,
    #[cfg_attr(not(feature = "telegram"), allow(unused_variables))] passport: Passport,
    mut enabled: [bool; 2],
) -> (SyncSender<Request>, JoinHandle<()>) {
    let (send, recv) = mpsc::sync_channel(32);
    let previous = PREVIOUS.lock().unwrap_or_else(|poison| poison.into_inner()).take();
    let worker = std::thread::spawn(move || {
        if let Some(previous) = previous {
            let _ = previous.join();
        }
        let bus = EventBus::new(NonZeroUsize::new(32).unwrap());
        let mut events = bus.subscribe();
        let open_local = || match LocalSession::open(&profile, seed(), bus.clone()) {
            Ok(session) => Some(session),
            Err(error) => {
                let _ = output.send(Response::Status(error.to_string()));
                None
            }
        };
        let mut local = enabled[0].then(open_local).flatten();
        if let Some(local) = &local {
            let _ = output.send(Response::Ready(Box::new(local.state().clone())));
        }
        let mut last_warning = None;
        #[cfg(feature = "discord-login")]
        let mut live: Option<network::Live> = None;
        #[cfg(feature = "telegram")]
        let mut active = Service::Discord;
        #[cfg(feature = "telegram")]
        let mut tg =
            (enabled[1] && profile.join("telegram/telegram.session").is_file()).then(|| {
                let worker = telegram::start(profile.join("telegram"), passport.clone(), output.clone());
                worker.send(telegram::Command::WarmUp);
                worker
            });
        // What the home page last got about Discord while Telegram is open, and when that was checked.
        #[cfg(all(feature = "telegram", feature = "discord-login"))]
        let mut away: (Option<Vec<Unread>>, Option<std::time::Instant>) = (None, None);
        loop {
            #[cfg(feature = "discord-login")]
            let request = if let Some(live) = &mut live {
                live.drain(&output);
                #[cfg(feature = "telegram")]
                if active == Service::Discord {
                    away = (None, None);
                } else if away.1.is_none_or(|checked| checked.elapsed() >= telegram::WAKE_POLL) {
                    away.1 = Some(std::time::Instant::now());
                    let unread = unread_chats(live.cache.state());
                    if away.0.as_ref() != Some(&unread) {
                        away.0 = Some(unread.clone());
                        let _ = output.send(Response::Unread(unread));
                    }
                }
                match recv.recv_timeout(std::time::Duration::from_millis(20)) {
                    Ok(request) => request,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            } else if let Ok(request) = recv.recv() {
                request
            } else {
                break;
            };
            #[cfg(not(feature = "discord-login"))]
            let Ok(request) = recv.recv() else { break };

            let request = match request {
                Request::Cache(clear) => {
                    // One owner per store: the live Telegram worker stops (and joins) before its
                    // database and media are cleared, then starts again on the clean cache.
                    #[cfg(feature = "telegram")]
                    let restart = clear && tg.take().is_some_and(|worker| {
                        worker.shutdown();
                        true
                    });
                    // The live Discord store keeps its connection: it clears itself, the scan skips it.
                    #[cfg(feature = "discord-login")]
                    let owned: ChatResult<Option<PathBuf>> = match live.as_mut().filter(|_| clear) {
                        Some(live) => live.cache.clear_remote_cache().map(|()| Some(live.path.clone())).map_err(Into::into),
                        None => Ok(None),
                    };
                    #[cfg(not(feature = "discord-login"))]
                    let owned: ChatResult<Option<PathBuf>> = Ok(None);
                    // A failure here must not skip the Telegram restart below.
                    let _ = output.send(Response::Cache(match owned {
                        Ok(owned) => disk_cache(&profile, clear, owned.as_deref()),
                        Err(error) => Err(error),
                    }));
                    #[cfg(feature = "telegram")]
                    if restart {
                        let worker = telegram::start(profile.join("telegram"), passport.clone(), output.clone());
                        worker.send(telegram::Command::WarmUp);
                        if active == Service::Telegram {
                            worker.send(telegram::Command::Activate);
                        }
                        tg = Some(worker);
                    }
                    continue;
                }
                Request::SetModule(service, on) => {
                    enabled[service.index()] = on;
                    let disabled: String = ["discord", "telegram"]
                        .into_iter()
                        .zip(enabled)
                        .filter(|(_, on)| !on)
                        .map(|(name, _)| format!("{name}\n"))
                        .collect();
                    // Sealed: which services a Persona uses is itself worth hiding.
                    let (temporary, path) = (profile.join("disabled-modules.tmp"), profile.join("disabled-modules"));
                    if let Err(error) = fs::create_dir_all(&profile)
                        .and_then(|()| napas_core::vault::seal(&path, disabled.as_bytes()))
                        .and_then(|sealed| fs::write(&temporary, sealed))
                        .and_then(|()| fs::rename(&temporary, &path))
                    {
                        let _ = output.send(Response::ModuleStatus(format!(
                            "Не удалось сохранить настройки модулей: {error}"
                        )));
                    }
                    match service {
                        Service::Discord => {
                            if !on {
                                local = None;
                                #[cfg(feature = "discord-login")]
                                {
                                    live = None;
                                }
                            } else if local.is_none() {
                                local = open_local();
                                if let Some(local) = &local {
                                    let _ = output
                                        .send(Response::Ready(Box::new(local.state().clone())));
                                }
                            }
                        }
                        #[cfg(feature = "telegram")]
                        Service::Telegram if !on => {
                            if let Some(worker) = tg.take() {
                                worker.shutdown();
                            }
                        }
                        #[cfg(feature = "telegram")]
                        Service::Telegram => {}
                    }
                    continue;
                }
                request => request,
            };
            #[cfg(feature = "telegram")]
            let request = match request {
                Request::Select(Service::Telegram) if enabled[1] => {
                    active = Service::Telegram;
                    #[cfg(feature = "discord-login")]
                    if let Some(live) = &mut live {
                        live.left();
                    }
                    if tg.as_ref().is_some_and(telegram::Worker::is_closed) {
                        tg = None;
                    }
                    tg.get_or_insert_with(|| {
                        telegram::start(profile.join("telegram"), passport.clone(), output.clone())
                    })
                    .send(telegram::Command::Activate);
                    continue;
                }
                Request::Select(Service::Discord) if enabled[0] => {
                    active = Service::Discord;
                    if let Some(worker) = &tg {
                        worker.send(telegram::Command::Deactivate);
                    }
                    let Some(local) = &local else { continue };
                    #[cfg(feature = "discord-login")]
                    let snapshot = live
                        .as_ref()
                        .map_or_else(|| local.state(), |live| live.cache.state());
                    #[cfg(not(feature = "discord-login"))]
                    let snapshot = local.state();
                    if output
                        .send(Response::Ready(Box::new(snapshot.clone())))
                        .is_err()
                    {
                        break;
                    }
                    continue;
                }
                Request::Select(_) => continue,
                // Whichever service is open: these belong to the Telegram store.
                request @ (Request::ReminderShown(..)
                | Request::PersonLogs(..)
                | Request::Intersections(..)
                | Request::Timeline(..)
                | Request::ArchiveFile(..)
                | Request::ArchiveMedia(..)
                | Request::ArchiveRead(..)
                | Request::Vacuum
                | Request::ArchiveSize
                | Request::DialogPhoto(..)) => {
                    match &tg {
                        Some(worker) => worker.send_chat(request),
                        None => telegram::refuse(request, &output),
                    }
                    continue;
                }
                Request::Telegram(command) if active == Service::Telegram && enabled[1] => {
                    if tg.as_ref().is_some_and(telegram::Worker::is_closed) {
                        tg = Some(telegram::start(profile.join("telegram"), passport.clone(), output.clone()));
                    }
                    if let Some(worker) = &tg {
                        worker.send(telegram::Command::Login(command));
                    }
                    continue;
                }
                Request::Telegram(_) => continue,
                #[cfg(not(target_os = "android"))]
                Request::DownloadFile(..) if active != Service::Telegram => continue,
                // Must match the Telegram-only arms that the local session treats as
                // unreachable: a request raced by a service switch is dropped, not a panic.
                Request::EditText(..)
                | Request::Voice(..)
                | Request::SendVoice(..)
                | Request::SendRound(..)
                | Request::Translate(..)
                | Request::OpenLink(..)
                | Request::JoinLink(..)
                | Request::CreateChat(..)
                | Request::Remind(..)
                | Request::SaveDraft(..)
                | Request::ForumTopics(..)
                | Request::CreateTopic(..)
                | Request::OpenComments(..)
                | Request::Profile(_)
                | Request::StoryFeed
                | Request::PeerStories(_)
                | Request::OwnProfile(_)
                | Request::Account(_)
                | Request::AccountSettings(_)
                | Request::Vote(..)
                | Request::BotButton(..)
                | Request::InlineQuery(..)
                | Request::SendInline(..)
                | Request::SearchGlobal(..)
                | Request::Moderate(..)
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
                | Request::Quiet(..)
                | Request::NextPin(..)
                | Request::SendMedia(..)
                | Request::CancelUpload(_)
                | Request::FullPhoto(..)
                | Request::Video(..) | Request::Story(..)
                | Request::MuteChat(..)
                | Request::ClearMentions(..)
                | Request::MarkRead(..)
                | Request::ReadThrough(..)
                | Request::MarkUnread(..)
                | Request::MarkFolderRead(..)
                | Request::Presence(..)
                | Request::UnpinAll(..)
                | Request::DeleteDialog(..)
                | Request::ClearHistory(..)
                | Request::PinDialog(..)
                | Request::SwapFolders(..)
                | Request::EditFolder(..)
                | Request::Schedule(..)
                | Request::ArchiveChat(..)
                    if active != Service::Telegram =>
                {
                    continue;
                }
                request => request,
            };
            #[cfg(feature = "discord-login")]
            let request = match request {
                Request::Session(connection) => {
                    let Some(local) = &local else { continue };
                    live = None;
                    last_warning = None;
                    #[cfg(feature = "telegram")]
                    if active == Service::Telegram {
                        away = (None, None);
                        let _ = output.send(Response::Unread(Vec::new()));
                    }
                    if let Some(connection) = connection {
                        let (client, ready) = *connection;
                        match network::Live::open(&profile, client, ready, bus.clone()) {
                            Ok(connected) => live = Some(connected),
                            Err(error) => {
                                let _ = output.send(Response::Status(error));
                            }
                        }
                    }
                    let state = live
                        .as_ref()
                        .map_or_else(|| local.state(), |live| live.cache.state());
                    if output
                        .send(Response::Ready(Box::new(state.clone())))
                        .is_err()
                    {
                        break;
                    }
                    continue;
                }
                request => request,
            };
            #[cfg(feature = "telegram")]
            if active == Service::Telegram {
                if let Some(worker) = &tg {
                    worker.send_chat(request);
                } else if let Request::MessageEdits(number, _) = request {
                    let _ = output.send(Response::MessageEdits(number, Err("Telegram не подключён".into())));
                }
                continue;
            }
            let Some(local) = &mut local else {
                if let Request::MessageEdits(number, _) = request {
                    let _ = output.send(Response::MessageEdits(number, Err("Discord не подключён".into())));
                }
                continue;
            };
            #[cfg(feature = "discord-login")]
            let request = match &mut live {
                Some(live) => {
                    if live.request(request, &output).is_err() {
                        break;
                    }
                    continue;
                }
                None => request,
            };
            let response = match request {
                Request::SetModule(..) | Request::Cache(_) => unreachable!(),
                #[cfg(feature = "discord-login")]
                Request::Session(_) => unreachable!(),
                #[cfg(all(feature = "telegram", not(target_os = "android")))]
                Request::DownloadFile(..) => unreachable!(),
                #[cfg(feature = "telegram")]
                Request::Select(_)
                | Request::Telegram(_)
                | Request::EditText(..)
                | Request::Voice(..)
                | Request::SendVoice(..)
                | Request::SendRound(..)
                | Request::DialogPhoto(..)
                | Request::Translate(..)
                | Request::OpenLink(..)
                | Request::JoinLink(..)
                | Request::ReminderShown(..)
                | Request::CreateChat(..)
                | Request::Remind(..)
                | Request::SaveDraft(..)
                | Request::ForumTopics(..)
                | Request::CreateTopic(..)
                | Request::OpenComments(..)
                | Request::Profile(_)
                | Request::StoryFeed
                | Request::PeerStories(_)
                | Request::OwnProfile(_)
                | Request::Account(_)
                | Request::AccountSettings(_)
                | Request::Vote(..)
                | Request::BotButton(..)
                | Request::InlineQuery(..)
                | Request::SendInline(..)
                | Request::SearchGlobal(..)
                | Request::Moderate(..)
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
                | Request::Quiet(..)
                | Request::NextPin(..)
                | Request::SendMedia(..)
                | Request::CancelUpload(_)
                | Request::FullPhoto(..)
                | Request::Video(..) | Request::Story(..)
                | Request::MuteChat(..)
                | Request::ClearMentions(..)
                | Request::MarkRead(..)
                | Request::ReadThrough(..)
                | Request::MarkUnread(..)
                | Request::MarkFolderRead(..)
                | Request::Presence(..)
                | Request::PersonLogs(..)
                | Request::Intersections(..)
                | Request::Timeline(..)
                | Request::ArchiveFile(..)
                | Request::ArchiveMedia(..)
                | Request::ArchiveRead(..)
                | Request::Vacuum
                | Request::ArchiveSize
                | Request::UnpinAll(..)
                | Request::DeleteDialog(..)
                | Request::ClearHistory(..)
                | Request::PinDialog(..)
                | Request::SwapFolders(..)
                | Request::EditFolder(..)
                | Request::Schedule(..)
                | Request::ArchiveChat(..) => unreachable!(),
                Request::Open(revision, channel, anchor, mark_read) => {
                    let result = local
                        .open_channel(&channel, anchor.as_ref(), mark_read)
                        .map_err(Into::into);
                    Some(Response::Opened(revision, anchor, result))
                }
                Request::Search(revision, query, scope) => {
                    debug_assert!(scope.is_none(), "scoped search belongs to Telegram");
                    Some(Response::Search(
                        revision,
                        local.search(&query).map_err(Into::into),
                    ))
                }
                Request::MessageEdits(revision, id) => Some(Response::MessageEdits(
                    revision,
                    local.message_edits(&id).map_err(Into::into),
                )),
                Request::Send(row) => {
                    let (id, channel) = (row.message.id.clone(), row.message.channel.clone());
                    Some(Response::Saved(
                        id,
                        channel,
                        local.send(row).map(Some).map_err(Into::into),
                    ))
                }
                Request::Edit(id, channel, body) => {
                    let result = local.edit(&id, &body).map(Some).map_err(Into::into);
                    Some(Response::Saved(id, channel, result))
                }
                Request::Delete(id, channel) => {
                    let result = local.delete(&id).map(|()| None).map_err(Into::into);
                    Some(Response::Saved(id, channel, result))
                }
                Request::Typing(channel, active) => {
                    local.typing(channel, active);
                    None
                }
            };
            if response.is_some_and(|response| output.send(response).is_err()) {
                break;
            }
            while let Ok(event) = events.try_recv() {
                if let NapasEvent::Typing {
                    channel,
                    user,
                    active,
                } = event
                    && output
                        .send(Response::Typing(channel, user, active))
                        .is_err()
                {
                    return;
                }
            }
            if last_warning != local.cache_warning {
                last_warning = local.cache_warning.clone();
                if let Some(warning) = &last_warning {
                    let _ = output.send(Response::Status(warning.clone()));
                }
            }
        }
    });
    (send, worker)
}

/// The profile root: vault, Persona list and app-wide settings. Each Persona's data lives in
/// `napas_core::personas::Registry::directory(root, id)`.
pub(crate) fn profile() -> PathBuf {
    // Tests never touch the real profile: each test thread gets its own folder, gone when it ends.
    #[cfg(test)]
    {
        thread_local!(static PROFILE: tempfile::TempDir = tempfile::tempdir().unwrap());
        PROFILE.with(|dir| dir.path().join("local-chat"))
    }
    #[cfg(not(test))]
    match std::env::var_os("NAPAS_PROFILE_DIR") {
        Some(directory) => directory.into(),
        None => base_dir().join("Napas Client").join("local-chat"),
    }
}

/// Per-user app data: never `%TEMP%`, which other tools clean and other users may read.
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn base_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_DATA_HOME"))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share")))
        .or_else(|| std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join("AppData").join("Local")));
    base.expect("no LOCALAPPDATA, XDG_DATA_HOME or HOME: nowhere private to keep the profile")
}

fn disk_cache(profile: &Path, clear: bool, owned: Option<&Path>) -> ChatResult<u64> {
    let mut directories = Vec::new();
    let mut accounts = vec![profile.join("accounts"), profile.join("telegram/accounts")];
    while let Some(directory) = accounts.pop() {
        if directory.join("messages.sqlite3").is_file() {
            directories.push(directory);
            continue;
        }
        for entry in read_cache_dir(&directory)?.into_iter().flatten() {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                accounts.push(entry.path());
            }
        }
    }
    let mut size = 0;
    for directory in &directories {
        if clear && owned != Some(directory.as_path()) {
            StorageEngine::open(directory, 64 * 1024 * 1024)?.clear_remote_cache()?;
        }
        for name in [
            "state.rkyv",
            "messages.sqlite3",
            "messages.sqlite3-wal",
            "messages.sqlite3-shm",
        ] {
            if let Ok(metadata) = fs::metadata(directory.join(name)) {
                size += metadata.len();
            }
        }
    }
    let media = directories.iter().map(|directory| directory.join("media"));
    // `map`: tiles of the map in the location form.
    for directory in media.chain([profile.join("media"), profile.join("map")]) {
        for entry in read_cache_dir(&directory)?
            .into_iter()
            .flatten()
        {
            let entry = entry?;
            let filename = entry.file_name();
            let Some(key) = filename
                .to_str()
                .and_then(|name| name.strip_suffix(".media"))
            else {
                continue;
            };
            if entry.file_type()?.is_file()
                && key.len() == 32
                && key.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                if clear {
                    match fs::remove_file(entry.path()) {
                        Ok(()) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => return Err(error.into()),
                    }
                } else if let Ok(metadata) = entry.metadata() {
                    size += metadata.len();
                }
            }
        }
    }
    Ok(size)
}

fn read_cache_dir(directory: &Path) -> std::io::Result<Option<fs::ReadDir>> {
    match fs::read_dir(directory) {
        Ok(entries) => Ok(Some(entries)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn seed() -> StateSnapshot {
    #[cfg(feature = "fixture-preview")]
    {
        let bytes = include_bytes!("../../../services/napas-discord/tests/sample_ready.json");
        let napas_discord::GatewayEvent::Ready { data, .. } =
            napas_discord::decode_gateway(bytes).expect("valid Discord preview fixture")
        else {
            panic!("expected Discord READY fixture");
        };
        data.to_snapshot()
    }
    #[cfg(not(feature = "fixture-preview"))]
    {
        use napas_core::model::{ServiceId, UnifiedUser};
        StateSnapshot {
            users: vec![UnifiedUser {
                id: EntityId {
                    service: ServiceId("discord".into()),
                    remote: "local".into(),
                },
                display_name: "Local".into(),
                avatar_url: None,
            }],
            ..StateSnapshot::default()
        }
    }
}

#[cfg(all(test, feature = "telegram"))]
#[test]
fn pasted_files_join_one_album_of_at_most_ten() {
    let file = |name: &str, photo: bool| MediaDraft {
        extra: vec![],
        size_bytes: 5,
        source: napas_telegram::MediaSource::Bytes(vec![0; 5].into()),
        filename: name.into(),
        as_photo: photo,
        can_send_as_photo: photo,
    };
    let mut album = file("a.png", true);
    assert!(album.append(file("b.png", true)).is_ok());
    assert_eq!(
        (album.len(), album.size_bytes, album.as_photo),
        (2, 10, true)
    );
    assert!(album.append(file("c.zip", false)).is_ok());
    assert!(!album.as_photo && !album.can_send_as_photo);
    assert_eq!(album.extra[1].1, "c.zip");
    for i in 3..MAX_ALBUM {
        assert!(album.append(file(&format!("{i}.png"), true)).is_ok());
    }
    assert_eq!(album.len(), MAX_ALBUM);
    assert!(album.append(file("11.png", true)).is_err());
}

#[cfg(all(test, feature = "fixture-preview"))]
mod tests {
    use super::*;

    #[test]
    fn clearing_disk_cache_preserves_local_messages_and_session_data() {
        let directory = tempfile::tempdir().unwrap();
        let profile = directory.path();
        let mut local = StorageEngine::open(profile, 1024).unwrap();
        let remote_path = profile.join("accounts/endpoint/123");
        let mut remote = StorageEngine::open(&remote_path, 1024).unwrap();
        let message = seed().recent_messages.remove(0);
        for store in [&mut local, &mut remote] {
            store.upsert_message(&message).unwrap();
            store.media().put(1, b"download").unwrap();
        }
        let session_path = profile.join("telegram/telegram.session");
        fs::create_dir_all(session_path.parent().unwrap()).unwrap();
        fs::write(&session_path, b"session data").unwrap();
        let before = disk_cache(profile, false, None).unwrap();
        let after = disk_cache(profile, true, None).unwrap();
        assert!(after < before);
        assert!(remote.chat_message(&message.id).unwrap().is_none());
        assert!(local.chat_message(&message.id).unwrap().is_some());
        assert!(local.media().get(1).unwrap().is_none());
        assert!(remote.media().get(1).unwrap().is_none());
        assert_eq!(fs::read(session_path).unwrap(), b"session data");
    }

    #[cfg(feature = "telegram")]
    #[test]
    fn telegram_request_raced_by_a_service_switch_keeps_the_worker_alive() {
        let directory = tempfile::tempdir().unwrap();
        let incoming = makepad_widgets::ToUIReceiver::<Response>::default();
        let (requests, worker) =
            start_worker(incoming.sender(), directory.path().into(), Passport::default(), [true, false]);
        let channel = seed().channels[0].id.clone();
        requests
            .send(Request::EditText(channel.clone(), channel))
            .unwrap();
        requests
            .send(Request::Search(7, "Napas".into(), None))
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            assert!(
                std::time::Instant::now() < deadline,
                "worker stopped answering"
            );
            match incoming.try_recv() {
                Ok(Response::Search(7, _)) => break,
                Ok(_) => {}
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
            }
        }
        drop(requests);
        worker.join().expect("chat worker panicked");
    }
}

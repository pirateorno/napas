use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

use grammers_client::{
    Client, InvocationError,
    client::UpdateStream,
    media::{Downloadable, Media, Photo, PhotoSize},
    message::{InputMessage, Message},
    peer::{Peer, User},
    tl,
    update::Update,
};
use grammers_session::{
    Session,
    types::{PeerId, PeerKind, PeerRef},
};
use napas_core::model::{
    ChatMessage, EntityId, MessageReaction, StateSnapshot, UnifiedChannel, UnifiedUser,
};
use tokio::{
    sync::{broadcast, oneshot},
    task::JoinHandle,
};

use crate::{
    DialogChange, DialogState, Result, TelegramError, UserPresence,
    convert::{
        GENERAL_TOPIC, dialog_model, in_topic, message_id, message_model, message_reactions,
        parse_dialog, parse_message, parse_peer, peer_channel, peer_id, reaction_models,
        reply_target, topic_of, user_model,
    },
    dialog_state::saved_channel,
    file_session::FileSession,
    session::Connection,
};

mod folders;
pub use folders::FolderEdit;
mod albums;
mod gallery;
pub use gallery::{GalleryPage, GalleryTab};
mod stickers;
mod create;
pub use create::NewChat;
mod polls;
pub use polls::PollDraft;
pub use stickers::{PackSticker, StickerPack};
mod drafts;
mod forum;
pub use forum::ForumTopic;
mod admin;
pub use admin::Moderation;
mod profile;
mod global_search;
mod account;
pub use account::{AccountSession, Contact};
pub use global_search::GlobalPeer;
pub use profile::{OwnProfile, ProfileCard, ProfileKind, ProfileMember, server_failure};
mod links;
mod inline;
pub use inline::{InlineItem, InlineResults, parse_inline};
pub(crate) use links::web_link;
pub use links::{LinkTarget, TelegramLink};
mod video;
pub(crate) use video::round_document;
pub use video::{MAX_VIDEO_BYTES, RoundVideo};
mod share;
pub use share::SharedMedia;
mod stories;
pub use stories::{Story, StoryPeer};
mod voice;
pub use voice::{MAX_VOICE_BYTES, VoiceNote};
mod privacy;
pub use privacy::{NotifyDefault, NotifyScope, PrivacyKey, PrivacyOption, PrivacyRule};
mod upload;
pub use upload::UploadProgress;

const EVENT_CAPACITY: usize = 256;
pub const MAX_PHOTO_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MediaSource {
    Path(PathBuf),
    Bytes(Arc<[u8]>),
}

/// A folder's explicit peers and candidates for its automatic rules.
#[derive(Clone, Debug)]
pub struct DialogFolder {
    pub shared: bool,
    pub id: i32,
    pub title: String,
    pub pinned: Vec<EntityId>,
    pub included: HashSet<EntityId>,
    pub matching: HashSet<EntityId>,
    pub exclude_read: bool,
}

pub struct TelegramDialogs {
    pub snapshot: StateSnapshot,
    /// A failed filter request leaves previously fetched folders in place.
    pub folders: Option<Vec<DialogFolder>>,
    pub bots: HashSet<EntityId>,
    pub states: HashMap<EntityId, DialogState>,
    pub presence: HashMap<EntityId, UserPresence>,
    /// @username (empty if none) of everyone there is a private chat with.
    pub usernames: HashMap<EntityId, String>,
    /// Cloud drafts; `None` when they could not be fetched.
    pub drafts: Option<Vec<napas_core::storage::Draft>>,
}

#[derive(Clone, Debug)]
pub struct TelegramMessage {
    pub chat: ChatMessage,
    pub author: Option<UnifiedUser>,
    /// The text in composer markers (`**bold**`, `__italic__`, ...), ready for editing.
    pub text: String,
    pub reactions_partial: bool,
    /// For a group message, the root of the reply thread it belongs to.
    pub thread: Option<i32>,
}

pub struct LinkPreview {
    pub url: String,
    pub site: String,
    pub title: String,
    pub description: String,
}

pub struct PostPreview {
    pub image: Option<Vec<u8>>,
    pub link: Option<LinkPreview>,
    /// Why `image` is only the blurred one from the message itself.
    pub failed: Option<String>,
}

#[derive(Clone, Debug)]
pub enum TelegramEvent {
    NewMessage(Arc<TelegramMessage>),
    MessageEdited(Arc<TelegramMessage>),
    MessageDeleted {
        /// Telegram omits the chat for private and basic group deletions.
        channel: Option<EntityId>,
        messages: Vec<EntityId>,
    },
    PinnedChanged(EntityId),
    DialogStateChanged(Vec<(EntityId, DialogChange)>),
    Typing {
        channel: EntityId,
        user: EntityId,
        active: bool,
    },
    /// This account read a chat elsewhere, up to `last_read`; `unread` messages remain.
    InboxRead {
        channel: EntityId,
        last_read: EntityId,
        unread: u32,
    },
    UserStatus(EntityId, UserPresence),
    /// A person renamed themselves or changed @username; both are empty if unset.
    UserName {
        user: EntityId,
        name: String,
        username: String,
    },
    ReactionsChanged {
        channel: EntityId,
        message: EntityId,
        reactions: Vec<MessageReaction>,
        partial: bool,
    },
    DialogsChanged,
    /// Someone posted a story, or stories were seen on another device.
    StoriesChanged,
    /// A chat's cloud draft changed on another device.
    Draft(napas_core::storage::Draft),
    UpdateStreamFailed(Arc<InvocationError>),
}

/// Dialogs that carry the manual «unread» mark, as far as this session knows.
type UnreadMarks = Arc<std::sync::Mutex<HashSet<EntityId>>>;

fn set_unread_mark(marks: &UnreadMarks, channel: EntityId, unread: bool) {
    if let Ok(mut marks) = marks.lock() {
        if unread {
            marks.insert(channel);
        } else {
            marks.remove(&channel);
        }
    }
}

/// Reading does not take the manual mark off; official clients send this too, and only when
/// the mark is there. The messages are read by now, so a failure only leaves the mark.
async fn clear_unread_mark(client: &Client, marks: &UnreadMarks, peer: PeerRef, channel: &EntityId) {
    if !marks.lock().is_ok_and(|marks| marks.contains(channel)) {
        return;
    }
    let cleared = client
        .invoke(&tl::functions::messages::MarkDialogUnread {
            unread: false,
            parent_peer: None,
            peer: tl::types::InputDialogPeer { peer: peer.into() }.into(),
        })
        .await;
    if let Ok(true) = cleared {
        set_unread_mark(marks, channel.clone(), false);
    }
}

/// An authorized client with a background update stream.
pub struct TelegramClient {
    history_thumbs: Arc<std::sync::Mutex<HistoryThumbs>>,
    client: Client,
    session: Arc<FileSession>,
    account: User,
    unread_marks: UnreadMarks,
    events: broadcast::WeakSender<TelegramEvent>,
    stop_updates: oneshot::Sender<()>,
    update_task: JoinHandle<Result<()>>,
}

// Short-lived download handles from the current account's history. Consume once,
// and fall back to a fresh message when the file reference has expired.
#[derive(Default)]
struct HistoryThumbs {
    entries: std::collections::VecDeque<(EntityId, EntityId, std::time::Instant, Thumbs)>,
}

/// The pictures of a photo or a file, and the server that holds them: a size alone does not know it.
#[derive(Default)]
struct Thumbs {
    sizes: Vec<PhotoSize>,
    dc: Option<i32>,
}

impl From<&Photo> for Thumbs {
    fn from(photo: &Photo) -> Self {
        Self { sizes: photo.thumbs(), dc: photo.dc_id() }
    }
}

impl From<&grammers_client::media::Document> for Thumbs {
    fn from(document: &grammers_client::media::Document) -> Self {
        Self { sizes: document.thumbs(), dc: document.dc_id() }
    }
}

struct Thumb<'a>(&'a PhotoSize, Option<i32>);

impl Downloadable for Thumb<'_> {
    fn to_raw_input_location(&self) -> Option<tl::enums::InputFileLocation> {
        self.0.to_raw_input_location()
    }
    fn to_data(&self) -> Option<Vec<u8>> {
        self.0.to_data()
    }
    fn size(&self) -> Option<usize> {
        Some(self.0.size())
    }
    fn dc_id(&self) -> Option<i32> {
        self.1
    }
}

impl HistoryThumbs {
    fn remember(&mut self, channel: &EntityId, id: &EntityId, media: Option<Media>) {
        self.entries.retain(|(c, m, _, _)| c != channel || m != id);
        let thumbs = match media {
            Some(Media::Photo(photo)) if photo_access(&photo, None) => Thumbs::from(&photo),
            Some(Media::Document(doc))
                if document_access(&doc, None)
                    && (doc.is_animated()
                        || doc.mime_type() == Some("image/gif")
                        || video::video_document(&doc)) =>
            {
                Thumbs::from(&doc)
            }
            _ => return,
        };
        if !thumbs.sizes.is_empty() {
            if self.entries.len() >= 128 {
                self.entries.pop_front();
            }
            self.entries.push_back((
                channel.clone(),
                id.clone(),
                std::time::Instant::now(),
                thumbs,
            ));
        }
    }

    fn take(&mut self, channel: &EntityId, id: &EntityId) -> Option<Thumbs> {
        let index = self
            .entries
            .iter()
            .position(|(c, m, _, _)| c == channel && m == id)?;
        let (_, _, created, thumbs) = self.entries.remove(index)?;
        (created.elapsed().as_secs() < 60).then_some(thumbs)
    }
}

impl TelegramClient {
    pub(crate) fn start(
        connection: Connection,
        session: Arc<FileSession>,
        account: User,
        mut updates: UpdateStream,
    ) -> (Self, broadcast::Receiver<TelegramEvent>) {
        let (events, receiver) = broadcast::channel(EVENT_CAPACITY);
        let event_handle = events.downgrade();
        let (stop_updates, mut stop) = oneshot::channel();
        let client = connection.client.clone();
        let own_id = account.id();
        let unread_marks = UnreadMarks::default();
        let marks = unread_marks.clone();
        let update_task = tokio::spawn(async move {
            let result = loop {
                let update = tokio::select! {
                    biased;
                    _ = &mut stop => break updates.sync_update_state().await.map_err(TelegramError::SessionStorage),
                    update = updates.next() => update,
                };
                match update {
                    Ok(update) => {
                        if let Update::Raw(raw) = &update
                            && let tl::enums::Update::DialogUnreadMark(mark) = &raw.raw
                            && let tl::enums::DialogPeer::Peer(dialog) = &mark.peer
                        {
                            let peer = PeerId::from(dialog.peer.clone());
                            set_unread_mark(&marks, peer_id(peer), mark.unread);
                        }
                        if let Some(event) = convert_update(update, own_id) {
                            let _ = events.send(event);
                        }
                    }
                    Err(error) => {
                        let error = Arc::new(error);
                        let _ = events.send(TelegramEvent::UpdateStreamFailed(Arc::clone(&error)));
                        break Err(TelegramError::UpdateStream(error));
                    }
                }
            };
            drop(updates);
            let disconnected = connection.shutdown().await;
            result.and(disconnected)
        });
        (
            Self {
                client,
                session,
                account,
                unread_marks,
                history_thumbs: Default::default(),
                events: event_handle,
                stop_updates,
                update_task,
            },
            receiver,
        )
    }

    pub fn account(&self) -> UnifiedUser {
        user_model(&self.account)
    }

    pub async fn saved_messages(&self) -> UnifiedChannel {
        let id = self
            .session
            .peer(PeerId::self_user())
            .await
            .ok()
            .flatten()
            .map_or_else(|| self.account.id(), |peer| peer.id());
        saved_channel(peer_id(id))
    }

    pub fn cached_dialog_states(&self) -> Result<HashMap<EntityId, DialogState>> {
        Ok(self
            .session
            .dialog_states()?
            .into_iter()
            .map(|(id, state)| (peer_id(id), state))
            .collect())
    }

    pub fn save_dialog_states(&self, states: &HashMap<EntityId, DialogState>) -> Result<()> {
        let states = states
            .iter()
            .map(|(id, state)| Ok((parse_peer(id)?, *state)))
            .collect::<Result<_>>()?;
        self.session.replace_dialog_states(states)?;
        Ok(())
    }

    pub async fn set_typing(&self, channel: &EntityId, active: bool) -> Result<()> {
        let peer = self.peer_ref(channel).await?;
        if peer.id != self.account.id() {
            use tl::enums::SendMessageAction;
            self.client
                .invoke(&tl::functions::messages::SetTyping {
                    peer: peer.into(),
                    top_msg_id: topic_of(channel).filter(|&topic| topic != GENERAL_TOPIC),
                    action: if active {
                        SendMessageAction::SendMessageTypingAction
                    } else {
                        SendMessageAction::SendMessageCancelAction
                    },
                })
                .await?;
        }
        Ok(())
    }

    /// Mutes until a unix time; 0 unmutes.
    pub async fn set_muted(&self, channel: &EntityId, mute_until: i32) -> Result<i32> {
        let peer = self.dialog_ref(channel).await?;
        let peer =
            tl::enums::InputNotifyPeer::Peer(tl::types::InputNotifyPeer { peer: peer.into() });
        let tl::enums::PeerNotifySettings::Settings(previous) = self
            .client
            .invoke(&tl::functions::account::GetNotifySettings { peer: peer.clone() })
            .await?;
        let updated = self
            .client
            .invoke(&tl::functions::account::UpdateNotifySettings {
                peer,
                settings: tl::enums::InputPeerNotifySettings::Settings(
                    tl::types::InputPeerNotifySettings {
                        show_previews: previous.show_previews,
                        silent: previous.silent,
                        mute_until: Some(mute_until),
                        sound: previous.other_sound,
                        stories_muted: previous.stories_muted,
                        stories_hide_sender: previous.stories_hide_sender,
                        stories_sound: previous.stories_other_sound,
                    },
                ),
            })
            .await?;
        if !updated {
            return Err(TelegramError::SettingsRejected);
        }
        Ok(mute_until)
    }

    pub async fn set_dialog_pinned(&self, channel: &EntityId, pinned: bool) -> Result<()> {
        let peer = self.dialog_ref(channel).await?;
        let updated = self
            .client
            .invoke(&tl::functions::messages::ToggleDialogPin {
                pinned,
                peer: tl::types::InputDialogPeer { peer: peer.into() }.into(),
            })
            .await?;
        if !updated {
            return Err(TelegramError::SettingsRejected);
        }
        Ok(())
    }

    pub async fn set_archived(&self, channel: &EntityId, archived: bool) -> Result<i32> {
        let peer = self.dialog_ref(channel).await?;
        let folder_id = i32::from(archived);
        match self
            .client
            .invoke(&tl::functions::folders::EditPeerFolders {
                folder_peers: vec![tl::enums::InputFolderPeer::Peer(
                    tl::types::InputFolderPeer {
                        peer: peer.into(),
                        folder_id,
                    },
                )],
            })
            .await
        {
            Ok(_) => {}
            Err(error) if error.is("CHAT_NOT_MODIFIED") => {}
            Err(error) => return Err(error.into()),
        }
        Ok(folder_id)
    }

    /// The channel is bounded. A lagging receiver can reload its snapshot and current history.
    pub fn subscribe(&self) -> Option<broadcast::Receiver<TelegramEvent>> {
        self.events.upgrade().map(|events| events.subscribe())
    }

    /// Downloads the small dialog photo, with a limit on the encoded image size.
    pub fn dialog_photo(
        &self,
        channel: EntityId,
    ) -> impl Future<Output = Result<Option<Vec<u8>>>> + use<> {
        self.dialog_photo_by_id(channel, None)
    }

    pub fn dialog_photo_by_id(
        &self,
        channel: EntityId,
        photo_id: Option<i64>,
    ) -> impl Future<Output = Result<Option<Vec<u8>>>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        async move {
            if photo_id == Some(0) {
                return Ok(None);
            }
            let peer = peer_ref(&session, &channel).await?;
            let photo = if let Some(photo_id) = photo_id {
                grammers_client::media::ChatPhoto {
                    raw: tl::types::InputPeerPhotoFileLocation {
                        peer: peer.into(),
                        photo_id,
                        big: false,
                    }
                    .into(),
                }
            } else {
                let Some(photo) = client.resolve_peer(peer).await?.photo(false).await? else {
                    return Ok(None);
                };
                photo
            };
            let mut download = client.iter_download(&photo).chunk_size(32 * 1024);
            let mut bytes = Vec::new();
            while let Some(chunk) = download.next().await? {
                if bytes.len() + chunk.len() > 128 * 1024 {
                    return Ok(None);
                }
                bytes.extend(chunk);
            }
            Ok((!bytes.is_empty()).then_some(bytes))
        }
    }

    /// Check the existing MTProto transport without changing the local updates cursor.
    pub fn check_connection(&self) -> impl Future<Output = Result<()>> + use<> {
        let client = self.client.clone();
        async move {
            client.invoke(&tl::functions::updates::GetState {}).await?;
            Ok(())
        }
    }

    /// Fetches dialogs, the latest message per dialog, and participant lists visible to the account.
    pub fn load_snapshot(&self) -> impl Future<Output = Result<StateSnapshot>> + use<> {
        let request = load_dialogs(
            self.client.clone(),
            self.account(),
            self.account.id(),
            false,
            self.unread_marks.clone(),
        );
        async move { Ok(request.await?.snapshot) }
    }

    pub fn load_dialogs(&self) -> impl Future<Output = Result<TelegramDialogs>> + use<> {
        load_dialogs(
            self.client.clone(),
            self.account(),
            self.account.id(),
            true,
            self.unread_marks.clone(),
        )
    }

    /// Returns up to `limit` messages newest first. Pass the last ID as `before` for the next page.
    pub async fn history(
        &self,
        channel: &EntityId,
        before: Option<&EntityId>,
        limit: usize,
    ) -> Result<Vec<ChatMessage>> {
        Ok(self
            .history_with_authors(channel, before, limit)
            .await?
            .into_iter()
            .map(|message| message.chat)
            .collect())
    }

    pub fn history_with_authors(
        &self,
        channel: &EntityId,
        before: Option<&EntityId>,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<TelegramMessage>>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let own_id = self.account.id();
        let channel = channel.clone();
        let history_thumbs = self.history_thumbs.clone();
        let before = before.cloned();
        async move {
            if limit == 0 {
                return Ok(Vec::new());
            }
            let peer = peer_ref(&session, &channel).await?;
            if let Some(topic) = topic_of(&channel) {
                let before = before
                    .map(|before| parse_message(peer.id, &before))
                    .transpose()?;
                let messages = forum::topic_page(&client, peer, topic, before, limit).await?;
                return Ok(messages
                    .iter()
                    .filter_map(|message| {
                        let mut row = describe(message, own_id)?;
                        row.chat = in_topic(row.chat, &channel);
                        if let Ok(mut cache) = history_thumbs.lock() {
                            cache.remember(&channel, &row.chat.message.id, message.media());
                        }
                        Some(row)
                    })
                    .collect());
            }
            let mut fetch_limit = limit;
            let mut history = client.iter_messages(peer).limit(fetch_limit);
            if let Some(before) = before {
                history = history.offset_id(parse_message(peer.id, &before)?);
            }
            let mut messages = Vec::new();
            while let Some(message) = history.next().await? {
                if let Some(row) = describe(&message, own_id) {
                    if let Ok(mut cache) = history_thumbs.lock() {
                        cache.remember(&channel, &row.chat.message.id, message.media());
                    }
                    messages.push(row);
                } else {
                    // Empty MTProto records should not consume a display slot or the lookahead.
                    fetch_limit = fetch_limit.saturating_add(1);
                    history = history.limit(fetch_limit);
                }
            }
            Ok(messages)
        }
    }

    /// Loads the page strictly before `before`, with one extra message to detect the end.
    pub fn earlier_history(
        &self,
        channel: &EntityId,
        before: &EntityId,
        limit: usize,
    ) -> impl Future<Output = Result<(Vec<TelegramMessage>, bool)>> + use<> {
        let request = self.history_with_authors(channel, Some(before), limit.saturating_add(1));
        async move {
            let mut messages = request.await?;
            let has_more = messages.len() > limit;
            messages.truncate(limit);
            Ok((messages, has_more))
        }
    }

    pub fn translate_message(
        &self,
        channel: EntityId,
        message: EntityId,
    ) -> impl Future<Output = Result<String>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            let id = parse_message(peer.id, &message)?;
            let tl::enums::messages::TranslatedText::TranslateResult(result) = client
                .invoke(&tl::functions::messages::TranslateText {
                    peer: Some(peer.into()),
                    id: Some(vec![id]),
                    text: None,
                    to_lang: "ru".into(),
                    tone: None,
                })
                .await?;
            let [tl::enums::TextWithEntities::Entities(item)] = result.result.as_slice() else {
                return Err(TelegramError::TranslationUnavailable);
            };
            if item.text.trim().is_empty()
                || item
                    .entities
                    .iter()
                    .any(|entity| matches!(entity, tl::enums::MessageEntity::Spoiler(_)))
            {
                return Err(TelegramError::TranslationUnavailable);
            }
            Ok(item.text.clone())
        }
    }

    pub async fn search_chat(
        &self,
        channel: &EntityId,
        query: &str,
        limit: usize,
    ) -> Result<Vec<TelegramMessage>> {
        let peer = peer_ref(&self.session, channel).await?;
        if let Some(topic) = topic_of(channel) {
            let found = forum::search_topic(&self.client, peer, topic, query, limit).await?;
            return Ok(found
                .iter()
                .filter_map(|message| {
                    let mut row = describe(message, self.account.id())?;
                    row.chat = in_topic(row.chat, channel);
                    Some(row)
                })
                .collect());
        }
        let mut search = self.client.search_messages(peer).query(query).limit(limit);
        let mut messages = Vec::new();
        while let Some(message) = search.next().await? {
            if message.peer_id() == peer.id
                && let Some(message) = describe(&message, self.account.id())
            {
                messages.push(message);
            }
        }
        Ok(messages)
    }

    pub async fn search(&self, query: &str, limit: usize) -> Result<Vec<TelegramMessage>> {
        let mut search = self.client.search_all_messages().query(query).limit(limit);
        let mut messages = Vec::new();
        while let Some(message) = search.next().await? {
            if let Some(message) = describe(&message, self.account.id()) {
                messages.push(message);
            }
        }
        Ok(messages)
    }

    pub fn message(
        &self,
        channel: &EntityId,
        id: &EntityId,
    ) -> impl Future<Output = Result<TelegramMessage>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let own_id = self.account.id();
        let channel = channel.clone();
        let id = id.clone();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            let message = find_message(&client, peer, &id).await?;
            describe(&message, own_id).ok_or(TelegramError::MessageNotFound)
        }
    }

    /// Votes in a poll (no options retracts the vote) and returns the updated message.
    pub fn vote(
        &self,
        channel: &EntityId,
        id: &EntityId,
        options: Vec<Vec<u8>>,
    ) -> impl Future<Output = Result<TelegramMessage>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let own_id = self.account.id();
        let (channel, id) = (channel.clone(), id.clone());
        async move {
            let peer = peer_ref(&session, &channel).await?;
            client
                .invoke(&tl::functions::messages::SendVote {
                    peer: peer.into(),
                    msg_id: parse_message(peer.id, &id)?,
                    options,
                })
                .await?;
            let message = find_message(&client, peer, &id).await?;
            describe(&message, own_id).ok_or(TelegramError::MessageNotFound)
        }
    }

    /// Presses an inline callback button; returns the bot's answer text or URL.
    pub fn bot_callback(
        &self,
        channel: &EntityId,
        id: &EntityId,
        data: Vec<u8>,
    ) -> impl Future<Output = Result<Option<String>>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let (channel, id) = (channel.clone(), id.clone());
        async move {
            let peer = peer_ref(&session, &channel).await?;
            let tl::enums::messages::BotCallbackAnswer::Answer(answer) = client
                .invoke(&tl::functions::messages::GetBotCallbackAnswer {
                    game: false,
                    peer: peer.into(),
                    msg_id: parse_message(peer.id, &id)?,
                    data: Some(data),
                    password: None,
                })
                .await?;
            Ok(answer.message.or(answer.url))
        }
    }

    /// Resolve a same-chat reply without guessing a peer for a forwarded quote.
    pub fn reply_original(
        &self,
        channel: EntityId,
        source: EntityId,
        target: EntityId,
    ) -> impl Future<Output = Result<Option<TelegramMessage>>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let own_id = self.account.id();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            let expected = parse_message(peer.id, &target)?;
            let message = find_message(&client, peer, &source).await?;
            if message.peer_id() != peer.id
                || message.reply_to_message_id() != Some(expected)
                || matches!(message.reply_header(), Some(tl::enums::MessageReplyHeader::Header(header))
                    if header.reply_to_peer_id.clone().is_some_and(|id| PeerId::from(id) != peer.id))
            {
                return Ok(None);
            }
            let original = client.get_reply_to_message(&message).await?;
            Ok(original
                .filter(|item| item.peer_id() == peer.id && item.id() == expected)
                .and_then(|item| describe(&item, own_id)))
        }
    }

    /// Refresh the file reference from the message and verify the cache identity.
    pub fn sticker_bytes(
        &self,
        channel: EntityId,
        id: EntityId,
        document_id: i64,
    ) -> impl Future<Output = Result<Vec<u8>>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            let message = find_message(&client, peer, &id).await?;
            let Some(Media::Sticker(sticker)) = message.media() else {
                return Err(TelegramError::MediaUnavailable);
            };
            if crate::convert::sticker_size(&sticker).is_none()
                || sticker.document.id() != document_id
            {
                return Err(TelegramError::MediaUnavailable);
            }
            download_photo_bytes(&client, &sticker.document, crate::MAX_STICKER_BYTES).await
        }
    }

    /// Telegram's own still picture of a message's sticker, for one that cannot be drawn.
    pub fn sticker_still(&self, channel: EntityId, id: EntityId) -> impl Future<Output = Result<Vec<u8>>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            let Some(Media::Sticker(sticker)) = find_message(&client, peer, &id).await?.media() else {
                return Err(TelegramError::MediaUnavailable);
            };
            media_thumb(&client, Thumbs::from(&sticker.document)).await.ok_or(TelegramError::MediaUnavailable)
        }
    }

    /// Uses Telegram's message media and cached link metadata, without visiting the linked site.
    /// Without `download` only what is inside the message itself: the blurred picture.
    pub fn post_preview(
        &self,
        channel: EntityId,
        id: EntityId,
        revealed: Option<i64>,
        download: bool,
    ) -> impl Future<Output = Result<Option<PostPreview>>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let thumbs = self.history_thumbs.clone();
        async move {
            let mut blurred = None;
            if revealed.is_none() {
                let sizes = thumbs
                    .lock()
                    .ok()
                    .and_then(|mut cache| cache.take(&channel, &id));
                // A failure is tried once more with a fresh message below.
                if let Some(sizes) = sizes
                    && let Ok(picture) = picture(&client, sizes, download).await
                {
                    if picture.failed.is_none() || !download {
                        return Ok(Some(picture));
                    }
                    blurred = picture.image.is_some().then_some(picture);
                }
            }
            let peer = peer_ref(&session, &channel).await?;
            let message = match find_message(&client, peer, &id).await {
                Ok(message) => message,
                Err(error) => return blurred.map(Some).ok_or(error),
            };
            match message.media() {
                Some(Media::Photo(photo)) if photo_access(&photo, revealed) => {
                    picture(&client, Thumbs::from(&photo), download).await.map(Some)
                }
                Some(Media::Document(document))
                    if document_access(&document, revealed)
                        && (document.is_animated()
                            || document.mime_type() == Some("image/gif")
                            || video::video_document(&document)) =>
                {
                    picture(&client, Thumbs::from(&document), download).await.map(Some)
                }
                Some(Media::Document(document))
                    if document_access(&document, revealed) && image_document(&document) =>
                {
                    if download
                        && let Ok(image) = download_photo_bytes(&client, &document, 2 * 1024 * 1024).await
                    {
                        return Ok(Some(PostPreview { image: Some(image), link: None, failed: None }));
                    }
                    // Too large for a preview: Telegram has a small one.
                    picture(&client, Thumbs::from(&document), download).await.map(Some)
                }
                Some(Media::WebPage(page)) if download => {
                    let tl::enums::WebPage::Page(page) = page.raw.webpage else {
                        return Ok(None);
                    };
                    let link = LinkPreview {
                        url: page.url,
                        site: page
                            .site_name
                            .unwrap_or(page.display_url)
                            .chars()
                            .take(96)
                            .collect(),
                        title: page.title.unwrap_or_default().chars().take(120).collect(),
                        description: page
                            .description
                            .unwrap_or_default()
                            .chars()
                            .take(220)
                            .collect(),
                    };
                    let image = if let Some(photo) = page.photo {
                        // A missing or slow preview image should not hide the site's text.
                        tokio::time::timeout(
                            std::time::Duration::from_secs(2),
                            post_photo(&client, &Photo::from_raw(photo)),
                        )
                        .await
                        .ok()
                        .flatten()
                    } else {
                        None
                    };
                    Ok(Some(PostPreview {
                        image,
                        link: Some(link),
                        failed: None,
                    }))
                }
                Some(Media::Photo(_) | Media::Document(_)) => Err(TelegramError::MediaUnavailable),
                _ => Ok(None),
            }
        }
    }

    pub async fn read_through(&self, channel: &EntityId, message: &EntityId) -> Result<()> {
        let peer = self.peer_ref(channel).await?;
        let max_id = parse_message(peer.id, message)?;
        if let Some(topic) = topic_of(channel) {
            self.client.invoke(&tl::functions::messages::ReadDiscussion {
                peer: peer.into(), msg_id: topic, read_max_id: max_id,
            }).await?;
        } else if peer.id.kind() == PeerKind::Channel {
            self.client.invoke(&tl::functions::channels::ReadHistory {
                channel: peer.into(), max_id,
            }).await?;
        } else {
            self.client.invoke(&tl::functions::messages::ReadHistory {
                peer: peer.into(), max_id,
            }).await?;
        }
        clear_unread_mark(&self.client, &self.unread_marks, peer, channel).await;
        Ok(())
    }

    pub fn mark_as_read(&self, channel: &EntityId) -> impl Future<Output = Result<()>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let marks = self.unread_marks.clone();
        let channel = channel.clone();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            match topic_of(&channel) {
                Some(topic) => forum::read_topic(&client, peer, topic).await?,
                None => client.mark_as_read(peer).await?,
            }
            clear_unread_mark(&client, &marks, peer, &channel).await;
            Ok(())
        }
    }

    pub async fn delete_dialog(&self, channel: &EntityId) -> Result<()> {
        let peer = self.dialog_ref(channel).await?;
        if peer.id == self.account.id() || peer.id == PeerId::self_user() {
            return Err(TelegramError::InvalidId);
        }
        self.client.delete_dialog(peer).await?;
        Ok(())
    }

    /// Clears a private chat's history for this account only.
    pub async fn clear_history(&self, channel: &EntityId) -> Result<()> {
        let peer = self.dialog_ref(channel).await?;
        loop {
            let tl::enums::messages::AffectedHistory::History(done) = self
                .client
                .invoke(&tl::functions::messages::DeleteHistory {
                    just_clear: true,
                    revoke: false,
                    peer: peer.into(),
                    max_id: 0,
                    min_date: None,
                    max_date: None,
                })
                .await?;
            // A non-zero offset means Telegram stopped early; repeat until done.
            if done.offset <= 0 {
                return Ok(());
            }
        }
    }

    /// The dialog's «unread» mark (messages.markDialogUnread), as a manual reminder.
    pub async fn mark_unread(&self, channel: &EntityId) -> Result<()> {
        let peer = self.dialog_ref(channel).await?;
        let updated = self
            .client
            .invoke(&tl::functions::messages::MarkDialogUnread {
                unread: true,
                parent_peer: None,
                peer: tl::types::InputDialogPeer { peer: peer.into() }.into(),
            })
            .await?;
        if !updated {
            return Err(TelegramError::SettingsRejected);
        }
        set_unread_mark(&self.unread_marks, channel.clone(), true);
        Ok(())
    }

    pub async fn clear_mentions(&self, channel: &EntityId) -> Result<()> {
        self.client
            .clear_mentions(self.dialog_ref(channel).await?)
            .await?;
        Ok(())
    }

    pub async fn sign_out(&self) -> Result<()> {
        self.client.sign_out().await?;
        Ok(())
    }

    pub async fn send_message(
        &self,
        channel: &EntityId,
        text: &str,
        reply_to: Option<&EntityId>,
    ) -> Result<ChatMessage> {
        self.send_text(channel, text, reply_to, false).await
    }

    pub async fn send_text(
        &self,
        channel: &EntityId,
        text: &str,
        reply_to: Option<&EntityId>,
        silent: bool,
    ) -> Result<ChatMessage> {
        let peer = self.peer_ref(channel).await?;
        let reply_to = reply_target(peer.id, channel, reply_to)?;
        let input = crate::markdown::input_message(text)
            .reply_to(reply_to)
            .silent(silent);
        let message = self.client.send_message(peer, input).await?;
        message_model(&message, self.account.id())
            .map(|row| in_topic(row, channel))
            .ok_or(TelegramError::MessageNotFound)
    }

    // grammers InputMessage::reply_to only takes an ID.
    pub async fn send_quote(
        &self,
        channel: &EntityId,
        text: &str,
        target: &EntityId,
        (quote, offset): &(String, i32),
        silent: bool,
    ) -> Result<ChatMessage> {
        let peer = self.peer_ref(channel).await?;
        let reply = parse_message(peer.id, target)?;
        let (message, entities) = crate::markdown::parse_composer(text);
        let random_id = forum::random_id();
        let updates = self
            .client
            .invoke(&tl::functions::messages::SendMessage {
                peer: peer.into(),
                message,
                random_id,
                silent,
                entities: (!entities.is_empty()).then_some(entities),
                reply_to: Some(tl::enums::InputReplyTo::Message(
                    tl::types::InputReplyToMessage {
                        reply_to_msg_id: reply,
                        top_msg_id: topic_of(channel).filter(|&id| id != GENERAL_TOPIC),
                        quote_text: Some(quote.clone()),
                        quote_offset: Some(*offset),
                        quote_rich: None,
                        quote_entities: None,
                        reply_to_peer_id: None,
                        monoforum_peer_id: None,
                        todo_item_id: None,
                        poll_option: None,
                    },
                )),
                no_webpage: false,
                background: false,
                clear_draft: false,
                reply_markup: None,
                schedule_date: None,
                schedule_repeat_period: None,
                send_as: None,
                noforwards: false,
                update_stickersets_order: false,
                invert_media: false,
                quick_reply_shortcut: None,
                effect: None,
                allow_paid_floodskip: false,
                allow_paid_stars: None,
                suggested_post: None,
                rich_message: None,
            })
            .await?;
        let sent = match updates {
            tl::enums::Updates::UpdateShortSentMessage(sent) => Message::from_raw_short_updates(
                &self.client,
                sent,
                crate::markdown::input_message(text)
                    .reply_to(Some(reply))
                    .silent(silent),
                peer,
            ),
            tl::enums::Updates::Updates(tl::types::Updates { updates, .. })
            | tl::enums::Updates::Combined(tl::types::UpdatesCombined { updates, .. }) => {
                let id = updates
                    .iter()
                    .find_map(|update| match update {
                        tl::enums::Update::MessageId(sent) if sent.random_id == random_id => {
                            Some(sent.id)
                        }
                        _ => None,
                    })
                    .or_else(|| {
                        updates.iter().find_map(|update| {
                            let message = match update {
                                tl::enums::Update::NewMessage(new) => &new.message,
                                tl::enums::Update::NewChannelMessage(new) => &new.message,
                                _ => return None,
                            };
                            match message {
                                tl::enums::Message::Message(m)
                                    if m.out && PeerId::from(m.peer_id.clone()) == peer.id =>
                                {
                                    Some(m.id)
                                }
                                _ => None,
                            }
                        })
                    })
                    .ok_or(TelegramError::MessageNotFound)?;
                find_message(&self.client, peer, &message_id(Some(peer.id), id)).await?
            }
            _ => return Err(TelegramError::MessageNotFound),
        };
        message_model(&sent, self.account.id())
            .map(|row| in_topic(row, channel))
            .ok_or(TelegramError::MessageNotFound)
    }

    pub fn schedule_text(
        &self,
        channel: EntityId,
        text: String,
        reply: Option<EntityId>,
        at: i64,
    ) -> impl Future<Output = Result<()>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            let reply = reply_target(peer.id, &channel, reply.as_ref())?;
            let input = crate::markdown::input_message(&text)
                .reply_to(reply)
                .schedule_date(Some(schedule_time(at, std::time::SystemTime::now())?));
            client.send_message(peer, input).await?;
            Ok(())
        }
    }

    pub fn send_media(
        &self,
        channel: &EntityId,
        source: MediaSource,
        filename: String,
        as_photo: bool,
        caption: String,
        reply_to: Option<&EntityId>,
        schedule: Option<i64>,
        silent: bool,
        progress: Arc<UploadProgress>,
    ) -> impl Future<Output = Result<ChatMessage>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let channel = channel.clone();
        let own_id = self.account.id();
        let reply_to = reply_to.cloned();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            let reply = reply_target(peer.id, &channel, reply_to.as_ref())?;
            // Videos go out with their duration and size, so chats play them inline.
            let video = if as_photo || !crate::mp4::video_name(&filename) {
                None
            } else {
                match &source {
                    MediaSource::Path(path) => {
                        let path = path.clone();
                        tokio::task::spawn_blocking(move || {
                            crate::mp4::probe(&mut std::fs::File::open(path).ok()?)
                        })
                        .await
                        .ok()
                        .flatten()
                    }
                    MediaSource::Bytes(bytes) => {
                        crate::mp4::probe(&mut std::io::Cursor::new(bytes.as_ref()))
                    }
                }
            };
            progress.add_total(upload::source_size(&source).await.map_err(TelegramError::File)?);
            let mut file = upload::upload(&client, source, filename.clone(), &progress)
                .await
                .map_err(TelegramError::File)?;
            if !filename.is_empty() {
                match &mut file.raw {
                    tl::enums::InputFile::File(file) => file.name = filename,
                    tl::enums::InputFile::Big(file) => file.name = filename,
                    tl::enums::InputFile::StoryDocument(_) => {}
                }
            }
            // Validate again after the upload. A near-past timestamp can send immediately.
            let date = schedule
                .map(|at| schedule_time(at, std::time::SystemTime::now()))
                .transpose()?;
            let input = crate::markdown::input_message(&caption)
                .silent(silent)
                .reply_to(reply)
                .schedule_date(date);
            let input = if as_photo {
                input.photo(file)
            } else if let Some(video) = video {
                input.mime_type("video/mp4").document(file).attribute(
                    grammers_client::media::Attribute::Video {
                        round_message: false,
                        supports_streaming: video.streaming,
                        duration: video.duration,
                        w: video.width,
                        h: video.height,
                    },
                )
            } else {
                input.file(file)
            };
            let message = client.send_message(peer, input).await?;
            message_model(&message, own_id)
                .map(|row| in_topic(row, &channel))
                .ok_or(TelegramError::MessageNotFound)
        }
    }

    pub fn full_photo(
        &self,
        channel: &EntityId,
        id: &EntityId,
        revealed: Option<i64>,
    ) -> impl Future<Output = Result<Vec<u8>>> + use<> {
        let client = self.client.clone();
        let media = self.downloadable_media(channel, id, revealed);
        async move {
            let media = media.await?;
            match &media {
                Media::Photo(_) => {}
                Media::Document(document) if image_document(document) => {}
                _ => return Err(TelegramError::MediaUnavailable),
            }
            download_photo_bytes(&client, &media, MAX_PHOTO_BYTES).await
        }
    }

    pub fn download_file(
        &self,
        channel: &EntityId,
        id: &EntityId,
        destination: PathBuf,
        revealed: Option<i64>,
    ) -> impl Future<Output = Result<()>> + use<> {
        let client = self.client.clone();
        let media = self.downloadable_media(channel, id, revealed);
        async move {
            let media = media.await?;
            let directory = destination
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| std::path::Path::new("."));
            let file = tempfile::NamedTempFile::new_in(directory).map_err(TelegramError::File)?;
            client.download_media(&media, file.path()).await?;
            file.persist(destination)
                .map_err(|error| TelegramError::File(error.error))?;
            Ok(())
        }
    }

    fn downloadable_media(
        &self,
        channel: &EntityId,
        id: &EntityId,
        revealed: Option<i64>,
    ) -> impl Future<Output = Result<Media>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let channel = channel.clone();
        let id = id.clone();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            let message = find_message(&client, peer, &id).await?;
            match message.media() {
                Some(Media::Photo(photo))
                    if photo_access(&photo, revealed) && photo.size().is_some() =>
                {
                    Ok(Media::Photo(photo))
                }
                Some(Media::Document(document))
                    if document_access(&document, revealed) && document.size().is_some() =>
                {
                    Ok(Media::Document(document))
                }
                _ => Err(TelegramError::MediaUnavailable),
            }
        }
    }

    pub async fn edit_message(
        &self,
        channel: &EntityId,
        message: &EntityId,
        text: &str,
    ) -> Result<()> {
        let peer = self.peer_ref(channel).await?;
        let message = self.own_message(peer, message).await?;
        let edited = crate::markdown::edited_message(
            message.text(),
            message.fmt_entities().map_or(&[], Vec::as_slice),
            text,
        )
        .ok_or(TelegramError::EditFormatting)?;
        self.client.edit_message(peer, message.id(), edited).await?;
        Ok(())
    }

    pub fn next_pin(
        &self,
        channel: EntityId,
        current: EntityId,
    ) -> impl Future<Output = Result<Option<ChatMessage>>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let own = self.account.id();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            for offset in [parse_message(peer.id, &current)?, 0] {
                let mut pins = client
                    .search_messages(peer)
                    .filter(tl::enums::MessagesFilter::InputMessagesFilterPinned)
                    .offset_id(offset)
                    .limit(1);
                if let Some(msg) = pins.next().await?
                    && let Some(row) = message_model(&msg, own)
                {
                    return Ok(Some(row));
                }
            }
            Ok(None)
        }
    }

    pub fn pinned_message(
        &self,
        channel: &EntityId,
    ) -> impl Future<Output = Result<Option<ChatMessage>>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let channel = channel.clone();
        let own_id = self.account.id();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            // messages.getMessages(InputMessagePinned) has no peer field for DMs or basic groups.
            if let Some(filter) = pinned_search_filter(peer.id) {
                let result = client
                    .search_messages(peer)
                    .filter(filter)
                    .limit(1)
                    .next()
                    .await?;
                return Ok(result.and_then(|message| message_model(&message, own_id)));
            }
            match client.get_pinned_message(peer).await {
                Ok(message) => Ok(message.and_then(|message| message_model(&message, own_id))),
                Err(error) if missing_pin(&error) => Ok(None),
                Err(error) => Err(error.into()),
            }
        }
    }

    pub async fn pin_message(
        &self,
        channel: &EntityId,
        message: &EntityId,
        notify: bool,
    ) -> Result<()> {
        let peer = self.peer_ref(channel).await?;
        let id = parse_message(peer.id, message)?;
        if notify {
            // The grammers helper always pins silently.
            self.client
                .invoke(&tl::functions::messages::UpdatePinnedMessage {
                    silent: false,
                    unpin: false,
                    pm_oneside: false,
                    peer: peer.into(),
                    id,
                })
                .await?;
        } else {
            self.client.pin_message(peer, id).await?;
        }
        Ok(())
    }

    pub async fn unpin_all_messages(&self, channel: &EntityId) -> Result<()> {
        self.client
            .unpin_all_messages(self.dialog_ref(channel).await?)
            .await?;
        Ok(())
    }

    pub async fn unpin_message(&self, channel: &EntityId, message: &EntityId) -> Result<()> {
        let peer = self.peer_ref(channel).await?;
        self.client
            .unpin_message(peer, parse_message(peer.id, message)?)
            .await?;
        Ok(())
    }

    pub async fn forward_messages(
        &self,
        from_channel: &EntityId,
        message_ids: &[EntityId],
        to_channel: &EntityId,
        drop_author: bool,
    ) -> Result<Vec<TelegramMessage>> {
        if message_ids.is_empty() {
            return Ok(Vec::new());
        }
        let source = self.peer_ref(from_channel).await?;
        let ids = message_ids
            .iter()
            .map(|id| parse_message(source.id, id))
            .collect::<Result<Vec<_>>>()?;
        let destination = self.peer_ref(to_channel).await?;
        // A forum topic other than General or a forward without the author: the raw call carries
        // `top_msg_id` / `drop_author`, which grammers' helper leaves out.
        let topic = topic_of(to_channel).filter(|&topic| topic != GENERAL_TOPIC);
        let messages = match topic {
            None if !drop_author => self.client.forward_messages(destination, &ids, source).await?,
            topic => {
                let random_id: Vec<i64> = ids.iter().map(|_| forum::random_id()).collect();
                let updates = self
                    .client
                    .invoke(&tl::functions::messages::ForwardMessages {
                        silent: false,
                        background: false,
                        with_my_score: false,
                        drop_author,
                        drop_media_captions: false,
                        from_peer: source.into(),
                        id: ids.clone(),
                        random_id,
                        to_peer: destination.into(),
                        top_msg_id: topic,
                        reply_to: None,
                        schedule_date: None,
                        schedule_repeat_period: None,
                        send_as: None,
                        noforwards: false,
                        quick_reply_shortcut: None,
                        allow_paid_floodskip: false,
                        effect: None,
                        video_timestamp: None,
                        allow_paid_stars: None,
                        suggested_post: None,
                        from_ephemeral: false,
                    })
                    .await?;
                // The reply carries only the new IDs (UpdateMessageId); fetch those rows, so the
                // chat shows them now. Live updates bring the same IDs later and overwrite, no dupes.
                let sent: Vec<i32> = match &updates {
                    tl::enums::Updates::Updates(tl::types::Updates { updates, .. })
                    | tl::enums::Updates::Combined(tl::types::UpdatesCombined { updates, .. }) => updates
                        .iter()
                        .filter_map(|update| match update {
                            tl::enums::Update::MessageId(update) => Some(update.id),
                            _ => None,
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                if sent.is_empty() {
                    Vec::new()
                } else {
                    self.client.get_messages_by_id(destination, &sent).await?
                }
            }
        };
        Ok(messages
            .iter()
            .flatten()
            .filter_map(|message| describe(message, self.account.id()))
            .collect())
    }

    pub async fn toggle_reaction(
        &self,
        channel: &EntityId,
        message: &EntityId,
        emoji: &str,
        add: bool,
    ) -> Result<Vec<MessageReaction>> {
        let peer = self.peer_ref(channel).await?;
        let message = find_message(&self.client, peer, message).await?;
        let current = message_reactions(&message);
        let mut reactions = current.map_or_else(Vec::new, reaction_models);
        let mut chosen: Vec<_> = current
            .into_iter()
            .flat_map(|reactions| &reactions.results)
            .filter_map(
                |tl::enums::ReactionCount::Count(reaction)| match reaction.reaction {
                    tl::enums::Reaction::Emoji(_) | tl::enums::Reaction::CustomEmoji(_) => {
                        Some((reaction.chosen_order?, reaction.reaction.clone()))
                    }
                    _ => None,
                },
            )
            .collect();
        chosen.sort_by_key(|(order, _)| *order);
        let mut chosen: Vec<_> = chosen.into_iter().map(|(_, reaction)| reaction).collect();
        let index = chosen
            .iter()
            .position(|reaction| emoji_matches(reaction, emoji));
        match (add, index) {
            (true, None) => chosen.push(match MessageReaction::document(emoji) {
                Some(document_id) => tl::types::ReactionCustomEmoji { document_id }.into(),
                None => tl::types::ReactionEmoji { emoticon: emoji.to_owned() }.into(),
            }),
            (false, Some(index)) => {
                chosen.remove(index);
            }
            _ => return Ok(reactions),
        }

        match self
            .client
            .send_reactions(peer, message.id(), chosen.clone())
            .await
        {
            Err(error) if add && chosen.len() > 1 && error.is("REACTIONS_TOO_MANY") => {
                chosen.remove(0);
                self.client
                    .send_reactions(peer, message.id(), chosen.clone())
                    .await?;
            }
            result => result?,
        }
        for reaction in &mut reactions {
            let selected = chosen
                .iter()
                .any(|item| emoji_matches(item, &reaction.emoji));
            match (reaction.chosen, selected) {
                (true, false) => reaction.count = reaction.count.saturating_sub(1),
                (false, true) => reaction.count = reaction.count.saturating_add(1),
                _ => {}
            }
            reaction.chosen = selected;
        }
        if add && !reactions.iter().any(|item| same_emoji(&item.emoji, emoji)) {
            reactions.push(MessageReaction {
                emoji: emoji.into(),
                count: 1,
                chosen: true,
            });
        }
        reactions.retain(|reaction| reaction.count > 0);
        Ok(reactions)
    }

    /// Telegram rechecks the group's current rights when processing the deletion.
    pub async fn delete_message(&self, channel: &EntityId, message: &EntityId) -> Result<()> {
        let peer = self.peer_ref(channel).await?;
        let message = find_message(&self.client, peer, message).await?;
        if message.peer_id() != peer.id {
            return Err(TelegramError::MessageNotFound);
        }
        if !message.outgoing() && !self.session.can_delete_messages(peer.id)? {
            return Err(TelegramError::NotOwnMessage);
        }
        self.client.delete_messages(peer, &[message.id()]).await?;
        // grammers' non-channel delete response advances the cursor without message IDs.
        if peer.id.kind() != PeerKind::Channel
            && let Some(events) = self.events.upgrade()
        {
            let _ = events.send(TelegramEvent::MessageDeleted {
                channel: Some(peer_id(peer.id)),
                messages: vec![message_id(None, message.id())],
            });
        }
        Ok(())
    }

    /// Saves the update cursor and waits for the network task to stop.
    pub async fn shutdown(self) -> Result<()> {
        let _ = self.stop_updates.send(());
        self.update_task.await?
    }

    async fn peer_ref(&self, channel: &EntityId) -> Result<PeerRef> {
        peer_ref(&self.session, channel).await
    }

    /// A whole dialog, never one forum topic: see [`parse_dialog`].
    async fn dialog_ref(&self, channel: &EntityId) -> Result<PeerRef> {
        parse_dialog(channel)?;
        peer_ref(&self.session, channel).await
    }

    async fn own_message(&self, peer: PeerRef, message: &EntityId) -> Result<Message> {
        let message = find_message(&self.client, peer, message).await?;
        if !message.outgoing() {
            return Err(TelegramError::NotOwnMessage);
        }
        Ok(message)
    }
}

fn schedule_time(at: i64, now: std::time::SystemTime) -> Result<std::time::SystemTime> {
    use std::time::{Duration, UNIX_EPOCH};
    if !(1..i64::from(i32::MAX - 1)).contains(&at) {
        return Err(TelegramError::ScheduleTime);
    }
    let date = UNIX_EPOCH + Duration::from_secs(at as u64);
    if date.duration_since(now).unwrap_or_default() < Duration::from_secs(60) {
        return Err(TelegramError::ScheduleTime);
    }
    Ok(date)
}

fn photo_access(photo: &Photo, revealed: Option<i64>) -> bool {
    photo.raw.photo.is_some()
        && photo.ttl_seconds().is_none()
        && photo.is_spoiler().then(|| photo.id()) == revealed
}

fn document_access(document: &grammers_client::media::Document, revealed: Option<i64>) -> bool {
    document.raw.document.is_some()
        && document.raw.ttl_seconds.is_none()
        && document.is_spoiler().then(|| document.id()) == revealed
}

fn image_document(document: &grammers_client::media::Document) -> bool {
    matches!(
        document.mime_type(),
        Some("image/jpeg" | "image/png" | "image/webp")
    )
}

async fn download_photo_bytes(
    client: &Client,
    media: &impl Downloadable,
    limit: usize,
) -> Result<Vec<u8>> {
    if media.size().is_some_and(|size| size > limit) {
        return Err(TelegramError::PhotoTooLarge);
    }
    let mut bytes = Vec::new();
    let mut download = client.iter_download(media);
    while let Some(chunk) = download.next().await? {
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err(TelegramError::PhotoTooLarge);
        }
        bytes.extend(chunk);
    }
    if bytes.is_empty() {
        return Err(TelegramError::MediaUnavailable);
    }
    Ok(bytes)
}

async fn post_photo(client: &Client, photo: &Photo) -> Option<Vec<u8>> {
    media_thumb(client, Thumbs::from(photo)).await
}

async fn media_thumb(client: &Client, thumbs: Thumbs) -> Option<Vec<u8>> {
    picture(client, thumbs, true).await.ok()?.image
}

/// A small picture of the media. When it cannot be had, the blurred one that came inside the
/// message stands in for it.
async fn picture(client: &Client, thumbs: Thumbs, download: bool) -> Result<PostPreview> {
    const MAX_BYTES: usize = 1024 * 1024;
    const PATIENCE: std::time::Duration = std::time::Duration::from_secs(15);
    let fits = |thumb: &PhotoSize, side: i32, bytes: usize| {
        let dimensions = match thumb {
            PhotoSize::Size(size) => (size.width, size.height),
            PhotoSize::Progressive(size) => (size.width, size.height),
            PhotoSize::Cached(size) => (size.width, size.height),
            _ => return false,
        };
        (1..=side).contains(&dimensions.0) && (1..=side).contains(&dimensions.1) && (1..=bytes).contains(&thumb.size())
    };
    let largest = |side, bytes| thumbs.sizes.iter().filter(|thumb| fits(thumb, side, bytes)).max_by_key(|thumb| thumb.size());
    // Some senders attach only a large picture.
    let failed = match largest(640, 256 * 1024).or_else(|| largest(1280, MAX_BYTES)) {
        None => None,
        Some(_) if !download => Some("автозагрузка выключена".to_owned()),
        Some(thumb) => {
            let thumb = Thumb(thumb, thumbs.dc);
            match tokio::time::timeout(PATIENCE, download_photo_bytes(client, &thumb, MAX_BYTES)).await {
                Ok(Ok(bytes)) => return Ok(PostPreview { image: Some(bytes), link: None, failed: None }),
                Ok(Err(TelegramError::Request(InvocationError::Rpc(error)))) => Some(error.name),
                Ok(Err(error)) => Some(error.to_string()),
                Err(_) => Some("Telegram не ответил".to_owned()),
            }
        }
    };
    let blurred = thumbs.sizes.iter().filter(|thumb| matches!(thumb, PhotoSize::Stripped(_)));
    let image = blurred.filter_map(Downloadable::to_data).find(|bytes| !bytes.is_empty());
    if image.is_none() && failed.is_none() {
        return Err(TelegramError::MediaUnavailable);
    }
    Ok(PostPreview { image, link: None, failed })
}

async fn find_message(client: &Client, peer: PeerRef, message: &EntityId) -> Result<Message> {
    let id = parse_message(peer.id, message)?;
    client
        .get_messages_by_id(peer, &[id])
        .await?
        .pop()
        .flatten()
        .filter(|message| !matches!(message.raw, tl::enums::Message::Empty(_)))
        .ok_or(TelegramError::MessageNotFound)
}

async fn load_dialogs(
    client: Client,
    account: UnifiedUser,
    own_id: PeerId,
    fetch_folders: bool,
    unread_marks: UnreadMarks,
) -> Result<TelegramDialogs> {
    let mut filters = if fetch_folders {
        match tokio::time::timeout(
            std::time::Duration::from_secs(4),
            client.invoke(&tl::functions::messages::GetDialogFilters {}),
        )
        .await
        {
            Ok(Ok(tl::enums::messages::DialogFilters::Filters(result))) => Some(
                result
                    .filters
                    .into_iter()
                    .filter_map(|filter| folder_rule(filter, own_id))
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        }
    } else {
        None
    };
    let mut bots = HashSet::new();
    let mut states = HashMap::new();
    let mut presence = HashMap::new();
    let mut usernames = HashMap::new();
    let mut snapshot = StateSnapshot::default();
    let mut user_ids = HashSet::new();
    let mut channel_ids = HashSet::new();
    user_ids.insert(account.id.clone());
    snapshot.users.push(account.clone());

    let mut dialogs = client.iter_dialogs();
    let participants_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    let mut pin_index = 0;
    while let Some(dialog) = dialogs.next().await? {
        let Some((mut channel, read)) = dialog_model(&dialog, pin_index) else {
            continue;
        };
        if !channel_ids.insert(channel.id.clone()) {
            continue;
        }
        if let tl::enums::Dialog::Dialog(raw) = &dialog.raw {
            let tl::enums::PeerNotifySettings::Settings(notify) = &raw.notify_settings;
            set_unread_mark(&unread_marks, channel.id.clone(), raw.unread_mark);
            states.insert(
                channel.id.clone(),
                DialogState {
                    read_outbox_max_id: raw.read_outbox_max_id,
                    folder_id: raw.folder_id.unwrap_or(0),
                    mute_until: notify.mute_until.unwrap_or(DialogState::MUTE_DEFAULT),
                    subscribers: match dialog.peer() {
                        Peer::Channel(channel) => channel.raw.participants_count,
                        _ => None,
                    },
                    can_post: matches!(dialog.peer(), Peer::Channel(channel)
                        if channel.raw.creator || channel.admin_rights().is_some_and(|rights| rights.post_messages)),
                    can_moderate: can_moderate(dialog.peer()),
                    can_delete_messages: can_delete_messages(dialog.peer()),
                    can_promote: can_promote(dialog.peer()),
                    photo_id: Some(match dialog.peer() {
                        Peer::User(user) => user.photo().map(|photo| photo.photo_id),
                        Peer::Group(group) => group.photo().map(|photo| photo.photo_id),
                        Peer::Channel(channel) => channel.photo().map(|photo| photo.photo_id),
                        Peer::Community(community) => community.photo().map(|photo| photo.photo_id),
                    }.unwrap_or_default()),
                },
            );
        }
        if channel.position.is_some() {
            pin_index += 1;
        }
        if let Some(filters) = &mut filters {
            for (folder, rule) in filters {
                if rule
                    .as_ref()
                    .is_some_and(|rule| matches_folder(rule, &dialog))
                {
                    folder.matching.insert(channel.id.clone());
                }
            }
        }
        if let Peer::User(user) = dialog.peer() {
            if user.is_bot() {
                bots.insert(channel.id.clone());
            }
            channel.participants.push(account.id.clone());
            if user.id() != own_id {
                presence.insert(channel.id.clone(), UserPresence::from(user.status()));
                let username = user.username().or_else(|| user.usernames().first().copied());
                usernames.insert(channel.id.clone(), username.unwrap_or_default().to_owned());
                channel.participants.push(peer_id(user.id()));
                add_user(&mut snapshot, &mut user_ids, user);
            } else {
                channel.name = "Избранное".into();
            }
        } else if dialog.peer_id().kind() == PeerKind::Chat
            && tokio::time::Instant::now() < participants_deadline
        {
            let mut participants = client.iter_participants(dialog.peer_id().to_ambient_ref());
            let mut ids = HashSet::new();
            for _ in 0..20 {
                match tokio::time::timeout_at(participants_deadline, participants.next()).await {
                    Ok(Ok(Some(participant))) => {
                        let id = peer_id(participant.user.id());
                        if ids.insert(id.clone()) {
                            channel.participants.push(id);
                            add_user(&mut snapshot, &mut user_ids, &participant.user);
                        }
                    }
                    Ok(Ok(None)) | Ok(Err(_)) | Err(_) => break,
                }
            }
        }
        if let Some(last) = dialog
            .last_message
            .as_ref()
            .and_then(|msg| describe(msg, own_id))
        {
            if let Some(author) = last.author
                && user_ids.insert(author.id.clone())
            {
                snapshot.users.push(author);
            }
            snapshot.recent_messages.push(last.chat.message);
        }
        snapshot.channels.push(channel);
        snapshot.read_states.push(read);
    }
    if !channel_ids.contains(&account.id) {
        snapshot.channels.push(saved_channel(account.id));
    }
    let drafts = if fetch_folders {
        tokio::time::timeout(
            std::time::Duration::from_secs(4),
            drafts::all_drafts(&client),
        )
        .await
        .ok()
        .and_then(Result::ok)
    } else {
        None
    };
    Ok(TelegramDialogs {
        snapshot,
        folders: filters.map(|filters| filters.into_iter().map(|(folder, _)| folder).collect()),
        bots,
        states,
        presence,
        usernames,
        drafts,
    })
}

fn folder_rule(
    filter: tl::enums::DialogFilter,
    own_id: PeerId,
) -> Option<(DialogFolder, Option<tl::types::DialogFilter>)> {
    use tl::enums::{DialogFilter, InputPeer, TextWithEntities};
    let to_id = |peer: &InputPeer| input_peer_id(peer, Some(own_id)).map(peer_id);
    let (id, title, pinned, included, excluded, exclude_read, rule) = match &filter {
        DialogFilter::Filter(rule) => (
            rule.id,
            &rule.title,
            &rule.pinned_peers,
            &rule.include_peers,
            rule.exclude_peers
                .iter()
                .filter_map(to_id)
                .collect::<HashSet<_>>(),
            rule.exclude_read,
            Some(rule.clone()),
        ),
        DialogFilter::Chatlist(rule) => (
            rule.id,
            &rule.title,
            &rule.pinned_peers,
            &rule.include_peers,
            HashSet::new(),
            false,
            None,
        ),
        DialogFilter::Default => return None,
    };
    let TextWithEntities::Entities(title) = title;
    let pinned: Vec<_> = pinned
        .iter()
        .filter_map(to_id)
        .filter(|id| !excluded.contains(id))
        .collect();
    let included = included
        .iter()
        .filter_map(to_id)
        .filter(|id| !excluded.contains(id))
        .chain(pinned.iter().cloned())
        .collect();
    Some((
        DialogFolder {
            shared: rule.is_none(),
            id,
            title: title.text.clone(),
            pinned,
            included,
            matching: HashSet::new(),
            exclude_read,
        },
        rule,
    ))
}

fn input_peer_id(peer: &tl::enums::InputPeer, own_id: Option<PeerId>) -> Option<PeerId> {
    use tl::enums::InputPeer;
    match peer {
        InputPeer::PeerSelf => own_id,
        InputPeer::Chat(peer) => PeerId::chat(peer.chat_id),
        InputPeer::User(peer) => PeerId::user(peer.user_id),
        InputPeer::Channel(peer) => PeerId::channel(peer.channel_id),
        InputPeer::UserFromMessage(peer) => PeerId::user(peer.user_id),
        InputPeer::ChannelFromMessage(peer) => PeerId::channel(peer.channel_id),
        InputPeer::Empty => None,
    }
}

fn matches_folder(rule: &tl::types::DialogFilter, dialog: &grammers_client::peer::Dialog) -> bool {
    let self_id = match dialog.peer() {
        Peer::User(user) if user.is_self() => Some(user.id()),
        _ => None,
    };
    if rule
        .exclude_peers
        .iter()
        .any(|peer| input_peer_id(peer, self_id) == Some(dialog.peer_id()))
    {
        return false;
    }
    if let tl::enums::Dialog::Dialog(raw) = &dialog.raw {
        let tl::enums::PeerNotifySettings::Settings(settings) = &raw.notify_settings;
        if rule.exclude_archived && raw.folder_id == Some(1)
            || rule.exclude_muted
                && settings.mute_until.is_some_and(|until| {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_secs();
                    i64::from(until) > now as i64
                })
        {
            return false;
        }
    }
    match dialog.peer() {
        Peer::User(user) if user.is_bot() => rule.bots,
        Peer::User(user) if user.contact() => rule.contacts,
        Peer::User(_) => rule.non_contacts,
        Peer::Group(_) | Peer::Community(_) => rule.groups,
        Peer::Channel(_) => rule.broadcasts,
    }
}

async fn peer_ref(session: &FileSession, channel: &EntityId) -> Result<PeerRef> {
    let id = parse_peer(channel)?;
    if id.kind() == PeerKind::Chat {
        return Ok(id.to_ambient_ref());
    }
    session
        .peer_ref(id)
        .await
        .map_err(|error| TelegramError::SessionStorage(Box::new(error)))?
        .ok_or(TelegramError::UnknownPeer)
}

fn can_delete_messages(peer: &Peer) -> bool {
    let Peer::Group(group) = peer else { return false };
    let (creator, rights) = match &group.raw {
        tl::enums::Chat::Channel(channel) => (channel.creator, &channel.admin_rights),
        tl::enums::Chat::Chat(chat) => (chat.creator, &chat.admin_rights),
        _ => return false,
    };
    creator || rights.as_ref().is_some_and(|tl::enums::ChatAdminRights::Rights(r)| r.delete_messages)
}

/// Whether the account may remove and restrict members of a group.
fn can_moderate(peer: &Peer) -> bool {
    let Peer::Group(group) = peer else {
        return false;
    };
    match &group.raw {
        tl::enums::Chat::Channel(channel) => {
            channel.creator
                || channel.admin_rights.as_ref().is_some_and(|rights| {
                    let tl::enums::ChatAdminRights::Rights(rights) = rights;
                    rights.ban_users
                })
        }
        tl::enums::Chat::Chat(chat) => chat.creator || chat.admin_rights.is_some(),
        _ => false,
    }
}

/// Whether the account may make others admins: Telegram checks `add_admins`, not `ban_users`.
fn can_promote(peer: &Peer) -> bool {
    let Peer::Group(group) = peer else {
        return false;
    };
    match &group.raw {
        tl::enums::Chat::Channel(channel) => {
            channel.creator
                || channel.admin_rights.as_ref().is_some_and(|rights| {
                    let tl::enums::ChatAdminRights::Rights(rights) = rights;
                    rights.add_admins
                })
        }
        // Basic groups: only the creator appoints admins.
        tl::enums::Chat::Chat(chat) => chat.creator,
        _ => false,
    }
}

fn add_user(snapshot: &mut StateSnapshot, user_ids: &mut HashSet<EntityId>, user: &User) {
    let user = user_model(user);
    if user_ids.insert(user.id.clone()) {
        snapshot.users.push(user);
    }
}

fn describe(message: &Message, own_id: PeerId) -> Option<TelegramMessage> {
    let chat = message_model(message, own_id)?;
    let author = message
        .sender()
        .or_else(|| {
            message
                .peer()
                .filter(|peer| peer_id(peer.id()) == chat.message.author)
        })
        .filter(|peer| peer_id(peer.id()) == chat.message.author)
        .map(|peer| match peer {
            Peer::User(user) => user_model(user),
            peer => UnifiedUser {
                id: peer_id(peer.id()),
                display_name: peer.name().unwrap_or("Telegram").to_owned(),
                avatar_url: None,
            },
        });
    Some(TelegramMessage {
        chat,
        author,
        text: crate::markdown::entities_to_composer(
            message.text(),
            message.fmt_entities().map_or(&[], Vec::as_slice),
        ),
        reactions_partial: message_reactions(message).is_some_and(|reactions| reactions.min),
        thread: crate::convert::reply_thread(message),
    })
}

fn convert_update(update: Update, own_id: PeerId) -> Option<TelegramEvent> {
    match update {
        Update::NewMessage(message) => {
            describe(&message, own_id).map(|message| TelegramEvent::NewMessage(Arc::new(message)))
        }
        Update::MessageEdited(message) => describe(&message, own_id)
            .map(|message| TelegramEvent::MessageEdited(Arc::new(message))),
        Update::MessageDeleted(update) if !update.messages().is_empty() => {
            let peer = update.channel_id().and_then(PeerId::channel);
            Some(TelegramEvent::MessageDeleted {
                channel: peer.map(peer_id),
                messages: update
                    .into_messages()
                    .into_iter()
                    .map(|id| message_id(peer, id))
                    .collect(),
            })
        }
        Update::Raw(update) => convert_raw_update(update.raw),
        _ => None,
    }
}

fn convert_raw_update(update: tl::enums::Update) -> Option<TelegramEvent> {
    match update {
        tl::enums::Update::ReadHistoryOutbox(update) => Some(dialog_change(
            PeerId::from(update.peer),
            DialogChange::Outbox(update.max_id),
        )),
        tl::enums::Update::ReadChannelOutbox(update) => PeerId::channel(update.channel_id)
            .map(|peer| dialog_change(peer, DialogChange::Outbox(update.max_id))),
        // A bot's topics are not listed as chats of their own.
        tl::enums::Update::ReadHistoryInbox(update) if update.top_msg_id.is_none() => {
            Some(inbox_read(PeerId::from(update.peer), update.max_id, update.still_unread_count))
        }
        tl::enums::Update::ReadChannelInbox(update) => PeerId::channel(update.channel_id)
            .map(|peer| inbox_read(peer, update.max_id, update.still_unread_count)),
        tl::enums::Update::UserTyping(update) => {
            let user = PeerId::user(update.user_id)?;
            typing_event(user, user, update.action)
        }
        tl::enums::Update::ChatUserTyping(update) => typing_event(
            PeerId::chat(update.chat_id)?,
            PeerId::from(update.from_id),
            update.action,
        ),
        tl::enums::Update::ChannelUserTyping(update) => typing_event(
            PeerId::channel(update.channel_id)?,
            PeerId::from(update.from_id),
            update.action,
        ),
        tl::enums::Update::UserName(update) => {
            // The editable username is the primary one; otherwise any active collectible.
            let username = update
                .usernames
                .into_iter()
                .map(|tl::enums::Username::Username(username)| username)
                .filter(|username| username.active)
                .max_by_key(|username| username.editable)
                .map(|username| username.username);
            Some(TelegramEvent::UserName {
                user: peer_id(PeerId::user(update.user_id)?),
                name: format!("{} {}", update.first_name, update.last_name).trim().to_owned(),
                username: username.unwrap_or_default(),
            })
        }
        tl::enums::Update::Story(_) | tl::enums::Update::ReadStories(_) => Some(TelegramEvent::StoriesChanged),
        tl::enums::Update::UserStatus(update) => Some(TelegramEvent::UserStatus(
            peer_id(PeerId::user(update.user_id)?),
            UserPresence::from(&update.status),
        )),
        tl::enums::Update::FolderPeers(update) => Some(TelegramEvent::DialogStateChanged(
            update
                .folder_peers
                .into_iter()
                .map(|tl::enums::FolderPeer::Peer(folder)| {
                    (
                        peer_id(PeerId::from(folder.peer)),
                        DialogChange::Folder(folder.folder_id),
                    )
                })
                .collect(),
        )),
        tl::enums::Update::NotifySettings(update) => {
            let tl::enums::NotifyPeer::Peer(peer) = update.peer else {
                return Some(TelegramEvent::DialogsChanged);
            };
            let tl::enums::PeerNotifySettings::Settings(settings) = update.notify_settings;
            Some(dialog_change(
                PeerId::from(peer.peer),
                DialogChange::MuteUntil(settings.mute_until.unwrap_or(DialogState::MUTE_DEFAULT)),
            ))
        }
        tl::enums::Update::MessageReactions(update) => {
            let peer = PeerId::from(update.peer);
            let tl::enums::MessageReactions::Reactions(reactions) = update.reactions;
            Some(TelegramEvent::ReactionsChanged {
                channel: peer_id(peer),
                message: message_id(Some(peer), update.msg_id),
                reactions: reaction_models(&reactions),
                partial: reactions.min,
            })
        }
        tl::enums::Update::PinnedMessages(update) => Some(TelegramEvent::PinnedChanged(peer_id(
            PeerId::from(update.peer),
        ))),
        tl::enums::Update::PinnedChannelMessages(update) => {
            PeerId::channel(update.channel_id).map(|id| TelegramEvent::PinnedChanged(peer_id(id)))
        }
        tl::enums::Update::DraftMessage(update) => drafts::draft_event(update),
        // A topic's read carries no unread count, so the list is loaded again.
        tl::enums::Update::ReadHistoryInbox(_)
        | tl::enums::Update::ReadChannelDiscussionInbox(_)
        | tl::enums::Update::DialogFilter(_)
        | tl::enums::Update::DialogFilterOrder(_)
        | tl::enums::Update::DialogPinned(_)
        | tl::enums::Update::PinnedDialogs(_)
        | tl::enums::Update::DialogFilters
        | tl::enums::Update::DialogUnreadMark(_) => Some(TelegramEvent::DialogsChanged),
        _ => None,
    }
}

fn inbox_read(peer: PeerId, max_id: i32, unread: i32) -> TelegramEvent {
    TelegramEvent::InboxRead {
        channel: peer_id(peer),
        last_read: message_id(Some(peer), max_id),
        unread: unread.max(0) as u32,
    }
}

fn dialog_change(peer: PeerId, change: DialogChange) -> TelegramEvent {
    TelegramEvent::DialogStateChanged(vec![(peer_id(peer), change)])
}

fn typing_event(
    channel: PeerId,
    user: PeerId,
    action: tl::enums::SendMessageAction,
) -> Option<TelegramEvent> {
    use tl::enums::SendMessageAction;
    let active = match action {
        SendMessageAction::SendMessageTypingAction => true,
        SendMessageAction::SendMessageCancelAction => false,
        _ => return None,
    };
    Some(TelegramEvent::Typing {
        channel: peer_id(channel),
        user: peer_id(user),
        active,
    })
}

fn pinned_search_filter(id: PeerId) -> Option<tl::enums::MessagesFilter> {
    (id.kind() != PeerKind::Channel).then_some(tl::enums::MessagesFilter::InputMessagesFilterPinned)
}

#[test]
fn private_and_basic_group_pins_require_peer_scoped_search() {
    for peer in [PeerId::user(42).unwrap(), PeerId::chat(42).unwrap()] {
        assert!(matches!(
            pinned_search_filter(peer),
            Some(tl::enums::MessagesFilter::InputMessagesFilterPinned)
        ));
    }
    assert!(pinned_search_filter(PeerId::channel(42).unwrap()).is_none());
}

fn missing_pin(error: &InvocationError) -> bool {
    // get_pinned_message always asks for InputMessage::Pinned. Some peers
    // return an empty ID error instead of an empty list when there is no pin.
    error.is("PINNED_MESSAGE_ID_INVALID") || error.is("MESSAGE_IDS_EMPTY")
}

fn same_emoji(a: &str, b: &str) -> bool {
    a.trim_end_matches('\u{fe0f}') == b.trim_end_matches('\u{fe0f}')
}

fn emoji_matches(reaction: &tl::enums::Reaction, emoji: &str) -> bool {
    match reaction {
        tl::enums::Reaction::Emoji(value) => same_emoji(&value.emoticon, emoji),
        tl::enums::Reaction::CustomEmoji(value) => MessageReaction::document(emoji) == Some(value.document_id),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_cannot_wrap_or_fall_back_to_immediate_delivery() {
        use std::time::{Duration, UNIX_EPOCH};
        let now = UNIX_EPOCH + Duration::from_secs(100);
        assert!(schedule_time(160, now).is_ok());
        for at in [
            -1,
            0,
            99,
            159,
            i64::from(i32::MAX - 1),
            i64::from(i32::MAX),
            i64::MAX,
        ] {
            assert!(schedule_time(at, now).is_err());
        }
    }

    #[test]
    fn history_thumbnail_handles_are_scoped_single_use_and_expire() {
        let channel = peer_id(PeerId::chat(42).unwrap());
        let other = peer_id(PeerId::chat(43).unwrap());
        let id = message_id(None, 7);
        let mut cache = HistoryThumbs::default();
        let now = std::time::Instant::now();
        cache
            .entries
            .push_back((channel.clone(), id.clone(), now, Thumbs::default()));
        assert!(cache.take(&other, &id).is_none());
        assert!(cache.take(&channel, &id).is_some());
        assert!(cache.take(&channel, &id).is_none());
        cache.entries.push_back((
            channel.clone(),
            id.clone(),
            now - std::time::Duration::from_secs(61),
            Thumbs::default(),
        ));
        assert!(cache.take(&channel, &id).is_none());
    }

    #[test]
    fn photo_spoiler_requires_exact_reveal_and_rejects_expiring_media() {
        let photo = |spoiler, ttl_seconds| {
            let media = tl::types::MessageMediaPhoto {
                spoiler,
                ttl_seconds,
                photo: Some(tl::types::PhotoEmpty { id: -7 }.into()),
                live_photo: false,
                video: None,
            };
            let Some(Media::Photo(photo)) = Media::from_raw(media.into()) else {
                panic!()
            };
            photo
        };
        assert!(photo_access(&photo(false, None), None));
        assert!(!photo_access(&photo(true, None), None));
        assert!(!photo_access(&photo(true, None), Some(-8)));
        assert!(photo_access(&photo(true, None), Some(-7)));
        assert!(!photo_access(&photo(true, Some(5)), Some(-7)));
    }

    #[test]
    fn treats_an_empty_pin_as_missing_without_hiding_other_rpc_errors() {
        let rpc = |name: &str| {
            InvocationError::Rpc(grammers_mtsender::RpcError::from(tl::types::RpcError {
                error_code: 400,
                error_message: name.to_owned(),
            }))
        };
        assert!(missing_pin(&rpc("MESSAGE_IDS_EMPTY")));
        assert!(missing_pin(&rpc("PINNED_MESSAGE_ID_INVALID")));
        assert!(!missing_pin(&rpc("CHANNEL_PRIVATE")));
    }

    #[test]
    fn raw_read_typing_and_folder_updates_use_their_dialog_peer() {
        let user = PeerId::user(7).unwrap();
        let group = PeerId::chat(42).unwrap();
        let raw_user = tl::enums::Peer::User(tl::types::PeerUser { user_id: 7 });
        let typing = tl::enums::Update::ChatUserTyping(tl::types::UpdateChatUserTyping {
            chat_id: 42,
            from_id: raw_user.clone(),
            action: tl::enums::SendMessageAction::SendMessageTypingAction,
        });
        assert!(
            matches!(convert_raw_update(typing), Some(TelegramEvent::Typing {
            channel, user: author, active: true,
        }) if channel == peer_id(group) && author == peer_id(user))
        );
        let read = tl::enums::Update::ReadHistoryOutbox(tl::types::UpdateReadHistoryOutbox {
            peer: raw_user.clone(),
            max_id: 10,
            pts: 1,
            pts_count: 1,
        });
        assert!(
            matches!(convert_raw_update(read), Some(TelegramEvent::DialogStateChanged(changes))
            if changes == [(peer_id(user), DialogChange::Outbox(10))])
        );
        let inbox = tl::enums::Update::ReadChannelInbox(tl::types::UpdateReadChannelInbox {
            folder_id: None,
            channel_id: 42,
            max_id: 10,
            still_unread_count: 3,
            pts: 1,
        });
        let channel = PeerId::channel(42).unwrap();
        assert!(
            matches!(convert_raw_update(inbox), Some(TelegramEvent::InboxRead { channel: id, last_read, unread: 3 })
            if id == peer_id(channel) && last_read == message_id(Some(channel), 10))
        );
        let archive = tl::enums::Update::FolderPeers(tl::types::UpdateFolderPeers {
            folder_peers: vec![tl::enums::FolderPeer::Peer(tl::types::FolderPeer {
                peer: raw_user,
                folder_id: 1,
            })],
            pts: 2,
            pts_count: 1,
        });
        assert!(
            matches!(convert_raw_update(archive), Some(TelegramEvent::DialogStateChanged(changes))
            if changes == [(peer_id(user), DialogChange::Folder(1))])
        );
        let status = tl::enums::Update::UserStatus(tl::types::UpdateUserStatus {
            user_id: 7,
            status: tl::enums::UserStatus::Online(tl::types::UserStatusOnline { expires: 100 }),
        });
        assert!(
            matches!(convert_raw_update(status), Some(TelegramEvent::UserStatus(id, UserPresence::OnlineUntil(100)))
            if id == peer_id(user))
        );
        let collectible = |username: &str, editable, active| {
            tl::enums::Username::Username(tl::types::Username {
                editable, active, deletable: false, expired: false, username: username.into(),
            })
        };
        let renamed = tl::enums::Update::UserName(tl::types::UpdateUserName {
            user_id: 7,
            first_name: "Ann".into(),
            last_name: String::new(),
            usernames: vec![collectible("old", false, false), collectible("nft", false, true), collectible("ann", true, true)],
        });
        assert!(matches!(convert_raw_update(renamed), Some(TelegramEvent::UserName { name, username, .. })
            if name == "Ann" && username == "ann"));
    }

    #[test]
    fn persists_dialog_state_and_does_not_move_read_receipts_backwards() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("telegram.session");
        let peer = PeerId::user(42).unwrap();
        let mut state = DialogState::default();
        state.apply(DialogChange::Outbox(50));
        state.apply(DialogChange::Outbox(45));
        state.apply(DialogChange::Folder(1));
        state.apply(DialogChange::MuteUntil(500));
        let session = FileSession::open(path.clone()).unwrap();
        session
            .replace_dialog_states(HashMap::from([(peer, state)]))
            .unwrap();
        drop(session);
        let session = FileSession::open(path).unwrap();
        let saved = session.dialog_states().unwrap()[&peer];
        assert_eq!(saved.read_outbox_max_id, 50);
        assert!(saved.archived() && saved.muted(400));
        assert!(!saved.muted(500));
        session.clear_account().unwrap();
        assert!(session.dialog_states().unwrap().is_empty());
    }

    #[test]
    fn raw_reaction_update_keeps_unicode_counts_and_chooses_by_order_flag() {
        let count = |reaction, chosen_order, count| {
            tl::enums::ReactionCount::Count(tl::types::ReactionCount {
                reaction,
                count,
                chosen_order,
            })
        };
        let peer = PeerId::channel(42).unwrap();
        let update = tl::enums::Update::MessageReactions(tl::types::UpdateMessageReactions {
            peer: tl::enums::Peer::Channel(tl::types::PeerChannel { channel_id: 42 }),
            msg_id: 7,
            top_msg_id: None,
            saved_peer_id: None,
            reactions: tl::enums::MessageReactions::Reactions(tl::types::MessageReactions {
                min: true,
                can_see_list: false,
                reactions_as_tags: false,
                results: vec![
                    count(
                        tl::enums::Reaction::Emoji(tl::types::ReactionEmoji {
                            emoticon: "👍".into(),
                        }),
                        Some(0),
                        3,
                    ),
                    count(tl::enums::Reaction::Paid, None, 10),
                    count(
                        tl::enums::Reaction::CustomEmoji(tl::types::ReactionCustomEmoji {
                            document_id: 10,
                        }),
                        Some(1),
                        2,
                    ),
                ],
                recent_reactions: None,
                top_reactors: None,
            }),
        });
        let Some(TelegramEvent::ReactionsChanged {
            channel,
            message,
            reactions,
            partial,
        }) = convert_raw_update(update)
        else {
            panic!("reaction update")
        };
        assert_eq!(channel, peer_id(peer));
        assert_eq!(message, message_id(Some(peer), 7));
        assert!(partial);
        assert_eq!(
            reactions,
            [
                MessageReaction { emoji: "👍".into(), chosen: true, count: 3 },
                MessageReaction { emoji: "custom:10".into(), chosen: true, count: 2 },
            ],
            "a paid reaction is not shown"
        );
    }

    #[test]
    fn raw_pin_and_unpin_updates_identify_the_chat() {
        let group = convert_raw_update(tl::enums::Update::PinnedMessages(
            tl::types::UpdatePinnedMessages {
                pinned: true,
                peer: tl::enums::Peer::Chat(tl::types::PeerChat { chat_id: 42 }),
                messages: vec![7],
                pts: 1,
                pts_count: 1,
            },
        ));
        let channel = convert_raw_update(tl::enums::Update::PinnedChannelMessages(
            tl::types::UpdatePinnedChannelMessages {
                pinned: false,
                channel_id: 42,
                messages: vec![7],
                pts: 2,
                pts_count: 1,
            },
        ));
        assert!(
            matches!(group, Some(TelegramEvent::PinnedChanged(id)) if id == peer_id(PeerId::chat(42).unwrap()))
        );
        assert!(
            matches!(channel, Some(TelegramEvent::PinnedChanged(id)) if id == peer_id(PeerId::channel(42).unwrap()))
        );
    }
}

use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::SyncSender,
    },
    time::{Duration, Instant},
};

#[cfg(all(test, windows, feature = "fixture-preview", feature = "telegram"))]
use makepad_widgets::image_cache::ImageBuffer;
use makepad_widgets::image_cache::ImageCacheImpl;
use makepad_widgets::{html::HtmlLinkAction, *};
use napas_core::{
    markdown,
    model::{
        ChannelKind, ChatMessage, EntityId, PresenceStatus, RelationshipKind, StateSnapshot,
        UnifiedMessage,
    },
    storage::MessageHit,
};
use napas_discord::local::unix_millis;

#[cfg(feature = "telegram")]
use crate::chat_worker::MediaDraft;
#[cfg(all(feature = "telegram", not(target_os = "android")))]
use crate::telegram_media;
use crate::{
    App, ReactionStrip,
    chat_worker::{self, Request, Response, Service},
};

#[cfg(feature = "telegram")]
mod account;
#[cfg(feature = "telegram")]
mod account_settings;
#[cfg(feature = "telegram")]
mod folders;
pub(crate) mod custom_emoji;
mod format_keys;
mod board;
mod board_tools;
mod keys_help;
mod palette;
pub(crate) mod personas;
mod settings;
#[cfg(feature = "telegram")]
mod inline_bots;
#[cfg(feature = "telegram")]
mod overlays;
#[cfg(feature = "telegram")]
mod forums;
#[cfg(feature = "telegram")]
mod island;
#[cfg(all(windows, feature = "telegram"))]
mod notifications;
#[cfg(all(windows, feature = "telegram"))]
mod taskbar;
#[cfg(all(windows, feature = "spotify"))]
mod music;
#[cfg(feature = "telegram")]
mod moderation;
#[cfg(feature = "telegram")]
mod polls;
#[cfg(feature = "telegram")]
mod new_chat;
#[cfg(feature = "telegram")]
mod profile;
#[cfg(feature = "telegram")]
mod schedule;
#[cfg(feature = "telegram")]
mod forward;
#[cfg(feature = "telegram")]
mod share;
#[cfg(feature = "telegram")]
mod stickers;
#[cfg(feature = "telegram")]
mod suggestions;
#[cfg(feature = "telegram")]
mod gallery;
#[cfg(feature = "telegram")]
mod stories;

mod actions;
#[cfg(feature = "telegram")]
mod camera;
mod compose;
#[cfg(feature = "telegram")]
mod links;
#[cfg(all(windows, feature = "link-inspector"))]
mod inspector;
#[cfg(feature = "telegram")]
mod media;
mod menu;
#[cfg(feature = "telegram")]
mod reminders;
mod responses;
mod rows;
mod home;
mod screen;
#[cfg(feature = "telegram")]
mod video;
mod unsent;
#[cfg(all(test, windows, feature = "fixture-preview", feature = "telegram"))]
mod telegram_tests;
#[cfg(feature = "telegram")]
mod voice;

use rows::*;
#[cfg(feature = "telegram")]
pub(crate) use rows::video_kind;

const MAX_CHAT_RESPONSES_PER_SIGNAL: usize = 24;
const CHAT_SIGNAL_BUDGET: Duration = Duration::from_millis(8);

#[cfg(feature = "telegram")]
const QUICK_REACTIONS: [(&[LiveId], &str); 6] = [
    (ids!(react_fire), "🔥"),
    (ids!(react_heart), "❤"),
    (ids!(react_like), "👍"),
    (ids!(react_laugh), "😁"),
    (ids!(react_cry), "😭"),
    (ids!(react_shock), "🤯"),
];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Guilds,
    All,
    Direct,
    Groups,
    Friends,
}

#[derive(Clone, Debug, PartialEq)]
enum Destination {
    Folder(EntityId),
    Guild(EntityId),
    Channel(EntityId),
    /// A public chat found by global search, opened through its username.
    #[cfg(feature = "telegram")]
    Public(String),
}

struct NavEntry {
    label: String,
    target: Destination,
    counts: String,
    preview: String,
    time: String,
    pinned: bool,
    #[cfg(feature = "telegram")]
    outgoing_id: Option<i32>,
}

impl NavEntry {
    fn new(label: String, target: Destination) -> Self {
        Self {
            label,
            target,
            counts: String::new(),
            preview: String::new(),
            time: String::new(),
            pinned: false,
            #[cfg(feature = "telegram")]
            outgoing_id: None,
        }
    }
}

#[cfg(feature = "telegram")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum TelegramFolder {
    #[default]
    All,
    Direct,
    Groups,
    Channels,
    Bots,
    Archive,
    Custom(i32),
}

enum Compose {
    Reply(EntityId),
    Edit(EntityId),
}

struct RightPress {
    message: EntityId,
    /// Left button: opens no menu, and inside its own message it leaves the text to be selected.
    primary: bool,
    /// Pressed on the message itself, not on the empty space beside it.
    inside: bool,
    at: DVec2,
    /// The selection before the drag, kept while the dragged range changes.
    base: HashSet<EntityId>,
    dragging: bool,
}

struct MessageMenu {
    selected: String,
    message: EntityId,
    bounds: Rect,
}

struct PostLink {
    url: String,
    site: String,
    title: String,
    description: String,
}

struct PostPhoto {
    texture: Texture,
    aspect: f64,
}

#[cfg(feature = "telegram")]
struct Lightbox {
    #[cfg(not(target_os = "android"))]
    channel: EntityId,
    #[cfg(not(target_os = "android"))]
    message: EntityId,
    #[cfg(not(target_os = "android"))]
    revealed: Option<i64>,
    filename: String,
    /// Set when the Lightbox plays a video instead of showing a photo.
    video: Option<VideoKind>,
    /// Message ids of the album the photo belongs to; arrows step through them.
    album: Vec<EntityId>,
    at: usize,
    /// Shows the open profile's photos; arrows step through them.
    profile: bool,
    /// Shows these stories, `at` first; arrows step through them.
    #[cfg(feature = "telegram")]
    stories: Vec<napas_telegram::Story>,
}

struct PostPreview {
    photo: Option<PostPhoto>,
    link: Option<PostLink>,
}

/// Per-message render cache. Parsing Markdown and shaping text on every frame of
/// every visible row is the hottest path while scrolling a chat.
struct FormattedBody {
    html: String,
    plain: String,
    /// (font size, measured width of the trimmed plain text)
    width: Option<(f64, f64)>,
    /// (font size, wrap width, width of the last wrapped row) for the time beside the text.
    last_row: Option<(f64, f64, Option<f64>)>,
}

impl FormattedBody {
    fn new(body: &str, revealed: Option<&HashSet<usize>>) -> Self {
        let default = HashSet::new();
        Self {
            html: markdown::render(body, revealed.unwrap_or(&default), unix_millis() / 1_000),
            plain: markdown::plain_text(body),
            width: None,
            last_row: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct ChatInsets {
    top: f64,
    bottom: f64,
}

impl Default for ChatInsets {
    fn default() -> Self {
        Self {
            top: 8.0,
            bottom: 8.0,
        }
    }
}

impl ChatInsets {
    fn apply_to_row(self, row: &WidgetRef, index: usize, count: usize, top: f64, bottom: f64) {
        // Space belongs to the boundary rows so PortalList indices still map to messages.
        if let Some(mut view) = row.as_view().borrow_mut() {
            view.layout.padding.top = top + if index == 0 { self.top } else { 0.0 };
            view.layout.padding.bottom =
                bottom + if index + 1 == count { self.bottom } else { 0.0 };
        }
    }

    fn anchor_offset(self, index: Option<usize>) -> f64 {
        if index.is_some_and(|index| index > 0) {
            self.top
        } else {
            0.0
        }
    }
}

#[cfg(feature = "telegram")]
fn cache_preview<T>(
    cache: &mut HashMap<EntityId, Option<T>>,
    order: &mut std::collections::VecDeque<EntityId>,
    limit: usize,
    id: EntityId,
    value: Option<T>,
) {
    if cache.insert(id.clone(), value).is_none() {
        order.push_back(id);
    }
    if order.len() > limit
        && let Some(oldest) = order.pop_front()
    {
        cache.remove(&oldest);
    }
}

#[cfg(all(test, feature = "telegram"))]
#[test]
fn visible_avatars_are_queued_together_without_duplicates_or_empty_photos() {
    let (sender, requests) = std::sync::mpsc::sync_channel(32);
    let mut chat = ChatUi {
        service: Service::Telegram,
        outgoing: Some(sender),
        ..Default::default()
    };
    for index in 0..12 {
        let peer = EntityId {
            service: napas_core::model::ServiceId("telegram".into()),
            remote: index.to_string(),
        };
        chat.telegram_dialogs.insert(
            peer.clone(),
            napas_telegram::DialogState {
                photo_id: Some(index),
                ..Default::default()
            },
        );
        chat.avatar_photo(&peer);
        chat.avatar_photo(&peer);
    }
    for index in 1..=8 {
        assert!(
            matches!(requests.try_recv(), Ok(Request::DialogPhoto(0, peer)) if peer.remote == index.to_string())
        );
    }
    assert!(requests.try_recv().is_err());
}

#[cfg(all(test, feature = "telegram"))]
#[test]
fn forwarded_messages_name_their_origin() {
    use napas_core::model::{Forwarded, ServiceId, UnifiedMessage, UnifiedUser};
    let id = |remote: &str| EntityId { service: ServiceId("telegram".into()), remote: remote.into() };
    let mut chat = ChatUi::default();
    // The first user is the account itself.
    chat.snapshot.users.push(UnifiedUser { id: id("1"), display_name: "Я".into(), avatar_url: None });
    chat.snapshot.users.push(UnifiedUser { id: id("7"), display_name: "Илья".into(), avatar_url: None });
    let row = |forwarded| ChatMessage {
        grouped_id: None,
        voice_waveform: None,
        voice_duration: None,
        message: UnifiedMessage { id: id("m"), channel: id("c"), author: id("a"), sent_at_unix_ms: 0, body: String::new(), attachments: vec![] },
        reply_to: None,
        reply_preview: None,
        edited_at_ms: None,
        deleted_at_ms: None,
        has_edits: false,
        reactions: vec![],
        comments: None,
        extras: napas_core::model::MessageExtras { forwarded, ..Default::default() },
    };
    assert_eq!(chat.forward_line(&row(None)), None);
    let from = |name: Option<&str>, peer: Option<&str>| {
        chat.forward_line(&row(Some(Forwarded { name: name.map(Into::into), peer: peer.map(Into::into) }))).unwrap()
    };
    assert_eq!(from(None, Some("7")), "Переслано от Илья");
    assert_eq!(from(Some("Анна"), None), "Переслано от Анна");
    assert_eq!(from(Some("Анна"), Some("7")), "Переслано от Илья (Анна)");
    assert_eq!(from(None, None), "Переслано от скрытого пользователя");
    assert_eq!(from(None, Some("1")), "Переслано от Вас");
}

#[cfg(all(test, feature = "telegram"))]
#[test]
fn preview_cache_bounds_misses_and_counts_duplicate_responses_once() {
    let id = |remote: &str| EntityId {
        service: napas_core::model::ServiceId("telegram".into()),
        remote: remote.into(),
    };
    let (mut cache, mut order) = Default::default();
    cache_preview(&mut cache, &mut order, 2, id("1"), None);
    cache_preview(&mut cache, &mut order, 2, id("2"), Some(2));
    cache_preview(&mut cache, &mut order, 2, id("2"), Some(20));
    cache_preview(&mut cache, &mut order, 2, id("3"), None);
    assert_eq!(order, [id("2"), id("3")]);
    assert_eq!(cache.get(&id("2")), Some(&Some(20)));
    assert_eq!(cache.get(&id("3")), Some(&None));
    assert!(!cache.contains_key(&id("1")));
}

#[cfg(feature = "telegram")]
struct OlderHistory {
    synced: bool,
    has_more: bool,
    pending: Option<EntityId>,
    near_start: bool,
}

#[cfg(feature = "telegram")]
fn near_history_start(list: &PortalListRef) -> bool {
    list.first_id() <= list.visible_items().clamp(5, 25)
}

#[cfg(feature = "telegram")]
impl Default for OlderHistory {
    fn default() -> Self {
        Self {
            synced: false,
            has_more: true,
            pending: None,
            near_start: false,
        }
    }
}

#[cfg(all(feature = "telegram", not(target_os = "android")))]
enum DesktopResult {
    Draft(Result<Option<MediaDraft>, String>),
    Save(EntityId, EntityId, Option<std::path::PathBuf>, Option<i64>),
    ProfilePhoto(Option<std::path::PathBuf>),
}

#[derive(Default)]
pub struct ChatUi {
    #[cfg(feature = "telegram")]
    suggestions: suggestions::Suggestions,
    #[cfg(feature = "telegram")]
    gallery: gallery::Gallery,
    #[cfg(feature = "telegram")]
    picker: stickers::Picker,
    #[cfg(feature = "telegram")]
    voice: voice::VoiceUi,
    #[cfg(feature = "telegram")]
    camera: camera::CameraUi,
    #[cfg(feature = "telegram")]
    links: links::LinkUi,
    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    desktop_pending: std::cell::Cell<bool>,
    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    desktop_results: ToUIReceiver<(u64, DesktopResult)>,
    pub(super) outgoing: Option<SyncSender<Request>>,
    pub(super) incoming: ToUIReceiver<Response>,
    deferred_refresh: Option<bool>,
    pub(super) snapshot: StateSnapshot,
    pub(super) service: Service,
    pub(super) home: bool,
    board: board::BoardUi,
    /// The chats in the home page's unread rows.
    home_unread: Vec<EntityId>,
    #[cfg(feature = "telegram")]
    away: home::Away,
    #[cfg(feature = "telegram")]
    reminders: Vec<home::Reminder>,
    /// The settings page open over the home screen.
    pub(super) settings: Option<settings::SettingsPage>,
    /// The settings were opened from the home page, not from a chat.
    settings_from_home: bool,
    settings_from_board: bool,
    disabled: [bool; 2],
    pub(super) reopen_service: bool,
    focus_search: bool,
    cache_pending: bool,
    telegram_name: Option<String>,
    #[cfg(feature = "telegram")]
    folder: TelegramFolder,
    #[cfg(feature = "telegram")]
    folders: Vec<napas_telegram::DialogFolder>,
    /// The custom folder picked in settings for renaming, moving or deleting.
    #[cfg(feature = "telegram")]
    settings_folder: Option<i32>,
    #[cfg(feature = "telegram")]
    confirm_folder_delete: bool,
    #[cfg(feature = "telegram")]
    bots: HashSet<EntityId>,
    #[cfg(feature = "telegram")]
    telegram_dialogs: HashMap<EntityId, napas_telegram::DialogState>,
    #[cfg(feature = "telegram")]
    presence: HashMap<EntityId, napas_telegram::UserPresence>,
    #[cfg(feature = "telegram")]
    dialog_menu: Option<overlays::DialogMenu>,
    #[cfg(feature = "telegram")]
    modal: Option<overlays::Modal>,
    /// The chat of the side panel.
    #[cfg(feature = "telegram")]
    profile: Option<EntityId>,
    /// Where each chat row of the list was drawn, for its right-click menu.
    #[cfg(feature = "telegram")]
    dialog_areas: Vec<(EntityId, Area)>,
    /// Forums whose topics are listed under them in the chat list.
    #[cfg(feature = "telegram")]
    forums_open: HashSet<EntityId>,
    /// The chat whose profile card is open, and the card once it arrived.
    /// The message whose author the next click on «Исключить» removes.
    #[cfg(feature = "telegram")]
    confirm_kick: Option<EntityId>,
    /// The settings box's contacts and sessions, and the row the next click removes.
    #[cfg(feature = "telegram")]
    contacts: Vec<napas_telegram::Contact>,
    #[cfg(feature = "telegram")]
    confirm_contact: Option<EntityId>,
    #[cfg(feature = "telegram")]
    sessions: Vec<napas_telegram::AccountSession>,
    #[cfg(feature = "telegram")]
    confirm_session: Option<i64>,
    /// Whether the open profile's person is a contact; `None` hides «В контакты».
    #[cfg(feature = "telegram")]
    profile_contact: Option<bool>,
    /// The chat where sending while the legend sleeps was already confirmed once.
    sleep_confirmed: Option<EntityId>,
    /// When the legend wakes up (unix seconds): the default time for scheduled sending.
    pub(crate) sleep_wake: Option<i64>,
    /// Whether the open profile's person is watched by the presence tracker (None: not known yet).
    profile_watched: Option<bool>,
    /// Link inspector: the unwound redirect chain of the open link, or why it failed.
    #[cfg(all(windows, feature = "link-inspector"))]
    link_hops: Option<Result<Vec<crate::link_worker::Hop>, String>>,
    #[cfg(all(windows, feature = "link-inspector"))]
    link_incoming: ToUIReceiver<crate::link_worker::Unwound>,
    /// Loads the map of the location form while it is open.
    #[cfg(all(windows, feature = "link-inspector"))]
    map: Option<tokio::sync::mpsc::UnboundedSender<Vec<crate::map_view::Tile>>>,
    #[cfg(all(windows, feature = "link-inspector"))]
    map_incoming: ToUIReceiver<crate::map_worker::Loaded>,
    /// Forums whose topic list was asked for and has not failed since.
    #[cfg(feature = "telegram")]
    topics_requested: HashSet<EntityId>,
    #[cfg(feature = "telegram")]
    confirm_unpin_all: bool,
    confirm_clear_history: bool,
    /// The chat the next click on «Удалить» in its menu removes.
    #[cfg(feature = "telegram")]
    remove_dialog: Option<EntityId>,
    #[cfg(feature = "telegram")]
    telegram_status_timer: Timer,
    #[cfg(feature = "telegram")]
    telegram_connecting: bool,
    #[cfg(feature = "telegram")]
    pub(super) pending_read: Option<EntityId>,
    #[cfg(feature = "telegram")]
    telegram_status_deadline: Option<i64>,
    #[cfg(feature = "telegram")]
    telegram_typing_at: i64,
    #[cfg(feature = "telegram")]
    pub(super) telegram: crate::telegram_ui::TelegramUi,
    tab: Tab,
    folders_closed: HashSet<EntityId>,
    guild: Option<EntityId>,
    pub(crate) channel: Option<EntityId>,
    nav: Vec<NavEntry>,
    /// The sidebar's last-message line per chat, with the hash of the body it came from.
    nav_previews: HashMap<EntityId, (u64, String)>,
    #[cfg(feature = "telegram")]
    pub(super) photo_generation: u64,
    #[cfg(feature = "telegram")]
    pending_photos: HashSet<EntityId>,
    #[cfg(feature = "telegram")]
    photos: HashMap<EntityId, Option<Texture>>,
    #[cfg(feature = "telegram")]
    loaded_photos: std::collections::VecDeque<EntityId>,
    media_reveals: HashMap<EntityId, i64>,
    post_previews: HashMap<EntityId, Option<PostPreview>>,
    #[cfg(feature = "telegram")]
    originals: HashMap<EntityId, Option<UnifiedMessage>>,
    #[cfg(feature = "telegram")]
    original_order: std::collections::VecDeque<EntityId>,
    #[cfg(feature = "telegram")]
    pending_originals: HashSet<EntityId>,
    #[cfg(feature = "telegram")]
    pending_previews: HashSet<EntityId>,
    /// How many times in a row a preview did not load, when it was last tried and why it failed.
    #[cfg(feature = "telegram")]
    failed_previews: HashMap<EntityId, (u8, std::time::Instant, Option<String>)>,
    #[cfg(feature = "telegram")]
    preview_timer: Timer,
    #[cfg(feature = "telegram")]
    preview_order: std::collections::VecDeque<EntityId>,
    pub(super) rows: Vec<ChatMessage>,
    pub(super) pending: HashMap<EntityId, ChatMessage>,
    #[cfg(feature = "telegram")]
    pending_reactions: HashSet<EntityId>,
    saving: HashSet<EntityId>,
    formatted: HashMap<EntityId, FormattedBody>,
    revealed: HashMap<EntityId, HashSet<usize>>,
    compose: Option<Compose>,
    quote_source: Option<EntityId>,
    quote: Option<(String, i32)>,
    /// The draft that was in the field when editing a sent message began.
    draft_before_edit: String,
    /// The chat being opened was picked automatically (after a list load), not by the user.
    auto_opened: bool,
    pub(super) hits: Vec<MessageHit>,
    query: String,
    query_revision: u64,
    search_scope: Option<EntityId>,
    search_timer: Timer,
    /// Focuses the header search once it has been drawn visible.
    chat_search_focus: NextFrame,
    /// Public chats outside the dialog list matching the chat list search.
    #[cfg(feature = "telegram")]
    global_hits: Vec<napas_telegram::GlobalPeer>,
    #[cfg(feature = "telegram")]
    edit_loading: Option<EntityId>,
    page_revision: u64,
    opened_revision: Option<u64>,
    #[cfg(feature = "telegram")]
    older_history: OlderHistory,
    anchor: Option<EntityId>,
    highlight: Option<Timer>,
    opening_read: Option<napas_core::model::ReadState>,
    message_areas: Vec<(EntityId, Area)>,
    /// Messages picked with «Выбрать»; a click toggles one while any is picked.
    selected: HashSet<EntityId>,
    /// A right press on a message: a click opens its menu on release, a drag selects.
    right_press: Option<RightPress>,
    message_menu: Option<MessageMenu>,
    #[cfg(feature = "telegram")]
    pinned: Option<ChatMessage>,
    #[cfg(feature = "telegram")]
    comment_posts: HashMap<EntityId, UnifiedMessage>,
    edit_history_revision: u64,
    drafts: HashMap<EntityId, String>,
    /// Draft texts as the worker last stored them (Telegram cloud drafts).
    #[cfg(feature = "telegram")]
    stored_drafts: HashMap<EntityId, String>,
    #[cfg(feature = "telegram")]
    attachment_drafts: unsent::Media,
    /// Unsent work of the accounts not shown now, by the account's own user.
    unsent: HashMap<EntityId, unsent::Unsent>,
    #[cfg(feature = "telegram")]
    pending_media: HashMap<EntityId, MediaDraft>,
    /// Percent uploaded of pending rows that carry files.
    #[cfg(feature = "telegram")]
    upload_progress: HashMap<EntityId, u8>,
    #[cfg(feature = "telegram")]
    schedule_open: bool,
    #[cfg(feature = "telegram")]
    calendar: schedule::Calendar,
    #[cfg(feature = "telegram")]
    quiet: bool,
    #[cfg(feature = "telegram")]
    scheduled: HashMap<EntityId, schedule::Pending>,
    #[cfg(feature = "telegram")]
    lightbox: Option<Lightbox>,
    #[cfg(feature = "telegram")]
    /// A chat, and a message in it, to open once Telegram is ready.
    reminder_target: Option<(EntityId, Option<EntityId>)>,
    /// Photos of the open profile box and the one shown.
    #[cfg(feature = "telegram")]
    profile_photos: Vec<Texture>,
    #[cfg(feature = "telegram")]
    profile_photo_at: usize,
    #[cfg(feature = "telegram")]
    profile_stories: Vec<napas_telegram::Story>,
    #[cfg(feature = "telegram")]
    profile_card: Option<Box<napas_telegram::ProfileCard>>,
    /// Everyone with active stories, and whether their row is unfolded.
    #[cfg(feature = "telegram")]
    story_feed: Vec<napas_telegram::StoryPeer>,
    #[cfg(feature = "telegram")]
    story_feed_open: bool,
    #[cfg(feature = "telegram")]
    story_timer: Timer,
    /// Whose story the viewer shows.
    #[cfg(feature = "telegram")]
    story_peer: Option<(EntityId, String)>,
    /// The bot's keyboard under the composer: its message and its rows.
    #[cfg(feature = "telegram")]
    keyboard: Option<(EntityId, EntityId, Vec<Vec<napas_core::model::MessageButton>>)>,
    /// How videos play until Napas closes; `None` is full volume and normal speed.
    #[cfg(feature = "telegram")]
    video_volume: Option<f64>,
    #[cfg(feature = "telegram")]
    video_muted: bool,
    #[cfg(feature = "telegram")]
    video_rate: Option<f64>,
    /// Quarter turns clockwise of the open video.
    #[cfg(feature = "telegram")]
    video_turn: u8,
    /// The viewer made the window fullscreen; whether it was maximized before.
    #[cfg(feature = "telegram")]
    video_fullscreen: Option<bool>,
    /// The own profile as loaded, to tell a changed username apart.
    #[cfg(feature = "telegram")]
    own_profile: Option<napas_telegram::OwnProfile>,
    /// What the profile form last got from the server or sent to it, by [`profile::OWN_FIELDS`].
    #[cfg(feature = "telegram")]
    own_shown: [String; 4],
    #[cfg(feature = "telegram")]
    polls: polls::Polls,
    /// Votes on their way in multiple-choice polls: `(chosen on the server, chosen here)`.
    #[cfg(feature = "telegram")]
    voting: HashMap<EntityId, (Vec<Vec<u8>>, Vec<Vec<u8>>)>,
    /// A chat is being created, perhaps by a box that was closed since.
    #[cfg(feature = "telegram")]
    creating_chat: bool,
    #[cfg(feature = "telegram")]
    account: account_settings::AccountUi,
    #[cfg(feature = "telegram")]
    lightbox_revision: u64,
    typing: Option<EntityId>,
    typing_timer: Timer,
    #[cfg(feature = "telegram")]
    draft_timer: Timer,
    #[cfg(feature = "telegram")]
    inline: inline_bots::InlineBot,
    #[cfg(feature = "telegram")]
    island: island::Island,
    #[cfg(all(windows, feature = "telegram"))]
    notifications: notifications::Notifications,
    #[cfg(all(windows, feature = "telegram"))]
    badge: taskbar::Badge,
    #[cfg(all(windows, feature = "spotify"))]
    music: music::Music,
    peer_typing: Option<EntityId>,
    peer_timer: Timer,
    compact: bool,
    window_width: f64,
    window_height: f64,
    nav_open: bool,
    align_chat_top: bool,
    chat_insets: ChatInsets,
    palette: palette::Palette,
}

impl ChatUi {
    fn open_unread_count(&self) -> u32 {
        self.snapshot.read_states.iter()
            .find(|read| Some(&read.channel) == self.channel.as_ref())
            .and_then(|read| read.unread_count)
            .unwrap_or(0)
    }

    /// Whether the chat pane lists message hits instead of the open chat.
    /// A Telegram chat list search finds chats, so only the header search does.
    fn searching_messages(&self) -> bool {
        !self.query.is_empty() && (!self.is_telegram() || self.search_scope.is_some())
    }

    fn media_hidden(&self, message: &UnifiedMessage) -> bool {
        spoiler_id(message).is_some_and(|id| self.media_reveals.get(&message.id) != Some(&id))
    }

    fn replace_page(&mut self, rows: Vec<ChatMessage>) {
        self.media_reveals.retain(|id, media| {
            rows.iter()
                .any(|row| &row.message.id == id && spoiler_id(&row.message) == Some(*media))
        });
        if !self.formatted.is_empty() || !self.revealed.is_empty() {
            let previous: HashMap<_, _> = self
                .rows
                .iter()
                .map(|row| (&row.message.id, &row.message.body))
                .collect();
            let unchanged: HashSet<_> = rows
                .iter()
                .filter(|row| previous.get(&row.message.id).copied() == Some(&row.message.body))
                .map(|row| &row.message.id)
                .collect();
            self.formatted.retain(|id, _| unchanged.contains(id));
            self.revealed.retain(|id, _| unchanged.contains(id));
        }
        self.rows = rows;
    }

    #[cfg(feature = "telegram")]
    fn avatar_photo(&mut self, peer: &EntityId) -> Option<Texture> {
        // Topics have no photo of their own: they show their title's initial.
        if !self.is_telegram() || napas_telegram::split_topic(peer).is_some() {
            return None;
        }
        if let Some(photo) = self.photos.get(peer) {
            return photo.clone();
        }
        if self.dialog_state(peer).photo_id != Some(0)
            && self.pending_photos.len() < 8
            && !self.pending_photos.contains(peer)
            && self.send(Request::DialogPhoto(self.photo_generation, peer.clone()))
        {
            self.pending_photos.insert(peer.clone());
        }
        None
    }

    fn can_write(&self, channel: &napas_core::model::UnifiedChannel) -> bool {
        #[cfg(feature = "telegram")]
        if self.is_telegram() && self.links.preview(&channel.id) {
            // Opened from a link without joining: the join bar replaces the composer.
            return false;
        }
        #[cfg(feature = "telegram")]
        if self.is_telegram() && channel.kind == ChannelKind::Announcement {
            return self.dialog_state(&channel.id).can_post;
        }
        let _ = channel;
        true
    }

    fn read_only(&self) -> bool {
        self.channel.as_ref().is_some_and(|id| {
            self.snapshot
                .channels
                .iter()
                .find(|channel| &channel.id == id)
                .is_some_and(|channel| !self.can_write(channel))
        })
    }

    fn message_limit(&self) -> usize {
        if self.is_telegram() { 4096 } else { 2000 }
    }

    pub(super) fn is_telegram(&self) -> bool {
        #[cfg(feature = "telegram")]
        {
            self.service == Service::Telegram
        }
        #[cfg(not(feature = "telegram"))]
        {
            false
        }
    }

    pub(super) fn enabled(&self, service: Service) -> bool {
        !self.disabled[service.index()]
    }

    #[cfg(feature = "telegram")]
    fn rail_folders(&self) -> Vec<(TelegramFolder, &str)> {
        use TelegramFolder::*;
        let mut folders = vec![(All, "Все чаты")];
        if self.folders.is_empty() {
            folders.extend([
                (Channels, "Каналы"),
                (Direct, "Личные"),
                (Groups, "Группы"),
                (Bots, "Боты"),
            ]);
        } else {
            folders.extend(
                self.folders
                    .iter()
                    .map(|folder| (Custom(folder.id), folder.title.as_str())),
            );
        }
        folders.push((Archive, "Архив"));
        folders
    }

    #[cfg(feature = "telegram")]
    fn in_folder(
        &self,
        folder: TelegramFolder,
        channel: &napas_core::model::UnifiedChannel,
        unread: bool,
    ) -> bool {
        use TelegramFolder::*;
        let archived = self.dialog_state(&channel.id).archived();
        match folder {
            All => !archived,
            Archive => archived,
            Channels => !archived && channel.kind == ChannelKind::Announcement,
            Direct => {
                !archived && channel.kind == ChannelKind::Direct && !self.bots.contains(&channel.id)
            }
            Groups => {
                !archived && matches!(channel.kind, ChannelKind::GroupDirect | ChannelKind::Forum)
            }
            Bots => !archived && self.bots.contains(&channel.id),
            Custom(id) => self
                .folders
                .iter()
                .find(|folder| folder.id == id)
                .is_some_and(|folder| {
                    folder.included.contains(&channel.id)
                        || ((!folder.exclude_read || unread)
                            && folder.matching.contains(&channel.id))
                }),
        }
    }

    /// Unread chats of `folder`, for «Прочитать всё».
    #[cfg(feature = "telegram")]
    fn unread_in_folder(&self, folder: TelegramFolder) -> Vec<EntityId> {
        self.snapshot
            .channels
            .iter()
            .filter(|channel| self.has_unread(&channel.id) && self.in_folder(folder, channel, true))
            .map(|channel| channel.id.clone())
            .collect()
    }

    #[cfg(feature = "telegram")]
    fn folder_neighbor(&self, id: i32, up: bool) -> Option<(i32, i32)> {
        self.folders
            .windows(2)
            .find(|pair| pair[usize::from(up)].id == id)
            .map(|pair| (pair[0].id, pair[1].id))
    }

    #[cfg(feature = "telegram")]
    fn dialog_pin(&self, id: &EntityId) -> Option<(Option<i32>, bool)> {
        if let TelegramFolder::Custom(folder) = self.folder {
            let rule = self.folders.iter().find(|rule| rule.id == folder)?;
            return (rule.included.contains(id) || rule.matching.contains(id))
                .then(|| (Some(folder), rule.pinned.contains(id)));
        }
        if !matches!(self.folder, TelegramFolder::All | TelegramFolder::Archive) {
            return None;
        }
        self.snapshot
            .channels
            .iter()
            .find(|channel| &channel.id == id)
            .map(|channel| (None, channel.position.is_some()))
    }

    #[cfg(feature = "telegram")]
    fn has_unread(&self, channel: &EntityId) -> bool {
        self.snapshot
            .read_states
            .iter()
            .any(|read| &read.channel == channel && read.unread_count.is_some_and(|count| count > 0))
    }

    #[cfg(feature = "telegram")]
    fn has_mentions(&self, channel: &EntityId) -> bool {
        self.snapshot
            .read_states
            .iter()
            .any(|read| &read.channel == channel && read.mention_count > 0)
    }

    #[cfg(feature = "telegram")]
    fn dialog_state(&self, channel: &EntityId) -> napas_telegram::DialogState {
        self.telegram_dialogs
            .get(channel)
            .copied()
            .unwrap_or_default()
    }

    #[cfg(feature = "telegram")]
    fn saved_messages_id(&self) -> Option<&EntityId> {
        let account = &self.snapshot.users.first()?.id;
        self.snapshot
            .channels
            .iter()
            .any(|channel| &channel.id == account)
            .then_some(account)
    }

    #[cfg(feature = "telegram")]
    fn folder_badges(&self, entries: &[(TelegramFolder, &str)], now: i64) -> Vec<(usize, bool)> {
        let mut counts = vec![(0, true); entries.len()];
        let unread: std::collections::HashSet<_> = self
            .snapshot
            .read_states
            .iter()
            .filter(|r| r.unread_count.unwrap_or_default() > 0)
            .map(|r| &r.channel)
            .collect();
        for channel in self
            .snapshot
            .channels
            .iter()
            .filter(|c| unread.contains(&c.id))
        {
            let muted = self.chat_muted(&channel.id, now);
            for ((folder, _), (count, quiet)) in entries.iter().zip(&mut counts) {
                if !(muted && *folder == TelegramFolder::All)
                    && self.in_folder(*folder, channel, true)
                {
                    *count += 1;
                    *quiet &= muted;
                }
            }
        }
        counts
    }

    fn rebuild_navigation(&mut self) {
        self.nav.clear();
        let mut latest: HashMap<EntityId, &UnifiedMessage> = HashMap::new();
        for message in &self.snapshot.recent_messages {
            // A topic's latest message is also its forum's latest.
            #[cfg(feature = "telegram")]
            let forum = napas_telegram::split_topic(&message.channel).map(|(forum, _)| forum);
            #[cfg(not(feature = "telegram"))]
            let forum = None;
            for chat in std::iter::once(message.channel.clone()).chain(forum) {
                let last = latest.entry(chat).or_insert(message);
                if last.sent_at_unix_ms <= message.sent_at_unix_ms {
                    *last = message;
                }
            }
        }
        let reads: HashMap<_, _> = self
            .snapshot
            .read_states
            .iter()
            .map(|read| (&read.channel, read))
            .collect();
        if self.tab == Tab::Guilds && !self.is_telegram() {
            let mut folders: Vec<_> = self.snapshot.guild_folders.iter().collect();
            folders.sort_by_key(|folder| folder.position);
            let mut assigned = HashSet::new();
            for folder in folders {
                let closed = self.folders_closed.contains(&folder.id);
                let marker = if closed { "+" } else { "−" };
                let mut label = format!("{marker} {}", folder.name.as_deref().unwrap_or("Папка"));
                if let Some(color) = folder.color_rgb {
                    label.push_str(&format!(" · #{color:06X}"));
                }
                self.nav
                    .push(NavEntry::new(label, Destination::Folder(folder.id.clone())));
                for guild in &folder.guilds {
                    assigned.insert(guild);
                    if !closed
                        && let Some(guild) =
                            self.snapshot.guilds.iter().find(|item| &item.id == guild)
                    {
                        self.nav.push(NavEntry::new(
                            format!("  {}", guild.name),
                            Destination::Guild(guild.id.clone()),
                        ));
                    }
                }
            }
            self.nav.extend(
                self.snapshot
                    .guilds
                    .iter()
                    .filter(|guild| !assigned.contains(&guild.id))
                    .map(|guild| {
                        NavEntry::new(guild.name.clone(), Destination::Guild(guild.id.clone()))
                    }),
            );
        }
        let query = if self.search_scope.is_some() {
            String::new()
        } else {
            self.query.to_lowercase()
        };
        let mut channels: Vec<_> = self
            .snapshot
            .channels
            .iter()
            .filter(|channel| {
                #[cfg(feature = "telegram")]
                if self.is_telegram() {
                    if !query.is_empty() {
                        // Comment threads are all called "Комментарии": they are
                        // reached from their post, not by name.
                        return channel
                            .parent
                            .as_ref()
                            .is_none_or(|parent| self.is_forum(parent))
                            && channel.name.to_lowercase().contains(&query);
                    }
                    // Topics follow their forum below, once it is opened.
                    if channel.parent.is_some() {
                        return false;
                    }
                    let unread = reads.get(&channel.id).is_some_and(|read| {
                        read.unread_count.unwrap_or(0) != 0 || read.mention_count != 0
                    });
                    return self.in_folder(self.folder, channel, unread);
                }
                if !query.is_empty() {
                    return channel.name.to_lowercase().contains(&query);
                }
                match self.tab {
                    Tab::Guilds => {
                        self.guild.is_some()
                            && channel.guild == self.guild
                            && !matches!(
                                channel.kind,
                                ChannelKind::Category | ChannelKind::Voice | ChannelKind::Stage
                            )
                    }
                    Tab::Direct => channel.kind == ChannelKind::Direct,
                    Tab::Groups => channel.kind == ChannelKind::GroupDirect,
                    Tab::All => true,
                    Tab::Friends => false,
                }
            })
            .collect();
        let telegram = self.is_telegram();
        let pin_rank = |channel: &napas_core::model::UnifiedChannel| {
            #[cfg(not(feature = "telegram"))]
            let _ = channel;
            if telegram && query.is_empty() {
                #[cfg(feature = "telegram")]
                match self.folder {
                    TelegramFolder::All | TelegramFolder::Archive => {
                        channel.position.and_then(|rank| usize::try_from(rank).ok())
                    }
                    TelegramFolder::Custom(id) => self
                        .folders
                        .iter()
                        .find(|folder| folder.id == id)
                        .and_then(|folder| {
                            folder.pinned.iter().position(|peer| peer == &channel.id)
                        }),
                    _ => None,
                }
                #[cfg(not(feature = "telegram"))]
                None
            } else {
                None
            }
        };
        if self.tab == Tab::All || !query.is_empty() {
            channels.sort_by_key(|channel| {
                (
                    pin_rank(channel).unwrap_or(usize::MAX),
                    std::cmp::Reverse(
                        latest
                            .get(&channel.id)
                            .map(|message| message.sent_at_unix_ms),
                    ),
                )
            });
        } else {
            channels.sort_by_key(|channel| channel.position.unwrap_or(0));
        }
        // Only the chats listed now stay cached, so the map never outgrows the sidebar.
        let mut old_previews = std::mem::take(&mut self.nav_previews);
        let mut previews = HashMap::new();
        let mut entry = |channel: &napas_core::model::UnifiedChannel, pinned: bool| {
            let label = match channel.kind {
                ChannelKind::Text => format!("# {}", channel.name),
                // Telegram forums open like folders: their topics follow them.
                #[cfg(feature = "telegram")]
                ChannelKind::Forum if telegram => {
                    let marker = if self.forums_open.contains(&channel.id) {
                        "−"
                    } else {
                        "+"
                    };
                    format!("{} {marker}", channel.name)
                }
                ChannelKind::Forum => format!("[Форум] {}", channel.name),
                ChannelKind::Thread if telegram => format!("# {}", channel.name),
                _ => channel.name.clone(),
            };
            let mut counts = String::new();
            if let Some(read) = reads.get(&channel.id) {
                if let Some(count) = read.unread_count.filter(|count| *count > 0) {
                    counts = count.to_string();
                }
                if read.mention_count > 0 {
                    if !counts.is_empty() {
                        counts.push_str(" · ");
                    }
                    counts.push_str(&format!("@{}", read.mention_count));
                }
            }
            NavEntry {
                label,
                target: Destination::Channel(channel.id.clone()),
                counts,
                pinned,
                #[cfg(feature = "telegram")]
                outgoing_id: latest
                    .get(&channel.id)
                    .filter(|message| self.is_telegram() && self.owned(&message.author))
                    .and_then(|message| receipt_id(message)),
                time: latest
                    .get(&channel.id)
                    .map_or_else(String::new, |msg| dialog_time(msg.sent_at_unix_ms)),
                preview: match self
                    .drafts
                    .get(&channel.id)
                    .filter(|text| !text.trim().is_empty())
                {
                    Some(draft) => format!("Черновик: {}", preview(draft)),
                    None => latest.get(&channel.id).map_or_else(
                        || "Нет сообщений".to_owned(),
                        |message| {
                            message_preview(&mut old_previews, &mut previews, &channel.id, &message.body)
                        },
                    ),
                },
            }
        };
        let mut entries = Vec::with_capacity(channels.len());
        for channel in &channels {
            entries.push(entry(channel, pin_rank(channel).is_some()));
            #[cfg(feature = "telegram")]
            if telegram && query.is_empty() && self.forums_open.contains(&channel.id) {
                let mut topics: Vec<_> = self
                    .snapshot
                    .channels
                    .iter()
                    .filter(|topic| topic.parent.as_ref() == Some(&channel.id))
                    .collect();
                // Telegram's pinned topics first, then the most recently active.
                topics.sort_by_key(|topic| {
                    (
                        topic.position.unwrap_or(i32::MAX),
                        std::cmp::Reverse(
                            latest.get(&topic.id).map(|message| message.sent_at_unix_ms),
                        ),
                    )
                });
                entries.extend(
                    topics
                        .into_iter()
                        .map(|topic| entry(topic, topic.position.is_some())),
                );
            }
        }
        self.nav.extend(entries);
        self.nav_previews = previews;
        #[cfg(feature = "telegram")]
        if telegram && !query.is_empty() {
            let mut global = self
                .global_hits
                .iter()
                .filter(|peer| !channels.iter().any(|channel| channel.name == peer.title))
                .peekable();
            if global.peek().is_some() {
                self.nav.push(NavEntry::new(
                    "Глобальный поиск".to_owned(),
                    Destination::Folder(EntityId {
                        service: napas_core::model::ServiceId("telegram".into()),
                        remote: "global-search".into(),
                    }),
                ));
            }
            for peer in global {
                self.nav.push(NavEntry::new(
                    format!("{}  ·  @{}", peer.title, peer.username),
                    Destination::Public(peer.username.clone()),
                ));
            }
        }
    }

    fn user_name(&self, id: &EntityId) -> &str {
        self.snapshot
            .users
            .iter()
            .find(|user| &user.id == id)
            .map(|user| user.display_name.as_str())
            .or_else(|| {
                self.snapshot
                    .channels
                    .iter()
                    .find(|channel| &channel.id == id)
                    .map(|channel| channel.name.as_str())
            })
            .unwrap_or("Участник")
    }

    #[cfg(feature = "telegram")]
    fn reset_originals(&mut self) {
        self.pending_originals.clear();
        self.originals.clear();
        self.original_order.clear();
    }

    #[cfg(feature = "telegram")]
    fn request_original(&mut self, index: usize) {
        let row = &self.rows[index];
        let Some(id) = &row.reply_to else { return };
        if self.pending_originals.len() < 3
            && !self.pending_originals.contains(id)
            && !self.originals.contains_key(id)
            && !self.rows.iter().any(|item| &item.message.id == id)
            && self.send(Request::ReplyOriginal(
                self.page_revision,
                row.message.channel.clone(),
                row.message.id.clone(),
                id.clone(),
            ))
        {
            self.pending_originals.insert(id.clone());
        }
    }

    fn can_translate(&self, row: &ChatMessage) -> bool {
        let text = row.message.body.trim();
        crate::menu_prefs::on(crate::menu_prefs::TRANSLATE)
            && self.is_telegram()
            && row.deleted_at_ms.is_none()
            && !self.pending.contains_key(&row.message.id)
            && !self.saving.contains(&row.message.id)
            && !text.is_empty()
            && !text.contains("||")
            && !matches!(
                text,
                "[Фото]"
                    | "[Стикер]"
                    | "[Кружок]"
                    | "[Голосовое]"
                    | "[Видео]"
                    | "[Файл]"
                    | "[GIF]"
            )
    }

    /// «Переслано от …» above a forwarded message's text.
    fn forward_line(&self, row: &ChatMessage) -> Option<String> {
        let origin = row.extras.forwarded.as_ref()?;
        let peer = origin.peer.as_ref().map(|remote| EntityId { service: row.message.channel.service.clone(), remote: remote.clone() });
        let from = match (peer, &origin.name) {
            (Some(peer), Some(signature)) => format!("{} ({signature})", self.user_name(&peer)),
            (Some(peer), None) if self.owned(&peer) => "Вас".to_owned(),
            (Some(peer), None) => self.user_name(&peer).to_owned(),
            (None, Some(name)) => name.clone(),
            (None, None) => "скрытого пользователя".to_owned(),
        };
        Some(format!("Переслано от {from}"))
    }

    fn reply_quote(&self, row: &ChatMessage) -> Option<(&str, String)> {
        let id = row.reply_to.as_ref()?;
        let target = self
            .rows
            .iter()
            .map(|row| &row.message)
            .find(|item| &item.id == id);
        #[cfg(feature = "telegram")]
        let target = target.or_else(|| self.originals.get(id)?.as_ref());
        let target = target.filter(|item| item.channel == row.message.channel);
        let author = match target {
            Some(item) if self.owned(&item.author) => "Вы",
            Some(item) => self.user_name(&item.author),
            None => "Ответ",
        };
        if let Some((quote, _)) = &row.extras.quote {
            return Some((
                author,
                quote
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(100)
                    .collect(),
            ));
        }
        let text = row
            .reply_preview
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| target.map(|item| item.body.as_str()))
            .map(preview)
            .map(|text| {
                if text.is_empty() {
                    "Вложение".into()
                } else {
                    text
                }
            })
            .unwrap_or_else(|| "Исходное сообщение недоступно".into());
        Some((author, text))
    }

    fn owned(&self, author: &EntityId) -> bool {
        self.snapshot
            .users
            .first()
            .is_some_and(|user| &user.id == author)
    }

    pub(crate) fn send(&self, request: Request) -> bool {
        self.outgoing
            .as_ref()
            .is_some_and(|queue| queue.try_send(request).is_ok())
    }

    /// Sends a recording; one the queue refuses comes back as an attachment.
    #[cfg(feature = "telegram")]
    fn send_recording(&self, request: Request) -> bool {
        use std::sync::mpsc::TrySendError;
        let Some(queue) = &self.outgoing else { return false };
        match queue.try_send(request) {
            Ok(()) => true,
            Err(TrySendError::Full(request) | TrySendError::Disconnected(request)) => {
                chat_worker::hand_back(request, self.incoming.sender());
                false
            }
        }
    }
}

impl App {
    #[cfg(feature = "discord-login")]
    pub(super) fn switch_chat_session(
        &mut self,
        cx: &mut Cx,
        session: Option<(napas_discord::DiscordClient, napas_discord::Ready)>,
    ) {
        if let Some(sender) = &self.chat.outgoing
            && sender
                .send(Request::Session(session.map(Box::new)))
                .is_err()
        {
            self.status(cx, "Не удалось переключить профиль чата");
        }
    }

    /// Starts workers once the vault is open.
    pub(super) fn start_session(&mut self, cx: &mut Cx) {
        self.ui
            .label(cx, ids!(app_version))
            .set_text(cx, concat!("Napas ", env!("CARGO_PKG_VERSION"), " — что нового"));
        self.ui.label(cx, ids!(app_changes)).set_text(cx, &crate::changelog::current());
        let profile = self.persona_directory();
        if self.personas_broken {
            // Fail closed: the Persona's proxy is unknown, so nothing may go online directly.
            self.status(cx, "Список персон повреждён: сеть не запущена. Восстановите personas.json");
            self.show_personas(cx);
            return;
        }
        let passport = self.persona_passport();
        let enabled = chat_worker::modules(&profile);
        self.chat.disabled = enabled.map(|value| !value);
        self.chat.outgoing = Some(chat_worker::start(self.chat.incoming.sender(), profile.clone(), passport, enabled));
        self.ui
            .label(cx, ids!(profile_path))
            .set_text(cx, &profile.display().to_string());
        #[cfg(all(windows, feature = "spotify"))]
        if self.chat.music.outgoing.is_none() {
            self.start_music(cx);
        }
        // Each Persona signs in to its own Discord account, through its own proxy.
        if enabled[Service::Discord.index()] {
            self.start_login(cx);
        }
        self.load_board(cx, profile);
        self.show_personas(cx);
        self.show_home(cx, true);
    }

    pub(super) fn chat_event(&mut self, cx: &mut Cx, event: &Event) {
        self.board_event(cx, event);
        #[cfg(feature = "telegram")]
        if self.voice_event(cx, event) || self.camera_event(cx, event) {
            return;
        }
        match event {
            Event::Startup => {
                if self.vault_ready(cx) {
                    self.start_session(cx);
                }
            }
            // The desktop island is a window of its own: only the main one sizes the layout.
            Event::WindowGeomChange(change)
                if self.ui.window(cx, ids!(main_window)).window_id().is_none_or(|id| id == change.window_id) =>
            {
                // Makepad uses the outer Win32 rect when maximized, including the invisible resize frame.
                let inset = if cfg!(target_os = "windows") && change.new_geom.is_fullscreen {
                    8.0
                } else {
                    0.0
                };
                if let Some(mut workspace) = self.ui.view(cx, ids!(workspace)).borrow_mut() {
                    workspace.layout.padding.left = inset;
                    workspace.layout.padding.right = inset;
                    workspace.layout.padding.bottom = inset;
                }
                self.chat.window_width = change.new_geom.inner_size.x - 2.0 * inset;
                self.chat.window_height = change.new_geom.inner_size.y - inset;
                self.fit_page_panels(cx);
                self.chat.compact = self.chat.window_width < 900.0;
                self.refresh_chat(cx);
            }
            // A skin switch re-applies the markup, which resets the panels to `Fill`.
            Event::LiveEdit => {
                rows::forget_applied();
                self.fit_page_panels(cx);
                // Its size and radius are set by hand too.
                #[cfg(feature = "telegram")]
                self.apply_island_size(cx);
            }
            Event::Signal => self.drain_chat_responses(cx),
            Event::Actions(actions) => self.chat_actions(cx, actions),
            #[cfg(feature = "telegram")]
            _ if self.chat.telegram_status_timer.is_event(event).is_some() => {
                self.chat.telegram_status_timer = Timer::default();
                self.chat.telegram_status_deadline = None;
                self.refresh_chat(cx);
            }
            _ if self.chat.highlight.is_some_and(|timer| timer.is_event(event).is_some()) => {
                self.chat.highlight = None;
                self.ui.portal_list(cx, ids!(chat)).redraw(cx);
            }
            #[cfg(feature = "telegram")]
            _ if self.chat.preview_timer.is_event(event).is_some() => {
                // Drawing asks again for what is still in sight.
                self.ui.portal_list(cx, ids!(chat)).redraw(cx);
                self.ui.portal_list(cx, ids!(gallery_list)).redraw(cx);
            }
            #[cfg(feature = "telegram")]
            _ if self.chat.story_timer.is_event(event).is_some() => {
                // Until Telegram is on the screen the wish waits.
                if !(self.chat.is_telegram() && self.chat.send(Request::StoryFeed)) {
                    self.reload_stories(cx, 3.0);
                }
            }
            _ if self.chat.search_timer.is_event(event).is_some() => {
                self.chat.search_timer = Timer::default();
                self.queue_search(cx);
            }
            _ if self.chat.typing_timer.is_event(event).is_some() => self.stop_typing(cx),
            #[cfg(feature = "telegram")]
            _ if self.chat.draft_timer.is_event(event).is_some() => self.save_open_draft(cx),
            #[cfg(feature = "telegram")]
            _ if self.chat.suggestions.timer.is_event(event).is_some() => self.ask_stickers(cx),
            #[cfg(feature = "telegram")]
            _ if self.chat.inline.is_timer(event) => self.inline_timer(cx),
            #[cfg(feature = "telegram")]
            _ if self.island_event(cx, event) => {}
            _ if self.chat.chat_search_focus.is_event(event).is_some() => {
                // NextFrame runs before that frame's draw: wait until the field has been drawn.
                let search = self.ui.widget(cx, ids!(chat_search));
                if search.area().is_valid(cx) {
                    search.set_key_focus(cx);
                } else {
                    self.chat.chat_search_focus = cx.new_next_frame();
                }
            }
            _ if self.chat.peer_timer.is_event(event).is_some() => {
                self.chat.peer_typing = None;
                self.refresh_chat(cx);
            }
            _ => {}
        }
    }
}

mod albums;

#[cfg(all(test, feature = "telegram"))]
#[test]
fn media_aspect_ignores_empty_animation_frames() {
    assert_eq!(media_aspect((200, 100), None), 2.0);
    assert_eq!(media_aspect((200, 100), Some((100, 100))), 1.0);
    assert_eq!(media_aspect((200, 100), Some((0, 0))), 2.0);
    assert_eq!(media_aspect((200, 100), Some((10, 0))), 2.0);
}

#[cfg(test)]
#[test]
fn photos_fit_the_width_and_height_without_cropping() {
    assert_eq!(inline_media_size(3.0, 396.0, false), dvec2(396.0, 132.0));
    assert_eq!(inline_media_size(0.5, 396.0, false), dvec2(130.0, 260.0));
    assert_eq!(inline_media_size(2.0, 140.0, false), dvec2(140.0, 70.0));
    assert_eq!(inline_media_size(2.0, 396.0, true), dvec2(180.0, 90.0));
    assert_eq!(inline_media_size(0.5, 396.0, true), dvec2(90.0, 180.0));
    assert_eq!(inline_media_size(2.0, 80.0, true), dvec2(80.0, 40.0));
}

#[cfg(all(test, windows, feature = "fixture-preview", feature = "telegram"))]
#[test]
fn late_file_picker_cannot_attach_to_a_different_chat() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    app.chat.service = Service::Telegram;
    app.chat.page_revision = 2;
    app.chat.channel = Some(EntityId {
        service: napas_core::model::ServiceId("telegram".into()),
        remote: "new".into(),
    });
    app.chat.desktop_pending.set(true);
    let draft = MediaDraft {
        extra: vec![],
        source: napas_telegram::MediaSource::Path("private.pdf".into()),
        filename: "private.pdf".into(),
        size_bytes: 123,
        as_photo: false,
        can_send_as_photo: false,
    };
    app.finish_desktop_job(&mut cx, 1, DesktopResult::Draft(Ok(Some(draft))));
    assert!(!app.chat.desktop_pending.get());
    assert!(app.chat.attachment_drafts.is_empty());
}

#[cfg(all(test, windows, feature = "fixture-preview", feature = "telegram"))]
#[test]
fn maximized_workspace_reserves_the_hidden_windows_frame_and_restores_it() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    for (maximized, expected) in [(true, 8.0), (false, 0.0)] {
        let mut change = WindowGeomChangeEvent {
            window_id: WindowId(0, 0),
            old_geom: Default::default(),
            new_geom: Default::default(),
        };
        change.new_geom.is_fullscreen = maximized;
        change.new_geom.inner_size = dvec2(1600., 900.);
        app.chat_event(&mut cx, &Event::WindowGeomChange(change));
        let workspace = app.ui.view(&cx, ids!(workspace));
        let padding = workspace.borrow().unwrap().layout.padding;
        assert_eq!(
            (padding.left, padding.right, padding.bottom),
            (expected, expected, expected)
        );
        assert_eq!(app.chat.window_width, 1600. - 2. * expected);
    }
}

#[cfg(all(test, windows, feature = "fixture-preview", feature = "telegram"))]
#[test]
fn avatar_photo_is_shared_by_chat_list_header_and_message_rows() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let app = crate::test_app(&mut cx);
    let dialog = app
        .ui
        .portal_list(&cx, ids!(nav_list))
        .item(&mut cx, 0, id!(DialogRow));
    let message = app
        .ui
        .portal_list(&cx, ids!(chat))
        .item(&mut cx, 0, id!(MessageRow));
    // PortalList can recycle a grouped row for an incoming private message.
    assert!(!incoming_sender(
        &mut cx, &message, true, false, false, false, false
    ));
    assert!(!message.widget(&cx, ids!(sender_avatar)).visible());
    assert!(incoming_sender(
        &mut cx, &message, true, true, false, false, true
    ));
    assert!(message.widget(&cx, ids!(avatar_slot)).visible());
    assert!(message.widget(&cx, ids!(sender_avatar)).visible());
    assert!(!message.widget(&cx, ids!(author_header)).visible());
    let header = app.ui.widget(&cx, ids!(channel_icon));
    let texture = ImageBuffer::new(&[0x55, 0x88, 0xcc, 255], 1, 1)
        .unwrap()
        .into_new_texture(&mut cx);

    let profile = app.ui.widget(&cx, ids!(profile_avatar));
    let own = app
        .ui
        .portal_list(&cx, ids!(chat))
        .item(&mut cx, 1, id!(LocalRow));
    let own_avatar = own.widget(&cx, ids!(own_avatar));
    own_avatar.set_visible(&mut cx, true);
    for avatar in [dialog, header, message, own_avatar, profile] {
        let photo = avatar.image(&cx, ids!(avatar_photo));
        bind_avatar_photo(&mut cx, &avatar, Some(texture.clone()));
        assert!(photo.visible());
        assert!(!avatar.widget(&cx, ids!(avatar_fallback)).visible());
        assert_eq!(
            photo
                .borrow()
                .unwrap()
                .get_texture(0)
                .as_ref()
                .map(Texture::texture_id),
            Some(texture.texture_id()),
        );
        bind_avatar_photo(&mut cx, &avatar, None);
        assert!(!photo.visible());
        assert!(avatar.widget(&cx, ids!(avatar_fallback)).visible());
        assert!(photo.borrow().unwrap().get_texture(0).is_none());
    }
}

fn local_time(milliseconds: i64) -> Option<jiff::ZonedDateTime> {
    Some(jiff::Timestamp::from_millisecond(milliseconds).ok()?.to_zoned_datetime(jiff::tz::TimeZone::system()))
}

/// This PC's UTC offset now, in seconds.
fn local_offset_seconds() -> i32 {
    jiff::ZonedDateTime::now().offset().seconds()
}

#[cfg(feature = "telegram")]
fn presence_label(presence: napas_telegram::UserPresence, now: i64) -> Option<String> {
    use napas_telegram::UserPresence;
    match presence {
        UserPresence::OnlineUntil(until) if i64::from(until) > now => Some("Онлайн".into()),
        UserPresence::OnlineUntil(time) | UserPresence::OfflineSince(time) => {
            if time <= 0 {
                return None;
            }
            let time = local_time(i64::from(time) * 1_000)?;
            let now = local_time(now * 1_000)?;
            let format = if time.date() == now.date() {
                "%H:%M"
            } else {
                "%d.%m.%Y %H:%M"
            };
            Some(format!("Был(а) в {}", time.strftime(format)))
        }
        UserPresence::Recently => Some("Был(а) недавно".into()),
        UserPresence::LastWeek => Some("Был(а) на этой неделе".into()),
        UserPresence::LastMonth => Some("Был(а) в этом месяце".into()),
        UserPresence::Hidden => None,
    }
}

#[cfg(feature = "telegram")]
fn receipt_id(message: &UnifiedMessage) -> Option<i32> {
    if message.id.remote.starts_with("local:") {
        return None;
    }
    let id: i32 = message.id.remote.rsplit(':').next()?.parse().ok()?;
    (id > 0).then_some(id)
}

fn dialog_time(milliseconds: i64) -> String {
    local_time(milliseconds).map_or_else(String::new, |time| {
        let format = if time.date() == jiff::ZonedDateTime::now().date() {
            "%H:%M"
        } else {
            "%d.%m.%y"
        };
        time.strftime(format).to_string()
    })
}

fn date_title(date: jiff::civil::Date) -> String {
    const MONTHS: [&str; 12] = [
        "января",
        "февраля",
        "марта",
        "апреля",
        "мая",
        "июня",
        "июля",
        "августа",
        "сентября",
        "октября",
        "ноября",
        "декабря",
    ];
    let title = format!("{} {}", date.day(), MONTHS[date.month() as usize - 1]);
    if date.year() == jiff::ZonedDateTime::now().year() {
        title
    } else {
        format!("{title} {}", date.year())
    }
}

fn service_tabs(telegram: bool) -> &'static [(&'static [LiveId], Tab)] {
    if telegram {
        &[]
    } else {
        &[
            (ids!(guild_tab), Tab::Guilds),
            (ids!(dm_tab), Tab::Direct),
            (ids!(group_tab), Tab::Groups),
            (ids!(friend_tab), Tab::Friends),
        ]
    }
}

pub(super) fn set_selected(cx: &mut Cx, button: ButtonRef, selected: bool, animate: Animate) {
    let state = if selected {
        ids!(selection.on)
    } else {
        ids!(selection.off)
    };
    if let Some(mut button) = button.borrow_mut()
        && !button.animator_in_state(cx, state)
    {
        match animate {
            Animate::Yes => button.animator_play(cx, state),
            Animate::No => button.animator_cut(cx, state),
        }
    }
}

fn glyph_width(ch: char) -> u32 {
    match ch {
        ' ' | 'i' | 'l' | 'I' | '.' | ',' | ':' | '!' | '·' | 'г' | 'т' | 'з' => 5,
        'W' | 'M' | 'w' | 'm' | '@' | '…' | 'Ш' | 'Щ' | 'Ж' | 'ш' | 'щ' | 'ж' | 'ы' => 12,
        ch if ch.is_ascii() => 8,
        '\u{0400}'..='\u{052f}' if ch.is_uppercase() => 10,
        '\u{0400}'..='\u{052f}' => 8,
        _ => 16,
    }
}

fn label_width(text: &str) -> u32 {
    text.chars().map(glyph_width).sum()
}

fn shorten_label(text: &str, budget: u32) -> std::borrow::Cow<'_, str> {
    if label_width(text) <= budget {
        return text.into();
    }
    let mut remaining = budget.saturating_sub(glyph_width('…'));
    for (index, ch) in text.char_indices() {
        let Some(next) = remaining.checked_sub(glyph_width(ch)) else {
            return format!("{}…", text[..index].trim_end()).into();
        };
        remaining = next;
    }
    text.into()
}

fn set_content(cx: &mut Cx, widget: WidgetRef, text: &str) {
    if widget.text() != text {
        widget.set_text(cx, text);
    }
}

fn set_visibility(cx: &mut Cx, widget: WidgetRef, visible: bool) {
    if widget.visible() != visible {
        widget.set_visible(cx, visible);
    }
}

#[test]
fn album_boundaries_override_time_grouping() {
    let id = EntityId {
        service: napas_core::model::ServiceId("telegram".into()),
        remote: "1".into(),
    };
    let mut a = ChatMessage::from(UnifiedMessage {
        id: id.clone(),
        channel: id.clone(),
        author: id,
        sent_at_unix_ms: 0,
        body: String::new(),
        attachments: vec![],
    });
    let mut b = a.clone();
    b.message.id.remote = "2".into();
    assert!(grouped_rows(&a, &b));
    a.grouped_id = Some(5);
    assert!(!grouped_rows(&a, &b));
    b.grouped_id = Some(6);
    assert!(!grouped_rows(&a, &b));
    b.grouped_id = Some(5);
    b.message.sent_at_unix_ms = 400_000;
    assert!(grouped_rows(&a, &b));
    for row in [&mut a, &mut b] {
        row.message.body = "[Фото]".into();
        row.message
            .attachments
            .push(napas_core::model::UnifiedAttachment {
                id: EntityId {
                    service: row.message.id.service.clone(),
                    remote: format!("{}:photo", row.message.id.remote),
                },
                filename: "photo.jpg".into(),
                url: String::new(),
                content_type: Some("image/jpeg".into()),
                size_bytes: 1,
            });
    }
    let mut rows = vec![a.clone(), b.clone(), b.clone()];
    rows[2].message.id.remote = "3".into();
    for i in 0..3 {
        assert_eq!(albums::span(&rows, i), 0..3);
    }
    rows[2].grouped_id = None;
    assert_eq!(albums::span(&rows, 1), 0..2);
    rows[1].message.attachments[0].id.remote = "spoiler:42:photo".into();
    assert_eq!(albums::span(&rows, 0), 0..1);
    b.message.channel.remote = "3".into();
    assert!(!grouped_rows(&a, &b));
}

impl App {
    /// The music page is a centred column at most 820 px wide; home and the settings get 980.
    fn fit_page_panels(&mut self, cx: &mut Cx) {
        let panel_width = self.chat.window_width.clamp(1.0, 820.0);
        let settings_width = self.chat.window_width.clamp(1.0, 980.0);
        for (panel, width) in [
            (ids!(home_panel), settings_width),
            (ids!(music_panel), panel_width),
            (ids!(settings_panel), settings_width),
        ] {
            if let Some(mut panel) = self.ui.view(cx, panel).borrow_mut() {
                panel.walk.width = Size::Fixed(width);
            }
        }
        if let Some(mut columns) = self.ui.view(cx, ids!(home_columns)).borrow_mut() {
            columns.layout.flow = if self.chat.compact { Flow::Down } else { Flow::right() };
        }
        // These lists scroll by themselves, so each takes the height left under the page header.
        let height = Size::Fixed((self.chat.window_height - 230.0).max(260.0));
        for list in [ids!(persona_box), ids!(contact_box), ids!(session_box)] {
            if let Some(mut list) = self.ui.view(cx, list).borrow_mut() {
                list.walk.height = height;
            }
        }
    }
}

fn area_contains(cx: &Cx, area: Area, position: DVec2) -> bool {
    // A redraw can replace a draw list before a pointer event uses the saved row area.
    area.is_valid(cx) && area.clipped_rect(cx).contains(position)
}

#[cfg(test)]
#[test]
fn pointer_ignores_rectangles_from_an_earlier_draw() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let list = cx.draw_lists.alloc();
    let area = Area::Rect(RectArea {
        draw_list_id: list.id(),
        rect_id: 0,
        redraw_id: 1,
    });
    let rect = Rect {
        pos: dvec2(0.0, 0.0),
        size: dvec2(10.0, 10.0),
    };
    cx.draw_lists[list.id()].redraw_id = 1;
    cx.draw_lists[list.id()].rect_areas.push(CxRectArea {
        rect,
        draw_clip: (rect.pos, rect.size),
    });
    let point = dvec2(5.0, 5.0);
    assert!(area_contains(&cx, area, point));

    cx.draw_lists[list.id()].redraw_id = 2;
    cx.draw_lists[list.id()].rect_areas.clear();
    assert!(!area_contains(&cx, area, point));
}

/// The last message's sidebar line, parsed again only when its body changes (edits included).
fn message_preview(
    old: &mut HashMap<EntityId, (u64, String)>,
    fresh: &mut HashMap<EntityId, (u64, String)>,
    channel: &EntityId,
    body: &str,
) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    body.hash(&mut hasher);
    let hash = hasher.finish();
    let line = match old.remove(channel) {
        Some((seen, line)) if seen == hash => line,
        _ => match body.trim() {
            "" => "Вложение или служебное сообщение".to_owned(),
            body if body.contains("||") => "Сообщение со спойлером".to_owned(),
            body => preview(body),
        },
    };
    fresh.insert(channel.clone(), (hash, line.clone()));
    line
}

fn preview(text: &str) -> String {
    markdown::plain_text(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(100)
        .collect()
}

#[cfg(test)]
#[test]
fn reply_shows_original_sender_and_prefers_the_selected_quote() {
    let mut chat = ChatUi::default();
    let id = |remote: &str| EntityId {
        service: napas_core::model::ServiceId("telegram".into()),
        remote: remote.into(),
    };
    for name in ["Я", "Аня"] {
        chat.snapshot.users.push(napas_core::model::UnifiedUser {
            id: id(name),
            display_name: name.into(),
            avatar_url: None,
        });
    }
    chat.rows.push(
        UnifiedMessage {
            id: id("1"),
            channel: id("dm"),
            author: id("Аня"),
            sent_at_unix_ms: 1,
            body: "Первая
строка"
                .into(),
            attachments: vec![],
        }
        .into(),
    );
    let mut reply = chat.rows[0].clone();
    reply.message.id = id("2");
    reply.reply_to = Some(id("1"));
    assert_eq!(
        chat.reply_quote(&reply),
        Some(("Аня", "Первая строка".into()))
    );
    reply.reply_preview = Some("строка".into());
    chat.rows[0].message.author = id("Я");
    assert_eq!(chat.reply_quote(&reply), Some(("Вы", "строка".into())));
    let original = chat.rows.remove(0).message;
    assert_eq!(chat.reply_quote(&reply), Some(("Ответ", "строка".into())));
    #[cfg(feature = "telegram")]
    {
        let (sender, requests) = std::sync::mpsc::sync_channel(3);
        chat.outgoing = Some(sender);
        chat.rows.push(reply.clone());
        chat.request_original(0);
        chat.request_original(0);
        assert!(
            matches!(requests.try_recv(), Ok(Request::ReplyOriginal(0, channel, source, target))
            if channel == id("dm") && source == id("2") && target == id("1"))
        );
        assert!(requests.try_recv().is_err());
        chat.originals.insert(id("1"), Some(original));
        assert_eq!(chat.reply_quote(&reply), Some(("Вы", "строка".into())));
        reply.reply_preview = None;
        assert_eq!(
            chat.reply_quote(&reply),
            Some(("Вы", "Первая строка".into()))
        );
        reply.message.channel = id("other");
        assert_eq!(
            chat.reply_quote(&reply),
            Some(("Ответ", "Исходное сообщение недоступно".into()))
        );
        chat.reset_originals();
        assert!(chat.pending_originals.is_empty() && chat.originals.is_empty());
    }
    #[cfg(not(feature = "telegram"))]
    drop(original);
}

#[cfg(test)]
#[test]
fn page_refresh_keeps_unchanged_markup_and_hides_edited_spoilers() {
    let mut chat = ChatUi::default();
    let row = |remote: &str, text: &str| {
        let id = EntityId {
            service: napas_core::model::ServiceId("telegram".into()),
            remote: remote.into(),
        };
        ChatMessage::from(UnifiedMessage {
            id: id.clone(),
            channel: id.clone(),
            author: id,
            sent_at_unix_ms: 1,
            body: text.into(),
            attachments: vec![],
        })
    };
    chat.rows = vec![row("1", "same"), row("2", "old"), row("3", "removed")];
    for entry in &chat.rows {
        chat.formatted
            .insert(entry.message.id.clone(), FormattedBody::new("cached", None));
        chat.revealed
            .insert(entry.message.id.clone(), HashSet::from([0]));
    }
    chat.replace_page(vec![row("1", "same"), row("2", "new")]);
    let unchanged = &chat.rows[0].message.id;
    assert_eq!(chat.formatted.len(), 1);
    assert_eq!(chat.revealed.len(), 1);
    assert!(chat.formatted.contains_key(unchanged));
    assert!(chat.revealed.contains_key(unchanged));
}

#[cfg(test)]
#[test]
fn preview_flattens_formatting_and_preserves_escaped_punctuation() {
    assert_eq!(
        preview(r"**Жирный** *курсив* `код` [ссылка](https://example.com) \! &#92;"),
        "Жирный курсив код ссылка ! \\",
    );
    assert_eq!(preview("[Фото]"), "[Фото]");
    assert_eq!(preview(&"я".repeat(101)), "я".repeat(100));
}

#[cfg(test)]
#[test]
fn message_preview_is_reused_until_the_body_changes() {
    let chat = EntityId { service: napas_core::model::ServiceId("telegram".into()), remote: "chat:1".into() };
    let (mut old, mut fresh) = (HashMap::new(), HashMap::new());
    assert_eq!(message_preview(&mut old, &mut fresh, &chat, "**привет**"), "привет");
    // A marked cached line proves the same body is not parsed again.
    fresh.get_mut(&chat).unwrap().1 = "из кэша".into();
    let mut old = std::mem::take(&mut fresh);
    assert_eq!(message_preview(&mut old, &mut fresh, &chat, "**привет**"), "из кэша");
    // An edit gives a new body: the line is rebuilt.
    let mut old = std::mem::take(&mut fresh);
    assert_eq!(message_preview(&mut old, &mut fresh, &chat, "пока ||тайна||"), "Сообщение со спойлером");
    assert!(old.is_empty());
}

#[cfg(windows)]
fn open_link(_: &mut Cx, url: &str) {
    use std::ptr::null;
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let target: Vec<u16> = url.encode_utf16().chain([0]).collect();
    // ShellExecute receives a validated HTTP(S) URL or our own folder as a file argument, without a command shell.
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            null(),
            target.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
    }
}

impl App {
    /// A web link from a message: shown in the link inspector first where it exists.
    pub(crate) fn open_web_link(&mut self, cx: &mut Cx, url: &str) {
        #[cfg(all(windows, feature = "link-inspector"))]
        self.inspect_link(cx, url);
        #[cfg(not(all(windows, feature = "link-inspector")))]
        open_link(cx, url);
    }
}

#[cfg(not(windows))]
fn open_link(cx: &mut Cx, url: &str) {
    cx.open_url(url, OpenUrlInPlace::No);
}

#[cfg(all(test, feature = "telegram"))]
#[test]
fn telegram_pins_use_the_active_folder_order() {
    use napas_core::model::{ServiceId, UnifiedChannel};

    let mut chat = ChatUi {
        service: Service::Telegram,
        tab: Tab::All,
        ..Default::default()
    };
    for (name, position, time) in [
        ("Новое", None, 40),
        ("Б", Some(1), 20),
        ("А", Some(0), 10),
        ("Старое", None, 30),
    ] {
        let id = EntityId {
            service: ServiceId("telegram".into()),
            remote: name.into(),
        };
        chat.snapshot.channels.push(UnifiedChannel {
            id: id.clone(),
            guild: None,
            parent: None,
            name: name.into(),
            kind: ChannelKind::Direct,
            participants: vec![],
            position,
            topic: None,
        });
        chat.snapshot.recent_messages.push(UnifiedMessage {
            id: id.clone(),
            channel: id.clone(),
            author: id,
            sent_at_unix_ms: time,
            body: String::new(),
            attachments: vec![],
        });
    }
    let order = |chat: &ChatUi| {
        chat.nav
            .iter()
            .map(|entry| (entry.label.clone(), entry.pinned))
            .collect::<Vec<_>>()
    };
    let expected =
        |items: [(&str, bool); 4]| items.map(|(label, pinned)| (label.to_owned(), pinned));
    chat.rebuild_navigation();
    assert_eq!(
        order(&chat),
        expected([
            ("А", true),
            ("Б", true),
            ("Новое", false),
            ("Старое", false)
        ])
    );

    chat.folder = TelegramFolder::Custom(1);
    chat.folders.push(napas_telegram::DialogFolder {
        shared: false,
        id: 1,
        title: "Папка".into(),
        pinned: vec![
            chat.snapshot.channels[1].id.clone(),
            chat.snapshot.channels[3].id.clone(),
        ],
        included: chat
            .snapshot
            .channels
            .iter()
            .map(|channel| channel.id.clone())
            .collect(),
        matching: HashSet::new(),
        exclude_read: false,
    });
    chat.rebuild_navigation();
    assert_eq!(
        chat.dialog_pin(&chat.folders[0].pinned[0]),
        Some((Some(1), true))
    );
    assert!(chat.folder_neighbor(1, false).is_none());
    let mut second = chat.folders[0].clone();
    second.id = 3;
    chat.folders.push(second);
    assert_eq!(chat.folder_neighbor(1, false), Some((1, 3)));
    assert!(chat.folder_neighbor(1, true).is_none());
    assert_eq!(chat.folder_neighbor(3, true), Some((1, 3)));
    assert!(chat.folder_neighbor(3, false).is_none());
    assert_eq!(
        order(&chat),
        expected([
            ("Б", true),
            ("Старое", true),
            ("Новое", false),
            ("А", false)
        ])
    );
}

#[cfg(all(test, feature = "telegram"))]
#[test]
fn forum_topics_follow_their_open_forum_and_feed_its_preview() {
    use napas_core::model::{ServiceId, UnifiedChannel};

    let (sender, requests) = std::sync::mpsc::sync_channel(8);
    let mut chat = ChatUi {
        service: Service::Telegram,
        tab: Tab::All,
        outgoing: Some(sender),
        ..Default::default()
    };
    let id = |remote: &str| EntityId {
        service: ServiceId("telegram".into()),
        remote: remote.into(),
    };
    let forum = id("-1000000000042");
    let channel =
        |remote: &str, name: &str, kind, parent: Option<&EntityId>, position| UnifiedChannel {
            id: id(remote),
            guild: None,
            parent: parent.cloned(),
            name: name.into(),
            kind,
            participants: vec![],
            position,
            topic: None,
        };
    chat.snapshot.channels = vec![
        channel("7", "Личка", ChannelKind::Direct, None, None),
        channel("-1000000000042", "Форум", ChannelKind::Forum, None, None),
        channel(
            "-1000000000042:topic:1",
            "General",
            ChannelKind::Thread,
            Some(&forum),
            None,
        ),
        channel(
            "-1000000000042:topic:9",
            "Идеи",
            ChannelKind::Thread,
            Some(&forum),
            None,
        ),
        channel(
            "-1000000000042:topic:5",
            "Правила",
            ChannelKind::Thread,
            Some(&forum),
            Some(0),
        ),
    ];
    for (channel, at, body) in [
        ("7", 10, "привет"),
        ("-1000000000042:topic:1", 20, "в общем"),
        ("-1000000000042:topic:9", 30, "идея"),
    ] {
        chat.snapshot.recent_messages.push(UnifiedMessage {
            id: id(&format!("message:{at}")),
            channel: id(channel),
            author: id("7"),
            sent_at_unix_ms: at,
            body: body.into(),
            attachments: vec![],
        });
    }
    let labels = |chat: &ChatUi| {
        chat.nav
            .iter()
            .map(|entry| entry.label.clone())
            .collect::<Vec<_>>()
    };

    chat.rebuild_navigation();
    // Closed: topics stay hidden, and the forum shows its newest topic message.
    assert_eq!(labels(&chat), ["Форум +", "Личка"]);
    assert_eq!(chat.nav[0].preview, "идея");
    assert!(chat.is_forum(&forum));
    assert!(!chat.is_forum(&id("-1000000000042:topic:9")));

    chat.forums_open.insert(forum.clone());
    chat.relist_open_forums();
    assert!(
        requests.try_recv().is_err(),
        "listed topics are not fetched again"
    );
    chat.rebuild_navigation();
    assert_eq!(
        labels(&chat),
        ["Форум −", "# Правила", "# Идеи", "# General", "Личка"]
    );
    assert!(chat.nav[1].pinned);

    // After a reconnect the topics are gone and get listed again, once.
    chat.snapshot.channels.retain(|item| item.parent.is_none());
    chat.forget_topic_requests();
    chat.relist_open_forums();
    chat.relist_open_forums();
    assert!(matches!(requests.try_recv(), Ok(Request::ForumTopics(asked)) if asked == forum));
    assert!(requests.try_recv().is_err());
}

#[cfg(all(test, feature = "telegram"))]
#[test]
fn telegram_archive_mute_and_own_receipts_use_dialog_state() {
    use napas_core::model::{ReadState, ServiceId, UnifiedChannel};
    use napas_telegram::DialogState;

    let mut chat = ChatUi {
        service: Service::Telegram,
        tab: Tab::All,
        ..Default::default()
    };
    for (remote, state) in [
        (
            "7",
            DialogState {
                mute_until: 500,
                ..Default::default()
            },
        ),
        (
            "8",
            DialogState {
                folder_id: 1,
                ..Default::default()
            },
        ),
        ("9", DialogState::default()),
    ] {
        let id = EntityId {
            service: ServiceId("telegram".into()),
            remote: remote.into(),
        };
        chat.telegram_dialogs.insert(id.clone(), state);
        chat.snapshot.channels.push(UnifiedChannel {
            name: remote.into(),
            id: id.clone(),
            guild: None,
            parent: None,
            kind: ChannelKind::Direct,
            participants: vec![],
            position: None,
            topic: None,
        });
        chat.snapshot.read_states.push(ReadState {
            channel: id,
            last_read_message: None,
            unread_count: Some(2),
            mention_count: 0,
        });
    }
    chat.folders.push(napas_telegram::DialogFolder {
        shared: false,
        id: 17,
        title: "Тихие".into(),
        pinned: vec![],
        included: [chat.snapshot.channels[0].id.clone()].into_iter().collect(),
        matching: HashSet::new(),
        exclude_read: false,
    });
    let custom = [(TelegramFolder::Custom(17), "")];
    assert_eq!(chat.folder_badges(&custom, 400), [(1, true)]);
    assert_eq!(chat.folder_badges(&custom, 500), [(1, false)]);
    let entries = [
        (TelegramFolder::All, ""),
        (TelegramFolder::Direct, ""),
        (TelegramFolder::Archive, ""),
    ];
    assert_eq!(
        chat.folder_badges(&entries, 400),
        [(1, false), (2, false), (1, false)]
    );
    assert_eq!(chat.folder_badges(&entries, 500)[0], (2, false));
    chat.rebuild_navigation();
    assert_eq!(
        chat.nav
            .iter()
            .map(|row| row.label.as_str())
            .collect::<Vec<_>>(),
        ["7", "9"]
    );
    chat.folder = TelegramFolder::Archive;
    chat.rebuild_navigation();
    assert_eq!(
        chat.nav
            .iter()
            .map(|row| row.label.as_str())
            .collect::<Vec<_>>(),
        ["8"]
    );

    let channel = chat.snapshot.channels[0].id.clone();
    let mut message = UnifiedMessage {
        id: EntityId {
            service: channel.service.clone(),
            remote: "message:10".into(),
        },
        channel: channel.clone(),
        author: channel,
        sent_at_unix_ms: 1,
        body: String::new(),
        attachments: vec![],
    };
    let mut state = DialogState {
        read_outbox_max_id: 9,
        ..Default::default()
    };
    assert_eq!(telegram_receipt(&message, state), Some(false));
    state.apply(napas_telegram::DialogChange::Outbox(10));
    assert_eq!(telegram_receipt(&message, state), Some(true));
    message.id.remote = "local:10:5:10".into();
    assert_eq!(telegram_receipt(&message, state), None);
}

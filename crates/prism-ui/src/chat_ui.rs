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
use prism_core::{
    markdown,
    model::{
        ChannelKind, ChatMessage, EntityId, PresenceStatus, RelationshipKind, StateSnapshot,
        UnifiedMessage,
    },
    storage::MessageHit,
};
use prism_discord::local::unix_millis;

#[cfg(feature = "telegram")]
use crate::chat_worker::MediaDraft;
#[cfg(all(feature = "telegram", not(target_os = "android")))]
use crate::telegram_media;
use crate::{
    App, ReactionStrip,
    chat_worker::{self, Request, Response, Service},
};

#[cfg(feature = "telegram")]
mod folders;
#[cfg(feature = "telegram")]
mod schedule;
#[cfg(feature = "telegram")]
mod stickers;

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

struct MessageMenu {
    message: EntityId,
    bounds: Rect,
}

#[cfg(feature = "telegram")]
struct ForwardPicker {
    source: EntityId,
    message: EntityId,
    dialogs: Vec<(EntityId, String)>,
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
}

struct PostPreview {
    photo: Option<PostPhoto>,
    link: Option<PostLink>,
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
            service: prism_core::model::ServiceId("telegram".into()),
            remote: index.to_string(),
        };
        chat.telegram_dialogs.insert(
            peer.clone(),
            prism_telegram::DialogState {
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
fn preview_cache_bounds_misses_and_counts_duplicate_responses_once() {
    let id = |remote: &str| EntityId {
        service: prism_core::model::ServiceId("telegram".into()),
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
}

#[derive(Default)]
pub struct ChatUi {
    #[cfg(feature = "telegram")]
    picker: stickers::Picker,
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
    disabled: [bool; 2],
    pub(super) reopen_service: bool,
    focus_search: bool,
    cache_pending: bool,
    telegram_name: Option<String>,
    #[cfg(feature = "telegram")]
    folder: TelegramFolder,
    #[cfg(feature = "telegram")]
    folders: Vec<prism_telegram::DialogFolder>,
    #[cfg(feature = "telegram")]
    folder_editor: Option<folders::Editor>,
    #[cfg(feature = "telegram")]
    bots: HashSet<EntityId>,
    #[cfg(feature = "telegram")]
    telegram_dialogs: HashMap<EntityId, prism_telegram::DialogState>,
    #[cfg(feature = "telegram")]
    presence: HashMap<EntityId, prism_telegram::UserPresence>,
    #[cfg(feature = "telegram")]
    dialog_options: bool,
    #[cfg(feature = "telegram")]
    confirm_unpin_all: bool,
    #[cfg(feature = "telegram")]
    remove_dialog: Option<EntityId>,
    #[cfg(feature = "telegram")]
    telegram_status_timer: Timer,
    #[cfg(feature = "telegram")]
    telegram_status_deadline: Option<i64>,
    #[cfg(feature = "telegram")]
    telegram_typing_at: i64,
    #[cfg(feature = "telegram")]
    pub(super) telegram: crate::telegram_ui::TelegramUi,
    tab: Tab,
    folders_closed: HashSet<EntityId>,
    guild: Option<EntityId>,
    channel: Option<EntityId>,
    nav: Vec<NavEntry>,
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
    #[cfg(feature = "telegram")]
    preview_order: std::collections::VecDeque<EntityId>,
    pub(super) rows: Vec<ChatMessage>,
    pub(super) pending: HashMap<EntityId, ChatMessage>,
    #[cfg(feature = "telegram")]
    pending_reactions: HashSet<EntityId>,
    saving: HashSet<EntityId>,
    formatted: HashMap<EntityId, String>,
    revealed: HashMap<EntityId, HashSet<usize>>,
    compose: Option<Compose>,
    pub(super) hits: Vec<MessageHit>,
    query: String,
    query_revision: u64,
    search_scope: Option<EntityId>,
    search_timer: Timer,
    #[cfg(feature = "telegram")]
    edit_loading: Option<EntityId>,
    page_revision: u64,
    opened_revision: Option<u64>,
    #[cfg(feature = "telegram")]
    older_history: OlderHistory,
    anchor: Option<EntityId>,
    message_areas: Vec<(EntityId, Area)>,
    message_menu: Option<MessageMenu>,
    #[cfg(feature = "telegram")]
    pinned: Option<ChatMessage>,
    #[cfg(feature = "telegram")]
    forward_picker: Option<ForwardPicker>,
    edit_history_revision: u64,
    drafts: HashMap<EntityId, String>,
    #[cfg(feature = "telegram")]
    attachment_drafts: HashMap<EntityId, MediaDraft>,
    #[cfg(feature = "telegram")]
    pending_media: HashMap<EntityId, MediaDraft>,
    #[cfg(feature = "telegram")]
    schedule_open: bool,
    #[cfg(feature = "telegram")]
    quiet: bool,
    #[cfg(feature = "telegram")]
    scheduled: HashMap<EntityId, schedule::Pending>,
    #[cfg(feature = "telegram")]
    lightbox: Option<Lightbox>,
    #[cfg(feature = "telegram")]
    lightbox_revision: u64,
    typing: Option<EntityId>,
    typing_timer: Timer,
    peer_typing: Option<EntityId>,
    peer_timer: Timer,
    compact: bool,
    window_width: f64,
    nav_open: bool,
    align_chat_top: bool,
    chat_insets: ChatInsets,
}

impl ChatUi {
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
        if !self.is_telegram() {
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

    fn can_write(&self, channel: &prism_core::model::UnifiedChannel) -> bool {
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
        channel: &prism_core::model::UnifiedChannel,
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
            Groups => !archived && channel.kind == ChannelKind::GroupDirect,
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

    #[cfg(feature = "telegram")]
    fn folder_neighbor(&self, up: bool) -> Option<(i32, i32)> {
        let TelegramFolder::Custom(id) = self.folder else {
            return None;
        };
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
    fn has_mentions(&self, channel: &EntityId) -> bool {
        self.snapshot
            .read_states
            .iter()
            .any(|read| &read.channel == channel && read.mention_count > 0)
    }

    #[cfg(feature = "telegram")]
    fn dialog_state(&self, channel: &EntityId) -> prism_telegram::DialogState {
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
            let muted = self.dialog_state(&channel.id).muted(now);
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
        let mut latest: HashMap<&EntityId, &UnifiedMessage> = HashMap::new();
        for message in &self.snapshot.recent_messages {
            let last = latest.entry(&message.channel).or_insert(message);
            if last.sent_at_unix_ms <= message.sent_at_unix_ms {
                *last = message;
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
                let marker = if closed { "▸" } else { "▾" };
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
                        return channel.name.to_lowercase().contains(&query);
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
        let pin_rank = |channel: &prism_core::model::UnifiedChannel| {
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
        for channel in channels {
            let prefix = match channel.kind {
                ChannelKind::Text => "# ",
                ChannelKind::Forum => "[Форум] ",
                _ => "",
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
            self.nav.push(NavEntry {
                label: format!("{prefix}{}", channel.name),
                target: Destination::Channel(channel.id.clone()),
                counts,
                pinned: pin_rank(channel).is_some(),
                #[cfg(feature = "telegram")]
                outgoing_id: latest
                    .get(&channel.id)
                    .filter(|message| self.is_telegram() && self.owned(&message.author))
                    .and_then(|message| receipt_id(message)),
                time: latest
                    .get(&channel.id)
                    .map_or_else(String::new, |msg| dialog_time(msg.sent_at_unix_ms)),
                preview: latest.get(&channel.id).map_or_else(
                    || "Нет сообщений".to_owned(),
                    |message| match message.body.trim() {
                        "" => "Вложение или служебное сообщение".to_owned(),
                        body if body.contains("||") => "Сообщение со спойлером".to_owned(),
                        body => preview(body),
                    },
                ),
            });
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
        self.is_telegram()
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

    pub(super) fn send(&self, request: Request) -> bool {
        self.outgoing
            .as_ref()
            .is_some_and(|queue| queue.try_send(request).is_ok())
    }
}

impl App {
    #[cfg(feature = "discord-login")]
    pub(super) fn switch_chat_session(
        &mut self,
        cx: &mut Cx,
        session: Option<(prism_discord::DiscordClient, prism_discord::Ready)>,
    ) {
        if let Some(sender) = &self.chat.outgoing
            && sender
                .send(Request::Session(session.map(Box::new)))
                .is_err()
        {
            self.status(cx, "Не удалось переключить профиль чата");
        }
    }

    pub(super) fn chat_event(&mut self, cx: &mut Cx, event: &Event) {
        match event {
            Event::Startup => {
                let profile = chat_worker::profile();
                let enabled = chat_worker::modules(&profile);
                self.chat.disabled = enabled.map(|value| !value);
                self.chat.outgoing = Some(chat_worker::start(self.chat.incoming.sender(), enabled));
                self.ui
                    .label(cx, ids!(profile_path))
                    .set_text(cx, &profile.display().to_string());
                if enabled[Service::Discord.index()] {
                    self.start_login(cx);
                }
                self.show_home(cx, true);
            }
            Event::WindowGeomChange(change) => {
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
                let panel_width = self.chat.window_width.clamp(1.0, 820.0);
                if let Some(mut panel) = self.ui.view(cx, ids!(home_panel)).borrow_mut() {
                    panel.walk.width = Size::Fixed(panel_width);
                }
                self.chat.compact = self.chat.window_width < 720.0;
                self.refresh_chat(cx);
            }
            Event::Signal => self.drain_chat_responses(cx),
            Event::Actions(actions) => self.chat_actions(cx, actions),
            #[cfg(feature = "telegram")]
            _ if self.chat.telegram_status_timer.is_event(event).is_some() => {
                self.chat.telegram_status_timer = Timer::default();
                self.chat.telegram_status_deadline = None;
                self.refresh_chat(cx);
            }
            _ if self.chat.search_timer.is_event(event).is_some() => {
                self.chat.search_timer = Timer::default();
                self.queue_search(cx);
            }
            _ if self.chat.typing_timer.is_event(event).is_some() => self.stop_typing(cx),
            _ if self.chat.peer_timer.is_event(event).is_some() => {
                self.chat.peer_typing = None;
                self.refresh_chat(cx);
            }
            _ => {}
        }
    }

    fn drain_chat_responses(&mut self, cx: &mut Cx) {
        let start = Instant::now();
        self.chat.deferred_refresh = Some(false);
        #[cfg(all(feature = "telegram", not(target_os = "android")))]
        if let Ok((revision, result)) = self.chat.desktop_results.try_recv() {
            self.finish_desktop_job(cx, revision, result);
        }
        for index in 0..MAX_CHAT_RESPONSES_PER_SIGNAL {
            let Ok(response) = self.chat.incoming.try_recv() else {
                break;
            };
            match response {
                #[cfg(feature = "telegram")]
                Response::Telegram(response)
                    if self.chat.is_telegram() && self.chat.enabled(Service::Telegram) =>
                {
                    self.chat_response(cx, *response);
                }
                #[cfg(feature = "telegram")]
                Response::Telegram(_) => {}
                response @ (Response::Cache(_) | Response::ModuleStatus(_)) => {
                    self.chat_response(cx, response);
                }
                response if !self.chat.is_telegram() && self.chat.enabled(Service::Discord) => {
                    self.chat_response(cx, response);
                }
                _ => {}
            }
            if index + 1 == MAX_CHAT_RESPONSES_PER_SIGNAL || start.elapsed() >= CHAT_SIGNAL_BUDGET {
                SignalToUI::set_ui_signal();
                break;
            }
        }
        if self.chat.deferred_refresh.take() == Some(true) {
            self.refresh_chat(cx);
        }
    }

    pub(super) fn message_menu_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        match event {
            Event::MouseDown(mouse) => {
                #[cfg(feature = "telegram")]
                {
                    let menu = self.ui.view(cx, ids!(send_options));
                    if mouse.button.is_secondary()
                        && self.can_compose_telegram()
                        && !self.chat.schedule_open
                        && area_contains(cx, self.ui.widget(cx, ids!(send)).area(), mouse.abs)
                    {
                        menu.set_visible(cx, true);
                        self.ui.redraw(cx);
                        return true;
                    }
                    if menu.visible() && !area_contains(cx, menu.area(), mouse.abs) {
                        menu.set_visible(cx, false);
                    }
                }
                if self
                    .chat
                    .message_menu
                    .as_ref()
                    .is_some_and(|menu| menu.bounds.contains(mouse.abs))
                {
                    if mouse.button.is_primary() {
                        self.ui.widget(cx, ids!(message_overlay)).handle_event(
                            cx,
                            event,
                            &mut Scope::empty(),
                        );
                    }
                    return true;
                }
                self.dismiss_message_menu(cx);
                if !mouse.button.is_secondary()
                    || !self.ui.view(cx, ids!(chat_root)).visible()
                    || !self.chat.query.is_empty()
                    || !area_contains(cx, self.ui.portal_list(cx, ids!(chat)).area(), mouse.abs)
                    || area_contains(cx, self.ui.view(cx, ids!(chat_top)).area(), mouse.abs)
                    || area_contains(cx, self.ui.view(cx, ids!(chat_footer)).area(), mouse.abs)
                {
                    return false;
                }
                let Some(message) =
                    self.chat.message_areas.iter().find_map(|(id, area)| {
                        area_contains(cx, *area, mouse.abs).then(|| id.clone())
                    })
                else {
                    return false;
                };
                let workspace = self.ui.view(cx, ids!(workspace)).area();
                if !workspace.is_valid(cx) {
                    return false;
                }
                self.show_message_menu(cx, &message, mouse.abs, workspace.clipped_rect(cx));
                true
            }
            Event::KeyDown(key) if key.key_code == KeyCode::Escape => {
                if self.ui.view(cx, ids!(send_options)).visible() {
                    self.ui.view(cx, ids!(send_options)).set_visible(cx, false);
                    return true;
                }
                if self.dismiss_message_menu(cx) {
                    return true;
                }
                #[cfg(feature = "telegram")]
                if self.chat.forward_picker.is_some() {
                    self.close_forward_picker(cx);
                    return true;
                }
                #[cfg(feature = "telegram")]
                if self.chat.dialog_options {
                    self.chat.dialog_options = false;
                    self.refresh_chat(cx);
                    return true;
                }
                false
            }
            Event::MouseUp(mouse) if self.chat.message_menu.is_some() => {
                if mouse.button.is_primary() {
                    self.ui.widget(cx, ids!(message_overlay)).handle_event(
                        cx,
                        event,
                        &mut Scope::empty(),
                    );
                }
                true
            }
            Event::Scroll(_)
            | Event::WindowLostFocus(_)
            | Event::Background
            | Event::WindowGeomChange(_) => {
                self.dismiss_message_menu(cx);
                false
            }
            _ => false,
        }
    }

    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    pub(super) fn attachment_target(&self, cx: &Cx) -> bool {
        self.chat.is_telegram()
            && self.chat.channel.is_some()
            && !self.chat.read_only()
            && self.chat.query.is_empty()
            && !matches!(self.chat.compose, Some(Compose::Edit(_)))
            && self.chat.lightbox.is_none()
            && self.ui.view(cx, ids!(chat_root)).visible()
            && cx.has_key_focus(self.ui.text_input(cx, ids!(draft)).area())
    }

    #[cfg(feature = "telegram")]
    pub(super) fn telegram_media_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        if self.chat.lightbox.is_some() {
            match event {
                Event::KeyDown(key) if key.key_code == KeyCode::Escape => {
                    self.close_lightbox(cx);
                    return true;
                }
                Event::MouseDown(mouse)
                    if mouse.button.is_primary()
                        && !area_contains(
                            cx,
                            self.ui.widget(cx, ids!(lightbox_image)).area(),
                            mouse.abs,
                        )
                        && !area_contains(
                            cx,
                            self.ui.widget(cx, ids!(lightbox_toolbar)).area(),
                            mouse.abs,
                        ) =>
                {
                    self.close_lightbox(cx);
                    return true;
                }
                Event::MouseDown(_)
                | Event::MouseUp(_)
                | Event::MouseMove(_)
                | Event::TouchUpdate(_)
                | Event::Scroll(_)
                | Event::KeyDown(_)
                | Event::KeyUp(_)
                | Event::TextInput(_) => {
                    self.ui
                        .widget(cx, ids!(lightbox))
                        .handle_event(cx, event, &mut Scope::empty());
                    return true;
                }
                _ => {}
            }
        }
        #[cfg(not(target_os = "android"))]
        if let Event::KeyDown(key) = event {
            #[cfg(windows)]
            let redirected =
                key.key_code == KeyCode::F12 && telegram_media::windows_paste::take_image_paste();
            #[cfg(not(windows))]
            let redirected = false;
            let paste = key.key_code == KeyCode::KeyV
                && (key.modifiers.control || key.modifiers.is_primary());
            if !key.is_repeat && (redirected || paste) && self.attachment_target(cx) {
                self.desktop_job(cx, || {
                    DesktopResult::Draft(telegram_media::clipboard_image().map(|source| {
                        source.map(|source| MediaDraft {
                            extra: vec![],
                            size_bytes: match &source {
                                prism_telegram::MediaSource::Bytes(bytes) => bytes.len() as u64,
                                prism_telegram::MediaSource::Path(path) => {
                                    std::fs::metadata(path).map_or(0, |file| file.len())
                                }
                            },
                            source,
                            filename: "clipboard.png".into(),
                            as_photo: true,
                            can_send_as_photo: true,
                        })
                    }))
                });
            }
            if redirected {
                return true;
            }
        }
        false
    }

    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    pub(super) fn stage_attachment(&mut self, cx: &mut Cx, draft: MediaDraft) {
        if let Some(channel) = &self.chat.channel {
            self.chat.attachment_drafts.insert(channel.clone(), draft);
            self.refresh_chat(cx);
            self.ui.widget(cx, ids!(draft)).set_key_focus(cx);
        }
    }

    #[cfg(feature = "telegram")]
    fn telegram_attachment_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if !self.chat.is_telegram()
            || !self.chat.query.is_empty()
            || matches!(self.chat.compose, Some(Compose::Edit(_)))
        {
            return false;
        }
        let Some(channel) = &self.chat.channel else {
            return false;
        };
        if self.ui.button(cx, ids!(attachment_remove)).clicked(actions) {
            self.chat.attachment_drafts.remove(channel);
            self.refresh_chat(cx);
            return true;
        }
        if self.ui.button(cx, ids!(attachment_mode)).clicked(actions)
            && let Some(draft) = self.chat.attachment_drafts.get_mut(channel)
            && draft.can_send_as_photo
        {
            draft.as_photo = !draft.as_photo;
            self.refresh_chat(cx);
            return true;
        }
        #[cfg(not(target_os = "android"))]
        if self.ui.button(cx, ids!(attach_file)).clicked(actions) {
            #[cfg(windows)]
            telegram_media::windows_paste::set_draft_focused(false);
            self.desktop_job(cx, || {
                let Some(paths) = rfd::FileDialog::new()
                    .set_title("Файлы или альбом до 10 элементов")
                    .pick_files()
                else {
                    return DesktopResult::Draft(Ok(None));
                };
                if paths.len() > 10 {
                    return DesktopResult::Draft(Err("В альбоме может быть до 10 файлов".into()));
                }
                let mut files = paths.into_iter().map(|path| {
                    let filename = path.file_name().map_or_else(
                        || "document".into(),
                        |name| name.to_string_lossy().into_owned(),
                    );
                    let is_image = path.extension().is_some_and(|extension| {
                        matches!(
                            extension.to_string_lossy().to_ascii_lowercase().as_str(),
                            "jpg" | "jpeg" | "png" | "webp"
                        )
                    });
                    let size_bytes = std::fs::metadata(&path).map(|file| file.len());
                    let can_send_as_photo = is_image
                        && size_bytes
                            .as_ref()
                            .is_ok_and(|size| *size <= prism_telegram::MAX_PHOTO_BYTES as u64);
                    MediaDraft {
                        extra: vec![],
                        size_bytes: size_bytes.unwrap_or_default(),
                        source: prism_telegram::MediaSource::Path(path),
                        filename,
                        as_photo: can_send_as_photo,
                        can_send_as_photo,
                    }
                });

                let mut draft = files.next();
                if let Some(first) = &mut draft {
                    for file in files {
                        first.as_photo &= file.as_photo;
                        first.can_send_as_photo &= file.can_send_as_photo;
                        first.extra.push((file.source, file.filename));
                    }
                }
                DesktopResult::Draft(Ok(draft))
            });
            return true;
        }
        false
    }

    #[cfg(feature = "telegram")]
    fn telegram_media_row_action(
        &mut self,
        cx: &mut Cx,
        actions: &Actions,
        widget: &WidgetRef,
        row: &ChatMessage,
    ) -> bool {
        if !self.chat.is_telegram()
            || self.chat.pending.contains_key(&row.message.id)
            || self.chat.saving.contains(&row.message.id)
        {
            return false;
        }
        let clicked = albums::clicked(cx, &self.chat, row, widget, actions);
        let row = clicked.as_ref().unwrap_or(row);
        if clicked.is_some()
            && self
                .chat
                .post_previews
                .get(&row.message.id)
                .is_some_and(|p| p.as_ref().is_none_or(|p| p.photo.is_none()))
        {
            self.chat.post_previews.remove(&row.message.id);
            self.chat.preview_order.retain(|id| id != &row.message.id);
            self.ui.portal_list(cx, ids!(chat)).redraw(cx);
            return true;
        }
        let revealed = spoiler_id(&row.message);
        if let Some(media) = revealed {
            if widget.button(cx, ids!(reveal_media)).clicked(actions) {
                let id = &row.message.id;
                self.chat.media_reveals.insert(id.clone(), media);
                self.chat.post_previews.remove(id);
                self.chat.preview_order.retain(|item| item != id);
                self.ui.portal_list(cx, ids!(chat)).redraw(cx);
                return true;
            }
            if self.chat.media_hidden(&row.message) {
                return false;
            }
        }
        #[cfg(not(target_os = "android"))]
        if widget.button(cx, ids!(document_save)).clicked(actions)
            && row.deleted_at_ms.is_none()
            && let Some(file) = telegram_document(row)
        {
            self.save_telegram_file(
                cx,
                &row.message.channel,
                &row.message.id,
                &file.filename,
                revealed,
            );
            return true;
        }
        if (clicked.is_some() || widget.button(cx, ids!(post_photo_open)).clicked(actions))
            && sticker_id(&row.message).is_none()
            && let Some(preview) = self
                .chat
                .post_previews
                .get(&row.message.id)
                .and_then(Option::as_ref)
            && preview.link.is_none()
            && let Some(photo) = &preview.photo
        {
            let texture = photo.texture.clone();
            let filename = row
                .message
                .attachments
                .first()
                .map_or("photo.jpg", |file| file.filename.as_str());
            self.dismiss_message_menu(cx);
            self.chat.lightbox_revision += 1;
            let revision = self.chat.lightbox_revision;
            self.chat.lightbox = Some(Lightbox {
                #[cfg(not(target_os = "android"))]
                channel: row.message.channel.clone(),
                #[cfg(not(target_os = "android"))]
                message: row.message.id.clone(),
                #[cfg(not(target_os = "android"))]
                revealed,
                filename: filename.into(),
            });
            self.ui
                .image(cx, ids!(lightbox_image))
                .set_texture(cx, Some(texture));
            self.ui
                .button(cx, ids!(lightbox_save))
                .set_visible(cx, cfg!(not(target_os = "android")));
            self.ui.view(cx, ids!(lightbox)).set_visible(cx, true);
            let request = Request::FullPhoto(
                revision,
                row.message.channel.clone(),
                row.message.id.clone(),
                revealed,
            );
            let status = if self.chat.send(request) {
                "Загружаю фото в полном размере…"
            } else {
                "Фото в полном размере недоступно"
            };
            self.lightbox_status(cx, status);
            self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
            return true;
        }
        false
    }

    #[cfg(feature = "telegram")]
    fn lightbox_status(&self, cx: &mut Cx, status: &str) {
        let label = self.ui.label(cx, ids!(lightbox_status));
        let name = self
            .chat
            .lightbox
            .as_ref()
            .map_or("", |photo| photo.filename.as_str());
        label.set_text(cx, if status.is_empty() { name } else { status });
    }

    #[cfg(feature = "telegram")]
    fn close_lightbox(&mut self, cx: &mut Cx) {
        if self.chat.lightbox.take().is_some() {
            self.ui
                .image(cx, ids!(lightbox_image))
                .set_texture(cx, None);
            self.ui.view(cx, ids!(lightbox)).set_visible(cx, false);
            self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
        }
    }

    #[cfg(feature = "telegram")]
    fn lightbox_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.ui.button(cx, ids!(lightbox_close)).clicked(actions) {
            self.close_lightbox(cx);
        }
        #[cfg(not(target_os = "android"))]
        if self.ui.button(cx, ids!(lightbox_save)).clicked(actions)
            && let Some(photo) = &self.chat.lightbox
        {
            self.save_telegram_file(
                cx,
                &photo.channel,
                &photo.message,
                &photo.filename,
                photo.revealed,
            );
        }
    }

    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    fn save_telegram_file(
        &self,
        cx: &mut Cx,
        channel: &EntityId,
        id: &EntityId,
        filename: &str,
        revealed: Option<i64>,
    ) {
        #[cfg(windows)]
        telegram_media::windows_paste::set_draft_focused(false);
        let name = filename.rsplit(['/', '\\']).next().unwrap_or_default();
        let name = name
            .chars()
            .take(180)
            .map(|ch| {
                if ch.is_control() || "<>:\"|?*".contains(ch) {
                    '_'
                } else {
                    ch
                }
            })
            .collect::<String>();
        let name = name.trim_matches(['.', ' ']);
        let name = if name.is_empty() { "download" } else { name };
        let (channel, id, name) = (channel.clone(), id.clone(), name.to_owned());
        self.desktop_job(cx, move || {
            let path = rfd::FileDialog::new()
                .set_title("Сохранить как…")
                .set_file_name(name)
                .save_file();
            DesktopResult::Save(channel, id, path, revealed)
        });
    }

    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    fn desktop_job(&self, cx: &mut Cx, job: impl FnOnce() -> DesktopResult + Send + 'static) {
        if self.chat.desktop_pending.replace(true) {
            self.status(cx, "Завершите предыдущую операцию с файлом");
            return;
        }
        let revision = self.chat.page_revision;
        let output = self.chat.desktop_results.sender();
        if let Err(error) = std::thread::Builder::new().spawn(move || {
            let _ = output.send((revision, job()));
        }) {
            self.chat.desktop_pending.set(false);
            self.status(cx, &error.to_string());
        }
    }

    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    fn finish_desktop_job(&mut self, cx: &mut Cx, revision: u64, result: DesktopResult) {
        self.chat.desktop_pending.set(false);
        if revision != self.chat.page_revision
            || !self.chat.is_telegram()
            || !self.chat.enabled(Service::Telegram)
        {
            return;
        }
        match result {
            DesktopResult::Draft(Ok(Some(draft)))
                if !matches!(self.chat.compose, Some(Compose::Edit(_))) =>
            {
                self.stage_attachment(cx, draft);
            }
            DesktopResult::Draft(Err(error)) => {
                self.status(cx, &format!("Не удалось вставить картинку: {error}"))
            }
            DesktopResult::Save(channel, id, Some(path), revealed) => {
                self.queue_telegram_action(cx, Request::DownloadFile(channel, id, path, revealed));
            }
            _ => {}
        }
    }

    pub(super) fn show_message_menu(
        &mut self,
        cx: &mut Cx,
        message: &EntityId,
        cursor: DVec2,
        workspace: Rect,
    ) {
        let Some(row) = self.chat.rows.iter().find(|row| &row.message.id == message) else {
            return;
        };
        let own = self.chat.owned(&row.message.author);
        let busy = self.chat.pending.contains_key(message) || self.chat.saving.contains(message);
        let deleted = row.deleted_at_ms.is_some();
        let telegram = self.chat.is_telegram();
        let translate = self.chat.can_translate(row);
        let rows = (2
            + u32::from(translate)
            + 2 * u32::from(own)
            + u32::from(row.has_edits)
            + 2 * u32::from(telegram)) as f64;
        #[cfg(feature = "telegram")]
        let quick = telegram && !busy && !deleted && !self.chat.pending_reactions.contains(message);
        #[cfg(not(feature = "telegram"))]
        let quick = false;
        let quick_height = if quick { 40.0 } else { 0.0 };
        let size = dvec2(
            208.0,
            quick_height + 16.0 + rows * 32.0 + (rows - 1.0) * 4.0,
        );
        let bounds = message_menu_bounds(workspace, cursor, size);
        let quick_reactions = self.ui.view(cx, ids!(quick_reactions));
        quick_reactions.set_visible(cx, quick);
        if let Some(mut view) = quick_reactions.borrow_mut() {
            view.walk.abs_pos = Some(bounds.pos);
            view.walk.width = Size::Fixed(bounds.size.x);
        }
        #[cfg(feature = "telegram")]
        if quick {
            for (button, emoji) in QUICK_REACTIONS {
                set_selected(
                    cx,
                    self.ui.button(cx, button),
                    reaction_chosen(row, emoji),
                    Animate::No,
                );
            }
        }
        let menu = self.ui.view(cx, ids!(message_menu));
        if let Some(mut view) = menu.borrow_mut() {
            view.walk.abs_pos = Some(bounds.pos + dvec2(0.0, quick_height));
            view.walk.width = Size::Fixed(bounds.size.x);
            view.walk.height = Size::Fixed((bounds.size.y - quick_height).max(0.0));
        }
        self.ui
            .button(cx, ids!(menu_reply))
            .set_enabled(cx, !busy && !deleted && !self.chat.read_only());
        self.ui
            .button(cx, ids!(menu_copy))
            .set_enabled(cx, !row.message.body.trim().is_empty());
        self.ui
            .button(cx, ids!(menu_history))
            .set_visible(cx, row.has_edits);
        self.ui
            .button(cx, ids!(menu_translate))
            .set_visible(cx, translate);
        self.ui.button(cx, ids!(menu_pin)).set_visible(cx, telegram);
        self.ui
            .button(cx, ids!(menu_forward))
            .set_visible(cx, telegram);
        #[cfg(feature = "telegram")]
        if telegram {
            let pinned = self
                .chat
                .pinned
                .as_ref()
                .is_some_and(|pinned| &pinned.message.id == message);
            let pin = self.ui.button(cx, ids!(menu_pin));
            pin.set_text(
                cx,
                if pinned {
                    "Открепить"
                } else {
                    "Закрепить"
                },
            );
            pin.set_enabled(cx, !busy && (pinned || !deleted));
            self.ui
                .button(cx, ids!(menu_forward))
                .set_enabled(cx, !busy && !deleted);
        }
        for (id, enabled) in [
            (ids!(menu_edit), !deleted && !self.chat.read_only()),
            (ids!(menu_delete), true),
        ] {
            let button = self.ui.button(cx, id);
            button.set_visible(cx, own);
            button.set_enabled(cx, !busy && enabled);
        }
        self.chat.message_menu = Some(MessageMenu {
            message: message.clone(),
            bounds,
        });
        menu.set_visible(cx, true);
        self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
    }

    fn dismiss_message_menu(&mut self, cx: &mut Cx) -> bool {
        if self.chat.message_menu.take().is_none() {
            return false;
        }
        self.ui.view(cx, ids!(message_menu)).set_visible(cx, false);
        self.ui
            .view(cx, ids!(quick_reactions))
            .set_visible(cx, false);
        self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
        true
    }

    fn clear_message_pointer(&mut self, cx: &mut Cx) {
        self.chat.message_areas.clear();
        self.dismiss_message_menu(cx);
        self.close_edit_history(cx);
        #[cfg(feature = "telegram")]
        {
            self.chat.folder_editor = None;
            self.ui
                .text_input(cx, ids!(folder_new_name))
                .set_text(cx, "");
            self.chat.dialog_options = false;
            self.ui
                .view(cx, ids!(dialog_options))
                .set_visible(cx, false);
            self.close_forward_picker(cx);
            self.close_lightbox(cx);
        }
    }

    fn close_edit_history(&mut self, cx: &mut Cx) {
        self.chat.edit_history_revision += 1;
        self.ui.view(cx, ids!(edit_history)).set_visible(cx, false);
        self.ui.label(cx, ids!(edit_history_body)).set_text(cx, "");
    }

    pub(super) fn status(&self, cx: &mut Cx, text: &str) {
        self.ui.label(cx, ids!(status)).set_text(cx, text);
    }

    pub(super) fn show_home(&mut self, cx: &mut Cx, visible: bool) {
        self.chat.home = visible;
        self.refresh_screen(cx);
        if visible {
            self.stop_typing(cx);
            self.request_cache(cx, false);
        }
        self.refresh_chat(cx);
    }

    pub(super) fn refresh_screen(&mut self, cx: &mut Cx) {
        let home = self.chat.home;
        let telegram = self.chat.is_telegram();
        let discord_login = !home && !telegram && self.login.screen_visible;
        #[cfg(feature = "telegram")]
        let telegram_login = !home && telegram && self.chat.telegram.screen_visible;
        #[cfg(not(feature = "telegram"))]
        let telegram_login = false;
        if home || discord_login || telegram_login {
            self.clear_message_pointer(cx);
        }
        self.ui.view(cx, ids!(home_screen)).set_visible(cx, home);
        self.ui
            .view(cx, ids!(login_screen))
            .set_visible(cx, discord_login);
        self.ui
            .view(cx, ids!(telegram_screen))
            .set_visible(cx, telegram_login);
        self.ui
            .view(cx, ids!(chat_root))
            .set_visible(cx, !home && !discord_login && !telegram_login);
        self.ui.redraw(cx);
    }

    fn request_cache(&mut self, cx: &mut Cx, clear: bool) {
        if !self.chat.cache_pending && self.chat.send(Request::Cache(clear)) {
            self.chat.cache_pending = true;
            self.ui.button(cx, ids!(clear_cache)).set_enabled(cx, false);
            self.ui.label(cx, ids!(cache_size)).set_text(
                cx,
                if clear {
                    "Очищаю…"
                } else {
                    "Вычисляю размер…"
                },
            );
        }
    }

    fn toggle_module(&mut self, cx: &mut Cx, service: Service, enabled: bool) {
        if self.chat.enabled(service) != enabled
            && self.chat.send(Request::SetModule(service, enabled))
        {
            self.chat.disabled[service.index()] = !enabled;
            if service == self.chat.service && !enabled {
                self.chat.reopen_service = true;
            }
            if service == Service::Discord {
                if enabled {
                    self.start_login(cx);
                } else {
                    self.stop_login(cx);
                }
            }
            #[cfg(feature = "telegram")]
            if service == Service::Telegram && !enabled {
                self.chat.telegram_name = None;
            }
        }
        self.refresh_chat(cx);
    }

    pub(super) fn refresh_chat(&mut self, cx: &mut Cx) {
        if let Some(requested) = &mut self.chat.deferred_refresh {
            *requested = true;
            return;
        }
        #[cfg(feature = "telegram")]
        if self.chat.picker.open && !self.can_pick_sticker() {
            self.close_stickers(cx);
        }
        let align_top = !self.chat.query.is_empty() || self.chat.tab == Tab::Friends;
        if self.chat.align_chat_top != align_top {
            self.chat.align_chat_top = align_top;
            {
                let mut target = self.ui.widget(cx, ids!(chat)).clone();
                script_apply_eval!(cx,target,{align_top_when_empty: #(align_top)});
            }
            self.ui
                .portal_list(cx, ids!(chat))
                .set_tail_range(!align_top && self.chat.anchor.is_none());
        }
        let chat = &self.chat;
        let telegram = chat.is_telegram();
        self.ui.button(cx, ids!(attach_file)).set_visible(
            cx,
            cfg!(all(feature = "telegram", not(target_os = "android")))
                && telegram
                && chat.channel.is_some()
                && !matches!(chat.compose, Some(Compose::Edit(_))),
        );
        #[cfg(feature = "telegram")]
        {
            let attachment = chat
                .channel
                .as_ref()
                .and_then(|channel| chat.attachment_drafts.get(channel))
                .filter(|_| {
                    !matches!(chat.compose, Some(Compose::Edit(_)))
                        && telegram
                        && chat.query.is_empty()
                });
            set_visibility(
                cx,
                self.ui.widget(cx, ids!(attachment_draft)),
                attachment.is_some(),
            );
            if let Some(attachment) = attachment {
                let mode = if !attachment.extra.is_empty() {
                    format!(
                        "Альбом · {} {}",
                        attachment.extra.len() + 1,
                        if attachment.as_photo {
                            "фото"
                        } else {
                            "файлов"
                        }
                    )
                } else if attachment.as_photo {
                    "Фото".into()
                } else {
                    "Файл".into()
                };
                set_content(
                    cx,
                    self.ui.widget(cx, ids!(attachment_name)),
                    &format!("{mode} · {}", attachment.filename),
                );
                let switch = self.ui.button(cx, ids!(attachment_mode));
                switch.set_visible(cx, attachment.can_send_as_photo);
                switch.set_text(
                    cx,
                    if attachment.as_photo {
                        "Как файл"
                    } else {
                        "Как фото"
                    },
                );
            }
        }
        #[cfg(feature = "telegram")]
        {
            let pinned = chat.pinned.as_ref().filter(|_| telegram);
            set_visibility(cx, self.ui.widget(cx, ids!(pinned_bar)), pinned.is_some());
            if let Some(row) = pinned {
                set_content(
                    cx,
                    self.ui.widget(cx, ids!(pinned_preview)),
                    &preview(&row.message.body),
                );
            }
        }
        let discord_enabled = chat.enabled(Service::Discord);
        #[cfg(feature = "telegram")]
        let telegram_enabled = chat.enabled(Service::Telegram);
        #[cfg(not(feature = "telegram"))]
        let telegram_enabled = false;
        self.ui
            .button(cx, ids!(discord_service))
            .set_visible(cx, discord_enabled);
        self.ui
            .button(cx, ids!(telegram_service))
            .set_visible(cx, telegram_enabled);
        self.ui
            .view(cx, ids!(telegram_module))
            .set_visible(cx, cfg!(feature = "telegram"));
        self.ui
            .view(cx, ids!(telegram_rail))
            .set_visible(cx, telegram);
        self.ui
            .view(cx, ids!(discord_account))
            .set_visible(cx, !telegram);
        for (id, enabled) in [
            (ids!(discord_enabled), discord_enabled),
            (ids!(telegram_enabled), telegram_enabled),
        ] {
            let toggle = self.ui.check_box(cx, id);
            if toggle.active(cx) != enabled {
                toggle.set_active(cx, enabled, Animate::No);
            }
            toggle.set_text(if enabled { "Вкл" } else { "Выкл" });
        }
        set_selected(
            cx,
            self.ui.button(cx, ids!(home_service)),
            chat.home,
            Animate::Yes,
        );
        self.ui.label(cx, ids!(profile_discord)).set_text(
            cx,
            self.login
                .account
                .as_ref()
                .map_or("Локальный профиль", |account| &account.name),
        );
        self.ui
            .view(cx, ids!(profile_telegram_row))
            .set_visible(cx, cfg!(feature = "telegram"));
        self.ui.label(cx, ids!(profile_telegram)).set_text(
            cx,
            chat.telegram_name
                .as_deref()
                .unwrap_or("Открыть для подключения"),
        );
        self.ui
            .view(cx, ids!(discord_tabs))
            .set_visible(cx, !telegram);
        for (id, tab) in service_tabs(telegram) {
            set_selected(cx, self.ui.button(cx, id), chat.tab == *tab, Animate::Yes);
        }
        set_selected(
            cx,
            self.ui.button(cx, ids!(discord_service)),
            !chat.home && !telegram,
            Animate::Yes,
        );
        set_selected(
            cx,
            self.ui.button(cx, ids!(telegram_service)),
            !chat.home && telegram,
            Animate::Yes,
        );
        self.ui
            .button(cx, ids!(logout))
            .set_visible(cx, !telegram && self.login.account.is_some());
        self.ui
            .button(cx, ids!(telegram_logout))
            .set_visible(cx, telegram && !chat.snapshot.users.is_empty());
        let account = if telegram {
            chat.snapshot
                .users
                .first()
                .map_or("", |user| user.display_name.as_str())
        } else {
            self.login
                .account
                .as_ref()
                .map_or("Local", |account| account.name.as_str())
        };
        self.ui
            .label(cx, ids!(account_badge))
            .set_text(cx, &shorten_label(account, if telegram { 54 } else { 128 }));
        if !telegram {
            self.ui
                .label(cx, ids!(discord_account_badge))
                .set_text(cx, &shorten_label(account, 128));
        }
        let searching = !chat.query.is_empty();
        let channel = chat.channel.as_ref().and_then(|id| {
            chat.snapshot
                .channels
                .iter()
                .find(|channel| &channel.id == id)
        });
        let title = if searching {
            "Результаты поиска"
        } else if chat.tab == Tab::Friends {
            "Друзья"
        } else {
            channel.map_or("Выберите чат", |channel| channel.name.as_str())
        };
        self.ui.label(cx, ids!(channel_title)).set_text(cx, title);
        let kind = channel.map(|channel| &channel.kind);
        let icon = match kind {
            Some(ChannelKind::Direct | ChannelKind::GroupDirect) => channel
                .and_then(|channel| channel.name.trim_start().chars().next())
                .map(|initial| initial.to_uppercase().collect::<String>())
                .unwrap_or_default(),
            Some(_) => "#".into(),
            None => String::new(),
        };
        let channel_icon = self.ui.view(cx, ids!(channel_icon));
        channel_icon.label(cx, ids!(avatar)).set_text(cx, &icon);
        let context = channel
            .and_then(|channel| channel.topic.as_deref())
            .filter(|topic| !topic.trim().is_empty())
            .unwrap_or(match (telegram, kind) {
                (true, Some(ChannelKind::Direct)) => "Личный чат",
                (true, Some(ChannelKind::GroupDirect)) => "Группа Telegram",
                (true, Some(ChannelKind::Announcement)) => "Канал Telegram",
                (true, _) => "Telegram",
                (false, _) => "Discord / Локальный режим",
            });
        #[cfg(feature = "telegram")]
        let live_context = if telegram
            && !searching
            && let Some(channel) = channel
            && channel.kind == ChannelKind::Announcement
        {
            chat.dialog_state(&channel.id)
                .subscribers
                .map(|count| format!("Подписчики · {count}"))
        } else if telegram
            && !searching
            && let Some(channel) = channel
            && channel.kind == ChannelKind::Direct
        {
            if chat.saved_messages_id() == Some(&channel.id) {
                Some("Личные заметки".into())
            } else {
                chat.presence
                    .get(&channel.id)
                    .and_then(|presence| presence_label(*presence, unix_millis() / 1000))
            }
        } else {
            None
        };
        #[cfg(feature = "telegram")]
        let context = live_context.as_deref().unwrap_or(context);
        self.ui
            .label(cx, ids!(channel_context))
            .set_text(cx, context);
        #[cfg(feature = "telegram")]
        {
            let saved = chat.saved_messages_id().filter(|_| telegram);
            self.ui
                .button(cx, ids!(saved_messages))
                .set_visible(cx, saved.is_some());
            set_selected(
                cx,
                self.ui.button(cx, ids!(saved_messages)),
                saved.is_some() && saved == chat.channel.as_ref(),
                Animate::No,
            );
            let selected_folder = chat
                .folders
                .iter()
                .find(|folder| chat.folder == TelegramFolder::Custom(folder.id));
            self.ui
                .view(cx, ids!(folder_controls))
                .set_visible(cx, telegram && !searching && selected_folder.is_some());
            self.render_folder_editor(cx, selected_folder);
            if let Some(folder) = selected_folder {
                self.ui
                    .label(cx, ids!(folder_name))
                    .set_text(cx, &shorten_label(&folder.title, 24));
                self.ui
                    .button(cx, ids!(folder_up))
                    .set_enabled(cx, chat.folder_neighbor(true).is_some());
                self.ui
                    .button(cx, ids!(folder_down))
                    .set_enabled(cx, chat.folder_neighbor(false).is_some());
            }
            let options = channel.filter(|_| telegram && !searching);
            self.ui
                .button(cx, ids!(dialog_options_toggle))
                .set_visible(cx, options.is_some());
            set_visibility(
                cx,
                self.ui.widget(cx, ids!(dialog_options)),
                options.is_some() && chat.dialog_options,
            );
            if let Some(channel) = options.filter(|_| chat.dialog_options) {
                let state = chat.dialog_state(&channel.id);
                let removing = chat.remove_dialog.as_ref() == Some(&channel.id);
                self.ui
                    .view(cx, ids!(folder_create_row))
                    .set_visible(cx, !removing);
                let pin = self.ui.button(cx, ids!(pin_dialog));
                let pinned = chat.dialog_pin(&channel.id);
                pin.set_visible(cx, !removing && pinned.is_some());
                pin.set_text(
                    cx,
                    match pinned {
                        Some((Some(_), true)) => "Открепить в папке",
                        Some((Some(_), false)) => "Закрепить в папке",
                        Some((None, true)) => "Открепить чат",
                        _ => "Закрепить чат",
                    },
                );
                let remove = self.ui.button(cx, ids!(remove_dialog));
                remove.set_visible(cx, !removing && !chat.owned(&channel.id));
                let (label, warning) = match channel.kind {
                    ChannelKind::Direct => (
                        "Удалить диалог…",
                        "Удалить историю только у себя в Telegram?",
                    ),
                    ChannelKind::Announcement => {
                        ("Покинуть канал…", "Выйти из канала и убрать его из списка?")
                    }
                    _ => ("Покинуть группу…", "Выйти из группы и убрать её из списка?"),
                };
                remove.set_text(cx, label);
                self.ui
                    .view(cx, ids!(remove_prompt))
                    .set_visible(cx, removing);
                self.ui
                    .label(cx, ids!(remove_warning))
                    .set_text(cx, warning);
                let unpin = self.ui.button(cx, ids!(unpin_all));
                self.ui
                    .button(cx, ids!(mute_dialog))
                    .set_visible(cx, !removing);
                self.ui
                    .button(cx, ids!(archive_dialog))
                    .set_visible(cx, !removing);
                unpin.set_visible(cx, !removing && chat.pinned.is_some());
                unpin.set_text(
                    cx,
                    if chat.confirm_unpin_all {
                        "Подтвердить открепление всех"
                    } else {
                        "Открепить все…"
                    },
                );
                self.ui
                    .button(cx, ids!(clear_mentions))
                    .set_visible(cx, !removing && chat.has_mentions(&channel.id));
                set_content(
                    cx,
                    self.ui.widget(cx, ids!(mute_dialog)),
                    if state.muted(unix_millis() / 1000) {
                        "Включить уведомления"
                    } else {
                        "Выключить уведомления"
                    },
                );
                set_content(
                    cx,
                    self.ui.widget(cx, ids!(archive_dialog)),
                    if state.archived() {
                        "Из архива"
                    } else {
                        "В архив"
                    },
                );
            }
        }
        self.ui
            .view(cx, ids!(navigation))
            .set_visible(cx, !chat.compact || chat.nav_open);
        self.ui
            .button(cx, ids!(nav_toggle))
            .set_visible(cx, chat.compact);
        let narrow_nav = chat.compact && chat.nav_open;
        let header_width = if !chat.compact || narrow_nav {
            chat.window_width - if telegram { 443.0 } else { 367.0 }
        } else {
            chat.window_width - 16.0
        };
        let short_header = chat.window_width > 0.0 && header_width < 450.0;
        channel_icon.set_visible(cx, !short_header && !icon.is_empty());
        self.ui
            .button(cx, ids!(clear_search))
            .set_visible(cx, searching);
        let scope = self.ui.button(cx, ids!(scope_toggle));
        scope.set_visible(cx, telegram && channel.is_some());
        if telegram {
            set_content(
                cx,
                self.ui.widget(cx, ids!(scope_toggle)),
                if chat.search_scope.is_some() {
                    "Этот чат"
                } else {
                    "Все чаты"
                },
            );
        }
        self.ui
            .button(cx, ids!(latest))
            .set_visible(cx, channel.is_some() && !searching);
        let read_only = channel.is_some_and(|channel| !chat.can_write(channel));
        let composing = channel.is_some() && chat.tab != Tab::Friends && !searching && !read_only;
        self.ui
            .view(cx, ids!(read_only_bar))
            .set_visible(cx, read_only && !searching);
        self.ui.view(cx, ids!(composer)).set_visible(cx, composing);
        #[cfg(feature = "telegram")]
        {
            let available = composing && self.can_compose_telegram();
            let scheduling = available && chat.schedule_open;
            let pending = chat
                .scheduled
                .values()
                .any(|item| Some(&item.channel) == chat.channel.as_ref());
            if !available || scheduling {
                self.ui.view(cx, ids!(send_options)).set_visible(cx, false);
            }
            self.ui
                .view(cx, ids!(schedule_bar))
                .set_visible(cx, scheduling);
            self.ui.button(cx, ids!(send)).set_visible(cx, !scheduling);
            self.ui
                .button(cx, ids!(schedule_submit))
                .set_enabled(cx, !pending);
        }
        #[cfg(feature = "telegram")]
        self.ui
            .button(cx, ids!(choose_sticker))
            .set_visible(cx, composing && self.can_pick_sticker());
        self.ui
            .view(cx, ids!(compose_context))
            .set_visible(cx, composing && chat.compose.is_some());
        let typing = self.ui.label(cx, ids!(typing));
        let indicator = if let Some(peer) = &chat.peer_typing {
            format!("{} печатает…", chat.user_name(peer))
        } else if chat.typing.is_some() {
            let len = self.ui.text_input(cx, ids!(draft)).text().chars().count();
            format!("Вы печатаете… ({len}/{})", chat.message_limit())
        } else {
            String::new()
        };
        typing.set_text(cx, &indicator);
        self.ui
            .view(cx, ids!(typing_indicator))
            .set_visible(cx, composing && !indicator.is_empty());
        let nav = self.ui.portal_list(cx, ids!(nav_list));
        if nav.first_id() >= chat.nav.len() {
            nav.set_first_id_and_scroll(chat.nav.len().saturating_sub(1), 0.0);
        }
        #[cfg(feature = "telegram")]
        self.schedule_telegram_status_refresh(cx);
        self.ui.redraw(cx);
    }

    #[cfg(feature = "telegram")]
    fn schedule_telegram_status_refresh(&mut self, cx: &mut Cx) {
        let chat = &mut self.chat;
        let now_ms = unix_millis();
        let deadline = if chat.is_telegram() {
            let online_until = chat
                .channel
                .as_ref()
                .and_then(|id| match chat.presence.get(id) {
                    Some(prism_telegram::UserPresence::OnlineUntil(until)) => Some(*until),
                    _ => None,
                });
            online_until
                .into_iter()
                .chain(
                    chat.telegram_dialogs
                        .values()
                        .map(|dialog| dialog.mute_until),
                )
                .filter(|&until| until < i32::MAX)
                .map(|until| i64::from(until) * 1000)
                .filter(|&until| until > now_ms)
                .min()
        } else {
            None
        };
        if deadline != chat.telegram_status_deadline {
            cx.stop_timer(chat.telegram_status_timer);
            chat.telegram_status_deadline = deadline;
            chat.telegram_status_timer = deadline.map_or(Timer::default(), |until| {
                cx.start_timeout(((until - now_ms) as f64 / 1000.0).clamp(0.02, 86_400.0))
            });
        }
    }

    pub(super) fn chat_response(&mut self, cx: &mut Cx, response: Response) {
        match response {
            Response::Cache(result) => {
                self.chat.cache_pending = false;
                self.ui.button(cx, ids!(clear_cache)).set_enabled(cx, true);
                let text = match result {
                    Ok(bytes) if bytes < 1024 => format!("{bytes} Б"),
                    Ok(bytes) if bytes < 1024 * 1024 => format!("{:.1} КиБ", bytes as f64 / 1024.0),
                    Ok(bytes) => format!("{:.1} МиБ", bytes as f64 / (1024.0 * 1024.0)),
                    Err(error) => format!("Кэш недоступен · {error}"),
                };
                self.ui.label(cx, ids!(cache_size)).set_text(cx, &text);
            }
            Response::ModuleStatus(text) => {
                self.ui.label(cx, ids!(home_status)).set_text(cx, &text)
            }
            #[cfg(feature = "telegram")]
            Response::DialogFilters(folders, bots) => {
                self.chat.folders = folders;
                self.chat.bots = bots;
                if !self
                    .chat
                    .rail_folders()
                    .iter()
                    .any(|(folder, _)| *folder == self.chat.folder)
                {
                    self.chat.folder = TelegramFolder::All;
                }
                self.chat.rebuild_navigation();
                self.refresh_chat(cx);
            }
            #[cfg(feature = "telegram")]
            Response::TelegramDialogStates(dialogs, presence) => {
                let changed = |id: &EntityId| {
                    dialogs.get(id).and_then(|state| state.photo_id)
                        != self
                            .chat
                            .telegram_dialogs
                            .get(id)
                            .and_then(|state| state.photo_id)
                };
                self.chat.photos.retain(|id, _| !changed(id));
                self.chat.loaded_photos.retain(|id| !changed(id));
                if self.chat.pending_photos.iter().any(changed) {
                    self.chat.photo_generation += 1;
                    self.chat.pending_photos.clear();
                    self.chat.pending_previews.clear();
                }
                self.chat.telegram_dialogs = dialogs;
                self.chat.presence = presence;
                self.chat.rebuild_navigation();
            }
            #[cfg(feature = "telegram")]
            Response::TelegramDialogChanged(channel, dialog) => {
                let previous = self.chat.dialog_state(&channel);
                self.chat.telegram_dialogs.insert(channel.clone(), dialog);
                if previous.folder_id != dialog.folder_id {
                    self.chat.rebuild_navigation();
                } else if previous.mute_until == dialog.mute_until
                    && previous.read_outbox_max_id == dialog.read_outbox_max_id
                    && self.chat.channel.as_ref() != Some(&channel)
                {
                    return;
                }
            }
            #[cfg(feature = "telegram")]
            Response::TelegramPresence(user, presence) => {
                let current = self.chat.channel.as_ref() == Some(&user);
                let previous = self.chat.presence.insert(user, presence);
                if !current || previous == Some(presence) {
                    return;
                }
            }
            Response::Ready(state) => {
                self.stop_typing(cx);
                self.cancel_compose(cx);
                self.clear_search(cx);
                self.chat.channel = None;
                #[cfg(feature = "telegram")]
                {
                    self.chat.pinned = None;
                    self.chat.attachment_drafts.clear();
                    self.chat.pending_media.clear();
                    self.chat.scheduled.clear();
                }
                self.chat.guild = None;
                self.chat.anchor = None;
                self.chat.rows.clear();
                self.clear_message_pointer(cx);
                self.chat.pending.clear();
                #[cfg(feature = "telegram")]
                self.chat.pending_reactions.clear();
                self.chat.saving.clear();
                self.chat.formatted.clear();
                self.chat.revealed.clear();
                self.chat.drafts.clear();
                self.chat.page_revision += 1;
                self.ui.text_input(cx, ids!(draft)).set_text(cx, "");
                self.chat.snapshot = *state;
                self.chat.media_reveals.clear();
                self.chat.post_previews.clear();
                #[cfg(feature = "telegram")]
                self.chat.reset_originals();
                #[cfg(feature = "telegram")]
                {
                    self.chat.photo_generation += 1;
                    self.chat.older_history = OlderHistory::default();
                    self.chat.pending_photos.clear();
                    self.chat.photos.clear();
                    self.chat.loaded_photos.clear();
                    self.chat.pending_previews.clear();
                    self.chat.preview_order.clear();
                }
                #[cfg(feature = "telegram")]
                if self.chat.is_telegram() {
                    self.chat.tab = Tab::All;
                    self.chat.folder = TelegramFolder::All;
                    self.chat.folders.clear();
                    self.chat.bots.clear();
                    self.chat.telegram_dialogs.clear();
                    self.chat.presence.clear();
                    self.chat.telegram_name = self
                        .chat
                        .snapshot
                        .users
                        .first()
                        .map(|user| user.display_name.clone());
                    if !self.chat.snapshot.users.is_empty() {
                        self.show_telegram(cx, false);
                        self.status(cx, "");
                    }
                }
                self.chat.rebuild_navigation();
                let initial =
                    if self.chat.is_telegram() && !self.chat.snapshot.recent_messages.is_empty() {
                        self.chat.nav.first().and_then(|entry| match &entry.target {
                            Destination::Channel(id) => Some(id.clone()),
                            _ => None,
                        })
                    } else {
                        self.chat
                            .snapshot
                            .channels
                            .iter()
                            .find(|channel| channel.kind == ChannelKind::Direct)
                            .or_else(|| self.chat.snapshot.channels.first())
                            .map(|channel| channel.id.clone())
                    };
                if let Some(initial) = initial {
                    self.open_chat(cx, initial, None);
                }
            }
            #[cfg(feature = "telegram")]
            Response::DialogRemoved(id) => {
                self.chat.snapshot.channels.retain(|item| item.id != id);
                self.chat
                    .snapshot
                    .read_states
                    .retain(|read| read.channel != id);
                self.chat
                    .snapshot
                    .recent_messages
                    .retain(|item| item.channel != id);
                self.chat.telegram_dialogs.remove(&id);
                self.chat.hits.retain(|hit| hit.channel != id);
                if self.chat.channel.as_ref() == Some(&id) {
                    self.close_stickers(cx);
                    self.chat.pinned = None;
                    self.chat.reset_originals();
                    self.switch_tab(cx, Tab::All);
                }
                self.chat.drafts.remove(&id);
                self.chat.rebuild_navigation();
            }
            #[cfg(feature = "telegram")]
            Response::Dialogs(state) => {
                self.chat.snapshot = *state;
                self.chat.rebuild_navigation();
                if !self.chat.snapshot.users.is_empty() {
                    self.show_telegram(cx, false);
                }
                if self.chat.channel.is_none()
                    && let Some(entry) = self.chat.nav.first()
                    && let Destination::Channel(channel) = &entry.target
                {
                    self.open_chat(cx, channel.clone(), None);
                }
            }
            Response::Opened(revision, anchor, result) => match result {
                _ if revision != self.chat.page_revision => return,
                Ok((mut rows, read)) => {
                    let first_page = self.chat.opened_revision != Some(revision);
                    self.chat.opened_revision = Some(revision);
                    let entries = &mut self.chat.snapshot.read_states;
                    if let Some(existing) = entries
                        .iter_mut()
                        .find(|existing| existing.channel == read.channel)
                    {
                        *existing = read;
                    } else {
                        entries.push(read);
                    }
                    self.chat.rebuild_navigation();
                    rows.extend(
                        self.chat
                            .pending
                            .values()
                            .filter(|row| {
                                Some(&row.message.channel) == self.chat.channel.as_ref()
                                    && !rows
                                        .iter()
                                        .any(|existing| existing.message.id == row.message.id)
                            })
                            .cloned()
                            .collect::<Vec<_>>(),
                    );
                    if self.chat.query.is_empty() {
                        self.position_opened_page(cx, &rows, anchor.as_ref(), first_page);
                        self.status(cx, "");
                    }
                    self.chat.replace_page(rows);
                }
                Err(error) if self.chat.query.is_empty() => self.status(cx, &error.to_string()),
                Err(_) => {}
            },
            #[cfg(feature = "telegram")]
            Response::HistorySynced(revision) if revision == self.chat.page_revision => {
                self.chat.older_history.synced = true;
                if self.chat.older_history.near_start {
                    let list = self.ui.portal_list(cx, ids!(chat));
                    self.maybe_load_older_history(cx, &list);
                }
            }
            #[cfg(feature = "telegram")]
            Response::OlderHistory(revision, before, result)
                if revision == self.chat.page_revision
                    && self.chat.older_history.pending.as_ref() == Some(&before) =>
            {
                self.chat.older_history.pending = None;
                match result {
                    Ok((rows, has_more)) => self.prepend_history(cx, rows, has_more),
                    Err(error) if self.chat.query.is_empty() => self.status(cx, &error.to_string()),
                    Err(_) => {}
                }
            }
            Response::Search(revision, result) if revision == self.chat.query_revision => {
                match result {
                    Ok(hits) => {
                        self.status(
                            cx,
                            if hits.is_empty() {
                                "Ничего не найдено"
                            } else {
                                ""
                            },
                        );
                        self.chat.hits = hits;
                        let list = self.ui.portal_list(cx, ids!(chat));
                        list.set_tail_range(false);
                        list.set_first_id_and_scroll(0, 0.0);
                    }
                    Err(error) => self.status(cx, &error.to_string()),
                }
            }
            #[cfg(feature = "telegram")]
            Response::Translation(revision, result)
                if revision == self.chat.edit_history_revision =>
            {
                self.ui.label(cx, ids!(edit_history_body)).set_text(
                    cx,
                    result
                        .as_deref()
                        .unwrap_or("Перевод недоступен. Попробуйте позже."),
                );
            }
            Response::MessageEdits(revision, result)
                if revision == self.chat.edit_history_revision =>
            {
                let text = match result {
                    Ok(edits) if edits.is_empty() => "Предыдущих версий нет".into(),
                    Ok(edits) => edits
                        .into_iter()
                        .rev()
                        .map(|(time, body)| {
                            let time = local_time(time).map_or_else(String::new, |date| {
                                date.format("%d.%m.%Y %H:%M:%S").to_string()
                            });
                            let body = if body.is_empty() {
                                "(пустой текст)"
                            } else {
                                &body
                            };
                            format!("{time}\n{body}")
                        })
                        .collect::<Vec<_>>()
                        .join("\n\n"),
                    Err(error) => error.to_string(),
                };
                self.ui
                    .label(cx, ids!(edit_history_body))
                    .set_text(cx, &text);
            }
            #[cfg(feature = "telegram")]
            Response::Pinned(revision, channel, row)
                if revision == self.chat.page_revision
                    && self.chat.channel.as_ref() == Some(&channel) =>
            {
                if self.chat.pinned.as_ref().map(|row| &row.message.id)
                    != row.as_ref().map(|row| &row.message.id)
                {
                    self.dismiss_message_menu(cx);
                }
                self.chat.confirm_unpin_all = false;
                self.chat.pinned = row;
            }
            #[cfg(feature = "telegram")]
            Response::ReactionsChanged(channel, id, reactions) => {
                self.show_reactions(&channel, &id, reactions);
            }
            #[cfg(feature = "telegram")]
            Response::ReactionToggled(channel, id, result) => {
                self.chat.pending_reactions.remove(&id);
                match result {
                    Ok(reactions) => self.show_reactions(&channel, &id, reactions),
                    Err(error) => self.status(cx, &format!("Не удалось изменить реакцию: {error}")),
                }
            }
            Response::Saved(id, channel, result) => {
                #[cfg(feature = "telegram")]
                if let Some(pending) = self.chat.scheduled.remove(&id) {
                    match result {
                        Ok(_) => self.schedule_complete(cx, pending),
                        Err(error) => {
                            self.status(cx, &format!("Не удалось запланировать отправку. {error}"))
                        }
                    }
                    self.refresh_chat(cx);
                    return;
                }
                #[cfg(feature = "telegram")]
                if let Some(attachment) = self.chat.pending_media.remove(&id)
                    && result.is_err()
                {
                    self.chat
                        .attachment_drafts
                        .entry(channel.clone())
                        .or_insert(attachment);
                    if self.chat.channel.as_ref() != Some(&channel)
                        && let Some(row) = self.chat.pending.get(&id)
                    {
                        self.chat
                            .drafts
                            .entry(channel.clone())
                            .or_insert_with(|| row.message.body.clone());
                    }
                }
                #[cfg(feature = "telegram")]
                if let Ok(row) = &result {
                    let available = row.as_ref().filter(|row| row.deleted_at_ms.is_none());
                    if self.chat.pinned.as_ref().is_some_and(|pinned| {
                        pinned.message.id == id && pinned.message.channel == channel
                    }) {
                        self.chat.pinned = available.cloned();
                    }
                    if available.is_none()
                        && self
                            .chat
                            .forward_picker
                            .as_ref()
                            .is_some_and(|picker| picker.message == id && picker.source == channel)
                    {
                        self.close_forward_picker(cx);
                    }
                }
                let pending = self.chat.pending.remove(&id);
                self.chat.saving.remove(&id);
                if let Ok(row) = &result {
                    let telegram = self.chat.is_telegram();
                    let recent = &mut self.chat.snapshot.recent_messages;
                    recent.retain(|message| {
                        message.id != id
                            && row.as_ref().is_none_or(|row| message.id != row.message.id)
                    });
                    if let Some(row) = row {
                        if !telegram {
                            recent.push(row.message.clone());
                            recent.sort_by_key(|message| message.sent_at_unix_ms);
                            recent.drain(..recent.len().saturating_sub(100));
                        } else if !recent.iter().any(|message| {
                            message.channel == channel
                                && message.sent_at_unix_ms > row.message.sent_at_unix_ms
                        }) {
                            recent.retain(|message| message.channel != channel);
                            recent.push(row.message.clone());
                        }
                    }
                    self.chat.rebuild_navigation();
                }
                if self.chat.channel.as_ref() == Some(&channel) {
                    self.chat.formatted.remove(&id);
                    self.chat.revealed.remove(&id);
                    match result {
                        Ok(row) => {
                            if row.as_ref().is_some_and(|row| row.deleted_at_ms.is_some()) {
                                #[cfg(feature = "telegram")]
                                if self.chat.edit_loading.as_ref() == Some(&id) {
                                    self.chat.edit_loading = None;
                                }
                                if matches!(&self.chat.compose, Some(Compose::Edit(target) | Compose::Reply(target)) if *target == id)
                                {
                                    self.cancel_compose(cx);
                                }
                                if self
                                    .chat
                                    .message_menu
                                    .as_ref()
                                    .is_some_and(|menu| menu.message == id)
                                {
                                    self.dismiss_message_menu(cx);
                                }
                            }
                            if let Some(updated) = &row
                                && matches!(&self.chat.compose, Some(Compose::Edit(target)) if *target == id)
                                && self.edit_body_matches(cx, &updated.message.body)
                            {
                                self.cancel_compose(cx);
                            }
                            if let Some(row) = &row
                                && row.message.id != id
                            {
                                self.chat.formatted.remove(&row.message.id);
                                self.chat.revealed.remove(&row.message.id);
                                self.chat
                                    .rows
                                    .retain(|existing| existing.message.id != row.message.id);
                            }
                            if let Some(index) = self
                                .chat
                                .rows
                                .iter()
                                .position(|existing| existing.message.id == id)
                            {
                                if let Some(row) = &row {
                                    self.chat.rows[index] = row.clone();
                                } else {
                                    self.chat.rows.remove(index);
                                }
                            } else if let Some(row) = &row
                                && (!self.chat.is_telegram()
                                    || self.chat.anchor.is_none()
                                    || pending.is_some())
                            {
                                self.chat.rows.push(row.clone());
                            }
                            self.chat
                                .rows
                                .sort_by_key(|row| row.message.sent_at_unix_ms);
                            for reply in self
                                .chat
                                .rows
                                .iter_mut()
                                .filter(|reply| reply.reply_to.as_ref() == Some(&id))
                            {
                                reply.reply_preview =
                                    row.as_ref().map(|row| preview(&row.message.body));
                            }
                            if row.is_none() {
                                self.chat.hits.retain(|hit| hit.id != id);
                            }
                            self.status(cx, "");
                        }
                        Err(error) => {
                            if let Some(pending) = pending {
                                self.chat.rows.retain(|row| row.message.id != id);
                                let draft = self.ui.text_input(cx, ids!(draft));
                                if draft.text().is_empty() && sticker_id(&pending.message).is_none()
                                {
                                    draft.set_text(cx, &pending.message.body);
                                }
                            }
                            self.status(cx, &error.to_string());
                        }
                    }
                } else if let Err(error) = result {
                    self.status(cx, &error.to_string());
                }
                if !self.chat.query.is_empty() {
                    self.search(cx, self.chat.query.clone());
                }
            }
            Response::Typing(channel, user, active)
                if self.chat.channel.as_ref() == Some(&channel) && !self.chat.owned(&user) =>
            {
                if active || self.chat.peer_typing.as_ref() == Some(&user) {
                    cx.stop_timer(self.chat.peer_timer);
                    self.chat.peer_typing = active.then_some(user);
                    self.chat.peer_timer = if active {
                        cx.start_timeout(if self.chat.is_telegram() { 6.0 } else { 8.0 })
                    } else {
                        Timer::default()
                    };
                }
            }
            Response::Status(status) => self.status(cx, &status),
            #[cfg(any(feature = "discord-login", feature = "telegram"))]
            Response::Users(users) => {
                for user in users {
                    if let Some(existing) = self
                        .chat
                        .snapshot
                        .users
                        .iter_mut()
                        .find(|item| item.id == user.id)
                    {
                        *existing = user;
                    } else {
                        self.chat.snapshot.users.push(user);
                    }
                }
            }
            #[cfg(feature = "telegram")]
            Response::TelegramLogin(update) => self.telegram_login(cx, update),
            #[cfg(feature = "telegram")]
            Response::EditText(id, channel, result) => {
                if self.chat.channel.as_ref() == Some(&channel)
                    && self.chat.edit_loading.as_ref() == Some(&id)
                {
                    self.chat.edit_loading = None;
                    match result {
                        Ok(text) => {
                            self.begin_edit(cx, id, &text);
                            self.status(cx, "");
                        }
                        Err(error) => self.status(cx, &error.to_string()),
                    }
                }
            }
            #[cfg(feature = "telegram")]
            Response::Read(read) => {
                let entries = &mut self.chat.snapshot.read_states;
                if let Some(existing) = entries
                    .iter_mut()
                    .find(|entry| entry.channel == read.channel)
                {
                    *existing = read;
                } else {
                    entries.push(read);
                }
                self.chat.rebuild_navigation();
            }
            #[cfg(feature = "telegram")]
            Response::DialogPreview(channel, message) => {
                let recent = &mut self.chat.snapshot.recent_messages;
                recent.retain(|last| last.channel != channel);
                recent.extend(message);
                self.chat.rebuild_navigation();
            }
            #[cfg(feature = "telegram")]
            reply @ (Response::StickerPacks(..)
            | Response::PackStickers(..)
            | Response::PackPreview(..)) => {
                self.sticker_response(cx, reply);
                return;
            }
            #[cfg(feature = "telegram")]
            Response::TelegramMediaReset => {
                self.chat.photo_generation += 1;
                self.chat.pending_photos.clear();
                self.chat.pending_previews.clear();
                self.chat.photos.retain(|_, photo| photo.is_some());
                self.chat
                    .loaded_photos
                    .retain(|id| self.chat.photos.contains_key(id));
                self.chat
                    .post_previews
                    .retain(|_, preview| preview.is_some());
                self.chat
                    .preview_order
                    .retain(|id| self.chat.post_previews.contains_key(id));
            }
            #[cfg(feature = "telegram")]
            Response::ReplyOriginal(rev, id, original) if rev == self.chat.page_revision => {
                if self.chat.pending_originals.remove(&id) {
                    let original = original.filter(|message| {
                        message.id == id && Some(&message.channel) == self.chat.channel.as_ref()
                    });
                    cache_preview(
                        &mut self.chat.originals,
                        &mut self.chat.original_order,
                        128,
                        id,
                        original,
                    );
                    self.ui.portal_list(cx, ids!(chat)).redraw(cx);
                }
            }
            #[cfg(feature = "telegram")]
            Response::PostPreview(generation, id, revealed, preview)
                if generation == self.chat.photo_generation =>
            {
                self.chat.pending_previews.remove(&id);
                if revealed != self.chat.media_reveals.get(&id).copied() {
                    self.ui.portal_list(cx, ids!(chat)).redraw(cx);
                    return;
                }
                // PortalList owns tail tracking during row height changes. A late
                // thumbnail must never override a wheel gesture or an active fling.
                let preview = preview.map(|preview| PostPreview {
                    photo: preview
                        .image
                        .filter(|image| image.width > 0 && image.height > 0)
                        .map(|image| PostPhoto {
                            aspect: image
                                .animation
                                .as_ref()
                                .map_or(image.width as f64 / image.height as f64, |frame| {
                                    frame.width as f64 / frame.height as f64
                                }),
                            texture: image.into_new_texture(cx),
                        }),
                    link: preview.link.map(|link| PostLink {
                        url: link.url,
                        site: link.site,
                        title: link.title,
                        description: link.description,
                    }),
                });
                cache_preview(
                    &mut self.chat.post_previews,
                    &mut self.chat.preview_order,
                    48,
                    id,
                    preview,
                );
                self.ui.portal_list(cx, ids!(chat)).redraw(cx);
                return;
            }
            #[cfg(feature = "telegram")]
            Response::FullPhoto(revision, result)
                if revision == self.chat.lightbox_revision && self.chat.lightbox.is_some() =>
            {
                match result {
                    Ok(buffer) => {
                        let texture = buffer.into_new_texture(cx);
                        self.ui
                            .image(cx, ids!(lightbox_image))
                            .set_texture(cx, Some(texture));
                        self.lightbox_status(cx, "");
                    }
                    Err(error) => self
                        .lightbox_status(cx, &format!("Фото в полном размере недоступно: {error}")),
                }
            }
            #[cfg(all(feature = "telegram", not(target_os = "android")))]
            Response::FileSaved(id, result) => {
                let status = match result {
                    Ok(path) => format!("Файл сохранён: {}", path.display()),
                    Err(error) => format!("Не удалось сохранить файл: {error}"),
                };
                self.status(cx, &status);
                if self
                    .chat
                    .lightbox
                    .as_ref()
                    .is_some_and(|photo| photo.message == id)
                {
                    self.lightbox_status(cx, &status);
                }
            }
            #[cfg(feature = "telegram")]
            Response::DialogPhoto(generation, channel, image)
                if generation == self.chat.photo_generation =>
            {
                self.chat.pending_photos.remove(&channel);
                let photo = image.map(|image| image.into_new_texture(cx));
                cache_preview(
                    &mut self.chat.photos,
                    &mut self.chat.loaded_photos,
                    128,
                    channel,
                    photo,
                );
            }
            _ => return,
        }
        self.refresh_chat(cx);
    }

    #[cfg(feature = "telegram")]
    fn maybe_load_older_history(&mut self, cx: &mut Cx, list: &PortalListRef) {
        // Preload about one viewport before reaching the first loaded row.
        // Scroll actions can arrive before PortalList updates first_id during draw.
        self.chat.older_history.near_start = near_history_start(list);
        if !self.chat.older_history.synced
            || !self.chat.older_history.near_start
            || !self.chat.is_telegram()
            || !self.ui.view(cx, ids!(chat_root)).visible()
            || !self.chat.query.is_empty()
            || !self.chat.older_history.has_more
            || self.chat.older_history.pending.is_some()
        {
            return;
        }
        let (Some(channel), Some(first)) = (&self.chat.channel, self.chat.rows.first()) else {
            return;
        };
        let before = first.message.id.clone();
        if !self.chat.pending.contains_key(&before)
            && self.chat.send(Request::OlderHistory(
                self.chat.page_revision,
                channel.clone(),
                before.clone(),
            ))
        {
            self.chat.older_history.pending = Some(before);
            self.status(cx, "");
        }
    }

    #[cfg(feature = "telegram")]
    fn prepend_history(&mut self, cx: &mut Cx, mut older: Vec<ChatMessage>, has_more: bool) {
        {
            let mut known: HashSet<_> = self
                .chat
                .rows
                .iter()
                .map(|row| row.message.id.clone())
                .collect();
            older.retain(|row| known.insert(row.message.id.clone()));
        }
        self.chat.older_history.has_more = has_more && !older.is_empty();
        let added = older.len();
        if added == 0 {
            return;
        }
        let list = self.ui.portal_list(cx, ids!(chat));
        if self.chat.query.is_empty() && !self.chat.rows.is_empty() {
            let first = list.first_id().min(self.chat.rows.len() - 1);
            let mut offset = list.scroll_position();
            if first == 0 {
                // The old first row loses its header spacer. It can also lose its
                // date divider and author when the boundary joins a message group.
                offset += self.chat.chat_insets.top;
                let row = &self.chat.rows[0].message;
                let previous = &older[added - 1].message;
                let date = local_time(row.sent_at_unix_ms).map(|time| time.date_naive());
                if date.is_some()
                    && date == local_time(previous.sent_at_unix_ms).map(|time| time.date_naive())
                    && let Some((_, item)) = list.get_item(0)
                {
                    offset += drawn_height(cx, item.view(cx, ids!(date_line)).area());
                    if grouped_rows(&older[added - 1], &self.chat.rows[0]) {
                        offset += 3.0 + drawn_height(cx, item.view(cx, ids!(author_header)).area());
                    }
                }
            }
            list.set_tail_range(false);
            list.set_first_id_and_scroll_in_place(first + added, offset);
            self.chat.older_history.near_start = false;
        }
        older.append(&mut self.chat.rows);
        self.chat.rows = older;
        list.redraw(cx);
    }

    fn position_opened_page(
        &self,
        cx: &mut Cx,
        rows: &[ChatMessage],
        anchor: Option<&EntityId>,
        first_page: bool,
    ) {
        let list = self.ui.portal_list(cx, ids!(chat));
        let index =
            |rows: &[ChatMessage], id: &EntityId| rows.iter().position(|row| &row.message.id == id);
        let anchor_index = anchor.and_then(|id| index(rows, id));
        let found_anchor =
            anchor_index.is_some() && anchor.and_then(|id| index(&self.chat.rows, id)).is_none();
        if first_page || found_anchor {
            list.set_tail_range(anchor_index.is_none());
            list.set_first_id_and_scroll(
                anchor_index.unwrap_or_else(|| rows.len().saturating_sub(1)),
                self.chat.chat_insets.anchor_offset(anchor_index),
            );
        } else if anchor.is_none() && list.is_at_end() {
            if self.chat.rows.last().map(|row| &row.message.id)
                != rows.last().map(|row| &row.message.id)
            {
                list.set_tail_range(true);
                list.set_first_id_and_scroll(rows.len().saturating_sub(1), 0.0);
            }
        } else if let Some(first) = self.chat.rows.get(list.first_id())
            && let Some(first_index) = index(rows, &first.message.id)
        {
            list.set_first_id_and_scroll_in_place(first_index, list.scroll_position());
        }
        list.redraw(cx);
    }

    fn open_chat(&mut self, cx: &mut Cx, id: EntityId, anchor: Option<EntityId>) {
        let Some(channel) = self
            .chat
            .snapshot
            .channels
            .iter()
            .find(|channel| channel.id == id)
        else {
            return;
        };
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

    fn switch_tab(&mut self, cx: &mut Cx, tab: Tab) {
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

    fn navigate(&mut self, cx: &mut Cx, destination: Destination) {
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
            Destination::Channel(channel) => self.open_chat(cx, channel, None),
        }
    }

    fn search(&mut self, cx: &mut Cx, query: String) {
        let query: String = query.trim().chars().take(256).collect();
        if query.is_empty() {
            self.clear_search(cx);
        } else {
            self.clear_message_pointer(cx);
            self.chat.query_revision += 1;
            self.chat.hits.clear();
            self.chat.query = query.clone();
            if self.chat.is_telegram() {
                cx.stop_timer(self.chat.search_timer);
                self.chat.search_timer = cx.start_timeout(0.3);
                self.status(cx, "Ищу…");
            } else {
                self.queue_search(cx);
            }
        }
        self.chat.rebuild_navigation();
        self.ui
            .portal_list(cx, ids!(nav_list))
            .set_first_id_and_scroll(0, 0.0);
        self.refresh_chat(cx);
    }

    fn queue_search(&self, cx: &mut Cx) {
        let queued = self.chat.send(Request::Search(
            self.chat.query_revision,
            self.chat.query.clone(),
            self.chat.search_scope.clone(),
        ));
        self.status(
            cx,
            if queued {
                "Ищу…"
            } else {
                "Поиск недоступен"
            },
        );
    }

    fn clear_search(&mut self, cx: &mut Cx) {
        self.chat.search_scope = None;
        cx.stop_timer(self.chat.search_timer);
        self.chat.search_timer = Timer::default();
        self.chat.query_revision += 1;
        if !self.chat.query.is_empty() {
            self.chat.query.clear();
            self.chat.rebuild_navigation();
            self.chat.hits.clear();
            self.ui.text_input(cx, ids!(search)).set_text(cx, "");
            let list = self.ui.portal_list(cx, ids!(chat));
            list.set_tail_range(self.chat.anchor.is_none());
            let index = self.chat.anchor.as_ref().and_then(|anchor| {
                self.chat
                    .rows
                    .iter()
                    .position(|row| &row.message.id == anchor)
            });
            list.set_first_id_and_scroll(
                index.unwrap_or_else(|| self.chat.rows.len().saturating_sub(1)),
                self.chat.chat_insets.anchor_offset(index),
            );
            self.status(cx, "");
        }
    }

    pub(super) fn stop_typing(&mut self, cx: &mut Cx) {
        cx.stop_timer(self.chat.typing_timer);
        self.chat.typing_timer = Timer::default();
        if let Some(channel) = self.chat.typing.take() {
            self.chat.send(Request::Typing(channel, false));
        }
        self.refresh_chat(cx);
    }

    fn draft_changed(&mut self, cx: &mut Cx, text: &str) {
        if self.chat.read_only() || text.trim().is_empty() {
            self.stop_typing(cx);
        } else if let Some(channel) = self.chat.channel.clone() {
            #[cfg(feature = "telegram")]
            let refresh_typing = self.chat.is_telegram()
                && unix_millis().saturating_sub(self.chat.telegram_typing_at) >= 4_000;
            #[cfg(not(feature = "telegram"))]
            let refresh_typing = false;
            if (self.chat.typing.is_none() || refresh_typing)
                && self.chat.send(Request::Typing(channel.clone(), true))
            {
                self.chat.typing = Some(channel);
                #[cfg(feature = "telegram")]
                {
                    self.chat.telegram_typing_at = unix_millis();
                }
            }
            cx.stop_timer(self.chat.typing_timer);
            self.chat.typing_timer = cx.start_timeout(3.0);
            self.refresh_chat(cx);
        }
    }

    fn cancel_compose(&mut self, cx: &mut Cx) {
        #[cfg(feature = "telegram")]
        {
            self.chat.edit_loading = None;
        }
        if matches!(self.chat.compose.take(), Some(Compose::Edit(_))) {
            self.ui.text_input(cx, ids!(draft)).set_text(cx, "");
        }
        self.ui
            .view(cx, ids!(compose_context))
            .set_visible(cx, false);
    }

    fn switch_draft(&mut self, cx: &mut Cx, next: Option<&EntityId>) {
        if self.chat.channel.as_ref() == next {
            return;
        }
        cx.stop_timer(self.chat.peer_timer);
        self.chat.peer_typing = None;
        let draft = self.ui.text_input(cx, ids!(draft));
        if let Some(previous) = &self.chat.channel {
            let text = draft.text();
            if text.is_empty() {
                self.chat.drafts.remove(previous);
            } else {
                self.chat.drafts.insert(previous.clone(), text);
            }
        }
        let text = next
            .and_then(|channel| self.chat.drafts.remove(channel))
            .unwrap_or_default();
        draft.set_text(cx, &text);
    }

    fn submit(&mut self, cx: &mut Cx, text: &str) {
        self.submit_message(
            cx,
            text,
            #[cfg(feature = "telegram")]
            None,
        );
    }

    fn submit_message(
        &mut self,
        cx: &mut Cx,
        text: &str,
        #[cfg(feature = "telegram")] sticker: Option<prism_telegram::PackSticker>,
    ) {
        if self.chat.read_only() {
            return;
        }
        let (Some(channel), Some(user)) =
            (self.chat.channel.clone(), self.chat.snapshot.users.first())
        else {
            return;
        };
        #[cfg(feature = "telegram")]
        let sending_sticker = sticker.is_some();
        #[cfg(feature = "telegram")]
        if self
            .chat
            .scheduled
            .values()
            .any(|item| item.channel == channel)
        {
            self.status(cx, "Дождитесь подтверждения отложенной отправки");
            return;
        }
        #[cfg(not(feature = "telegram"))]
        let sending_sticker = false;
        let body = text.trim();
        #[cfg(feature = "telegram")]
        let attachment = self
            .chat
            .attachment_drafts
            .get(&channel)
            .cloned()
            .filter(|_| {
                !sending_sticker
                    && self.chat.is_telegram()
                    && !matches!(self.chat.compose, Some(Compose::Edit(_)))
            });
        #[cfg(feature = "telegram")]
        let has_attachment = attachment.is_some();
        #[cfg(feature = "telegram")]
        if attachment.as_ref().is_some_and(|a| !a.extra.is_empty())
            && (self.chat.quiet || self.chat.schedule_open)
        {
            self.status(cx, "Для альбома выберите обычную отправку");
            return;
        }
        #[cfg(not(feature = "telegram"))]
        let has_attachment = false;
        if body.is_empty() && !has_attachment {
            return;
        }
        let limit = self.chat.message_limit();
        if body.chars().take(limit + 1).count() > limit {
            self.status(cx, &format!("Максимум {limit} символов"));
            return;
        }
        if let Some(Compose::Edit(id)) = &self.chat.compose {
            let id = id.clone();
            if self.chat.saving.contains(&id) {
                return;
            }
            if !self
                .chat
                .send(Request::Edit(id.clone(), channel, body.into()))
            {
                self.status(cx, "Не удалось поставить изменение в очередь");
                return;
            }
            self.chat.saving.insert(id);
            self.stop_typing(cx);
            self.ui.redraw(cx);
            return;
        } else {
            static SEQUENCE: AtomicU64 = AtomicU64::new(0);
            let time = unix_millis();
            let id = EntityId {
                service: channel.service.clone(),
                remote: format!(
                    "local:{time}:{}:{}",
                    std::process::id(),
                    SEQUENCE.fetch_add(1, Ordering::Relaxed)
                ),
            };
            let mut row: ChatMessage = UnifiedMessage {
                id: id.clone(),
                channel,
                author: user.id.clone(),
                sent_at_unix_ms: time,
                body: body.into(),
                attachments: Vec::new(),
            }
            .into();
            if let Some(Compose::Reply(target)) = &self.chat.compose {
                row.reply_to = Some(target.clone());
                row.reply_preview = self
                    .chat
                    .rows
                    .iter()
                    .find(|item| &item.message.id == target)
                    .map(|item| preview(&item.message.body));
            }
            #[cfg(feature = "telegram")]
            if self.chat.schedule_open && self.chat.is_telegram() && !sending_sticker {
                self.schedule(cx, row, attachment);
                return;
            }
            #[cfg(feature = "telegram")]
            if let Some(attachment) = &attachment
                && !attachment.as_photo
            {
                let size_bytes = attachment.size_bytes;
                row.message
                    .attachments
                    .push(prism_core::model::UnifiedAttachment {
                        id: EntityId {
                            service: id.service.clone(),
                            remote: format!("{}:document", id.remote),
                        },
                        filename: attachment.filename.clone(),
                        url: String::new(),
                        content_type: None,
                        size_bytes,
                    });
            }
            let request = Request::Send(row.clone());
            #[cfg(feature = "telegram")]
            let request = if self.chat.quiet {
                Request::Quiet(row.clone(), attachment.clone())
            } else if let Some(sticker) = sticker {
                row.message.attachments.push(sticker.attachment());
                Request::SendSticker(row.clone(), sticker)
            } else if let Some(attachment) = &attachment {
                Request::SendMedia(row.clone(), attachment.clone())
            } else {
                request
            };
            if !self.chat.send(request) {
                self.status(cx, "Не удалось поставить сообщение в очередь");
                return;
            }
            #[cfg(feature = "telegram")]
            if let Some(attachment) = attachment {
                self.chat.attachment_drafts.remove(&row.message.channel);
                self.chat.pending_media.insert(id.clone(), attachment);
            }
            self.chat.pending.insert(id, row.clone());
            self.chat.rows.push(row);
            let list = self.ui.portal_list(cx, ids!(chat));
            list.set_tail_range(true);
            list.set_first_id_and_scroll(self.chat.rows.len() - 1, 0.0);
        }
        self.stop_typing(cx);
        self.cancel_compose(cx);
        if !sending_sticker {
            self.ui.text_input(cx, ids!(draft)).set_text(cx, "");
        }
        #[cfg(feature = "telegram")]
        self.close_stickers(cx);
        if has_attachment {
            self.refresh_chat(cx);
        } else {
            self.ui.redraw(cx);
        }
    }

    fn chat_actions(&mut self, cx: &mut Cx, actions: &Actions) {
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
    fn telegram_dialog_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.folder_actions(cx, actions) {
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

    fn row_action(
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
            open_link(cx, &link.url);
            return true;
        }
        self.markdown_actions(cx, actions, widget, &id)
    }

    fn message_menu_action(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let Some(message) = self.chat.message_menu.as_ref().map(|menu| &menu.message) else {
            return false;
        };
        let reply = self.ui.button(cx, ids!(menu_reply)).clicked(actions);
        let copy = self.ui.button(cx, ids!(menu_copy)).clicked(actions);
        let translate = self.ui.button(cx, ids!(menu_translate)).clicked(actions);
        let history = self.ui.button(cx, ids!(menu_history)).clicked(actions);
        let edit = self.ui.button(cx, ids!(menu_edit)).clicked(actions);
        let delete = self.ui.button(cx, ids!(menu_delete)).clicked(actions);
        let pin = self.ui.button(cx, ids!(menu_pin)).clicked(actions);
        let forward = self.ui.button(cx, ids!(menu_forward)).clicked(actions);
        #[cfg(feature = "telegram")]
        let reaction = QUICK_REACTIONS
            .into_iter()
            .find(|(button, _)| self.ui.button(cx, button).clicked(actions))
            .map(|(_, emoji)| emoji);
        #[cfg(not(feature = "telegram"))]
        let reaction: Option<&str> = None;
        if !(reply
            || copy
            || translate
            || history
            || edit
            || delete
            || pin
            || forward
            || reaction.is_some())
        {
            return false;
        }
        let row = self
            .chat
            .rows
            .iter()
            .find(|row| &row.message.id == message)
            .cloned();
        self.dismiss_message_menu(cx);
        let Some(row) = row else { return true };
        #[cfg(feature = "telegram")]
        if let Some(emoji) = reaction {
            self.toggle_reaction(cx, &row, emoji);
            return true;
        }
        let translate = translate && self.chat.can_translate(&row);
        let id = row.message.id;
        if copy {
            cx.copy_to_clipboard(markdown::plain_text(&row.message.body).trim_end_matches('\n'));
            return true;
        }
        if translate || (history && row.has_edits) {
            let revision = self.chat.edit_history_revision + 1;
            let (request, title) = match translate {
                #[cfg(feature = "telegram")]
                true => (
                    Request::Translate(revision, row.message.channel, id),
                    "Перевод на русский",
                ),
                _ => (Request::MessageEdits(revision, id), "История правок"),
            };
            if self.chat.send(request) {
                self.ui
                    .label(cx, ids!(message_detail_title))
                    .set_text(cx, title);
                self.chat.edit_history_revision = revision;
                self.ui
                    .label(cx, ids!(edit_history_body))
                    .set_text(cx, "Загружаю…");
                self.ui
                    .view(cx, ids!(edit_history_scroll))
                    .set_scroll_pos(cx, dvec2(0.0, 0.0));
                self.ui.view(cx, ids!(edit_history)).set_visible(cx, true);
            } else {
                self.status(cx, "Не удалось поставить загрузку в очередь");
            }
            return true;
        }
        if (row.deleted_at_ms.is_some() || self.chat.read_only()) && (reply || edit) {
            return true;
        }
        if self.chat.pending.contains_key(&id) || self.chat.saving.contains(&id) {
            return true;
        }
        #[cfg(feature = "telegram")]
        if self.chat.is_telegram() && (pin || forward) {
            let channel = row.message.channel;
            if pin
                && self
                    .chat
                    .pinned
                    .as_ref()
                    .is_some_and(|pinned| pinned.message.id == id)
            {
                self.queue_telegram_action(
                    cx,
                    Request::Unpin {
                        channel,
                        message: id,
                    },
                );
            } else if row.deleted_at_ms.is_none() {
                if pin {
                    self.queue_telegram_action(
                        cx,
                        Request::Pin {
                            channel,
                            message: id,
                            notify: false,
                        },
                    );
                } else {
                    self.open_forward_picker(cx, channel, id);
                }
            }
            return true;
        }
        if reply {
            self.cancel_compose(cx);
            self.chat.compose = Some(Compose::Reply(id));
            self.ui
                .label(cx, ids!(compose_title))
                .set_text(cx, &format!("Ответ: {}", preview(&row.message.body)));
        } else if edit && self.chat.owned(&row.message.author) {
            #[cfg(feature = "telegram")]
            if self.chat.is_telegram() {
                self.cancel_compose(cx);
                if self
                    .chat
                    .send(Request::EditText(id.clone(), row.message.channel))
                {
                    self.chat.edit_loading = Some(id);
                    self.status(cx, "Загружаю текст сообщения…");
                } else {
                    self.status(cx, "Не удалось поставить загрузку в очередь");
                }
                return true;
            }
            self.begin_edit(cx, id, &row.message.body);
        } else if delete && self.chat.owned(&row.message.author) {
            if self
                .chat
                .send(Request::Delete(id.clone(), row.message.channel))
            {
                self.chat.saving.insert(id.clone());
                if matches!(&self.chat.compose, Some(Compose::Edit(target) | Compose::Reply(target)) if *target == id)
                {
                    self.cancel_compose(cx);
                }
            } else {
                self.status(cx, "Не удалось поставить удаление в очередь");
            }
        }
        self.refresh_chat(cx);
        true
    }

    #[cfg(feature = "telegram")]
    fn queue_telegram_action(&self, cx: &mut Cx, request: Request) -> bool {
        if self.chat.send(request) {
            self.status(cx, "Выполняю…");
            true
        } else {
            self.status(cx, "Не удалось поставить запрос в очередь");
            false
        }
    }

    #[cfg(feature = "telegram")]
    fn open_forward_picker(&mut self, cx: &mut Cx, source: EntityId, message: EntityId) {
        let dialogs: Vec<_> = self
            .chat
            .snapshot
            .channels
            .iter()
            .filter(|channel| channel.id.service == source.service && self.chat.can_write(channel))
            .map(|channel| (channel.id.clone(), channel.name.clone()))
            .collect();
        if dialogs.is_empty() {
            self.status(cx, "Нет доступных чатов для пересылки");
            return;
        }
        self.close_edit_history(cx);
        self.chat.forward_picker = Some(ForwardPicker {
            source,
            message,
            dialogs,
        });
        self.ui
            .portal_list(cx, ids!(forward_dialogs))
            .set_first_id_and_scroll(0, 0.0);
        self.ui.view(cx, ids!(forward_picker)).set_visible(cx, true);
    }

    #[cfg(feature = "telegram")]
    fn close_forward_picker(&mut self, cx: &mut Cx) {
        if self.chat.forward_picker.take().is_some() {
            self.ui
                .view(cx, ids!(forward_picker))
                .set_visible(cx, false);
        }
    }

    #[cfg(feature = "telegram")]
    fn telegram_message_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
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

    #[cfg(feature = "telegram")]
    fn toggle_reaction(&mut self, cx: &mut Cx, row: &ChatMessage, emoji: &str) {
        let message = &row.message.id;
        if !self.chat.is_telegram()
            || row.deleted_at_ms.is_some()
            || self.chat.pending.contains_key(message)
            || self.chat.saving.contains(message)
            || self.chat.pending_reactions.contains(message)
        {
            return;
        }
        if self.chat.send(Request::ToggleReaction {
            channel: row.message.channel.clone(),
            message: message.clone(),
            emoji: emoji.into(),
            add: !reaction_chosen(row, emoji),
        }) {
            self.chat.pending_reactions.insert(message.clone());
            self.ui.portal_list(cx, ids!(chat)).redraw(cx);
        } else {
            self.status(cx, "Не удалось поставить реакцию в очередь");
        }
    }

    #[cfg(feature = "telegram")]
    fn show_reactions(
        &mut self,
        channel: &EntityId,
        id: &EntityId,
        reactions: Vec<prism_core::model::MessageReaction>,
    ) {
        if self.chat.channel.as_ref() == Some(channel)
            && let Some(row) = self
                .chat
                .rows
                .iter_mut()
                .find(|row| &row.message.id == id && row.deleted_at_ms.is_none())
        {
            row.reactions = reactions;
        }
    }

    fn begin_edit(&mut self, cx: &mut Cx, id: EntityId, text: &str) {
        #[cfg(feature = "telegram")]
        {
            self.chat.schedule_open = false;
        }
        self.chat.compose = Some(Compose::Edit(id));
        self.ui
            .label(cx, ids!(compose_title))
            .set_text(cx, "Редактирование сообщения");
        self.ui.text_input(cx, ids!(draft)).set_text(cx, text);
    }

    fn edit_body_matches(&self, cx: &Cx, body: &str) -> bool {
        let draft = self.ui.text_input(cx, ids!(draft)).text();
        #[cfg(feature = "telegram")]
        if self.chat.is_telegram() {
            return prism_telegram::entities_to_markdown(draft.trim(), &[]) == body;
        }
        draft.trim() == body
    }

    fn markdown_actions(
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
                    open_link(cx, &url);
                }
                return true;
            }
        }
        false
    }

    pub(super) fn draw_chat(&mut self, cx: &mut Cx2d) {
        #[cfg(feature = "telegram")]
        {
            let profile = self.ui.widget(cx, ids!(profile_avatar));
            let account = self
                .chat
                .snapshot
                .users
                .first()
                .filter(|_| self.chat.is_telegram())
                .map(|u| u.id.clone());
            let photo = account.and_then(|id| self.chat.avatar_photo(&id));
            set_visibility(cx, profile.clone(), photo.is_some());
            bind_avatar_photo(cx, &profile, photo);
            let header = self.ui.widget(cx, ids!(channel_icon));
            let peer = self.chat.channel.clone();
            let photo = peer
                .filter(|_| header.visible())
                .and_then(|peer| self.chat.avatar_photo(&peer));
            bind_avatar_photo(cx, &header, photo);
        }
        let mut scope = Scope::empty();
        let chat = self.ui.portal_list(cx, ids!(chat));
        let navigation = self.ui.portal_list(cx, ids!(nav_list));
        #[cfg(feature = "telegram")]
        let forward_dialogs = self.ui.portal_list(cx, ids!(forward_dialogs));
        #[cfg(feature = "telegram")]
        let folders = self.ui.portal_list(cx, ids!(folder_list));
        #[cfg(feature = "telegram")]
        let emoji_grid = self.ui.portal_list(cx, ids!(emoji_grid));
        let count = if !self.chat.query.is_empty() {
            self.chat.hits.len()
        } else if self.chat.tab == Tab::Friends {
            self.chat
                .snapshot
                .relationships
                .iter()
                .filter(|user| user.kind == RelationshipKind::Friend)
                .count()
        } else {
            self.chat.rows.len()
        };
        if chat.first_id() > 0 && chat.first_id() >= count {
            chat.set_first_id_and_scroll(count.saturating_sub(1), 0.0);
        }
        #[cfg(feature = "telegram")]
        let tiles = self.ui.portal_list(cx, ids!(sticker_tiles));
        #[cfg(feature = "telegram")]
        let mut load_more_stickers = false;
        while let Some(next) = self.ui.draw(cx, &mut scope).step() {
            #[cfg(feature = "telegram")]
            if let Some(mut list) = folders.borrow_mut_if_eq(&next) {
                let entries = self.chat.rail_folders();
                let badges = self.chat.folder_badges(&entries, unix_millis() / 1000);
                list.set_item_range(cx, 0, entries.len());
                while let Some(index) = list.next_visible_item(cx) {
                    let Some(&(folder, title)) = entries.get(index) else {
                        continue;
                    };
                    let item = list.item(cx, index, id!(RailFolder));
                    let pick = item.widget(cx, ids!(folder_pick));
                    pick.set_action_data(folder);
                    let target = item.button(cx, ids!(folder_pick));
                    set_selected(cx, target, self.chat.folder == folder, Animate::No);
                    let glyph = match folder {
                        TelegramFolder::All | TelegramFolder::Direct => 1.0,
                        TelegramFolder::Archive => 2.0,
                        _ => 0.0,
                    };
                    let accent = if self.chat.folder == folder {
                        vec4(0.36, 0.73, 1.0, 1.0)
                    } else {
                        vec4(0.50, 0.59, 0.68, 1.0)
                    };
                    {
                        let mut target = item.widget(cx, ids!(folder_symbol));
                        script_apply_eval!(cx,target,{draw_bg +: { glyph: #(glyph), accent: #(accent) }});
                    }
                    set_content(cx, pick, &shorten_label(title, 78));
                    let (unread, muted) = badges[index];
                    let has_badge = unread != 0;
                    let color = if muted {
                        vec4(0.46, 0.55, 0.63, 1.0)
                    } else {
                        vec4(0.32, 0.69, 0.98, 1.0)
                    };
                    {
                        let mut target = item.widget(cx, ids!(folder_badge));
                        script_apply_eval!(cx,target,{draw_bg +: {color: #(color)}});
                    }
                    let count = if unread > 999 {
                        "999+".to_owned()
                    } else {
                        unread.to_string()
                    };
                    let target = item.widget(cx, ids!(folder_badge));
                    set_visibility(cx, target, has_badge);
                    let target = item.widget(cx, ids!(folder_count));
                    set_content(cx, target, &count);
                    item.draw_all(cx, &mut scope);
                }
            }
            if let Some(mut list) = navigation.borrow_mut_if_eq(&next) {
                list.set_item_range(cx, 0, self.chat.nav.len());
                while let Some(index) = list.next_visible_item(cx) {
                    if let Some(entry) = self.chat.nav.get(index) {
                        let dialog = matches!(entry.target, Destination::Channel(_));
                        let item =
                            list.item(cx, index, if dialog { id!(DialogRow) } else { id!(NavRow) });
                        let selected = match &entry.target {
                            Destination::Channel(id) => self.chat.channel.as_ref() == Some(id),
                            Destination::Guild(id) => self.chat.guild.as_ref() == Some(id),
                            Destination::Folder(_) => false,
                        };
                        item.widget(cx, ids!(nav_pick))
                            .set_action_data(entry.target.clone());
                        let target = item.button(cx, ids!(nav_pick));
                        set_selected(cx, target, selected, Animate::No);
                        if let Destination::Channel(channel) = &entry.target {
                            #[cfg(feature = "telegram")]
                            let receipt = entry
                                .outgoing_id
                                .map(|id| id <= self.chat.dialog_state(channel).read_outbox_max_id);
                            #[cfg(not(feature = "telegram"))]
                            let receipt: Option<bool> = None;
                            let target = item.widget(cx, ids!(nav_sent));
                            set_visibility(cx, target, receipt == Some(false));
                            let target = item.widget(cx, ids!(nav_read));
                            set_visibility(cx, target, receipt == Some(true));
                            let meta = label_width(&entry.counts).saturating_add(16).max(
                                label_width(&entry.time) + if receipt.is_some() { 20 } else { 0 },
                            );
                            let budget =
                                292_u32.saturating_sub(meta + if entry.pinned { 14 } else { 0 });
                            let target = item.widget(cx, ids!(nav_pin));
                            set_visibility(cx, target, entry.pinned);
                            let initial: String = entry
                                .label
                                .trim_start_matches(['#', ' '])
                                .chars()
                                .next()
                                .map_or('?'.into(), |ch| ch.to_uppercase().collect());
                            // Color emoji ignore the transparent text color of the hit target.
                            let target = item.widget(cx, ids!(nav_pick));
                            set_content(cx, target, "");
                            let target = item.widget(cx, ids!(avatar));
                            set_content(cx, target, &initial);
                            let target = item.widget(cx, ids!(nav_title));
                            set_content(cx, target, &shorten_label(&entry.label, budget));
                            let target = item.widget(cx, ids!(nav_preview));
                            set_content(cx, target, &shorten_label(&entry.preview, budget));
                            let target = item.widget(cx, ids!(nav_time));
                            set_content(cx, target, &entry.time);
                            #[cfg(feature = "telegram")]
                            let muted = self.chat.is_telegram()
                                && self.chat.dialog_state(channel).muted(unix_millis() / 1000);
                            #[cfg(not(feature = "telegram"))]
                            let muted = false;
                            let count = if muted {
                                ids!(nav_muted_count)
                            } else {
                                ids!(nav_count)
                            };
                            let target = item.widget(cx, count);
                            set_content(cx, target, &entry.counts);
                            let target = item.widget(cx, ids!(nav_badge));
                            set_visibility(cx, target, !entry.counts.is_empty() && !muted);
                            let target = item.widget(cx, ids!(nav_muted_badge));
                            set_visibility(cx, target, !entry.counts.is_empty() && muted);
                            #[cfg(feature = "telegram")]
                            {
                                let peer = channel.clone();
                                let photo = self.chat.avatar_photo(&peer);
                                bind_avatar_photo(cx, &item, photo);
                            }
                            #[cfg(not(feature = "telegram"))]
                            let _ = channel;
                        } else {
                            let target = item.widget(cx, ids!(nav_pick));
                            set_content(cx, target, &shorten_label(&entry.label, 228));
                        }
                        item.draw_all(cx, &mut scope);
                    }
                }
            }
            #[cfg(feature = "telegram")]
            if let Some(mut list) = forward_dialogs.borrow_mut_if_eq(&next) {
                let dialogs = self
                    .chat
                    .forward_picker
                    .as_ref()
                    .map_or(&[][..], |picker| picker.dialogs.as_slice());
                list.set_item_range(cx, 0, dialogs.len());
                while let Some(index) = list.next_visible_item(cx) {
                    if let Some((_, name)) = dialogs.get(index) {
                        let item = list.item(cx, index, id!(ForwardDialog));
                        let target = item.widget(cx, ids!(forward_to));
                        set_content(cx, target, name);
                        item.draw_all(cx, &mut scope);
                    }
                }
            }
            if let Some(mut list) = chat.borrow_mut_if_eq(&next) {
                self.draw_rows(cx, &mut scope, &mut list);
            }
            #[cfg(feature = "telegram")]
            if let Some(mut list) = tiles.borrow_mut_if_eq(&next) {
                load_more_stickers |= self.draw_stickers(cx, &mut scope, &mut list);
            }
            #[cfg(feature = "telegram")]
            if self.chat.picker.open
                && self.chat.picker.tab == stickers::Tab::Emoji
                && let Some(mut list) = emoji_grid.borrow_mut_if_eq(&next)
            {
                self.draw_emoji(cx, &mut scope, &mut list);
            }
        }
        // Updating the pack status redraws sticker_tiles and must happen after
        // the PortalList borrow and the entire widget draw pass have ended.
        #[cfg(feature = "telegram")]
        if load_more_stickers {
            self.fetch_next_pack(cx);
        }
        #[cfg(feature = "telegram")]
        if self.chat.is_telegram() && self.chat.query.is_empty() {
            // Observe crossings during a fling even without another wheel event.
            // Avoid retrying failed requests on every animation frame.
            if chat.visible_items() > 0
                && !self.chat.rows.is_empty()
                && self.chat.older_history.near_start != near_history_start(&chat)
            {
                self.maybe_load_older_history(cx, &chat);
            }
        }
        if std::mem::take(&mut self.chat.focus_search) {
            self.ui.widget(cx, ids!(search)).set_key_focus(cx);
        }
    }

    fn draw_rows(&mut self, cx: &mut Cx2d, scope: &mut Scope, list: &mut PortalList) {
        self.chat.message_areas.clear();
        let insets = self.chat.chat_insets;
        if !self.chat.query.is_empty() {
            list.set_item_range(cx, 0, self.chat.hits.len());
            while let Some(index) = list.next_visible_item(cx) {
                if let Some(hit) = self.chat.hits.get(index) {
                    let channel = self
                        .chat
                        .snapshot
                        .channels
                        .iter()
                        .find(|channel| channel.id == hit.channel);
                    let channel = channel.map_or("Канал", |channel| &channel.name);
                    let item = list.item(cx, index, id!(SearchRow));
                    insets.apply_to_row(&item, index, self.chat.hits.len(), 6.0, 0.0);
                    let target = item.widget(cx, ids!(result));
                    set_content(
                        cx,
                        target,
                        &format!("{channel}  ·  {}", preview(&hit.snippet)),
                    );
                    item.draw_all(cx, scope);
                }
            }
            return;
        }
        if self.chat.tab == Tab::Friends {
            let friends: Vec<_> = self
                .chat
                .snapshot
                .relationships
                .iter()
                .filter(|user| user.kind == RelationshipKind::Friend)
                .collect();
            list.set_item_range(cx, 0, friends.len());
            while let Some(index) = list.next_visible_item(cx) {
                if let Some(friend) = friends.get(index) {
                    let item = list.item(cx, index, id!(FriendRow));
                    insets.apply_to_row(&item, index, friends.len(), 5.0, 5.0);
                    let status = match friend.presence {
                        PresenceStatus::Online => "В сети",
                        PresenceStatus::Idle => "Неактивен",
                        PresenceStatus::DoNotDisturb => "Не беспокоить",
                        PresenceStatus::Offline => "Не в сети",
                        PresenceStatus::Unknown => "Статус неизвестен",
                    };
                    let status = friend
                        .custom_status
                        .as_ref()
                        .map_or_else(|| status.into(), |custom| format!("{status} · {custom}"));
                    let target = item.widget(cx, ids!(friend));
                    set_content(cx, target, self.chat.user_name(&friend.user));
                    let target = item.widget(cx, ids!(presence));
                    set_content(cx, target, &status);
                    item.draw_all(cx, scope);
                }
            }
            return;
        }
        let channel = self
            .chat
            .snapshot
            .channels
            .iter()
            .find(|channel| Some(&channel.id) == self.chat.channel.as_ref());
        let direct = channel.is_some_and(|channel| channel.kind == ChannelKind::Direct);
        let telegram = self.chat.is_telegram();
        let broadcast =
            telegram && channel.is_some_and(|channel| channel.kind == ChannelKind::Announcement);
        let channel_name = channel
            .map(|channel| channel.name.clone())
            .unwrap_or_default();
        list.set_item_range(cx, 0, self.chat.rows.len());
        while let Some(index) = list.next_visible_item(cx) {
            #[cfg(feature = "telegram")]
            if telegram && index < self.chat.rows.len() {
                self.chat.request_original(index);
            }
            let Some(row) = self.chat.rows.get(index) else {
                continue;
            };
            let album = if telegram {
                albums::span(&self.chat.rows, index)
            } else {
                index..index + 1
            };
            let mosaic = album.len() > 1;
            if album.start != index {
                list.item(cx, index, id!(AlbumContinuation))
                    .draw_all(cx, scope);
                continue;
            }
            #[cfg(feature = "telegram")]
            if mosaic {
                for other in &self.chat.rows[album.clone()] {
                    let m = &other.message;
                    if self.chat.pending_previews.len() >= 6 {
                        break;
                    }
                    if !self.chat.post_previews.contains_key(&m.id)
                        && !self.chat.pending_previews.contains(&m.id)
                        && self.chat.send(Request::PostPreview(
                            self.chat.photo_generation,
                            m.channel.clone(),
                            m.id.clone(),
                            None,
                            None,
                        ))
                    {
                        self.chat.pending_previews.insert(m.id.clone());
                    }
                }
            }
            let message = &row.message;
            let body = if telegram && message.body.trim().is_empty() {
                "Вложение или служебное сообщение"
            } else {
                &message.body
            };
            let mine = self.chat.owned(&message.author);
            let time = local_time(message.sent_at_unix_ms);
            let date = time.map(|time| time.date_naive());
            let previous = index
                .checked_sub(1)
                .map(|index| &self.chat.rows[index].message);
            let new_day = date.is_some()
                && date
                    != previous
                        .and_then(|message| local_time(message.sent_at_unix_ms))
                        .map(|time| time.date_naive());
            let grouped = !new_day && index > 0 && grouped_rows(&self.chat.rows[index - 1], row);
            let local = mine && !broadcast;
            let show_author = !direct && !local && (broadcast || !grouped);
            let group_end = mosaic
                || !self.chat.rows.get(index + 1).is_some_and(|next| {
                    grouped_rows(row, next)
                        && date == local_time(next.message.sent_at_unix_ms).map(|t| t.date_naive())
                });
            let busy = self.chat.pending.contains_key(&message.id)
                || self.chat.saving.contains(&message.id);
            let item = list.item(
                cx,
                index,
                if local {
                    id!(LocalRow)
                } else {
                    id!(MessageRow)
                },
            );
            insets.apply_to_row(&item, index, self.chat.rows.len(), 0.0, 0.0);
            let viewport_width = cx.turtle().inner_size().x;
            let lane_width = if telegram {
                viewport_width.min(544.0)
            } else {
                viewport_width.min(960.0)
            };
            let side_inset = if telegram {
                14.0
            } else {
                20.0 + (viewport_width - lane_width) * 0.5
            };
            let target = item.widget(cx, ids!(date_line));
            set_visibility(cx, target, new_day);
            if new_day && let Some(mut line) = item.view(cx, ids!(date_line)).borrow_mut() {
                line.walk.width = if telegram {
                    Size::Fixed(lane_width)
                } else {
                    Size::fill()
                };
            }
            if let Some(date) = date.filter(|_| new_day) {
                let target = item.widget(cx, ids!(date_text));
                set_content(cx, target, &date_title(date));
            }
            if let Some(mut view) = item.view(cx, ids!(message_lane)).borrow_mut() {
                view.layout.align.x = if local && !telegram { 1.0 } else { 0.0 };
                view.layout.align.y = 1.0;
                view.layout.padding.left = side_inset;
                view.layout.padding.right = side_inset;
                view.layout.padding.top = if grouped { 2.0 } else { 4.0 };
                view.layout.padding.bottom = if telegram && !broadcast { 2.0 } else { 4.0 };
                view.layout.spacing = if direct && !telegram { 0.0 } else { 8.0 };
            }
            if !local {
                let target = item.widget(cx, ids!(share_post));
                set_visibility(
                    cx,
                    target,
                    broadcast && !busy && row.deleted_at_ms.is_none(),
                );
            }
            let horizontal_gutters = if local && telegram {
                80.0
            } else if broadcast {
                72.0
            } else if local || (direct && !telegram) {
                40.0
            } else {
                80.0
            };
            let available =
                (lane_width - horizontal_gutters).clamp(1.0, if broadcast { 456.0 } else { 660.0 });
            let mut details =
                time.map_or_else(String::new, |time| time.format("%H:%M").to_string());
            if !mosaic && row.grouped_id.is_some() && !grouped {
                details.insert_str(0, "Альбом · ");
            }
            if row.edited_at_ms.is_some() {
                details.push_str(" · ред.");
            }
            if row.deleted_at_ms.is_some() {
                details.push_str(" · удалено");
            }
            if busy {
                details.push_str(" · Сохраняю…");
            }
            #[cfg(feature = "telegram")]
            let receipt = if telegram && local && !busy && row.deleted_at_ms.is_none() {
                telegram_receipt(message, self.chat.dialog_state(&message.channel))
            } else {
                None
            };
            #[cfg(not(feature = "telegram"))]
            let receipt: Option<bool> = None;
            if local {
                let target = item.widget(cx, ids!(sent_check));
                set_visibility(cx, target, receipt == Some(false));
                let target = item.widget(cx, ids!(read_check));
                set_visibility(cx, target, receipt == Some(true));
            }
            let hidden = telegram && self.chat.media_hidden(message);
            let retry = !hidden
                && spoiler_id(message).is_some()
                && self
                    .chat
                    .post_previews
                    .get(&message.id)
                    .is_some_and(Option::is_none)
                && telegram_document(row).is_none();
            let sticker = telegram.then(|| sticker_id(message)).flatten();
            let gif = body == "[GIF]"
                || message.attachments.iter().any(|f| {
                    f.id.remote.starts_with("gif:")
                        || f.id.remote.ends_with(":gif")
                        || f.content_type.as_deref() == Some("image/gif")
                });
            let receipt_width = if receipt.is_some() { 21.0 } else { 0.0 };
            #[cfg(feature = "telegram")]
            if telegram
                && !busy
                && !hidden
                && (sticker.is_some()
                    || gif
                    || body == "[Фото]"
                    || message.attachments.iter().any(|file| {
                        matches!(
                            file.content_type.as_deref(),
                            Some("image/jpeg" | "image/png" | "image/webp")
                        )
                    })
                    || body.contains("https://")
                    || body.contains("http://"))
                && !self.chat.post_previews.contains_key(&message.id)
                && self.chat.pending_previews.len() < 6
                && !self.chat.pending_previews.contains(&message.id)
                && self.chat.send(Request::PostPreview(
                    self.chat.photo_generation,
                    message.channel.clone(),
                    message.id.clone(),
                    sticker,
                    spoiler_id(message),
                ))
            {
                self.chat.pending_previews.insert(message.id.clone());
            }
            let post = self
                .chat
                .post_previews
                .get(&message.id)
                .filter(|_| !hidden)
                .and_then(Option::as_ref);
            let link = post.and_then(|post| post.link.as_ref());
            let photo = post.and_then(|post| post.photo.as_ref());
            let document = if telegram && !hidden && !gif {
                telegram_document(row)
            } else {
                None
            };
            let plain = markdown::plain_text(body);
            let display_body = !((mosaic && (body == "[Фото]" || message.body.is_empty()))
                || (hidden && matches!(body, "[Фото]" | "[Файл]" | "[Видео]"))
                || link.is_some_and(|link| {
                    markdown::is_web_link(&link.url) && plain.trim() == link.url
                })
                || (photo.is_some()
                    && (matches!(body, "[Фото]" | "[GIF]")
                        || (gif && body == "[Видео]")
                        || (sticker.is_some() && body == "[Стикер]")))
                || (document.is_some() && body == "[Файл]"));
            let text = item.html(cx, ids!(message));
            let (body_width, details_width) = if let Some(mut html) = text.borrow_mut() {
                html.draw_text.text_style.font_size = html.font_size;
                let width = text_layout_width(cx, &html.draw_text, plain.trim_end());
                html.draw_text.text_style.font_size = 9.5;
                let details_width =
                    text_layout_width(cx, &html.draw_text, &details).ceil() + receipt_width;
                html.draw_text.text_style.font_size = html.font_size;
                (width.ceil(), details_width)
            } else {
                (
                    f64::from(body.lines().map(label_width).max().unwrap_or(0)),
                    f64::from(label_width(&details)) + receipt_width,
                )
            };
            let reply_preview = self.chat.reply_quote(row);
            let inline = telegram
                && !mosaic
                && !broadcast
                && !busy
                && row.deleted_at_ms.is_none()
                && row.reactions.is_empty()
                && reply_preview.is_none()
                && !hidden
                && post.is_none()
                && document.is_none()
                && display_body
                && !body.contains(['\n', '\r'])
                && plain.trim_end() == body
                && body_width + details_width + 44.0 <= available;
            let text_width = if inline {
                body_width + details_width + 8.0
            } else {
                body_width.max(details_width)
            };
            let quote_width = reply_preview.as_ref().map_or(0.0, |(author, text)| {
                (f64::from(label_width(text).max(label_width(author))) + 22.0).clamp(112.0, 336.0)
            });
            let compact = (mosaic || photo.is_some())
                && !display_body
                && link.is_none()
                && reply_preview.is_none()
                && !broadcast;
            let media_padding = if compact { 6.0 } else { 24.0 };
            let post_width = if mosaic {
                430.0 + media_padding
            } else if hidden || retry {
                240.0
            } else if link.is_some() {
                388.0
            } else {
                photo.map_or(0.0, |photo| {
                    inline_media_size(photo.aspect, 364.0, sticker.is_some()).x + media_padding
                })
            };
            let heading_width = if broadcast && show_author {
                f64::from(label_width(&channel_name)).min(248.0) + 24.0
            } else {
                0.0
            };
            let bubble_width = post_width
                .max(heading_width)
                .max(if document.is_some() { 255.0 } else { 0.0 })
                .max(text_width.max(quote_width).ceil() + 26.0)
                .max(if telegram && !row.reactions.is_empty() {
                    24.0 + row
                        .reactions
                        .iter()
                        .map(|reaction| 42.0 + 7.0 * f64::from(reaction.count.max(1).ilog10()))
                        .sum::<f64>()
                } else {
                    0.0
                })
                .min(available);
            let show_avatar = if local {
                let target = item.widget(cx, ids!(own_slot));
                set_visibility(cx, target, telegram);
                let visible = telegram && group_end;
                let target = item.widget(cx, ids!(own_avatar));
                set_visibility(cx, target, visible);
                visible
            } else {
                incoming_sender(
                    cx,
                    &item,
                    telegram,
                    direct,
                    broadcast,
                    show_author,
                    group_end,
                )
            };
            let author = (show_avatar || (!broadcast && show_author))
                .then(|| self.chat.user_name(&message.author));
            let author_width = author
                .filter(|_| show_author)
                .map_or(0.0, |author| f64::from(label_width(author)));
            if let Some(mut column) = item.view(cx, ids!(message_column)).borrow_mut() {
                column.walk.width = Size::Fixed(bubble_width.max(author_width).min(available));
            }
            let bubble = item.view(cx, ids!(bubble));
            if let Some(mut view) = bubble.borrow_mut() {
                view.walk.width = Size::Fixed(bubble_width);
                view.layout.padding.left = if compact { 3.0 } else { 11.0 };
                view.layout.padding.right = view.layout.padding.left;
                view.layout.padding.top = if compact { 3.0 } else { 6.0 };
                view.layout.padding.bottom = view.layout.padding.top;
                view.layout.flow = if inline { Flow::right() } else { Flow::Down };
                view.layout.align.y = if inline { 0.5 } else { 0.0 };
                view.layout.spacing = if inline { 7.0 } else { 4.0 };
            }
            if let Some(mut view) = item.view(cx, ids!(message_body)).borrow_mut() {
                view.walk.width = if inline {
                    Size::Fixed(body_width + 4.0)
                } else {
                    Size::fill()
                };
            }
            if let Some(mut view) = item.view(cx, ids!(metadata)).borrow_mut() {
                view.walk.width = if inline { Size::fit() } else { Size::fill() };
            }
            if !local {
                let target = item.widget(cx, ids!(post_header));
                set_visibility(cx, target, broadcast && show_author);
                if broadcast && show_author {
                    let target = item.widget(cx, ids!(post_author));
                    set_content(
                        cx,
                        target,
                        &shorten_label(&channel_name, (bubble_width - 24.0) as u32),
                    );
                }
            }
            let target = item.widget(cx, ids!(message_body));
            set_visibility(cx, target, display_body);
            let target = item.widget(cx, ids!(media));
            set_visibility(
                cx,
                target,
                mosaic
                    || hidden
                    || retry
                    || link.is_some()
                    || photo.is_some()
                    || document.is_some(),
            );
            let target = item.widget(cx, ids!(reveal_media));
            set_visibility(cx, target, hidden || retry);
            if hidden || retry {
                let target = item.widget(cx, ids!(reveal_media));
                set_content(
                    cx,
                    target,
                    if retry {
                        "Повторить загрузку"
                    } else {
                        "Спойлер · Показать"
                    },
                );
            }
            let target = item.widget(cx, ids!(post_link));
            set_visibility(cx, target, link.is_some());
            let target = item.widget(cx, ids!(document_card));
            set_visibility(cx, target, document.is_some());
            if let Some(file) = document {
                let target = item.widget(cx, ids!(document_name));
                set_content(
                    cx,
                    target,
                    &row.voice_waveform
                        .as_deref()
                        .filter(|v| !v.is_empty())
                        .map(|v| {
                            let bars = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
                            v.chunks(v.len().div_ceil(12))
                                .map(|chunk| {
                                    bars[usize::from(
                                        chunk.iter().copied().max().unwrap_or(0).min(31) / 4,
                                    )]
                                })
                                .collect::<String>()
                        })
                        .unwrap_or_else(|| {
                            shorten_label(&file.filename, (bubble_width - 112.0).max(60.0) as u32)
                                .into_owned()
                        }),
                );
                let target = item.widget(cx, ids!(document_size));
                set_content(cx, target, &file_size(file.size_bytes));
                let target = item.widget(cx, ids!(document_save));
                set_visibility(
                    cx,
                    target,
                    cfg!(not(target_os = "android")) && !busy && row.deleted_at_ms.is_none(),
                );
            }
            albums::draw(cx, &item, &self.chat, album, bubble_width - media_padding);
            let inline_photo = photo.filter(|_| !mosaic && link.is_none());
            let frame = item.view(cx, ids!(post_photo_frame));
            frame.set_visible(cx, inline_photo.is_some());
            let target = item.widget(cx, ids!(post_photo_open));
            set_visibility(cx, target, sticker.is_none());
            if let Some(photo) = inline_photo
                && let Some(mut view) = frame.borrow_mut()
            {
                let size = inline_media_size(
                    photo.aspect,
                    bubble_width - media_padding,
                    sticker.is_some(),
                );
                view.walk.width = Size::Fixed(size.x);
                view.walk.height = Size::Fixed(size.y);
            }
            post_image(
                cx,
                &item,
                ids!(post_photo),
                inline_photo.map(|photo| &photo.texture),
            );
            post_image(
                cx,
                &item,
                ids!(post_link_photo),
                photo.filter(|_| link.is_some()).map(|photo| &photo.texture),
            );
            if let Some(link) = link {
                let text_width =
                    (bubble_width - if photo.is_some() { 116.0 } else { 40.0 }).max(0.0) as u32;
                let target = item.widget(cx, ids!(post_link_site));
                set_content(cx, target, &shorten_label(&link.site, text_width));
                let title = if link.title.is_empty() {
                    &link.url
                } else {
                    &link.title
                };
                let target = item.widget(cx, ids!(post_link_title));
                set_content(cx, target, &shorten_label(title, text_width));
                let target = item.widget(cx, ids!(post_link_summary));
                set_content(cx, target, &link.description);
            }
            if let Some(author) = author {
                let initial = author
                    .chars()
                    .next()
                    .map_or("", |c| &author[..c.len_utf8()]);
                let target = item.widget(cx, ids!(avatar));
                set_content(cx, target, initial);
                if show_author {
                    let target = item.widget(cx, ids!(author));
                    set_content(cx, target, &shorten_label(author, available as u32));
                }
            }
            let label = item.widget(cx, ids!(details));
            if let Some(mut strip) = item
                .widget(cx, ids!(reactions))
                .borrow_mut::<ReactionStrip>()
            {
                #[cfg(feature = "telegram")]
                let interactive = telegram
                    && !busy
                    && row.deleted_at_ms.is_none()
                    && !self.chat.pending_reactions.contains(&message.id);
                #[cfg(not(feature = "telegram"))]
                let interactive = false;
                strip.update(cx, if telegram { &row.reactions } else { &[] }, interactive);
            }
            if label.text() != details {
                let color = if row.deleted_at_ms.is_some() {
                    vec4(0.97, 0.73, 0.57, 1.0)
                } else {
                    if local {
                        vec4(0.68, 0.83, 0.96, 1.0)
                    } else {
                        vec4(0.56, 0.67, 0.78, 1.0)
                    }
                };
                {
                    let mut target = label.clone();
                    script_apply_eval!(cx,target,{draw_text +: { color: #(color) }});
                }
                label.set_text(cx, &details);
            }
            let target = item.widget(cx, ids!(quote));
            set_visibility(cx, target, reply_preview.is_some());
            if let Some((author, text)) = reply_preview {
                let budget = (bubble_width - 46.0).max(0.0) as u32;
                let target = item.widget(cx, ids!(quote_author));
                set_content(cx, target, &shorten_label(author, budget));
                let target = item.widget(cx, ids!(quote_body));
                set_content(cx, target, &shorten_label(&text, budget));
            }
            let html = self
                .chat
                .formatted
                .entry(message.id.clone())
                .or_insert_with(|| {
                    let default = HashSet::new();
                    markdown::render(
                        body,
                        self.chat.revealed.get(&message.id).unwrap_or(&default),
                        unix_millis() / 1_000,
                    )
                });
            let target = item.widget(cx, ids!(message));
            set_content(cx, target, html);
            let id = message.id.clone();
            #[cfg(feature = "telegram")]
            if show_avatar {
                let peer = message.author.clone();
                let photo = self.chat.avatar_photo(&peer);
                bind_avatar_photo(cx, &item, photo);
            }
            item.draw_all(cx, scope);
            self.chat.message_areas.push((id, bubble.area()));
        }
    }
}

mod albums;
fn spoiler_id(message: &UnifiedMessage) -> Option<i64> {
    message.attachments.iter().find_map(|file| {
        let (id, kind) = file.id.remote.strip_prefix("spoiler:")?.split_once(':')?;
        if matches!(kind, "photo" | "document" | "gif") {
            id.parse().ok()
        } else {
            None
        }
    })
}

fn sticker_id(message: &UnifiedMessage) -> Option<i64> {
    message
        .attachments
        .iter()
        .find_map(|file| file.id.remote.strip_prefix("sticker:")?.parse().ok())
}

fn inline_media_size(aspect: f64, max_width: f64, sticker: bool) -> DVec2 {
    let width = if sticker {
        max_width.clamp(0.0, 180.0).min(180.0 * aspect)
    } else {
        max_width.max(0.0).min(260.0 * aspect)
    };
    dvec2(width, width / aspect)
}

fn telegram_document(row: &ChatMessage) -> Option<&prism_core::model::UnifiedAttachment> {
    row.message
        .attachments
        .iter()
        .find(|file| file.id.remote.ends_with(":document"))
}

fn file_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} Б")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} КиБ", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} МиБ", bytes as f64 / (1024.0 * 1024.0))
    }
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

fn post_image(cx: &mut Cx, row: &WidgetRef, id: &[LiveId], texture: Option<&Texture>) {
    if let Some(mut image) = row.image(cx, id).borrow_mut() {
        image.set_texture(texture.cloned(), 0);
    }
    set_visibility(cx, row.widget(cx, id), texture.is_some());
}

#[cfg(feature = "telegram")]
fn bind_avatar_photo(cx: &mut Cx, widget: &WidgetRef, texture: Option<Texture>) {
    let has_photo = texture.is_some();
    if let Some(mut image) = widget.image(cx, ids!(avatar_photo)).borrow_mut() {
        image.set_texture(texture, 0);
    }
    set_visibility(cx, widget.widget(cx, ids!(avatar_fallback)), !has_photo);
    set_visibility(cx, widget.widget(cx, ids!(avatar_photo)), has_photo);
}

#[cfg(all(test, windows, feature = "fixture-preview", feature = "telegram"))]
#[test]
fn late_file_picker_cannot_attach_to_a_different_chat() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    app.chat.service = Service::Telegram;
    app.chat.page_revision = 2;
    app.chat.channel = Some(EntityId {
        service: prism_core::model::ServiceId("telegram".into()),
        remote: "new".into(),
    });
    app.chat.desktop_pending.set(true);
    let draft = MediaDraft {
        extra: vec![],
        source: prism_telegram::MediaSource::Path("private.pdf".into()),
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

fn local_time(milliseconds: i64) -> Option<chrono::DateTime<chrono::Local>> {
    chrono::DateTime::from_timestamp_millis(milliseconds)
        .map(|time| time.with_timezone(&chrono::Local))
}

#[cfg(feature = "telegram")]
fn presence_label(presence: prism_telegram::UserPresence, now: i64) -> Option<String> {
    use prism_telegram::UserPresence;
    match presence {
        UserPresence::OnlineUntil(until) if i64::from(until) > now => Some("Онлайн".into()),
        UserPresence::OnlineUntil(time) | UserPresence::OfflineSince(time) => {
            if time <= 0 {
                return None;
            }
            let time = local_time(i64::from(time) * 1_000)?;
            let now = local_time(now * 1_000)?;
            let format = if time.date_naive() == now.date_naive() {
                "%H:%M"
            } else {
                "%d.%m.%Y %H:%M"
            };
            Some(format!("Был(а) в {}", time.format(format)))
        }
        UserPresence::Recently => Some("Был(а) недавно".into()),
        UserPresence::LastWeek => Some("Был(а) на этой неделе".into()),
        UserPresence::LastMonth => Some("Был(а) в этом месяце".into()),
        UserPresence::Hidden => None,
    }
}

#[cfg(feature = "telegram")]
fn telegram_receipt(message: &UnifiedMessage, dialog: prism_telegram::DialogState) -> Option<bool> {
    receipt_id(message).map(|id| id <= dialog.read_outbox_max_id)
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
        let format = if time.date_naive() == chrono::Local::now().date_naive() {
            "%H:%M"
        } else {
            "%d.%m.%y"
        };
        time.format(format).to_string()
    })
}

fn date_title(date: chrono::NaiveDate) -> String {
    use chrono::Datelike;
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
    let title = format!("{} {}", date.day(), MONTHS[date.month0() as usize]);
    if date.year() == chrono::Local::now().year() {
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

#[cfg(feature = "telegram")]
fn reaction_chosen(row: &ChatMessage, emoji: &str) -> bool {
    row.reactions.iter().any(|reaction| {
        reaction.chosen
            && reaction.emoji.trim_end_matches('\u{fe0f}') == emoji.trim_end_matches('\u{fe0f}')
    })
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

fn incoming_sender(
    cx: &mut Cx,
    item: &WidgetRef,
    telegram: bool,
    direct: bool,
    broadcast: bool,
    show_author: bool,
    group_end: bool,
) -> bool {
    let direct_avatar = telegram && direct;
    let group = !direct && !broadcast;
    let header = group && show_author;
    set_visibility(
        cx,
        item.widget(cx, ids!(avatar_slot)),
        direct_avatar || group,
    );
    let visible = if telegram {
        (direct_avatar || group) && group_end
    } else {
        header
    };
    set_visibility(cx, item.widget(cx, ids!(sender_avatar)), visible);
    set_visibility(cx, item.widget(cx, ids!(author_header)), header);
    visible
}

fn set_visibility(cx: &mut Cx, widget: WidgetRef, visible: bool) {
    if widget.visible() != visible {
        widget.set_visible(cx, visible);
    }
}

fn message_menu_bounds(workspace: Rect, cursor: DVec2, requested: DVec2) -> Rect {
    let size = dvec2(
        requested.x.min(workspace.size.x),
        requested.y.min(workspace.size.y),
    );
    let end = workspace.pos + workspace.size;
    let origin = cursor + dvec2(4.0, 4.0);
    let x = if origin.x + size.x > end.x {
        cursor.x - size.x - 4.0
    } else {
        origin.x
    };
    let y = if origin.y + size.y > end.y {
        cursor.y - size.y - 4.0
    } else {
        origin.y
    };
    Rect {
        pos: dvec2(
            x.clamp(workspace.pos.x, end.x - size.x),
            y.clamp(workspace.pos.y, end.y - size.y),
        ),
        size,
    }
}

fn text_layout_width(cx: &mut Cx, draw: &DrawText, text: &str) -> f64 {
    f64::from(
        draw.layout(cx, 0.0, 0.0, None, false, Align::default(), text)
            .size_in_lpxs
            .width,
    )
}

#[test]
fn album_boundaries_override_time_grouping() {
    let id = EntityId {
        service: prism_core::model::ServiceId("telegram".into()),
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
            .push(prism_core::model::UnifiedAttachment {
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

fn grouped_rows(a: &ChatMessage, b: &ChatMessage) -> bool {
    match (a.grouped_id, b.grouped_id) {
        (None, None) => same_message_group(&a.message, &b.message),
        (Some(x), Some(y)) => {
            x == y && a.message.channel == b.message.channel && a.message.author == b.message.author
        }
        _ => false,
    }
}
fn same_message_group(previous: &UnifiedMessage, current: &UnifiedMessage) -> bool {
    previous.author == current.author
        && current
            .sent_at_unix_ms
            .saturating_sub(previous.sent_at_unix_ms)
            <= 300_000
}

#[cfg(feature = "telegram")]
fn drawn_height(cx: &Cx, area: Area) -> f64 {
    if area.is_valid(cx) {
        area.rect(cx).size.y
    } else {
        0.0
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
        service: prism_core::model::ServiceId("telegram".into()),
        remote: remote.into(),
    };
    for name in ["Я", "Аня"] {
        chat.snapshot.users.push(prism_core::model::UnifiedUser {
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
            service: prism_core::model::ServiceId("telegram".into()),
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
            .insert(entry.message.id.clone(), "cached".into());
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

#[cfg(windows)]
fn open_link(_: &mut Cx, url: &str) {
    use std::ptr::null;
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let target: Vec<u16> = url.encode_utf16().chain([0]).collect();
    // ShellExecute receives a validated HTTP(S) URL as a file argument, without a command shell.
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

#[cfg(not(windows))]
fn open_link(cx: &mut Cx, url: &str) {
    cx.open_url(url, OpenUrlInPlace::No);
}

#[cfg(all(test, feature = "telegram"))]
#[test]
fn telegram_pins_use_the_active_folder_order() {
    use prism_core::model::{ServiceId, UnifiedChannel};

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
    chat.folders.push(prism_telegram::DialogFolder {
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
    assert!(chat.folder_neighbor(false).is_none());
    let mut second = chat.folders[0].clone();
    second.id = 3;
    chat.folders.push(second);
    assert_eq!(chat.folder_neighbor(false), Some((1, 3)));
    assert!(chat.folder_neighbor(true).is_none());
    chat.folder = TelegramFolder::Custom(3);
    assert_eq!(chat.folder_neighbor(true), Some((1, 3)));
    assert!(chat.folder_neighbor(false).is_none());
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
fn telegram_archive_mute_and_own_receipts_use_dialog_state() {
    use prism_core::model::{ReadState, ServiceId, UnifiedChannel};
    use prism_telegram::DialogState;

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
    chat.folders.push(prism_telegram::DialogFolder {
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
    state.apply(prism_telegram::DialogChange::Outbox(10));
    assert_eq!(telegram_receipt(&message, state), Some(true));
    message.id.remote = "local:10:5:10".into();
    assert_eq!(telegram_receipt(&message, state), None);
}

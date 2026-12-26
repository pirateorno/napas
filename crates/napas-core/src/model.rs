use rkyv::{Archive, Deserialize, Serialize};

#[derive(Archive, Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash)]
pub struct ServiceId(pub String);

#[derive(Archive, Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash)]
pub struct EntityId {
    pub service: ServiceId,
    pub remote: String,
}

#[derive(Archive, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UnifiedUser {
    pub id: EntityId,
    pub display_name: String,
    pub avatar_url: Option<String>,
}

#[derive(Archive, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UnifiedGuild {
    pub id: EntityId,
    pub name: String,
    pub icon_url: Option<String>,
}

#[derive(Archive, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum ChannelKind {
    Direct,
    GroupDirect,
    Text,
    Voice,
    Forum,
    Announcement,
    Category,
    Thread,
    Other,
    Stage,
    PublicThread,
    PrivateThread,
    AnnouncementThread,
    Directory,
    Media,
    Unknown(u16),
}

#[derive(Archive, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UnifiedChannel {
    pub id: EntityId,
    pub guild: Option<EntityId>,
    pub parent: Option<EntityId>,
    pub name: String,
    pub kind: ChannelKind,
    pub participants: Vec<EntityId>,
    pub position: Option<i32>,
    pub topic: Option<String>,
}

#[derive(Archive, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GuildFolder {
    pub id: EntityId,
    pub name: Option<String>,
    pub color_rgb: Option<u32>,
    pub position: u32,
    pub guilds: Vec<EntityId>,
}

#[derive(Archive, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum PresenceStatus {
    Online,
    Idle,
    DoNotDisturb,
    Offline,
    Unknown,
}

#[derive(Archive, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum RelationshipKind {
    Friend,
    Blocked,
    IncomingRequest,
    OutgoingRequest,
    Other,
}

#[derive(Archive, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UserRelationship {
    pub user: EntityId,
    pub kind: RelationshipKind,
    pub presence: PresenceStatus,
    pub custom_status: Option<String>,
}

#[derive(Archive, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ReadState {
    pub channel: EntityId,
    pub last_read_message: Option<EntityId>,
    pub unread_count: Option<u32>,
    pub mention_count: u32,
}

#[derive(Archive, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UnifiedAttachment {
    pub id: EntityId,
    pub filename: String,
    pub url: String,
    pub content_type: Option<String>,
    pub size_bytes: u64,
}

/// For newer attachments, optional metadata is stored alongside the stable message schema.
#[derive(Archive, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AttachmentDetails {
    pub attachment: EntityId,
    pub description: Option<String>,
    pub proxy_url: Option<String>,
    pub dimensions: Option<(u32, u32)>,
    pub duration_ms: Option<u64>,
    pub waveform: Option<String>,
    pub ephemeral: bool,
    pub flags: u64,
}

#[derive(Archive, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UnifiedMessage {
    pub id: EntityId,
    pub channel: EntityId,
    pub author: EntityId,
    pub sent_at_unix_ms: i64,
    pub body: String,
    pub attachments: Vec<UnifiedAttachment>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatMessage {
    pub grouped_id: Option<i64>,
    pub voice_waveform: Option<Vec<u8>>,
    /// Length of a voice note in seconds.
    pub voice_duration: Option<u32>,
    pub message: UnifiedMessage,
    pub reply_to: Option<EntityId>,
    pub reply_preview: Option<String>,
    pub edited_at_ms: Option<i64>,
    pub deleted_at_ms: Option<i64>,
    pub has_edits: bool,
    pub reactions: Vec<MessageReaction>,
    /// Comments under a channel post, when the post takes comments.
    pub comments: Option<u32>,
    pub extras: MessageExtras,
}

/// A poll and bot buttons a message carries; stored as JSON.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MessageExtras {
    /// Original Telegram text when Markdown or a media label changed the body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_text: Option<String>,
    /// Quoted text and its UTF-16 offset in the original message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<(String, i32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll: Option<Poll>,
    /// Button rows: under the message, or under the composer when `keyboard` is set.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<Vec<MessageButton>>,
    /// Where a forwarded message came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forwarded: Option<Forwarded>,
    /// Only reactions or buttons changed: `edited_at_ms` is set, but nobody edited the text.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edit_hidden: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyboard: Option<Keyboard>,
}

/// What a message does to the bot's keyboard under the composer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Keyboard {
    Stay,
    /// Goes away after the first answer.
    Once,
    Hide,
}

/// The «Переслано от» header: a name when the origin hides its account, otherwise its peer.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Forwarded {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer: Option<String>,
}

impl MessageExtras {
    pub fn is_empty(&self) -> bool {
        self.original_text.is_none()
            && self.quote.is_none()
            && self.poll.is_none()
            && self.buttons.is_empty()
            && self.forwarded.is_none()
            && !self.edit_hidden
            && self.keyboard.is_none()
    }

    pub fn keyboard(&self) -> Option<Keyboard> {
        // Rows stored before `keyboard` existed tell by their buttons.
        let old = matches!(self.buttons.first().and_then(|row| row.first()), Some(MessageButton { action: ButtonAction::Text(_), .. }));
        self.keyboard.or(old.then_some(Keyboard::Stay))
    }

    /// The buttons drawn under the message itself.
    pub fn inline_buttons(&self) -> &[Vec<MessageButton>] {
        if self.keyboard().is_some() { &[] } else { &self.buttons }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Poll {
    pub question: String,
    pub answers: Vec<PollAnswer>,
    pub closed: bool,
    pub multiple: bool,
    pub quiz: bool,
    pub total: u32,
}

impl Poll {
    /// Results are shown once the user voted or the poll closed.
    pub fn answered(&self) -> bool {
        self.closed || self.answers.iter().any(|answer| answer.chosen)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PollAnswer {
    pub text: String,
    pub option: Vec<u8>,
    pub voters: u32,
    pub chosen: bool,
    pub correct: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MessageButton {
    pub text: String,
    pub action: ButtonAction,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ButtonAction {
    /// Data sent back to the bot.
    Callback(Vec<u8>),
    Url(String),
    Copy(String),
    /// A reply-keyboard button: pressing it sends its text.
    Text(String),
    /// A kind Napas does not handle yet.
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MessageReaction {
    pub emoji: String,
    pub count: u32,
    pub chosen: bool,
}

impl MessageReaction {
    /// The `emoji` of a premium reaction, which has a picture instead of a character.
    pub fn custom(document: i64) -> String {
        format!("custom:{document}")
    }

    /// The picture's document, if this `emoji` is a premium one.
    pub fn document(emoji: &str) -> Option<i64> {
        emoji.strip_prefix("custom:")?.parse().ok()
    }

    pub fn preserve_chosen(reactions: &mut [Self], previous: &[Self]) {
        for reaction in reactions {
            let emoji = reaction.emoji.trim_end_matches('\u{fe0f}');
            reaction.chosen |= previous
                .iter()
                .any(|old| old.chosen && old.emoji.trim_end_matches('\u{fe0f}') == emoji);
        }
    }
}

impl From<UnifiedMessage> for ChatMessage {
    fn from(message: UnifiedMessage) -> Self {
        Self {
            message,
            reply_to: None,
            grouped_id: None,
            voice_waveform: None,
            voice_duration: None,
            extras: MessageExtras::default(),
            reply_preview: None,
            edited_at_ms: None,
            deleted_at_ms: None,
            has_edits: false,
            reactions: Vec::new(),
            comments: None,
        }
    }
}

#[derive(Archive, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UnifiedAudioTrack {
    pub id: EntityId,
    pub title: String,
    pub artist: String,
    pub duration_ms: Option<u64>,
    pub artwork_url: Option<String>,
}

/// A reconstructible startup view. Credentials and Gateway session data live elsewhere.
#[derive(Archive, Serialize, Deserialize, Clone, Default)]
pub struct StateSnapshot {
    pub users: Vec<UnifiedUser>,
    pub guilds: Vec<UnifiedGuild>,
    pub channels: Vec<UnifiedChannel>,
    pub guild_folders: Vec<GuildFolder>,
    pub relationships: Vec<UserRelationship>,
    pub read_states: Vec<ReadState>,
    pub attachment_details: Vec<AttachmentDetails>,
    pub recent_messages: Vec<UnifiedMessage>,
}

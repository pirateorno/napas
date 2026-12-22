use grammers_client::tl;
use napas_core::model::{ChannelKind, EntityId, UnifiedChannel};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DialogState {
    pub read_outbox_max_id: i32,
    pub folder_id: i32,
    pub mute_until: i32,
    #[serde(default)]
    pub can_post: bool,
    /// The account may remove and restrict members of this group.
    #[serde(default)]
    pub can_moderate: bool,
    /// Group message deletion is independent of member bans.
    #[serde(default)]
    pub can_delete_messages: bool,
    /// The account may also make others admins (`add_admins`, or the creator).
    #[serde(default)]
    pub can_promote: bool,
    #[serde(default)]
    pub subscribers: Option<i32>,
    /// None for older sessions, zero when Telegram reports no photo.
    #[serde(default)]
    pub photo_id: Option<i64>,
}

impl DialogState {
    /// `mute_until` when the chat has no setting of its own and follows its type's default.
    pub const MUTE_DEFAULT: i32 = -1;

    pub fn muted(self, now: i64) -> bool {
        i64::from(self.mute_until) > now
    }

    pub fn archived(self) -> bool {
        self.folder_id == 1
    }

    pub fn apply(&mut self, change: DialogChange) {
        match change {
            DialogChange::Outbox(id) => self.read_outbox_max_id = self.read_outbox_max_id.max(id),
            DialogChange::Folder(id) => self.folder_id = id,
            DialogChange::MuteUntil(until) => self.mute_until = until,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogChange {
    Outbox(i32),
    Folder(i32),
    MuteUntil(i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserPresence {
    Hidden,
    OnlineUntil(i32),
    OfflineSince(i32),
    Recently,
    LastWeek,
    LastMonth,
}

impl From<&tl::enums::UserStatus> for UserPresence {
    fn from(status: &tl::enums::UserStatus) -> Self {
        use tl::enums::UserStatus;
        match status {
            UserStatus::Empty => Self::Hidden,
            UserStatus::Online(status) => Self::OnlineUntil(status.expires),
            UserStatus::Offline(status) => Self::OfflineSince(status.was_online),
            UserStatus::Recently(_) => Self::Recently,
            UserStatus::LastWeek(_) => Self::LastWeek,
            UserStatus::LastMonth(_) => Self::LastMonth,
        }
    }
}

pub(crate) fn saved_channel(id: EntityId) -> UnifiedChannel {
    UnifiedChannel {
        id: id.clone(),
        name: "Избранное".into(),
        kind: ChannelKind::Direct,
        participants: vec![id],
        guild: None,
        parent: None,
        position: None,
        topic: None,
    }
}

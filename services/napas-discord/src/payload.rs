use napas_core::model::{
    AttachmentDetails, ChannelKind, EntityId, GuildFolder, PresenceStatus, ReadState,
    RelationshipKind, ServiceId, StateSnapshot, UnifiedAttachment, UnifiedChannel, UnifiedGuild,
    UnifiedMessage, UnifiedUser, UserRelationship,
};
use serde::{Deserialize, Deserializer};
use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};

#[derive(Deserialize)]
pub struct DiscordUser {
    pub id: String,
    pub username: String,
    pub global_name: Option<String>,
    #[serde(default)]
    pub bot: bool,
}

#[derive(Deserialize)]
pub struct DiscordChannel {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: u16,
    pub name: Option<String>,
    pub guild_id: Option<String>,
    pub parent_id: Option<String>,
    pub position: Option<i32>,
    pub topic: Option<String>,
    #[serde(default)]
    pub recipients: Vec<DiscordUser>,
}

#[derive(Deserialize)]
pub struct DiscordAttachment {
    pub id: String,
    pub filename: String,
    pub url: String,
    pub content_type: Option<String>,
    pub size: u64,
    pub description: Option<String>,
    pub proxy_url: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration_secs: Option<f64>,
    pub waveform: Option<String>,
    #[serde(default)]
    pub ephemeral: bool,
    #[serde(default)]
    pub flags: u64,
}

#[derive(Deserialize)]
pub struct DiscordMessage {
    pub id: String,
    pub channel_id: String,
    pub author: DiscordUser,
    #[serde(default)]
    pub content: String,
    pub timestamp: Option<String>,
    pub timestamp_ms: Option<i64>,
    pub edited_timestamp: Option<String>,
    message_reference: Option<MessageReference>,
    #[serde(default)]
    pub attachments: Vec<DiscordAttachment>,
}

#[derive(Deserialize)]
struct MessageReference {
    message_id: Option<String>,
    #[serde(rename = "type")]
    kind: Option<u8>,
}

#[derive(Deserialize)]
pub struct MessageUpdate {
    pub id: String,
    pub channel_id: String,
    pub content: Option<String>,
    pub edited_timestamp: Option<String>,
    pub attachments: Option<Vec<DiscordAttachment>>,
}

#[derive(Deserialize)]
pub struct MessageDelete {
    pub id: String,
    pub channel_id: String,
}

#[derive(Deserialize)]
pub struct Ready {
    #[serde(default)]
    pub v: u8,
    pub user: DiscordUser,
    #[serde(default, deserialize_with = "null_default")]
    pub guilds: Vec<ReadyGuild>,
    pub session_id: String,
    pub resume_gateway_url: String,
    #[serde(default)]
    guild_folders: Option<Vec<ReadyFolder>>,
    user_settings: Option<ReadyUserSettings>,
    #[serde(default, deserialize_with = "null_default")]
    private_channels: Vec<DiscordChannel>,
    #[serde(default, deserialize_with = "null_default")]
    users: Vec<DiscordUser>,
    #[serde(default, deserialize_with = "null_default")]
    relationships: Vec<ReadyRelationship>,
    #[serde(default, deserialize_with = "null_default")]
    presences: Vec<ReadyPresence>,
    merged_presences: Option<ReadyMergedPresences>,
    read_state: Option<ReadyReads>,
    #[serde(default)]
    messages: Vec<DiscordMessage>,
}

#[derive(Deserialize)]
pub struct ReadyGuild {
    pub id: String,
    pub name: Option<String>,
    pub icon: Option<String>,
    properties: Option<ReadyGuildProperties>,
    #[serde(default, deserialize_with = "null_default")]
    pub unavailable: bool,
    #[serde(default, deserialize_with = "null_default")]
    channels: Vec<DiscordChannel>,
}

#[derive(Deserialize)]
struct ReadyGuildProperties {
    name: Option<String>,
    icon: Option<String>,
}

#[derive(Deserialize)]
struct ReadyUserSettings {
    #[serde(default, deserialize_with = "null_default")]
    guild_folders: Vec<ReadyFolder>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum FolderId {
    Text(String),
    Number(u64),
}

#[derive(Deserialize)]
struct ReadyFolder {
    id: Option<FolderId>,
    name: Option<String>,
    color: Option<u32>,
    #[serde(default, deserialize_with = "null_default")]
    guild_ids: Vec<String>,
}

#[derive(Deserialize)]
struct ReadyRelationship {
    id: Option<String>,
    user: Option<DiscordUser>,
    #[serde(rename = "type")]
    kind: u8,
}

#[derive(Deserialize)]
struct ReadyPresence {
    user_id: Option<String>,
    user: Option<ReadyIdentity>,
    status: Option<String>,
    custom_status: Option<ReadyCustomStatus>,
    #[serde(default, deserialize_with = "null_default")]
    activities: Vec<ReadyActivity>,
}

#[derive(Deserialize)]
struct ReadyIdentity {
    id: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ReadyCustomStatus {
    Text(String),
    Object { text: Option<String> },
}

#[derive(Deserialize)]
struct ReadyActivity {
    #[serde(rename = "type")]
    kind: Option<u8>,
    state: Option<String>,
}

#[derive(Deserialize)]
struct ReadyMergedPresences {
    #[serde(default, deserialize_with = "null_default")]
    friends: Vec<ReadyPresence>,
}

struct ReadyReads {
    entries: Vec<ReadyRead>,
    #[cfg(feature = "transport")]
    diagnostics: String,
}

struct ReadyRead {
    id: String,
    last_message_id: Option<String>,
    unread_count: Option<u32>,
    mention_count: u32,
}

impl<'de> Deserialize<'de> for ReadyReads {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let wrapped = value.is_object();
        let rows = if wrapped {
            value.get("entries")
        } else {
            Some(&value)
        };
        let mut entries = Vec::new();
        let mut issues = Vec::new();
        let mut issue_count = 0;
        let mut skipped = 0;
        let received = rows.and_then(|rows| rows.as_array()).map_or(0, |rows| {
            for (index, row) in rows.iter().enumerate() {
                let field = |name: &str| row.get(name).filter(|value| !value.is_null());
                let mut issue = |name: &str, value: Option<&Value>| {
                    issue_count += 1;
                    if issues.len() < 12 {
                        let actual = value.map_or_else(
                            || "missing".into(),
                            |value| format!("{:?}", value.get_type()),
                        );
                        issues.push(format!("[{index}].{name}={actual}"));
                    }
                };
                let identifier = field("id").and_then(read_state_id);
                let kind = field("read_state_type").or_else(|| field("type"));
                let kind_number = kind.and_then(read_state_number);
                if kind.is_some() && kind_number.is_none() {
                    issue("read_state_type", kind);
                    skipped += 1;
                    continue;
                }
                if kind_number.is_some_and(|kind| kind != 0) {
                    skipped += 1;
                    continue;
                }
                let Some(id) = identifier else {
                    issue("id", field("id"));
                    skipped += 1;
                    continue;
                };
                let last_message = field("last_message_id");
                let last_message_id = last_message.and_then(read_state_id);
                if last_message_id.is_none()
                    && last_message.is_some_and(|value| read_state_number(value) != Some(0))
                {
                    issue("last_message_id", last_message);
                }
                let mut count = |name: &str, fallback: Option<&str>| {
                    let value = field(name).or_else(|| fallback.and_then(field));
                    let count = value
                        .and_then(read_state_number)
                        .and_then(|n| u32::try_from(n).ok());
                    if value.is_some() && count.is_none() {
                        issue(name, value);
                    }
                    count
                };
                entries.push(ReadyRead {
                    id,
                    last_message_id,
                    unread_count: count("unread_count", None),
                    mention_count: count("mention_count", Some("badge_count")).unwrap_or_default(),
                });
            }
            rows.len()
        });
        let shape = if wrapped { "object.entries" } else { "root" };
        let row_type =
            rows.map_or_else(|| "missing".into(), |rows| format!("{:?}", rows.get_type()));
        let mut diagnostics = format!(
            "READY.read_state: {shape}={row_type}; received={received}, accepted={}, skipped={skipped}, field issues={issue_count}",
            entries.len()
        );
        if !issues.is_empty() {
            diagnostics.push_str("; ");
            diagnostics.push_str(&issues.join(", "));
        }
        Ok(Self {
            entries,
            #[cfg(feature = "transport")]
            diagnostics,
        })
    }
}

fn read_state_number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn read_state_id(value: &Value) -> Option<String> {
    read_state_number(value)
        .filter(|id| *id != 0)
        .map(|id| id.to_string())
}

fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Option::unwrap_or_default)
}

fn id(remote: &str) -> EntityId {
    EntityId {
        service: ServiceId("discord".into()),
        remote: remote.into(),
    }
}

impl DiscordUser {
    pub fn to_unified(&self) -> UnifiedUser {
        UnifiedUser {
            id: id(&self.id),
            display_name: self.global_name.as_ref().unwrap_or(&self.username).clone(),
            avatar_url: None,
        }
    }
}

impl DiscordMessage {
    pub fn to_chat(&self) -> napas_core::model::ChatMessage {
        napas_core::model::ChatMessage {
            message: self.to_unified(),
            reply_to: self
                .message_reference
                .as_ref()
                .filter(|reference| reference.kind.unwrap_or(0) == 0)
                .and_then(|reference| reference.message_id.as_deref())
                .map(id),
            grouped_id: None,
            voice_waveform: None,
            voice_duration: None,
            extras: Default::default(),
            reply_preview: None,
            edited_at_ms: self.edited_timestamp.as_deref().and_then(timestamp_ms),
            deleted_at_ms: None,
            has_edits: false,
            comments: None,
            reactions: Vec::new(),
        }
    }
    pub fn to_unified(&self) -> UnifiedMessage {
        UnifiedMessage {
            id: id(&self.id),
            channel: id(&self.channel_id),
            author: id(&self.author.id),
            sent_at_unix_ms: self
                .timestamp
                .as_deref()
                .and_then(timestamp_ms)
                .or(self.timestamp_ms)
                .or_else(|| {
                    self.id
                        .parse::<u64>()
                        .ok()
                        .map(|id| (id >> 22) as i64 + 1_420_070_400_000)
                })
                .unwrap_or_default(),
            body: self.content.clone(),
            attachments: self
                .attachments
                .iter()
                .map(DiscordAttachment::to_unified)
                .collect(),
        }
    }
}

fn timestamp_ms(timestamp: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(timestamp)
        .ok()
        .map(|time| time.timestamp_millis())
}

impl DiscordAttachment {
    fn to_unified(&self) -> UnifiedAttachment {
        UnifiedAttachment {
            id: id(&self.id),
            filename: self.filename.clone(),
            url: self.url.clone(),
            content_type: self.content_type.clone(),
            size_bytes: self.size,
        }
    }
}

impl MessageUpdate {
    pub fn apply(&self, row: &mut napas_core::model::ChatMessage) {
        if let Some(content) = &self.content {
            row.message.body.clone_from(content);
        }
        if let Some(edited) = self.edited_timestamp.as_deref().and_then(timestamp_ms) {
            row.edited_at_ms = Some(edited);
        }
        if let Some(attachments) = &self.attachments {
            row.message.attachments = attachments
                .iter()
                .map(DiscordAttachment::to_unified)
                .collect();
        }
    }
}

impl DiscordChannel {
    fn to_unified(&self, guild: Option<&str>) -> UnifiedChannel {
        let kind = match self.kind {
            0 => ChannelKind::Text,
            1 => ChannelKind::Direct,
            2 => ChannelKind::Voice,
            3 => ChannelKind::GroupDirect,
            4 => ChannelKind::Category,
            5 => ChannelKind::Announcement,
            10 => ChannelKind::AnnouncementThread,
            11 => ChannelKind::PublicThread,
            12 => ChannelKind::PrivateThread,
            13 => ChannelKind::Stage,
            14 => ChannelKind::Directory,
            15 => ChannelKind::Forum,
            16 => ChannelKind::Media,
            other => ChannelKind::Unknown(other),
        };
        UnifiedChannel {
            id: id(&self.id),
            guild: self.guild_id.as_deref().or(guild).map(id),
            parent: self.parent_id.as_deref().map(id),
            name: self.name.clone().unwrap_or_else(|| {
                self.recipients
                    .iter()
                    .map(|user| user.global_name.as_deref().unwrap_or(&user.username))
                    .collect::<Vec<_>>()
                    .join(", ")
            }),
            kind,
            participants: self.recipients.iter().map(|user| id(&user.id)).collect(),
            position: self.position,
            topic: self.topic.clone(),
        }
    }
}

impl Ready {
    #[cfg(feature = "transport")]
    pub(crate) fn read_state_diagnostics(&self) -> &str {
        self.read_state
            .as_ref()
            .map_or("READY.read_state: absent or null", |reads| {
                &reads.diagnostics
            })
    }

    pub fn to_snapshot(&self) -> StateSnapshot {
        let mut snapshot = StateSnapshot {
            users: vec![self.user.to_unified()],
            ..StateSnapshot::default()
        };
        let mut seen = std::collections::HashSet::from([self.user.id.as_str()]);
        let users = self
            .relationships
            .iter()
            .filter_map(|item| item.user.as_ref())
            .chain(&self.users)
            .chain(
                self.private_channels
                    .iter()
                    .flat_map(|channel| &channel.recipients),
            )
            .chain(self.messages.iter().map(|message| &message.author));
        snapshot.users.extend(
            users
                .filter(|user| seen.insert(user.id.as_str()))
                .map(DiscordUser::to_unified),
        );
        snapshot.guilds.extend(self.guilds.iter().map(|guild| {
            UnifiedGuild {
                id: id(&guild.id),
                name: guild
                    .properties
                    .as_ref()
                    .and_then(|properties| properties.name.as_ref())
                    .or(guild.name.as_ref())
                    .unwrap_or(&guild.id)
                    .clone(),
                icon_url: guild
                    .properties
                    .as_ref()
                    .and_then(|properties| properties.icon.as_ref())
                    .or(guild.icon.as_ref())
                    .map(|icon| {
                        format!("https://cdn.discordapp.com/icons/{}/{icon}.png", guild.id)
                    }),
            }
        }));
        snapshot.channels.extend(
            self.private_channels
                .iter()
                .map(|channel| channel.to_unified(None)),
        );
        snapshot
            .channels
            .extend(self.guilds.iter().flat_map(|guild| {
                guild
                    .channels
                    .iter()
                    .map(|channel| channel.to_unified(Some(&guild.id)))
            }));
        let folders = self
            .guild_folders
            .as_deref()
            .or_else(|| {
                self.user_settings
                    .as_ref()
                    .map(|settings| settings.guild_folders.as_slice())
            })
            .unwrap_or_default();
        snapshot
            .guild_folders
            .extend(
                folders
                    .iter()
                    .enumerate()
                    .map(|(position, folder)| GuildFolder {
                        id: id(&match &folder.id {
                            Some(FolderId::Text(value)) => value.clone(),
                            Some(FolderId::Number(value)) => value.to_string(),
                            None => format!(
                                "ungrouped:{}",
                                folder
                                    .guild_ids
                                    .first()
                                    .map(String::as_str)
                                    .filter(|id| !id.is_empty())
                                    .map(str::to_owned)
                                    .unwrap_or_else(|| position.to_string())
                            ),
                        }),
                        name: folder.name.clone(),
                        color_rgb: folder.color,
                        position: position as u32,
                        guilds: folder.guild_ids.iter().map(|guild| id(guild)).collect(),
                    }),
            );
        let presences: std::collections::HashMap<_, _> = self
            .presences
            .iter()
            .chain(
                self.merged_presences
                    .iter()
                    .flat_map(|merged| &merged.friends),
            )
            .filter_map(|presence| {
                let user = presence
                    .user_id
                    .as_deref()
                    .or_else(|| presence.user.as_ref().map(|user| user.id.as_str()))?;
                Some((user, presence))
            })
            .collect();
        snapshot
            .relationships
            .extend(self.relationships.iter().filter_map(|relationship| {
                let user = relationship
                    .user
                    .as_ref()
                    .map(|user| user.id.as_str())
                    .or(relationship.id.as_deref())?;
                let presence = presences.get(user);
                Some(UserRelationship {
                    user: id(user),
                    kind: match relationship.kind {
                        1 => RelationshipKind::Friend,
                        2 => RelationshipKind::Blocked,
                        3 => RelationshipKind::IncomingRequest,
                        4 => RelationshipKind::OutgoingRequest,
                        _ => RelationshipKind::Other,
                    },
                    presence: match presence.and_then(|presence| presence.status.as_deref()) {
                        Some("online") => PresenceStatus::Online,
                        Some("idle") => PresenceStatus::Idle,
                        Some("dnd") => PresenceStatus::DoNotDisturb,
                        Some("offline") => PresenceStatus::Offline,
                        _ => PresenceStatus::Unknown,
                    },
                    custom_status: presence.and_then(|presence| {
                        let status = match &presence.custom_status {
                            Some(ReadyCustomStatus::Text(text)) => Some(text),
                            Some(ReadyCustomStatus::Object { text }) => text.as_ref(),
                            None => None,
                        };
                        status
                            .or_else(|| {
                                presence
                                    .activities
                                    .iter()
                                    .filter(|activity| activity.kind == Some(4))
                                    .find_map(|activity| activity.state.as_ref())
                            })
                            .cloned()
                    }),
                })
            }));
        let reads = self
            .read_state
            .as_ref()
            .map_or(&[][..], |reads| reads.entries.as_slice());
        snapshot
            .read_states
            .extend(reads.iter().map(|entry| ReadState {
                channel: id(&entry.id),
                last_read_message: entry.last_message_id.as_deref().map(id),
                unread_count: entry.unread_count,
                mention_count: entry.mention_count,
            }));
        snapshot
            .recent_messages
            .extend(self.messages.iter().map(DiscordMessage::to_unified));
        snapshot.attachment_details.extend(
            self.messages
                .iter()
                .flat_map(|message| &message.attachments)
                .map(|file| AttachmentDetails {
                    attachment: id(&file.id),
                    description: file.description.clone(),
                    proxy_url: file.proxy_url.clone(),
                    dimensions: file.width.zip(file.height),
                    duration_ms: file
                        .duration_secs
                        .and_then(|seconds| std::time::Duration::try_from_secs_f64(seconds).ok())
                        .and_then(|duration| duration.as_millis().try_into().ok()),
                    waveform: file.waveform.clone(),
                    ephemeral: file.ephemeral,
                    flags: file.flags,
                }),
        );
        snapshot
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_accepts_nested_account_data_and_rfc3339_messages() {
        let ready: Ready = sonic_rs::from_str(
            r#"{
                "user":{"id":"1","username":"owner"},
                "session_id":"test",
                "resume_gateway_url":"wss://gateway.discord.gg",
                "guilds":[{"id":"2","properties":{"name":"Guild","icon":"abc"},
                    "channels":[{"id":"3","type":0}]}],
                "user_settings":{"guild_folders":[
                    {"id":42,"guild_ids":["2"]},{"id":null,"guild_ids":["4"]}
                ]},
                "users":[{"id":"5","username":"friend"}],
                "relationships":[{"id":"5","type":1}],
                "presences":null,
                "merged_presences":{"friends":[{"user":{"id":"5"},"status":"idle",
                    "activities":[{"type":4,"state":"Away"}]}]},
                "read_state":{"entries":[{"id":3,"last_message_id":0,"mention_count":null,"badge_count":"2"},
                    {"id":"2","read_state_type":1},{"id":[]}]},
                "messages":[{"id":"6","channel_id":"3","author":{"id":"5","username":"friend"},
                    "content":"hello","timestamp":"2024-01-01T02:30:00.123+02:30"}]
            }"#,
        )
        .unwrap();
        let snapshot = ready.to_snapshot();
        assert_eq!(snapshot.guilds[0].name, "Guild");
        assert_eq!(snapshot.channels[0].guild, Some(id("2")));
        assert_eq!(snapshot.guild_folders[0].id, id("42"));
        assert_eq!(snapshot.guild_folders[1].id, id("ungrouped:4"));
        assert_eq!(snapshot.relationships[0].presence, PresenceStatus::Idle);
        assert_eq!(
            snapshot.relationships[0].custom_status.as_deref(),
            Some("Away")
        );
        assert_eq!(snapshot.read_states.len(), 1);
        assert_eq!(snapshot.read_states[0].mention_count, 2);
        assert_eq!(
            snapshot.recent_messages[0].sent_at_unix_ms,
            1_704_067_200_123
        );
    }
}

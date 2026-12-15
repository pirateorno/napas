//! Profile cards: what Telegram tells about a person, group or channel.
//!
//! People come from `users.getFullUser`, basic groups from
//! `messages.getFullChat` and supergroups and channels from
//! `channels.getFullChannel`. Members are listed where the account may see
//! them, which Telegram refuses for most channels.

use grammers_client::{
    Client,
    peer::{Peer, Role, User},
    tl,
};
use grammers_session::types::{PeerKind, PeerRef};
use prism_core::model::{EntityId, UnifiedUser};

use super::{TelegramClient, links::cache, peer_ref};
use crate::{
    Result, UserPresence,
    convert::{peer_id, user_model},
    file_session::FileSession,
};

/// Members listed on a card. Telegram pages them by 200; a card shows a glance.
const MEMBER_LIMIT: usize = 50;

/// What kind of chat a card describes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileKind {
    Person,
    Bot,
    Group,
    Channel,
}

/// A member of a group as a card lists it.
#[derive(Clone, Debug)]
pub struct ProfileMember {
    pub user: UnifiedUser,
    /// "Создатель", "Администратор" or a custom admin title.
    pub role: Option<String>,
    pub presence: UserPresence,
}

#[derive(Clone, Debug)]
pub struct ProfileCard {
    pub channel: EntityId,
    pub kind: ProfileKind,
    pub title: String,
    pub username: Option<String>,
    pub phone: Option<String>,
    /// Bio of a person, description of a group or channel.
    pub about: Option<String>,
    pub presence: Option<UserPresence>,
    pub members: Option<i32>,
    pub admins: Option<i32>,
    pub online: Option<i32>,
    pub common_chats: Option<i32>,
    pub photos: Option<usize>,
    /// The account's own standing in a group or channel.
    pub own_role: Option<&'static str>,
    pub participants: Vec<ProfileMember>,
}

impl ProfileCard {
    fn new(channel: EntityId, kind: ProfileKind, title: String) -> Self {
        Self {
            channel,
            kind,
            title,
            username: None,
            phone: None,
            about: None,
            presence: None,
            members: None,
            admins: None,
            online: None,
            common_chats: None,
            photos: None,
            own_role: None,
            participants: Vec::new(),
        }
    }
}

impl TelegramClient {
    /// The profile card of a chat. A forum topic or comment thread shows its
    /// forum or discussion group.
    pub fn profile(&self, channel: &EntityId) -> impl Future<Output = Result<ProfileCard>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let channel = channel.clone();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            let channel = peer_id(peer.id);
            match peer.id.kind() {
                PeerKind::User => person(&client, peer, channel).await,
                PeerKind::Chat => basic_group(&client, &session, peer, channel).await,
                PeerKind::Channel => supergroup(&client, &session, peer, channel).await,
            }
        }
    }
}

async fn person(client: &Client, peer: PeerRef, channel: EntityId) -> Result<ProfileCard> {
    let tl::enums::users::UserFull::Full(full) = client
        .invoke(&tl::functions::users::GetFullUser { id: peer.into() })
        .await?;
    let tl::enums::UserFull::Full(about) = full.full_user;
    let user = full
        .users
        .into_iter()
        .map(|user| User::from_raw(client, user))
        .find(|user| user.id() == peer.id);
    let mut card = ProfileCard::new(
        channel,
        if user.as_ref().is_some_and(User::is_bot) {
            ProfileKind::Bot
        } else {
            ProfileKind::Person
        },
        user.as_ref().map(User::full_name).unwrap_or_default(),
    );
    if let Some(user) = &user {
        card.username = user.username().map(str::to_owned);
        card.phone = user.phone().map(|phone| format!("+{phone}"));
        card.presence = Some(UserPresence::from(user.status()));
    }
    card.about = about.about.filter(|text| !text.trim().is_empty());
    card.common_chats = Some(about.common_chats_count).filter(|&count| count > 0);
    card.photos = client.iter_profile_photos(peer).total().await.ok();
    Ok(card)
}

async fn basic_group(
    client: &Client,
    session: &FileSession,
    peer: PeerRef,
    channel: EntityId,
) -> Result<ProfileCard> {
    let tl::enums::messages::ChatFull::Full(full) = client
        .invoke(&tl::functions::messages::GetFullChat {
            chat_id: peer.id.bare_id_unchecked(),
        })
        .await?;
    let mut card = ProfileCard::new(channel, ProfileKind::Group, String::new());
    if let Some(tl::enums::Chat::Chat(chat)) = full
        .chats
        .iter()
        .find(|chat| chat_id(chat) == Some(peer.id.bare_id_unchecked()))
    {
        card.title = chat.title.clone();
        card.members = Some(chat.participants_count);
        card.own_role = if chat.creator {
            Some("Вы создатель")
        } else if chat.admin_rights.is_some() {
            Some("Вы администратор")
        } else {
            None
        };
    }
    if let tl::enums::ChatFull::Full(info) = full.full_chat {
        card.about = Some(info.about).filter(|text| !text.trim().is_empty());
    }
    card.participants = members(client, session, peer).await;
    Ok(card)
}

async fn supergroup(
    client: &Client,
    session: &FileSession,
    peer: PeerRef,
    channel: EntityId,
) -> Result<ProfileCard> {
    let tl::enums::messages::ChatFull::Full(full) = client
        .invoke(&tl::functions::channels::GetFullChannel {
            channel: peer.into(),
        })
        .await?;
    let raw = full.chats.iter().find_map(|chat| match chat {
        tl::enums::Chat::Channel(raw) if raw.id == peer.id.bare_id_unchecked() => Some(raw),
        _ => None,
    });
    let broadcast = raw.is_some_and(|raw| raw.broadcast);
    let mut card = ProfileCard::new(
        channel,
        if broadcast {
            ProfileKind::Channel
        } else {
            ProfileKind::Group
        },
        raw.map(|raw| raw.title.clone()).unwrap_or_default(),
    );
    if let Some(raw) = raw {
        card.username = raw.username.clone().or_else(|| {
            raw.usernames.as_ref().and_then(|names| {
                names
                    .iter()
                    .find_map(|tl::enums::Username::Username(name)| {
                        name.active.then(|| name.username.clone())
                    })
            })
        });
        card.own_role = if raw.creator {
            Some("Вы создатель")
        } else if raw.admin_rights.is_some() {
            Some("Вы администратор")
        } else {
            None
        };
    }
    if let tl::enums::ChatFull::ChannelFull(info) = full.full_chat {
        card.about = Some(info.about).filter(|text| !text.trim().is_empty());
        card.members = info.participants_count;
        card.admins = info.admins_count;
        card.online = info.online_count.filter(|&count| count > 0);
    }
    // Only admins may list a channel's subscribers.
    if !broadcast || card.own_role.is_some() {
        card.participants = members(client, session, peer).await;
    }
    Ok(card)
}

fn chat_id(chat: &tl::enums::Chat) -> Option<i64> {
    match chat {
        tl::enums::Chat::Chat(chat) => Some(chat.id),
        _ => None,
    }
}

/// The first members of a group, admins marked. Telegram may hide the list
/// from members: the card then shows only the counts.
async fn members(client: &Client, session: &FileSession, peer: PeerRef) -> Vec<ProfileMember> {
    let mut list = Vec::new();
    let mut participants = client.iter_participants(peer);
    while list.len() < MEMBER_LIMIT
        && let Ok(Some(participant)) = participants.next().await
    {
        // Admin tools act on members by their access hash.
        cache(session, &Peer::User(participant.user.clone())).await;
        let role = match &participant.role {
            Role::Creator(creator) => Some(creator.rank().unwrap_or("Создатель").to_owned()),
            Role::Admin(admin) => Some(admin.rank().unwrap_or("Администратор").to_owned()),
            _ => None,
        };
        list.push(ProfileMember {
            user: user_model(&participant.user),
            role,
            presence: UserPresence::from(participant.user.status()),
        });
    }
    list
}

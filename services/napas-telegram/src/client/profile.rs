//! Profile cards: what Telegram tells about a person, group or channel.
//!
//! People come from `users.getFullUser`, basic groups from
//! `messages.getFullChat` and supergroups and channels from
//! `channels.getFullChannel`. Members are listed where the account may see
//! them, which Telegram refuses for most channels.

use grammers_client::{
    Client, InvocationError,
    peer::{Peer, Role, User},
    tl,
};
use grammers_session::types::{PeerKind, PeerRef};
use napas_core::model::{EntityId, UnifiedUser};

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
    /// Whether a person is in the contacts; `None` for chats, bots and the account itself.
    pub contact: Option<bool>,
    pub participants: Vec<ProfileMember>,
    /// Active ones, oldest first.
    pub stories: Vec<super::Story>,
    /// Messages of each kind, only the kinds there are.
    pub counts: Vec<(super::GalleryTab, i32)>,
    /// The data center that keeps the photo.
    pub dc: Option<i32>,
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
            contact: None,
            participants: Vec::new(),
            stories: Vec::new(),
            counts: Vec::new(),
            dc: None,
        }
    }
}

impl TelegramClient {
    /// Current online status of people (users.GetUsers): the presence tracker polls the
    /// accounts it watches, since Telegram pushes statuses only for some of them.
    pub fn presences(
        &self,
        users: Vec<EntityId>,
    ) -> impl Future<Output = Result<Vec<(EntityId, UserPresence)>>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        async move {
            let mut ids = Vec::with_capacity(users.len());
            for user in &users {
                let peer = peer_ref(&session, user).await?;
                if peer.id.kind() == PeerKind::User {
                    ids.push(tl::enums::InputUser::from(peer));
                }
            }
            if ids.is_empty() {
                return Ok(Vec::new());
            }
            let found = client.invoke(&tl::functions::users::GetUsers { id: ids }).await?;
            Ok(found
                .into_iter()
                .map(|user| User::from_raw(&client, user))
                .map(|user| (peer_id(user.id()), UserPresence::from(user.status())))
                .collect())
        }
    }

    /// The profile card of a chat. A forum topic or comment thread shows its
    /// forum or discussion group.
    pub fn profile(&self, channel: &EntityId) -> impl Future<Output = Result<ProfileCard>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let channel = channel.clone();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            let channel = peer_id(peer.id);
            let card = async {
                match peer.id.kind() {
                    PeerKind::User => person(&client, peer, channel).await,
                    PeerKind::Chat => basic_group(&client, &session, peer, channel).await,
                    PeerKind::Channel => supergroup(&client, &session, peer, channel).await,
                }
            };
            let (card, counts) = tokio::join!(card, super::gallery::counts(&client, peer));
            Ok(ProfileCard { counts, ..card? })
        }
    }
}

impl TelegramClient {
    /// Up to `limit` profile photos of a chat, newest first, as encoded bytes.
    /// A photo that fails to download is skipped rather than failing the rest.
    pub fn profile_photos(
        &self,
        channel: &EntityId,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<Vec<u8>>>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let channel = channel.clone();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            // The main photo may be an older one set as main; it goes first.
            let main = main_photo(&client, peer).await.map(grammers_client::media::Photo::from_raw);
            let main_id = main.as_ref().map(photo_id);
            let mut photos = client.iter_profile_photos(peer);
            let mut out = Vec::new();
            if let Some(main) = &main
                && let Ok(bytes) = super::download_photo_bytes(&client, main, 4 * 1024 * 1024).await
            {
                out.push(bytes);
            }
            while out.len() < limit
                && let Some(photo) = photos.next().await?
            {
                if main_id.is_some_and(|id| id == photo_id(&photo)) {
                    continue;
                }
                if let Ok(bytes) = super::download_photo_bytes(&client, &photo, 4 * 1024 * 1024).await {
                    out.push(bytes);
                }
            }
            Ok(out)
        }
    }
}

/// The account's own editable profile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnProfile {
    pub first_name: String,
    pub last_name: String,
    pub about: String,
    pub username: String,
    /// Read-only here; shown with a leading +.
    pub phone: String,
    /// Read-only here: `02.11` or `02.11.2000`, empty when not set.
    pub birthday: String,
}

fn birthday_text(birthday: Option<tl::enums::Birthday>) -> String {
    let Some(tl::enums::Birthday::Birthday(date)) = birthday else { return String::new() };
    let year = date.year.map(|year| format!(".{year}")).unwrap_or_default();
    format!("{:02}.{:02}{year}", date.day, date.month)
}

impl TelegramClient {
    pub fn own_profile(&self) -> impl Future<Output = Result<OwnProfile>> + use<> {
        let client = self.client.clone();
        async move {
            let request = tl::functions::users::GetFullUser { id: tl::enums::InputUser::UserSelf };
            let full = match client.invoke(&request).await {
                // Telegram's own passing failure; repeating a read is harmless.
                Err(error) if server_failure(&error) => {
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    client.invoke(&request).await
                }
                result => result,
            };
            let tl::enums::users::UserFull::Full(full) = full?;
            let tl::enums::UserFull::Full(about) = full.full_user;
            let me = client.get_me().await?;
            Ok(OwnProfile {
                first_name: me.first_name().unwrap_or_default().to_owned(),
                last_name: me.last_name().unwrap_or_default().to_owned(),
                birthday: birthday_text(about.birthday),
                about: about.about.unwrap_or_default(),
                username: me.username().unwrap_or_default().to_owned(),
                phone: me.phone().map(|p| format!("+{p}")).unwrap_or_default(),
            })
        }
    }

    /// Saves the name and bio, and the username when it changed.
    pub fn update_own_profile(
        &self,
        profile: OwnProfile,
        old_username: String,
    ) -> impl Future<Output = Result<()>> + use<> {
        let client = self.client.clone();
        async move {
            client
                .invoke(&tl::functions::account::UpdateProfile {
                    first_name: Some(profile.first_name),
                    last_name: Some(profile.last_name),
                    about: Some(profile.about),
                })
                .await?;
            if profile.username != old_username {
                client
                    .invoke(&tl::functions::account::UpdateUsername {
                        username: profile.username,
                    })
                    .await?;
            }
            Ok(())
        }
    }

    /// Uploads a new profile photo from disk; `None` removes the current one.
    pub fn set_own_photo(
        &self,
        path: Option<std::path::PathBuf>,
    ) -> impl Future<Output = Result<()>> + use<> {
        let client = self.client.clone();
        async move {
            match path {
                Some(path) => {
                    let file = client.upload_file(&path).await?;
                    client
                        .invoke(&tl::functions::photos::UploadProfilePhoto {
                            fallback: false,
                            bot: None,
                            file: Some(file.raw),
                            video: None,
                            video_start_ts: None,
                            video_emoji_markup: None,
                        })
                        .await?;
                }
                None => {
                    client
                        .invoke(&tl::functions::photos::UpdateProfilePhoto {
                            fallback: false,
                            bot: None,
                            id: tl::enums::InputPhoto::Empty,
                        })
                        .await?;
                }
            }
            Ok(())
        }
    }
}

fn photo_id(photo: &grammers_client::media::Photo) -> i64 {
    match photo.to_raw_input_photo() {
        tl::enums::InputPhoto::Photo(input) => input.id,
        tl::enums::InputPhoto::Empty => 0,
    }
}

/// The photo the chat shows as its avatar; for people, the one you set for them wins.
async fn main_photo(client: &Client, peer: PeerRef) -> Option<tl::enums::Photo> {
    let photo = match peer.id.kind() {
        PeerKind::User => {
            let tl::enums::users::UserFull::Full(full) =
                client.invoke(&tl::functions::users::GetFullUser { id: peer.into() }).await.ok()?;
            let tl::enums::UserFull::Full(user) = full.full_user;
            user.personal_photo.or(user.profile_photo)?
        }
        PeerKind::Chat => {
            let tl::enums::messages::ChatFull::Full(full) = client
                .invoke(&tl::functions::messages::GetFullChat { chat_id: peer.id.bare_id_unchecked() })
                .await
                .ok()?;
            match full.full_chat {
                tl::enums::ChatFull::Full(chat) => chat.chat_photo?,
                _ => return None,
            }
        }
        PeerKind::Channel => {
            let tl::enums::messages::ChatFull::Full(full) = client
                .invoke(&tl::functions::channels::GetFullChannel { channel: peer.into() })
                .await
                .ok()?;
            match full.full_chat {
                tl::enums::ChatFull::ChannelFull(chat) => chat.chat_photo,
                _ => return None,
            }
        }
    };
    matches!(photo, tl::enums::Photo::Photo(_)).then_some(photo)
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
        if let tl::enums::User::User(raw) = &user.raw
            && let Some(tl::enums::UserProfilePhoto::Photo(photo)) = &raw.photo
        {
            card.dc = Some(photo.dc_id);
        }
        card.username = user.username().map(str::to_owned);
        card.phone = user.phone().map(|phone| format!("+{phone}"));
        card.presence = Some(UserPresence::from(user.status()));
        card.contact = (!user.is_bot() && !user.is_self()).then(|| user.contact());
    }
    card.about = about.about.filter(|text| !text.trim().is_empty());
    card.common_chats = Some(about.common_chats_count).filter(|&count| count > 0);
    card.photos = client.iter_profile_photos(peer).total().await.ok();
    card.stories = super::stories::active(client, peer, about.stories).await;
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
        card.dc = photo_dc(&chat.photo);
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
        card.dc = photo_dc(&raw.photo);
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
        card.stories = super::stories::active(client, peer, info.stories).await;
    }
    // Only admins may list a channel's subscribers.
    if !broadcast || card.own_role.is_some() {
        card.participants = members(client, session, peer).await;
    }
    Ok(card)
}

fn photo_dc(photo: &tl::enums::ChatPhoto) -> Option<i32> {
    match photo {
        tl::enums::ChatPhoto::Photo(photo) => Some(photo.dc_id),
        tl::enums::ChatPhoto::Empty => None,
    }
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

/// An error inside Telegram (code 5xx), not something wrong with the request.
pub fn server_failure(error: &InvocationError) -> bool {
    matches!(error, InvocationError::Rpc(rpc) if rpc.code.abs() / 100 == 5)
}

#[cfg(test)]
#[test]
fn only_5xx_is_a_server_failure() {
    let error = |error_code, text: &str| {
        InvocationError::Rpc(
            tl::types::RpcError { error_code, error_message: text.into() }.into(),
        )
    };
    assert!(server_failure(&error(500, "RPC_CALL_FAIL")));
    assert!(!server_failure(&error(420, "FLOOD_WAIT_5")));
    assert!(!server_failure(&error(400, "USERNAME_INVALID")));
}

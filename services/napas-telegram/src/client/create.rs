//! New chats: `messages.createChat` (basic group) and `channels.createChannel`
//! (broadcast channel or supergroup).

use std::future::Future;

use grammers_client::{peer::Peer, tl};
use napas_core::model::{EntityId, UnifiedChannel};

use super::{TelegramClient, links::cache, peer_ref};
use crate::{Result, TelegramError, convert::peer_channel};

/// A chat to be created.
#[derive(Clone, Debug)]
pub enum NewChat {
    Group { title: String, members: Vec<EntityId> },
    /// `supergroup` makes a group where everyone writes instead of a broadcast channel.
    Channel { title: String, about: String, supergroup: bool },
}

impl NewChat {
    /// The limits Telegram Desktop enforces; the message is for the user.
    pub fn validate(&self) -> std::result::Result<(), &'static str> {
        let (Self::Group { title, .. } | Self::Channel { title, .. }) = self;
        let length = title.trim().chars().count();
        if length == 0 {
            return Err("Введите название");
        }
        if length > 128 {
            return Err("Название длиннее 128 символов");
        }
        match self {
            Self::Group { members, .. } if members.is_empty() => Err("Выберите хотя бы одного участника"),
            Self::Channel { about, .. } if about.trim().chars().count() > 255 => Err("Описание длиннее 255 символов"),
            _ => Ok(()),
        }
    }
}

impl TelegramClient {
    /// Creates the chat. The number is how many people Telegram did not let in
    /// (their privacy settings).
    pub fn create_chat(&self, new: NewChat) -> impl Future<Output = Result<(UnifiedChannel, usize)>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        async move {
            let (updates, missing) = match new {
                NewChat::Group { title, members } => {
                    let mut users = Vec::with_capacity(members.len());
                    for member in &members {
                        users.push(peer_ref(&session, member).await?.into());
                    }
                    let tl::enums::messages::InvitedUsers::Users(invited) = client
                        .invoke(&tl::functions::messages::CreateChat {
                            users,
                            title: title.trim().to_owned(),
                            ttl_period: None,
                        })
                        .await?;
                    (invited.updates, invited.missing_invitees.len())
                }
                NewChat::Channel { title, about, supergroup } => {
                    let updates = client
                        .invoke(&tl::functions::channels::CreateChannel {
                            broadcast: !supergroup,
                            megagroup: supergroup,
                            for_import: false,
                            forum: false,
                            title: title.trim().to_owned(),
                            about: about.trim().to_owned(),
                            geo_point: None,
                            address: None,
                            ttl_period: None,
                        })
                        .await?;
                    (updates, 0)
                }
            };
            let chats = match updates {
                tl::enums::Updates::Updates(updates) => updates.chats,
                tl::enums::Updates::Combined(updates) => updates.chats,
                _ => Vec::new(),
            };
            let chat = chats.into_iter().next().ok_or(TelegramError::ChatUnavailable)?;
            let peer = Peer::from_raw(&client, chat);
            // Later requests need the access hash.
            cache(&session, &peer).await;
            Ok((peer_channel(&peer, None), missing))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_chat_needs_a_title_of_up_to_128_characters() {
        let channel = |title: &str| NewChat::Channel { title: title.into(), about: String::new(), supergroup: false };
        assert!(channel("  ").validate().is_err());
        assert!(channel(&"я".repeat(128)).validate().is_ok());
        assert!(channel(&"я".repeat(129)).validate().is_err());
        assert!(NewChat::Group { title: "Друзья".into(), members: Vec::new() }.validate().is_err());
    }
}

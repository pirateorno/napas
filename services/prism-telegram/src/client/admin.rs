//! Basic moderation of groups: removing, muting and promoting members.

use prism_core::model::EntityId;

use super::{TelegramClient, peer_ref};
use crate::{Result, TelegramError, convert::parse_dialog};

/// What an admin does to a member of a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moderation {
    /// Removes the member; they may join again.
    Kick,
    /// Takes away sending messages and media.
    Mute,
    /// Lifts every restriction.
    Unrestrict,
    /// Makes the member an admin who can delete messages, ban, invite and pin.
    Promote,
    /// Takes the member's admin rights away.
    Demote,
}

impl Moderation {
    /// What the status line says once Telegram accepted it.
    pub fn done(self) -> &'static str {
        match self {
            Self::Kick => "Участник исключён",
            Self::Mute => "Участнику запрещено писать",
            Self::Unrestrict => "Ограничения сняты",
            Self::Promote => "Участник назначен администратором",
            Self::Demote => "Права администратора сняты",
        }
    }
}

impl TelegramClient {
    /// Applies `action` to `member` of the group `chat`. A topic acts on its forum.
    pub fn moderate(
        &self,
        chat: &EntityId,
        member: &EntityId,
        action: Moderation,
    ) -> impl Future<Output = Result<()>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let own = self.account.id();
        let chat = chat.clone();
        let member = member.clone();
        async move {
            let chat = peer_ref(&session, &chat).await?;
            parse_dialog(&crate::convert::peer_id(chat.id))?;
            let user = peer_ref(&session, &member).await?;
            if user.id == own {
                return Err(TelegramError::UnknownPeer);
            }
            match action {
                Moderation::Kick => client.kick_participant(chat, user).await?,
                Moderation::Mute => {
                    client
                        .set_banned_rights(chat, user)
                        .send_messages(false)
                        .send_media(false)
                        .send_stickers(false)
                        .send_gifs(false)
                        .send_polls(false)
                        .await?
                }
                Moderation::Unrestrict => client.set_banned_rights(chat, user).await?,
                Moderation::Promote => {
                    client
                        .set_admin_rights(chat, user)
                        .delete_messages(true)
                        .ban_users(true)
                        .invite_users(true)
                        .pin_messages(true)
                        .await?
                }
                Moderation::Demote => client.set_admin_rights(chat, user).await?,
            }
            Ok(())
        }
    }
}

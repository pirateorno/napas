//! The account's contacts (`contacts.getContacts`, `addContact`,
//! `deleteContacts`) and its active sessions (`account.getAuthorizations`,
//! `resetAuthorization`).

use std::future::Future;

use grammers_client::{peer::Peer, peer::User, tl};
use napas_core::model::{EntityId, UnifiedChannel};

use super::{TelegramClient, links::cache, peer_ref};
use crate::{Result, UserPresence, convert::peer_channel};

/// A contact: its private chat, opened like any dialog, and when it was seen.
#[derive(Clone, Debug)]
pub struct Contact {
    pub channel: UnifiedChannel,
    pub first_name: String,
    pub last_name: String,
    /// With a plus; `None` when Telegram does not show it.
    pub phone: Option<String>,
    pub presence: UserPresence,
}

/// A logged-in device of the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountSession {
    /// What `resetAuthorization` ends it by; 0 is the current one.
    pub hash: i64,
    pub current: bool,
    pub device: String,
    pub app: String,
    pub place: String,
    /// Unix seconds.
    pub active_at: i64,
}

impl TelegramClient {
    /// The contact list, sorted by name.
    pub fn contacts(&self) -> impl Future<Output = Result<Vec<Contact>>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        async move {
            let tl::enums::contacts::Contacts::Contacts(found) = client
                .invoke(&tl::functions::contacts::GetContacts { hash: 0 })
                .await?
            else {
                return Ok(Vec::new());
            };
            let mut contacts = Vec::new();
            for user in found.users {
                let user = User::from_raw(&client, user);
                if user.is_self() || user.deleted() {
                    continue;
                }
                let presence = UserPresence::from(user.status());
                let first_name = user.first_name().unwrap_or_default().to_owned();
                let last_name = user.last_name().unwrap_or_default().to_owned();
                let phone = user.phone().filter(|phone| !phone.is_empty()).map(|phone| format!("+{phone}"));
                let peer = Peer::User(user);
                // Opening the chat needs the access hash.
                cache(&session, &peer).await;
                contacts.push(Contact {
                    presence,
                    first_name,
                    last_name,
                    phone,
                    channel: peer_channel(&peer, None),
                });
            }
            contacts.sort_by_cached_key(|contact| contact.channel.name.to_lowercase());
            Ok(contacts)
        }
    }

    /// Adds a person to the contacts under `name`, or removes them.
    pub fn set_contact(&self, user: &EntityId, name: String, add: bool) -> impl Future<Output = Result<()>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let user = user.clone();
        async move {
            let id: tl::enums::InputUser = peer_ref(&session, &user).await?.into();
            if add {
                client
                    .invoke(&tl::functions::contacts::AddContact {
                        add_phone_privacy_exception: false,
                        id,
                        first_name: name,
                        last_name: String::new(),
                        phone: String::new(),
                        note: None,
                    })
                    .await?;
            } else {
                client
                    .invoke(&tl::functions::contacts::DeleteContacts { id: vec![id] })
                    .await?;
            }
            Ok(())
        }
    }

    /// The account's sessions, the current first, then the latest active.
    pub fn sessions(&self) -> impl Future<Output = Result<Vec<AccountSession>>> + use<> {
        let client = self.client.clone();
        async move {
            let tl::enums::account::Authorizations::Authorizations(list) =
                client.invoke(&tl::functions::account::GetAuthorizations {}).await?;
            let mut sessions: Vec<_> = list
                .authorizations
                .into_iter()
                .map(|tl::enums::Authorization::Authorization(auth)| account_session(auth))
                .collect();
            sessions.sort_by_key(|session| (!session.current, -session.active_at));
            Ok(sessions)
        }
    }

    /// Logs a device out of the account.
    pub fn end_session(&self, hash: i64) -> impl Future<Output = Result<()>> + use<> {
        let client = self.client.clone();
        async move {
            client.invoke(&tl::functions::account::ResetAuthorization { hash }).await?;
            Ok(())
        }
    }
}

fn joined(parts: &[&str], separator: &str) -> String {
    parts
        .iter()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(separator)
}

fn account_session(auth: tl::types::Authorization) -> AccountSession {
    AccountSession {
        hash: auth.hash,
        current: auth.current,
        device: joined(&[&auth.device_model, &joined(&[&auth.platform, &auth.system_version], " ")], " · "),
        app: joined(&[&auth.app_name, &auth.app_version], " "),
        place: joined(&[&auth.region, &auth.country, &auth.ip], " · "),
        active_at: i64::from(auth.date_active),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_skips_empty_parts() {
        let session = account_session(tl::types::Authorization {
            current: false,
            official_app: true,
            password_pending: false,
            encrypted_requests_disabled: false,
            call_requests_disabled: false,
            unconfirmed: false,
            hash: 42,
            device_model: "Pixel 8".into(),
            platform: "Android".into(),
            system_version: " ".into(),
            api_id: 6,
            app_name: "Telegram Android".into(),
            app_version: "11.2".into(),
            date_created: 1,
            date_active: 1_700_000_000,
            ip: "203.0.113.7".into(),
            country: "Germany".into(),
            region: "".into(),
        });
        assert_eq!(session.device, "Pixel 8 · Android");
        assert_eq!(session.app, "Telegram Android 11.2");
        assert_eq!(session.place, "Germany · 203.0.113.7");
        assert_eq!((session.hash, session.active_at), (42, 1_700_000_000));
    }
}

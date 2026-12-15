//! Global search for public chats by name, like the chat list search of
//! Telegram Desktop (`contacts.search`). Results open through their t.me
//! username, so chats the account never joined need no session state yet.

use grammers_client::tl;

use super::TelegramClient;
use crate::Result;

/// A public chat or person found outside the account's dialogs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlobalPeer {
    pub title: String,
    pub username: String,
}

/// Telegram returns at most this many matches; the list shows a glance.
const LIMIT: i32 = 20;

impl TelegramClient {
    pub fn search_global(
        &self,
        query: &str,
    ) -> impl Future<Output = Result<Vec<GlobalPeer>>> + use<> {
        let client = self.client.clone();
        let q = query.trim().to_owned();
        async move {
            // Telegram rejects queries shorter than its minimum with QUERY_TOO_SHORT.
            if q.chars().count() < 3 {
                return Ok(Vec::new());
            }
            let tl::enums::contacts::Found::Found(found) = client
                .invoke(&tl::functions::contacts::Search {
                    broadcasts: false,
                    bots: false,
                    q,
                    limit: LIMIT,
                })
                .await?;
            Ok(global_peers(&found))
        }
    }
}

fn active_username(
    username: &Option<String>,
    usernames: &Option<Vec<tl::enums::Username>>,
) -> Option<String> {
    username.clone().or_else(|| {
        usernames.as_ref().and_then(|names| {
            names.iter().find_map(|tl::enums::Username::Username(name)| {
                name.active.then(|| name.username.clone())
            })
        })
    })
}

/// Only the global results (`results`), not `my_results`, which are chats the
/// account already has and the local filter shows.
fn global_peers(found: &tl::types::contacts::Found) -> Vec<GlobalPeer> {
    found
        .results
        .iter()
        .filter_map(|peer| match peer {
            tl::enums::Peer::Channel(peer) => found.chats.iter().find_map(|chat| match chat {
                tl::enums::Chat::Channel(chat) if chat.id == peer.channel_id => {
                    Some(GlobalPeer {
                        title: chat.title.clone(),
                        username: active_username(&chat.username, &chat.usernames)?,
                    })
                }
                _ => None,
            }),
            tl::enums::Peer::User(peer) => found.users.iter().find_map(|user| match user {
                tl::enums::User::User(user) if user.id == peer.user_id => Some(GlobalPeer {
                    title: [user.first_name.as_deref(), user.last_name.as_deref()]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" "),
                    username: active_username(&user.username, &user.usernames)?,
                }),
                _ => None,
            }),
            tl::enums::Peer::Chat(_) => None,
        })
        .collect()
}

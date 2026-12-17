//! t.me links and usernames: parsing, resolving them to chats, and joining.
//! Follows tdesktop's `core/local_url_handlers.cpp`: public usernames with an
//! optional post, invite hashes (`+hash`, `joinchat/hash`) and private posts
//! (`c/<channel>/<post>`); other t.me paths stay web links.

use grammers_client::Client;
use grammers_session::types::PeerInfo;
use url::Url;

use super::*;

const HOSTS: [&str; 5] = [
    "t.me",
    "telegram.me",
    "telegram.dog",
    "www.t.me",
    "www.telegram.me",
];

/// t.me paths that are not usernames (stickers, themes, proxies, logins…).
const RESERVED: [&str; 20] = [
    "addemoji",
    "addlist",
    "addstickers",
    "addtheme",
    "auth",
    "bg",
    "boost",
    "confirmphone",
    "contact",
    "giftcode",
    "invoice",
    "iv",
    "login",
    "m",
    "nft",
    "proxy",
    "setlanguage",
    "share",
    "socks",
    "stars_topup",
];

/// A link Prism opens itself instead of the browser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TelegramLink {
    /// `t.me/name` or `t.me/name/123`.
    Username { name: String, post: Option<i32> },
    /// `t.me/+hash` or `t.me/joinchat/hash`.
    Invite(String),
    /// `t.me/c/<channel>/<post>`: a channel the account is already in.
    Private { channel: i64, post: Option<i32> },
}

/// What a link leads to.
#[derive(Clone, Debug)]
pub enum LinkTarget {
    /// A chat to open. `member` is false for public chats the account has not
    /// joined: they open for reading with a join button.
    Chat {
        channel: UnifiedChannel,
        member: bool,
        message: Option<EntityId>,
    },
    /// An invite to a private chat the account is not in.
    Invite {
        title: String,
        members: i32,
        broadcast: bool,
        /// Admins approve each join.
        request: bool,
    },
    /// A join request was sent and waits for an admin.
    Requested,
}

fn valid_username(name: &str) -> bool {
    (4..=32).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn post(segment: Option<&str>) -> Option<i32> {
    segment
        .and_then(|value| value.parse().ok())
        .filter(|&id| id > 0)
}

impl TelegramLink {
    /// Parses a t.me link or a `tg://resolve` / `tg://join` link.
    pub fn parse(link: &str) -> Option<Self> {
        let url = Url::parse(link.trim()).ok()?;
        if url.scheme() == "tg" {
            let query = |key: &str| {
                url.query_pairs()
                    .find(|(name, _)| name == key)
                    .map(|(_, value)| value.into_owned())
            };
            return match url.host_str()? {
                "resolve" => {
                    let name = query("domain").filter(|name| valid_username(name))?;
                    let post = post(query("post").as_deref());
                    Some(Self::Username { name, post })
                }
                "join" => query("invite")
                    .filter(|hash| !hash.is_empty())
                    .map(Self::Invite),
                _ => None,
            };
        }
        if !matches!(url.scheme(), "http" | "https")
            || !HOSTS.contains(&url.host_str()?.to_ascii_lowercase().as_str())
        {
            return None;
        }
        if let Some(hash) = Client::parse_invite_link(url.as_str()).filter(|hash| !hash.is_empty())
        {
            return Some(Self::Invite(hash));
        }
        let mut segments = url.path_segments()?.filter(|segment| !segment.is_empty());
        let first = segments.next()?;
        if first == "c" {
            let channel = segments.next()?.parse().ok().filter(|&id: &i64| id > 0)?;
            return Some(Self::Private {
                channel,
                post: post(segments.next()),
            });
        }
        // t.me/s/name is the web preview of a channel.
        let name = if first == "s" {
            segments.next()?
        } else {
            first
        };
        if RESERVED.contains(&name.to_ascii_lowercase().as_str()) || !valid_username(name) {
            return None;
        }
        Some(Self::Username {
            name: name.to_owned(),
            post: post(segments.next()),
        })
    }
}

/// The web form of a `tg://` link, so message text can carry it as a link.
pub(crate) fn web_link(link: &str) -> Option<String> {
    match TelegramLink::parse(link)? {
        TelegramLink::Username { name, post } => Some(match post {
            Some(post) => format!("https://t.me/{name}/{post}"),
            None => format!("https://t.me/{name}"),
        }),
        TelegramLink::Invite(hash) => Some(format!("https://t.me/+{hash}")),
        TelegramLink::Private { channel, post } => Some(match post {
            Some(post) => format!("https://t.me/c/{channel}/{post}"),
            None => format!("https://t.me/c/{channel}"),
        }),
    }
}

/// Whether the account has left (or never joined) a chat.
fn left(peer: &Peer) -> bool {
    match peer {
        Peer::User(_) => false,
        Peer::Channel(channel) => channel.raw.left,
        Peer::Group(group) => match &group.raw {
            tl::enums::Chat::Chat(chat) => chat.left,
            tl::enums::Chat::Channel(channel) => channel.left,
            _ => true,
        },
        Peer::Community(community) => community.raw.left,
    }
}

fn chat_target(peer: &Peer, post: Option<i32>) -> LinkTarget {
    LinkTarget::Chat {
        channel: peer_channel(peer, None),
        member: !left(peer),
        message: post.map(|post| message_id(Some(peer.id()), post)),
    }
}

impl TelegramClient {
    /// Resolves a link to the chat or invite it points at.
    pub fn resolve_link(
        &self,
        link: TelegramLink,
    ) -> impl Future<Output = Result<LinkTarget>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        async move { resolve(&client, &session, link).await }
    }

    /// Joins the chat of a link: a public chat by username or a private one by invite.
    pub fn join_link(
        &self,
        link: TelegramLink,
    ) -> impl Future<Output = Result<LinkTarget>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        async move {
            let joined = match &link {
                TelegramLink::Username { name, .. } => {
                    let peer = client
                        .resolve_username(name)
                        .await?
                        .ok_or(TelegramError::UsernameNotFound)?;
                    let peer = peer
                        .to_ref()
                        .await
                        .ok()
                        .flatten()
                        .ok_or(TelegramError::ChatUnavailable)?;
                    client.join_chat(peer).await
                }
                TelegramLink::Invite(hash) => {
                    client
                        .accept_invite_link(&format!("https://t.me/+{hash}"))
                        .await
                }
                TelegramLink::Private { .. } => return Err(TelegramError::ChatUnavailable),
            };
            let peer = match joined {
                Ok(peer) => peer,
                Err(error) if error.is("INVITE_REQUEST_SENT") => return Ok(LinkTarget::Requested),
                // Already in: open it like any other link.
                Err(error) if error.is("USER_ALREADY_PARTICIPANT") => None,
                Err(error) => return Err(invite_error(error)),
            };
            match peer {
                Some(peer) => {
                    // Join results bypass the peer cache, and later requests need the hash.
                    cache(&session, &peer).await;
                    Ok(chat_target(&peer, None))
                }
                None => resolve(&client, &session, link).await,
            }
        }
    }
}

async fn resolve(client: &Client, session: &FileSession, link: TelegramLink) -> Result<LinkTarget> {
    match link {
        TelegramLink::Username { name, post } => {
            let peer = client
                .resolve_username(&name)
                .await?
                .ok_or(TelegramError::UsernameNotFound)?;
            Ok(chat_target(&peer, post))
        }
        TelegramLink::Private { channel, post } => {
            let id = PeerId::channel(channel).ok_or(TelegramError::InvalidId)?;
            let peer = peer_ref(session, &peer_id(id))
                .await
                .map_err(|_| TelegramError::ChatUnavailable)?;
            let peer = client.resolve_peer(peer).await?;
            Ok(chat_target(&peer, post))
        }
        TelegramLink::Invite(hash) => {
            let invite = client
                .invoke(&tl::functions::messages::CheckChatInvite { hash })
                .await
                .map_err(invite_error)?;
            match invite {
                tl::enums::ChatInvite::Already(already) => {
                    cached_chat_target(client, session, already.chat).await
                }
                tl::enums::ChatInvite::Peek(peek) => {
                    cached_chat_target(client, session, peek.chat).await
                }
                tl::enums::ChatInvite::Invite(invite) => Ok(LinkTarget::Invite {
                    title: invite.title,
                    members: invite.participants_count,
                    broadcast: invite.broadcast,
                    request: invite.request_needed,
                }),
            }
        }
    }
}

pub(super) async fn cache(session: &FileSession, peer: &Peer) {
    // The session merges this with what it knows: a min peer keeps a stored hash.
    let _ = session.cache_peer(PeerInfo::from(peer)).await;
}

async fn cached_chat_target(
    client: &Client,
    session: &FileSession,
    chat: tl::enums::Chat,
) -> Result<LinkTarget> {
    let peer = Peer::from_raw(client, chat);
    cache(session, &peer).await;
    Ok(chat_target(&peer, None))
}

fn invite_error(error: InvocationError) -> TelegramError {
    if error.is("INVITE_HASH_EXPIRED")
        || error.is("INVITE_HASH_INVALID")
        || error.is("INVITE_HASH_EMPTY")
    {
        TelegramError::InviteInvalid
    } else if error.is("CHANNELS_TOO_MUCH") {
        TelegramError::TooManyChats
    } else if error.is("CHANNEL_PRIVATE") || error.is("CHANNEL_INVALID") {
        TelegramError::ChatUnavailable
    } else {
        TelegramError::Request(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn username(name: &str, post: Option<i32>) -> Option<TelegramLink> {
        Some(TelegramLink::Username {
            name: name.into(),
            post,
        })
    }

    #[test]
    fn parses_usernames_posts_invites_and_private_posts() {
        assert_eq!(
            TelegramLink::parse("https://t.me/durov"),
            username("durov", None)
        );
        assert_eq!(
            TelegramLink::parse("http://telegram.me/durov/42?single"),
            username("durov", Some(42))
        );
        assert_eq!(
            TelegramLink::parse("https://t.me/s/telegram"),
            username("telegram", None)
        );
        assert_eq!(
            TelegramLink::parse("tg://resolve?domain=durov&post=7"),
            username("durov", Some(7))
        );
        assert_eq!(
            TelegramLink::parse("https://t.me/+AbCd-12_x"),
            Some(TelegramLink::Invite("AbCd-12_x".into()))
        );
        assert_eq!(
            TelegramLink::parse("https://t.me/joinchat/AbCd"),
            Some(TelegramLink::Invite("AbCd".into()))
        );
        assert_eq!(
            TelegramLink::parse("tg://join?invite=AbCd"),
            Some(TelegramLink::Invite("AbCd".into()))
        );
        assert_eq!(
            TelegramLink::parse("https://t.me/c/1234567/89"),
            Some(TelegramLink::Private {
                channel: 1234567,
                post: Some(89)
            })
        );
    }

    #[test]
    fn leaves_other_links_to_the_browser() {
        for link in [
            "https://example.com/durov",
            "https://t.me/addstickers/Animals",
            "https://t.me/share/url?url=x",
            "https://t.me/proxy?server=x",
            "https://t.me/ab",
            "https://t.me/1durov",
            "https://t.me/",
            "ftp://t.me/durov",
            "tg://settings",
        ] {
            assert_eq!(TelegramLink::parse(link), None, "{link}");
        }
    }

    #[test]
    fn tg_links_get_their_web_form() {
        assert_eq!(
            web_link("tg://resolve?domain=durov&post=7").as_deref(),
            Some("https://t.me/durov/7")
        );
        assert_eq!(
            web_link("tg://join?invite=AbCd").as_deref(),
            Some("https://t.me/+AbCd")
        );
        assert_eq!(web_link("tg://settings"), None);
    }
}

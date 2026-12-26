//! Active stories of a person or channel. The author learns of a view only from `read_story`,
//! which ghost mode leaves out.

use super::{video::video_document, *};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Story {
    pub id: i32,
    pub sent_at_ms: i64,
    pub video: bool,
    pub caption: String,
}

/// Someone in the row of stories above the chats.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoryPeer {
    pub channel: EntityId,
    pub name: String,
    pub unseen: bool,
}

async fn by_id(client: &Client, peer: PeerRef, id: Vec<i32>) -> Result<Vec<tl::enums::StoryItem>> {
    let tl::enums::stories::Stories::Stories(found) =
        client.invoke(&tl::functions::stories::GetStoriesById { peer: peer.into(), id }).await?;
    Ok(found.stories)
}

/// A photo or a video; a live broadcast and anything newer is neither.
fn media(mut raw: tl::enums::MessageMedia) -> Option<Media> {
    if let tl::enums::MessageMedia::Document(document) = &mut raw
        && let Some(simple) = document.alt_documents.take().and_then(|all| all.into_iter().next())
    {
        // The main file is HEVC, which Windows plays only with a paid extension; this one is H.264.
        document.document = Some(simple);
    }
    Media::from_raw(raw).filter(|media| match media {
        Media::Photo(_) => true,
        Media::Document(document) => video_document(document),
        _ => false,
    })
}

/// The stories that come with a full profile.
pub(super) async fn active(client: &Client, peer: PeerRef, stories: Option<tl::enums::PeerStories>) -> Vec<Story> {
    let Some(tl::enums::PeerStories::Stories(stories)) = stories else { return Vec::new() };
    let mut items = stories.stories;
    // Some may come as bare ids.
    if items.iter().any(|item| matches!(item, tl::enums::StoryItem::Skipped(_))) {
        let ids = items.iter().map(|item| match item {
            tl::enums::StoryItem::Item(story) => story.id,
            tl::enums::StoryItem::Skipped(story) => story.id,
            tl::enums::StoryItem::Deleted(story) => story.id,
        });
        if let Ok(found) = by_id(client, peer, ids.collect()).await {
            items = found;
        }
    }
    let story = |item| {
        let tl::enums::StoryItem::Item(story) = item else { return None };
        Some(Story {
            id: story.id,
            sent_at_ms: i64::from(story.date) * 1000,
            video: matches!(media(story.media)?, Media::Document(_)),
            caption: story.caption.unwrap_or_default(),
        })
    };
    items.into_iter().filter_map(story).collect()
}

impl TelegramClient {
    /// Everyone with active stories, as Telegram lists them: unseen first, then the newest.
    pub fn story_feed(&self) -> impl Future<Output = Result<Vec<StoryPeer>>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let own = self.account.id();
        async move {
            let mut found = Vec::new();
            let mut state = None;
            // shortcut: five pages of the server's size; load more on scrolling if someone follows that many.
            for _ in 0..5 {
                let request = tl::functions::stories::GetAllStories { next: state.is_some(), hidden: false, state: state.take() };
                let tl::enums::stories::AllStories::Stories(page) = client.invoke(&request).await? else { break };
                let mut names = HashMap::new();
                let users = page.users.into_iter().map(|user| Peer::User(User::from_raw(&client, user)));
                let chats = page.chats.into_iter().map(|chat| Peer::from_raw(&client, chat));
                for peer in users.chain(chats) {
                    links::cache(&session, &peer).await;
                    names.insert(peer.id(), peer.name().unwrap_or_default().to_owned());
                }
                for tl::enums::PeerStories::Stories(stories) in page.peer_stories {
                    let peer = PeerId::from(stories.peer);
                    let last = stories.stories.iter().map(|item| match item {
                        tl::enums::StoryItem::Item(story) => (story.id, story.date),
                        tl::enums::StoryItem::Skipped(story) => (story.id, story.date),
                        tl::enums::StoryItem::Deleted(_) => (0, 0),
                    });
                    let Some((id, date)) = last.max() else { continue };
                    if peer != own && id > 0 {
                        let name = names.get(&peer).cloned().unwrap_or_default();
                        let unseen = id > stories.max_read_id.unwrap_or_default();
                        found.push((date, StoryPeer { channel: peer_id(peer), name, unseen }));
                    }
                }
                if !page.has_more {
                    break;
                }
                state = Some(page.state);
            }
            found.sort_by_key(|(date, peer)| (!peer.unseen, std::cmp::Reverse(*date)));
            Ok(found.into_iter().map(|(_, peer)| peer).collect())
        }
    }

    /// The active stories of one of them and the place of the first unseen one.
    pub fn peer_stories(&self, channel: &EntityId) -> impl Future<Output = Result<(Vec<Story>, usize)>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let channel = channel.clone();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            let tl::enums::stories::PeerStories::Stories(found) =
                client.invoke(&tl::functions::stories::GetPeerStories { peer: peer.into() }).await?;
            let tl::enums::PeerStories::Stories(stories) = &found.stories;
            let read = stories.max_read_id.unwrap_or_default();
            let stories = active(&client, peer, Some(found.stories)).await;
            let at = stories.iter().position(|story| story.id > read).unwrap_or(0);
            Ok((stories, at))
        }
    }

    /// Marks the stories up to this one as seen: the author gets the view.
    pub fn read_story(&self, channel: &EntityId, id: i32) -> impl Future<Output = Result<()>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let channel = channel.clone();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            client.invoke(&tl::functions::stories::ReadStories { peer: peer.into(), max_id: id }).await?;
            Ok(())
        }
    }

    /// The picture or the video of a story.
    pub fn story_bytes(&self, channel: &EntityId, id: i32) -> impl Future<Output = Result<Vec<u8>>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let channel = channel.clone();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            // Asked for again: the file link from the profile may be too old by now.
            let raw = by_id(&client, peer, vec![id]).await?.into_iter().find_map(|item| match item {
                tl::enums::StoryItem::Item(story) if story.id == id => Some(story.media),
                _ => None,
            });
            match raw.and_then(media) {
                Some(file @ Media::Photo(_)) => download_photo_bytes(&client, &file, MAX_PHOTO_BYTES).await,
                Some(file) => download_photo_bytes(&client, &file, MAX_VIDEO_BYTES).await.map_err(|error| match error {
                    TelegramError::PhotoTooLarge => TelegramError::VideoTooLarge,
                    error => error,
                }),
                None => Err(TelegramError::MediaUnavailable),
            }
        }
    }
}

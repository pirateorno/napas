use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GalleryTab {
    Photos,
    Videos,
    Files,
    Audio,
    Links,
    Polls,
    Voice,
    Gifs,
}

impl GalleryTab {
    const ALL: [Self; 8] =
        [Self::Photos, Self::Videos, Self::Files, Self::Audio, Self::Links, Self::Polls, Self::Voice, Self::Gifs];

    fn filter(self) -> tl::enums::MessagesFilter {
        use tl::enums::MessagesFilter::*;
        match self {
            Self::Photos => InputMessagesFilterPhotos,
            Self::Videos => InputMessagesFilterVideo,
            Self::Files => InputMessagesFilterDocument,
            Self::Audio => InputMessagesFilterMusic,
            Self::Links => InputMessagesFilterUrl,
            Self::Polls => InputMessagesFilterPoll,
            Self::Voice => InputMessagesFilterVoice,
            Self::Gifs => InputMessagesFilterGif,
        }
    }
}

/// How many messages of each kind a chat has; empty when Telegram does not say.
pub(super) async fn counts(client: &Client, peer: PeerRef) -> Vec<(GalleryTab, i32)> {
    let request = tl::functions::messages::GetSearchCounters {
        peer: peer.into(),
        saved_peer_id: None,
        top_msg_id: None,
        filters: GalleryTab::ALL.map(GalleryTab::filter).into(),
    };
    let found = client.invoke(&request).await.unwrap_or_default();
    let count = |tab: &GalleryTab| {
        let filter = tab.filter();
        found.iter().find_map(|tl::enums::messages::SearchCounter::Counter(found)| (found.filter == filter).then_some(found.count))
    };
    GalleryTab::ALL.into_iter().filter_map(|tab| Some((tab, count(&tab).filter(|&count| count > 0)?))).collect()
}

pub struct GalleryPage {
    pub rows: Vec<ChatMessage>,
    pub next: Option<i32>,
}

const PAGE: usize = 30;

fn next_cursor(offset: i32, count: usize, last: i32) -> Option<i32> {
    (count == PAGE && last > 0 && (offset == 0 || last < offset)).then_some(last)
}

impl TelegramClient {
    pub fn gallery(
        &self,
        channel: EntityId,
        tab: GalleryTab,
        offset: i32,
    ) -> impl Future<Output = Result<GalleryPage>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let own = self.account.id();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            let mut search = client
                .search_messages(peer)
                .filter(tab.filter())
                .offset_id(offset)
                .limit(PAGE);
            let mut rows = Vec::new();
            let (mut count, mut last) = (0, 0);
            // Advance by server results even if a message cannot be displayed.
            while let Some(message) = search.next().await? {
                count += 1;
                last = message.id();
                if let Some(row) = message_model(&message, own) {
                    rows.push(row);
                }
            }
            Ok(GalleryPage {
                rows,
                next: next_cursor(offset, count, last),
            })
        }
    }
}

#[test]
fn cursor_requires_a_full_page_and_progress() {
    assert_eq!(next_cursor(0, PAGE, 71), Some(71));
    assert_eq!(next_cursor(71, PAGE, 23), Some(23));
    assert_eq!(next_cursor(71, PAGE, 71), None);
    assert_eq!(next_cursor(71, PAGE, 0), None);
    assert_eq!(next_cursor(71, PAGE - 1, 23), None);
}

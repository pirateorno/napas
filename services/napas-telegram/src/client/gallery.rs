use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GalleryTab {
    Media,
    Files,
    Links,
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
        use tl::enums::MessagesFilter::*;
        let client = self.client.clone();
        let session = self.session.clone();
        let own = self.account.id();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            let filter = match tab {
                GalleryTab::Media => InputMessagesFilterPhotoVideo,
                GalleryTab::Files => InputMessagesFilterDocument,
                GalleryTab::Links => InputMessagesFilterUrl,
            };
            let mut search = client
                .search_messages(peer)
                .filter(filter)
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

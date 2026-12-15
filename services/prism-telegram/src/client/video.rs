use grammers_client::media::Document;

use super::*;

/// Videos played inside Prism are held in memory; larger ones are saved as files.
pub const MAX_VIDEO_BYTES: usize = 64 * 1024 * 1024;

fn video_attribute(document: &Document) -> Option<&tl::types::DocumentAttributeVideo> {
    let Some(tl::enums::Document::Document(raw)) = &document.raw.document else {
        return None;
    };
    raw.attributes.iter().find_map(|attribute| match attribute {
        tl::enums::DocumentAttribute::Video(video) => Some(video),
        _ => None,
    })
}

/// A round video message ("кружок").
pub(crate) fn round_document(document: &Document) -> bool {
    document.raw.round || video_attribute(document).is_some_and(|video| video.round_message)
}

/// A playable video: GIFs and stickers are animations, not videos.
pub(crate) fn video_document(document: &Document) -> bool {
    !document.is_animated()
        && document.mime_type() != Some("image/gif")
        && (document.raw.video
            || round_document(document)
            || video_attribute(document).is_some()
            || document
                .mime_type()
                .is_some_and(|mime| mime.starts_with("video/")))
}

impl TelegramClient {
    /// Downloads a video or round video message for playback.
    pub fn video_bytes(
        &self,
        channel: &EntityId,
        id: &EntityId,
        revealed: Option<i64>,
    ) -> impl Future<Output = Result<Vec<u8>>> + use<> {
        let client = self.client.clone();
        let media = self.downloadable_media(channel, id, revealed);
        async move {
            let media = media.await?;
            match &media {
                Media::Document(document) if video_document(document) => {}
                _ => return Err(TelegramError::MediaUnavailable),
            }
            download_photo_bytes(&client, &media, MAX_VIDEO_BYTES)
                .await
                .map_err(|error| match error {
                    TelegramError::PhotoTooLarge => TelegramError::VideoTooLarge,
                    error => error,
                })
        }
    }
}

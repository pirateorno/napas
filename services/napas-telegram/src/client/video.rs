use grammers_client::media::Document;

use super::*;

/// Videos played inside Napas are held in memory; larger ones are saved as files.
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

impl TelegramClient {
    /// The whole GIF of a message: Telegram keeps it as a silent MP4.
    pub fn gif_bytes(
        &self,
        channel: &EntityId,
        id: &EntityId,
        revealed: Option<i64>,
    ) -> impl Future<Output = Result<Vec<u8>>> + use<> {
        let client = self.client.clone();
        let media = self.downloadable_media(channel, id, revealed);
        async move {
            match media.await? {
                Media::Document(document) if document.is_animated() => {
                    download_photo_bytes(&client, &document, crate::MAX_GIF_BYTES).await
                }
                _ => Err(TelegramError::MediaUnavailable),
            }
        }
    }
}

/// A recorded round video message ready for upload.
pub struct RoundVideo {
    /// H.264 + AAC MP4, square.
    pub mp4: Vec<u8>,
    pub duration: std::time::Duration,
    /// Width and height of the square.
    pub side: i32,
}

impl TelegramClient {
    /// Sends a recorded round video ("кружок"). Round messages carry no caption.
    pub fn send_round(
        &self,
        channel: &EntityId,
        round: RoundVideo,
        reply_to: Option<&EntityId>,
        progress: Arc<super::UploadProgress>,
    ) -> impl Future<Output = Result<ChatMessage>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let channel = channel.clone();
        let own_id = self.account.id();
        let reply_to = reply_to.cloned();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            let reply = crate::convert::reply_target(peer.id, &channel, reply_to.as_ref())?;
            let RoundVideo {
                mp4,
                duration,
                side,
            } = round;
            // The container knows the exact length; fall back to what the recorder measured.
            let probed = crate::mp4::probe(&mut std::io::Cursor::new(mp4.as_slice()))
                .filter(|info| !info.duration.is_zero());
            let file = super::upload::upload_bytes(&client, &mp4, "round.mp4", &progress)
                .await
                .map_err(TelegramError::File)?;
            let input = InputMessage::new()
                .reply_to(reply)
                .mime_type("video/mp4")
                .document(file)
                .attribute(grammers_client::media::Attribute::Video {
                    round_message: true,
                    supports_streaming: probed.as_ref().is_some_and(|info| info.streaming),
                    duration: probed.as_ref().map_or(duration, |info| info.duration),
                    w: side,
                    h: side,
                });
            let message = client.send_message(peer, input).await?;
            message_model(&message, own_id)
                .map(|row| crate::convert::in_topic(row, &channel))
                .ok_or(TelegramError::MessageNotFound)
        }
    }
}

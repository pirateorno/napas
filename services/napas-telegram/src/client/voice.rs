use std::time::Duration;

use grammers_client::media::Attribute;

use super::*;

/// Voice notes are small Opus files; this bounds a hostile or broken document.
pub const MAX_VOICE_BYTES: usize = 32 * 1024 * 1024;

/// An encoded voice note ready for upload.
pub struct VoiceNote {
    /// Ogg Opus file contents.
    pub ogg: Vec<u8>,
    pub duration: Duration,
    /// Telegram's packed 5-bit waveform.
    pub waveform: Vec<u8>,
}

pub(crate) fn voice_document(document: &grammers_client::media::Document) -> bool {
    document.raw.voice
        || matches!(
            &document.raw.document,
            Some(tl::enums::Document::Document(raw)) if raw.attributes.iter().any(|attribute| {
                matches!(attribute, tl::enums::DocumentAttribute::Audio(audio) if audio.voice)
            })
        )
}

impl TelegramClient {
    /// Downloads the Ogg Opus file of a voice note.
    pub fn voice_bytes(
        &self,
        channel: &EntityId,
        id: &EntityId,
    ) -> impl Future<Output = Result<Vec<u8>>> + use<> {
        let client = self.client.clone();
        let media = self.downloadable_media(channel, id, None);
        async move {
            let media = media.await?;
            match &media {
                Media::Document(document) if voice_document(document) => {}
                _ => return Err(TelegramError::MediaUnavailable),
            }
            download_photo_bytes(&client, &media, MAX_VOICE_BYTES).await
        }
    }

    /// Sends a recorded voice note with an optional caption and reply.
    pub fn send_voice(
        &self,
        channel: &EntityId,
        voice: VoiceNote,
        caption: String,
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
            let VoiceNote {
                ogg,
                duration,
                waveform,
            } = voice;
            let file = super::upload::upload_bytes(&client, &ogg, "voice.ogg", &progress)
                .await
                .map_err(TelegramError::File)?;
            let input = InputMessage::new()
                .text(caption)
                .reply_to(reply)
                .mime_type("audio/ogg")
                .document(file)
                .attribute(Attribute::Voice {
                    duration,
                    waveform: Some(waveform),
                });
            let message = client.send_message(peer, input).await?;
            message_model(&message, own_id)
                .map(|row| crate::convert::in_topic(row, &channel))
                .ok_or(TelegramError::MessageNotFound)
        }
    }
}

use super::*;
use grammers_client::media::InputMedia;

fn validate_count(count: usize) -> Result<()> {
    if (2..=10).contains(&count) {
        Ok(())
    } else {
        Err(TelegramError::InvalidAlbum)
    }
}

impl TelegramClient {
    pub fn send_album(
        &self,
        row: &ChatMessage,
        files: Vec<(MediaSource, String)>,
        photos: bool,
        progress: Arc<super::UploadProgress>,
    ) -> impl Future<Output = Result<Vec<ChatMessage>>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let channel = row.message.channel.clone();
        let reply = row.reply_to.clone();
        let (caption, entities) = crate::markdown::parse_composer(&row.message.body);
        let own_id = self.account.id();
        async move {
            let count = files.len();
            validate_count(count)?;
            let peer = peer_ref(&session, &channel).await?;
            let reply = crate::convert::reply_target(peer.id, &channel, reply.as_ref())?;
            let mut items = Vec::with_capacity(count);
            for (source, _) in &files {
                let size = super::upload::source_size(source).await;
                progress.add_total(size.map_err(TelegramError::File)?);
            }
            for (source, name) in files {
                let uploaded = super::upload::upload(&client, source, name, &progress)
                    .await
                    .map_err(TelegramError::File)?;
                let mut item = InputMedia::new();
                if items.is_empty() {
                    item = item
                        .caption(caption.as_str())
                        .fmt_entities(entities.iter().cloned())
                        .reply_to(reply);
                }
                items.push(if photos {
                    item.photo(uploaded)
                } else {
                    item.file(uploaded)
                });
            }
            let rows: Vec<_> = client
                .send_album(peer, items)
                .await?
                .into_iter()
                .flatten()
                .filter_map(|m| {
                    message_model(&m, own_id).map(|row| crate::convert::in_topic(row, &channel))
                })
                .collect();
            if rows.len() != count {
                return Err(TelegramError::IncompleteAlbum);
            }
            Ok(rows)
        }
    }
}

#[test]
fn album_limits() {
    for n in [0, 1, 2, 10, 11] {
        assert_eq!(validate_count(n).is_ok(), matches!(n, 2 | 10));
    }
}

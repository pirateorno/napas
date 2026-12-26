use super::*;
use crate::{MAX_STICKER_BYTES, convert::sticker_size};
use grammers_client::media::{Document, Sticker};

pub struct StickerPack {
    pub title: String,
    pub short_name: String,
}

/// A transient reference to a Telegram document. Never included in snapshots.
#[derive(Clone)]
pub struct PackSticker(Arc<PackItem>);
enum PackItem {
    Sticker(Sticker),
    Gif(Document),
}

impl PackSticker {
    fn document(&self) -> &Document {
        match self.0.as_ref() {
            PackItem::Sticker(item) => &item.document,
            PackItem::Gif(doc) => doc,
        }
    }
    pub fn emoji(&self) -> Option<&str> {
        match self.0.as_ref() {
            PackItem::Sticker(s) => Some(s.emoji()),
            PackItem::Gif(_) => None,
        }
    }

    pub fn is_gif(&self) -> bool {
        matches!(self.0.as_ref(), PackItem::Gif(_))
    }
    pub fn id(&self) -> i64 {
        self.document().id()
    }

    pub fn attachment(&self) -> napas_core::model::UnifiedAttachment {
        match self.0.as_ref() {
            PackItem::Sticker(s) => {
                crate::convert::sticker_attachment(s).expect("validated sticker")
            }
            PackItem::Gif(doc) => napas_core::model::UnifiedAttachment {
                id: EntityId {
                    service: napas_core::model::ServiceId("telegram".into()),
                    remote: format!("gif:{}", doc.id()),
                },
                filename: "animation.mp4".into(),
                url: String::new(),
                content_type: doc.mime_type().map(str::to_owned),
                size_bytes: doc.size().unwrap_or_default() as u64,
            },
        }
    }

    pub(crate) fn from_document(document: tl::enums::Document) -> Option<Self> {
        Self::from_media(document, false)
    }
    fn from_media(document: tl::enums::Document, gif: bool) -> Option<Self> {
        let raw = tl::types::MessageMediaDocument {
            nopremium: false,
            spoiler: false,
            video: false,
            round: false,
            voice: false,
            document: Some(document),
            alt_documents: None,
            video_cover: None,
            video_timestamp: None,
            ttl_seconds: None,
        };
        match Media::from_raw(raw.into())? {
            Media::Sticker(s) if !gif => {
                sticker_size(&s)?;
                Some(Self(Arc::new(PackItem::Sticker(s))))
            }
            Media::Document(doc)
                if gif
                    && doc.size().is_some_and(|n| n > 0)
                    && matches!(doc.mime_type(), Some("video/mp4" | "image/gif")) =>
            {
                Some(Self(Arc::new(PackItem::Gif(doc))))
            }
            _ => None,
        }
    }
}

/// A premium emoji is a sticker in all but the attribute that says so.
fn as_sticker(mut document: tl::enums::Document) -> tl::enums::Document {
    if let tl::enums::Document::Document(document) = &mut document {
        for attribute in &mut document.attributes {
            if let tl::enums::DocumentAttribute::CustomEmoji(emoji) = attribute {
                *attribute = tl::types::DocumentAttributeSticker {
                    mask: false,
                    alt: std::mem::take(&mut emoji.alt),
                    stickerset: emoji.stickerset.clone(),
                    mask_coords: None,
                }
                .into();
            }
        }
    }
    document
}

async fn sticker_set(
    client: &Client,
    short_name: String,
) -> Result<tl::types::messages::StickerSet> {
    let result = client
        .invoke(&tl::functions::messages::GetStickerSet {
            stickerset: tl::types::InputStickerSetShortName { short_name }.into(),
            hash: 0,
        })
        .await?;
    let tl::enums::messages::StickerSet::Set(set) = result else {
        return Err(TelegramError::MediaUnavailable);
    };
    Ok(set)
}

impl TelegramClient {
    pub fn installed_stickers(
        &self,
    ) -> impl Future<Output = Result<HashMap<String, Vec<PackSticker>>>> + use<> {
        let packs = self.sticker_packs();
        let client = self.client.clone();
        async move {
            let mut index = HashMap::<String, Vec<PackSticker>>::new();
            for pack in packs.await? {
                let set = match sticker_set(&client, pack.short_name).await {
                    Ok(set) => set,
                    // Keep matches already found without hammering a rate-limited endpoint.
                    Err(_) if !index.is_empty() => break,
                    Err(error) => return Err(error),
                };
                let items: HashMap<_, _> = set
                    .documents
                    .into_iter()
                    .filter_map(PackSticker::from_document)
                    .map(|item| (item.id(), item))
                    .collect();
                // A sticker can match several emoji beyond its display emoji.
                for tl::enums::StickerPack::Pack(group) in set.packs {
                    let matches = index
                        .entry(group.emoticon.replace('\u{fe0f}', ""))
                        .or_default();
                    for id in group.documents {
                        if matches.len() >= 6 {
                            break;
                        }
                        if let Some(item) = items.get(&id)
                            && !matches.iter().any(|s| s.id() == id)
                        {
                            matches.push(item.clone());
                        }
                    }
                }
            }
            Ok(index)
        }
    }

    pub fn suggested_stickers(
        &self,
        emoticon: String,
    ) -> impl Future<Output = Result<Vec<PackSticker>>> + use<> {
        let client = self.client.clone();
        async move {
            let tl::enums::messages::Stickers::Stickers(items) = client
                .invoke(&tl::functions::messages::GetStickers { emoticon, hash: 0 })
                .await?
            else {
                return Err(TelegramError::MediaUnavailable);
            };
            Ok(items
                .stickers
                .into_iter()
                .filter_map(PackSticker::from_document)
                .take(8)
                .collect())
        }
    }

    pub fn saved_gifs(&self) -> impl Future<Output = Result<Vec<PackSticker>>> + use<> {
        let client = self.client.clone();
        async move {
            let tl::enums::messages::SavedGifs::Gifs(items) = client
                .invoke(&tl::functions::messages::GetSavedGifs { hash: 0 })
                .await?
            else {
                return Err(TelegramError::MediaUnavailable);
            };
            Ok(items
                .gifs
                .into_iter()
                .filter_map(|doc| PackSticker::from_media(doc, true))
                .collect())
        }
    }

    pub fn sticker_packs(&self) -> impl Future<Output = Result<Vec<StickerPack>>> + use<> {
        let client = self.client.clone();
        async move {
            let result = client
                .invoke(&tl::functions::messages::GetAllStickers { hash: 0 })
                .await?;
            let tl::enums::messages::AllStickers::Stickers(all) = result else {
                return Err(TelegramError::MediaUnavailable);
            };
            Ok(all
                .sets
                .into_iter()
                .filter_map(|tl::enums::StickerSet::Set(set)| {
                    (!set.archived && !set.masks && !set.emojis && !set.short_name.is_empty())
                        .then_some(StickerPack {
                            title: set.title,
                            short_name: set.short_name,
                        })
                })
                .collect())
        }
    }

    pub fn pack_stickers(
        &self,
        short_name: String,
    ) -> impl Future<Output = Result<Vec<PackSticker>>> + use<> {
        let client = self.client.clone();
        async move {
            let set = sticker_set(&client, short_name).await?;
            Ok(set
                .documents
                .into_iter()
                .filter_map(PackSticker::from_document)
                .collect())
        }
    }

    /// Premium emoji pictures by document id.
    pub fn custom_emoji(
        &self,
        ids: Vec<i64>,
    ) -> impl Future<Output = Result<Vec<(i64, Vec<u8>)>>> + use<> {
        let client = self.client.clone();
        async move {
            let documents = client
                .invoke(&tl::functions::messages::GetCustomEmojiDocuments { document_id: ids })
                .await?;
            let mut pictures = Vec::new();
            for sticker in documents.into_iter().map(as_sticker).filter_map(PackSticker::from_document) {
                if let Ok(bytes) = download_photo_bytes(&client, sticker.document(), MAX_STICKER_BYTES).await {
                    pictures.push((sticker.id(), bytes));
                }
            }
            Ok(pictures)
        }
    }

    pub fn pack_preview(
        &self,
        sticker: PackSticker,
    ) -> impl Future<Output = Result<Vec<u8>>> + use<> {
        let client = self.client.clone();
        async move {
            if sticker.is_gif() {
                return media_thumb(&client, super::Thumbs::from(sticker.document()))
                    .await
                    .ok_or(TelegramError::MediaUnavailable);
            }
            download_photo_bytes(&client, sticker.document(), MAX_STICKER_BYTES).await
        }
    }

    /// The whole GIF of the picker.
    pub fn pack_gif(&self, gif: PackSticker) -> impl Future<Output = Result<Vec<u8>>> + use<> {
        let client = self.client.clone();
        async move { download_photo_bytes(&client, gif.document(), crate::MAX_GIF_BYTES).await }
    }

    /// Telegram's own still picture of a sticker, for one that cannot be drawn.
    pub fn pack_still(&self, sticker: PackSticker) -> impl Future<Output = Result<Vec<u8>>> + use<> {
        let client = self.client.clone();
        async move {
            media_thumb(&client, super::Thumbs::from(sticker.document())).await.ok_or(TelegramError::MediaUnavailable)
        }
    }

    pub fn send_sticker(
        &self,
        row: &ChatMessage,
        sticker: PackSticker,
    ) -> impl Future<Output = Result<ChatMessage>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let own_id = self.account.id();
        let channel = row.message.channel.clone();
        let reply = row.reply_to.clone();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            let reply = crate::convert::reply_target(peer.id, &channel, reply.as_ref())?;
            let input = InputMessage::new()
                .media(sticker.document().to_raw_input_media())
                .reply_to(reply);
            let message = client.send_message(peer, input).await?;
            message_model(&message, own_id)
                .map(|row| crate::convert::in_topic(row, &channel))
                .ok_or(TelegramError::MessageNotFound)
        }
    }
}

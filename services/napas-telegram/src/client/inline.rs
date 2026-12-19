//! Inline bots: `@bot query` in the composer lists the bot's results.

use super::*;

/// One answer of an inline bot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineItem {
    pub id: String,
    pub title: String,
    pub description: String,
    /// A small preview picture, as encoded bytes.
    pub thumb: Option<Vec<u8>>,
}

/// The answer to one inline query; `query_id` is needed to send an item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineResults {
    pub bot: String,
    pub query_id: i64,
    pub items: Vec<InlineItem>,
}

impl TelegramClient {
    pub fn inline_query(
        &self,
        channel: &EntityId,
        bot: String,
        query: String,
    ) -> impl Future<Output = Result<InlineResults>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let channel = channel.clone();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            let bot_peer = client
                .resolve_username(&bot)
                .await?
                .ok_or(TelegramError::UsernameNotFound)?
                .to_ref()
                .await
                .ok()
                .flatten()
                .ok_or(TelegramError::ChatUnavailable)?;
            let tl::enums::messages::BotResults::Results(results) = client
                .invoke(&tl::functions::messages::GetInlineBotResults {
                    bot: bot_peer.into(),
                    peer: peer.into(),
                    geo_point: None,
                    query,
                    offset: String::new(),
                })
                .await?;
            // Picture bots send no titles; name them by kind and number.
            let untitled = |kind: &str, index: usize| {
                let kind = match kind {
                    "photo" => "Картинка",
                    "gif" => "GIF",
                    "video" => "Видео",
                    "sticker" => "Стикер",
                    "audio" | "voice" => "Аудио",
                    other => other,
                };
                format!("{kind} {}", index + 1)
            };
            let raw = results.results.clone();
            let items = results
                .results
                .into_iter()
                .enumerate()
                .map(|(index, result)| match result {
                    tl::enums::BotInlineResult::Result(r) => InlineItem {
                        title: r.title.or(r.url).unwrap_or_else(|| untitled(&r.r#type, index)),
                        description: r.description.unwrap_or_default(),
                        id: r.id,
                        thumb: None,
                    },
                    tl::enums::BotInlineResult::BotInlineMediaResult(r) => InlineItem {
                        title: r.title.unwrap_or_else(|| untitled(&r.r#type, index)),
                        description: r.description.unwrap_or_default(),
                        id: r.id,
                        thumb: None,
                    },
                })
                .collect::<Vec<_>>();
            let mut items = items;
            let proxied = raw.iter().any(|r| matches!(r, tl::enums::BotInlineResult::Result(r) if r.thumb.is_some() || r.content.is_some()));
            let dc = if proxied { web_dc(&client).await } else { None };
            let mut thumbs = tokio::task::JoinSet::new();
            for (index, result) in raw.into_iter().enumerate().take(MAX_THUMBS) {
                let client = client.clone();
                thumbs.spawn(async move { (index, thumb(&client, dc, result).await) });
            }
            while let Some(Ok((index, bytes))) = thumbs.join_next().await {
                items[index].thumb = bytes;
            }
            Ok(InlineResults { bot, query_id: results.query_id, items })
        }
    }

    pub fn send_inline(
        &self,
        channel: &EntityId,
        query_id: i64,
        id: String,
    ) -> impl Future<Output = Result<()>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let channel = channel.clone();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            client
                .invoke(&tl::functions::messages::SendInlineBotResult {
                    silent: false,
                    background: false,
                    clear_draft: true,
                    hide_via: false,
                    peer: peer.into(),
                    // In a topic the result must reply to its root, or it lands in General.
                    reply_to: crate::convert::topic_of(&channel)
                        .filter(|&topic| topic != crate::convert::GENERAL_TOPIC)
                        .map(|topic| {
                            tl::enums::InputReplyTo::Message(tl::types::InputReplyToMessage {
                                reply_to_msg_id: topic,
                                top_msg_id: Some(topic),
                                reply_to_peer_id: None,
                                quote_text: None,
                                quote_rich: None,
                                quote_entities: None,
                                quote_offset: None,
                                monoforum_peer_id: None,
                                todo_item_id: None,
                                poll_option: None,
                            })
                        }),
                    random_id: super::forum::random_id(),
                    query_id,
                    id,
                    schedule_date: None,
                    send_as: None,
                    quick_reply_shortcut: None,
                    allow_paid_stars: None,
                })
                .await?;
            Ok(())
        }
    }
}

const MAX_THUMBS: usize = 8;

/// Downloads a result's preview: a Telegram photo, or a web file proxied by Telegram.
async fn thumb(client: &Client, dc: Option<i32>, result: tl::enums::BotInlineResult) -> Option<Vec<u8>> {
    match result {
        tl::enums::BotInlineResult::BotInlineMediaResult(r) => {
            let photo = grammers_client::media::Photo::from_raw(r.photo?);
            // The largest size under the cap (~320 px "m"), not the blurry 90 px one.
            let sizes: Vec<_> = photo.thumbs().into_iter().filter(|t| t.size() > 0 && !matches!(t.photo_type().as_str(), "i" | "j")).collect();
            let size = sizes.iter().filter(|t| t.size() <= 160 * 1024).max_by_key(|t| t.size())
                .or_else(|| sizes.iter().min_by_key(|t| t.size()))?;
            super::download_photo_bytes(client, size, 256 * 1024).await.ok()
        }
        tl::enums::BotInlineResult::Result(r) => {
            let doc = |d: Option<tl::enums::WebDocument>| match d {
                Some(tl::enums::WebDocument::Document(web)) => Some(web),
                _ => None,
            };
            let dc = dc?;
            // The full picture looks sharp in the tile; the bot's thumb is often 90 px.
            if let Some(full) = doc(r.content).filter(|w| w.mime_type.starts_with("image/") && w.size <= 512 * 1024)
                && let Some(bytes) = web_file(client, dc, full).await
            {
                return Some(bytes);
            }
            web_file(client, dc, doc(r.thumb)?).await
        }
    }
}

/// The web-file DC, authorized for this account; `upload.getWebFile` only works there.
async fn web_dc(client: &Client) -> Option<i32> {
    let tl::enums::Config::Config(config) =
        client.invoke(&tl::functions::help::GetConfig {}).await.ok()?;
    let dc = config.webfile_dc_id;
    if dc != config.this_dc {
        let tl::enums::auth::ExportedAuthorization::Authorization(auth) = client
            .invoke(&tl::functions::auth::ExportAuthorization { dc_id: dc })
            .await
            .ok()?;
        // Fails harmlessly when the DC already knows this account.
        let _ = client
            .invoke_in_dc(dc, &tl::functions::auth::ImportAuthorization { id: auth.id, bytes: auth.bytes })
            .await;
    }
    Some(dc)
}

async fn web_file(client: &Client, dc: i32, web: tl::types::WebDocument) -> Option<Vec<u8>> {
    if web.size > 512 * 1024 {
        return None;
    }
    let location = tl::enums::InputWebFileLocation::Location(tl::types::InputWebFileLocation {
        url: web.url,
        access_hash: web.access_hash,
    });
    let mut bytes = Vec::new();
    loop {
        let tl::enums::upload::WebFile::File(chunk) = client
            .invoke_in_dc(dc, &tl::functions::upload::GetWebFile {
                location: location.clone(),
                offset: bytes.len() as i32,
                limit: 128 * 1024,
            })
            .await
            .ok()?;
        let done = chunk.bytes.len() < 128 * 1024;
        bytes.extend(chunk.bytes);
        if done || bytes.len() > 512 * 1024 {
            break;
        }
    }
    (!bytes.is_empty()).then_some(bytes)
}

/// Splits `@bot query` into the bot's username and the query.
pub fn parse_inline(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix('@')?;
    let (bot, query) = rest.split_once(' ')?;
    // Official inline bots have short names: @gif, @pic, @vid.
    (bot.len() >= 3 && bot.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .then_some((bot, query))
}

#[test]
fn inline_needs_a_bot_name_and_a_space() {
    assert_eq!(parse_inline("@pic банан"), Some(("pic", "банан")));
    assert_eq!(parse_inline("@ab x"), None);
    assert_eq!(parse_inline("@gifbot cats"), Some(("gifbot", "cats")));
    assert_eq!(parse_inline("@gifbot "), Some(("gifbot", "")));
    assert_eq!(parse_inline("@gifbot"), None);
    assert_eq!(parse_inline("hi @gifbot x"), None);
}

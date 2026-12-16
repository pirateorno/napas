//! Inline bots: `@bot query` in the composer lists the bot's results.

use super::*;

/// One answer of an inline bot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineItem {
    pub id: String,
    pub title: String,
    pub description: String,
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
            let items = results
                .results
                .into_iter()
                .enumerate()
                .map(|(index, result)| match result {
                    tl::enums::BotInlineResult::Result(r) => InlineItem {
                        title: r.title.or(r.url).unwrap_or_else(|| untitled(&r.r#type, index)),
                        description: r.description.unwrap_or_default(),
                        id: r.id,
                    },
                    tl::enums::BotInlineResult::BotInlineMediaResult(r) => InlineItem {
                        title: r.title.unwrap_or_else(|| untitled(&r.r#type, index)),
                        description: r.description.unwrap_or_default(),
                        id: r.id,
                    },
                })
                .collect();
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
                    reply_to: None,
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

//! Inline bots: `@bot query` in the composer shows the bot's results above it.

use super::*;

pub(super) const INLINE_SLOTS: [&[LiveId]; 8] = [
    ids!(inline_0), ids!(inline_1), ids!(inline_2), ids!(inline_3),
    ids!(inline_4), ids!(inline_5), ids!(inline_6), ids!(inline_7),
];

const INLINE_TILES: [(&[LiveId], &[LiveId], &[LiveId]); 8] = [
    (ids!(inline_tile_0), ids!(inline_img_0), ids!(inline_pick_0)),
    (ids!(inline_tile_1), ids!(inline_img_1), ids!(inline_pick_1)),
    (ids!(inline_tile_2), ids!(inline_img_2), ids!(inline_pick_2)),
    (ids!(inline_tile_3), ids!(inline_img_3), ids!(inline_pick_3)),
    (ids!(inline_tile_4), ids!(inline_img_4), ids!(inline_pick_4)),
    (ids!(inline_tile_5), ids!(inline_img_5), ids!(inline_pick_5)),
    (ids!(inline_tile_6), ids!(inline_img_6), ids!(inline_pick_6)),
    (ids!(inline_tile_7), ids!(inline_img_7), ids!(inline_pick_7)),
];

/// The query being typed and the bot's last answer to it.
#[derive(Default)]
pub(crate) struct InlineBot {
    revision: u64,
    /// `(bot, query)` waiting for the typing pause.
    pending: Option<(String, String)>,
    asked: Option<(String, String)>,
    /// The chat the query was typed in: results only ever go back there.
    channel: Option<EntityId>,
    results: Option<napas_telegram::InlineResults>,
    thumbs: Vec<Option<Texture>>,
    timer: Timer,
}

impl InlineBot {
    pub(crate) fn is_timer(&self, event: &Event) -> bool {
        self.timer.is_event(event).is_some()
    }
}

impl App {
    /// Called on every draft change: asks the bot after a short pause.
    pub(super) fn inline_draft_changed(&mut self, cx: &mut Cx, text: &str) {
        let wanted = self
            .chat
            .is_telegram()
            .then(|| napas_telegram::parse_inline(text))
            .flatten()
            .map(|(bot, query)| (bot.to_owned(), query.to_owned()));
        let inline = &mut self.chat.inline;
        cx.stop_timer(inline.timer);
        if wanted.is_none() {
            inline.pending = None;
            inline.asked = None;
            inline.thumbs.clear();
            if inline.results.take().is_some() {
                self.render_inline(cx);
            }
            return;
        }
        // Another chat's draft: its bot results must not stay offered here.
        if inline.channel != self.chat.channel {
            inline.asked = None;
            inline.channel = self.chat.channel.clone();
        }
        if wanted == inline.asked {
            inline.pending = None;
            return;
        }
        // Answers to the previous query, shown or still on their way, are not offered for this one.
        inline.asked = None;
        inline.revision += 1;
        inline.thumbs.clear();
        inline.pending = wanted;
        inline.timer = cx.start_timeout(0.35);
        if inline.results.take().is_some() {
            self.render_inline(cx);
        }
    }

    /// The typing pause ended: send the pending query.
    pub(super) fn inline_timer(&mut self, cx: &mut Cx) {
        let Some((bot, query)) = self.chat.inline.pending.take() else { return };
        // The pause ended after a chat switch: that query belongs to the old chat.
        let Some(channel) = self.chat.channel.clone().filter(|channel| self.chat.inline.channel.as_ref() == Some(channel))
        else {
            return;
        };
        self.chat.inline.revision += 1;
        let revision = self.chat.inline.revision;
        if self.chat.send(Request::InlineQuery(revision, channel, bot.clone(), query.clone())) {
            self.chat.inline.asked = Some((bot, query));
        } else {
            self.status(cx, "Не удалось спросить бота");
        }
    }

    pub(super) fn inline_results(
        &mut self,
        cx: &mut Cx,
        revision: u64,
        results: Result<
            (napas_telegram::InlineResults, Vec<Option<makepad_widgets::image_cache::ImageBuffer>>),
            String,
        >,
    ) {
        if revision != self.chat.inline.revision
            || self.chat.inline.asked.is_none()
            || self.chat.inline.channel != self.chat.channel
        {
            return;
        }
        match results {
            Ok((results, thumbs)) => {
                self.chat.inline.thumbs =
                    thumbs.into_iter().map(|t| t.map(|t| t.into_new_texture(cx))).collect();
                self.chat.inline.results = Some(results);
            }
            Err(error) => {
                self.chat.inline.results = None;
                self.status(cx, &format!("Бот не ответил: {error}"));
            }
        }
        self.render_inline(cx);
    }

    /// Results shown as buttons: all of them, or those without a picture next to the grid.
    fn inline_listed(&self) -> Vec<usize> {
        let count = self.chat.inline.results.as_ref().map_or(0, |results| results.items.len());
        let picture = |index: &usize| {
            *index < INLINE_TILES.len() && self.chat.inline.thumbs.get(*index).is_some_and(Option::is_some)
        };
        (0..count).filter(|index| !picture(index)).take(INLINE_SLOTS.len()).collect()
    }

    fn render_inline(&mut self, cx: &mut Cx) {
        let listed = self.inline_listed();
        let results = self.chat.inline.results.as_ref();
        let items = results.map_or(&[][..], |r| r.items.as_slice());
        self.ui.view(cx, ids!(inline_panel)).set_visible(cx, results.is_some());
        self.ui.label(cx, ids!(inline_title)).set_text(
            cx,
            &results.map_or(String::new(), |r| match r.items.len() {
                0 => format!("@{} ничего не нашёл", r.bot),
                _ => format!("@{}", r.bot),
            }),
        );
        // Picture bots get a grid of previews; the rest a list of titles.
        let grid = !items.is_empty() && self.chat.inline.thumbs.iter().any(Option::is_some);
        self.ui.view(cx, ids!(inline_grid)).set_visible(cx, grid);
        for (index, (tile, image, _)) in INLINE_TILES.into_iter().enumerate() {
            let texture = self.chat.inline.thumbs.get(index).cloned().flatten().filter(|_| grid);
            self.ui.view(cx, tile).set_visible(cx, texture.is_some());
            self.ui.image(cx, image).set_texture(cx, texture);
        }
        for (index, slot) in INLINE_SLOTS.into_iter().enumerate() {
            let button = self.ui.button(cx, slot);
            let item = listed.get(index).and_then(|&item| Some((item, items.get(item)?)));
            button.set_visible(cx, item.is_some());
            if let Some((number, item)) = item {
                let text = if item.title.is_empty() && item.description.is_empty() {
                    format!("Вариант {}", number + 1)
                } else if item.description.is_empty() {
                    item.title.clone()
                } else {
                    format!("{} — {}", item.title, item.description)
                };
                button.set_text(cx, &shorten_label(&text, 420));
            }
        }
        self.ui.widget(cx, ids!(chat_footer)).redraw(cx);
    }

    pub(super) fn inline_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let Some(results) = &self.chat.inline.results else { return false };
        let Some(index) = INLINE_SLOTS
            .into_iter()
            .position(|slot| self.ui.button(cx, slot).clicked(actions))
            .and_then(|slot| self.inline_listed().get(slot).copied())
            .or_else(|| {
                INLINE_TILES
                    .into_iter()
                    .position(|(_, _, pick)| self.ui.button(cx, pick).clicked(actions))
            })
        else {
            return false;
        };
        let (Some(item), Some(channel)) = (
            results.items.get(index),
            self.chat.channel.clone().filter(|channel| self.chat.inline.channel.as_ref() == Some(channel)),
        ) else {
            return true;
        };
        let request = Request::SendInline(channel, results.query_id, item.id.clone());
        if self.chat.send(request) {
            self.ui.text_input(cx, ids!(draft)).set_text(cx, "");
            self.inline_draft_changed(cx, "");
            self.status(cx, "Отправляю…");
        }
        true
    }

    pub(super) fn inline_sent(&mut self, cx: &mut Cx, channel: EntityId, result: Result<(), String>) {
        match result {
            // The bot's message is not echoed by updates; reload the chat to show it.
            Ok(()) if self.chat.channel.as_ref() == Some(&channel) => {
                self.status(cx, "");
                self.open_chat(cx, channel, None);
            }
            Ok(()) => {}
            Err(error) => self.status(cx, &format!("Не удалось отправить: {error}")),
        }
    }
}

#[cfg(all(test, windows, feature = "fixture-preview", feature = "telegram"))]
mod tests {
    use super::*;

    fn results(count: usize) -> napas_telegram::InlineResults {
        let item = |n: usize| napas_telegram::InlineItem {
            id: n.to_string(),
            title: String::new(),
            description: String::new(),
            thumb: None,
        };
        napas_telegram::InlineResults { bot: "gif".into(), query_id: 1, items: (0..count).map(item).collect() }
    }

    fn app(cx: &mut Cx) -> (App, std::sync::mpsc::Receiver<Request>) {
        let mut app = crate::test_app(cx);
        let (send, receive) = std::sync::mpsc::sync_channel(8);
        app.chat.outgoing = Some(send);
        app.chat.service = Service::Telegram;
        app.chat.channel =
            Some(EntityId { service: napas_core::model::ServiceId("telegram".into()), remote: "c".into() });
        (app, receive)
    }

    #[test]
    fn a_new_query_drops_the_answers_to_the_old_one() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let (mut app, _requests) = app(&mut cx);
        app.inline_draft_changed(&mut cx, "@gif cat");
        app.inline_timer(&mut cx);
        let asked = app.chat.inline.revision;
        app.inline_results(&mut cx, asked, Ok((results(1), vec![None])));
        assert!(app.chat.inline.results.is_some());
        app.inline_draft_changed(&mut cx, "@gif dog");
        assert!(app.chat.inline.results.is_none(), "cats are not offered for dogs");
        app.inline_results(&mut cx, asked, Ok((results(1), vec![None])));
        assert!(app.chat.inline.results.is_none(), "nor when they arrive late");
    }

    #[test]
    fn items_without_a_picture_stay_available() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let (mut app, _requests) = app(&mut cx);
        let picture = Texture::new(&mut cx);
        app.chat.inline.results = Some(results(3));
        app.chat.inline.thumbs = vec![Some(picture), None, None];
        assert_eq!(app.inline_listed(), [1, 2]);
        app.render_inline(&mut cx);
        assert_eq!(app.ui.button(&cx, ids!(inline_0)).text(), "Вариант 2");
    }
}

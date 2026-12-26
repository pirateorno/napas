//! The row of stories above the chats: folded into a few faces beside the search box, as in
//! Telegram Desktop.

use napas_telegram::StoryPeer;

use super::*;

const FACES: [&[LiveId]; 3] = [ids!(story_face_a), ids!(story_face_b), ids!(story_face_c)];

impl App {
    /// Asks who has stories in `seconds`; asking again only moves the time.
    pub(super) fn reload_stories(&mut self, cx: &mut Cx, seconds: f64) {
        cx.stop_timer(self.chat.story_timer);
        self.chat.story_timer = cx.start_timeout(seconds);
    }

    pub(super) fn story_feed_response(&mut self, cx: &mut Cx, feed: Result<Vec<StoryPeer>, String>) {
        // Telegram pushes only new stories: expired ones leave with the next look.
        self.reload_stories(cx, if feed.is_ok() { 600.0 } else { 10.0 });
        if let Ok(feed) = feed {
            self.chat.story_feed = feed;
            self.render_stories(cx);
        }
    }

    pub(super) fn render_stories(&mut self, cx: &mut Cx) {
        let any = self.chat.is_telegram() && !self.chat.story_feed.is_empty();
        let open = any && self.chat.story_feed_open;
        self.ui.view(cx, ids!(story_faces)).set_visible(cx, any && !open);
        self.ui.button(cx, ids!(story_fold)).set_visible(cx, open);
        self.ui.view(cx, ids!(story_bar)).set_visible(cx, open);
        if open {
            self.ui.portal_list(cx, ids!(story_list)).redraw(cx);
            return;
        }
        for (at, face) in FACES.into_iter().enumerate() {
            let peer = self.chat.story_feed.get(at).filter(|_| any).cloned();
            let widget = self.ui.widget(cx, face);
            widget.set_visible(cx, peer.is_some());
            if let Some(peer) = peer {
                self.chat.fill_story_face(cx, &widget, &peer);
            }
        }
    }

    pub(super) fn draw_stories(&mut self, cx: &mut Cx2d, scope: &mut Scope, list: &mut PortalList) {
        list.set_item_range(cx, 0, self.chat.story_feed.len());
        while let Some(at) = list.next_visible_item(cx) {
            let Some(peer) = self.chat.story_feed.get(at).cloned() else { continue };
            let item = list.item(cx, at, id!(StoryItem));
            let name = item.widget(cx, ids!(story_name));
            set_content(cx, name, &peer.name);
            let face = item.widget(cx, ids!(story_face));
            self.chat.fill_story_face(cx, &face, &peer);
            item.draw_all(cx, scope);
        }
    }

    pub(super) fn story_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.ui.button(cx, ids!(story_unfold)).clicked(actions) || self.ui.button(cx, ids!(story_fold)).clicked(actions) {
            self.chat.story_feed_open = !self.chat.story_feed_open;
            self.render_stories(cx);
            self.ui.redraw(cx);
            return true;
        }
        let picked = self.ui.portal_list(cx, ids!(story_list)).items_with_actions(actions).into_iter()
            .find_map(|(at, item)| item.button(cx, ids!(story_open)).clicked(actions).then_some(at));
        let Some(peer) = picked.and_then(|at| self.chat.story_feed.get(at)) else { return false };
        let channel = peer.channel.clone();
        self.chat.story_peer = Some((channel.clone(), peer.name.clone()));
        self.queue_telegram_action(cx, Request::PeerStories(channel));
        true
    }

    pub(super) fn peer_stories_response(
        &mut self,
        cx: &mut Cx,
        channel: EntityId,
        found: Result<(Vec<napas_telegram::Story>, usize), String>,
    ) {
        // Another one was picked, or a photo opened, while this one loaded.
        let Some((wanted, name)) = self.chat.story_peer.clone().filter(|(wanted, _)| *wanted == channel) else { return };
        if self.chat.lightbox.is_some() {
            return;
        }
        match found {
            Ok((stories, at)) if !stories.is_empty() => self.open_story(cx, (wanted, name), stories, at),
            Ok(_) => {
                self.status(cx, "Историй больше нет");
                self.reload_stories(cx, 1.0);
            }
            Err(error) => self.status(cx, &format!("Не удалось открыть историю: {error}")),
        }
    }
}

impl ChatUi {
    fn fill_story_face(&mut self, cx: &mut Cx, face: &WidgetRef, peer: &StoryPeer) {
        let initial: String = peer.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
        let label = face.widget(cx, ids!(avatar));
        set_content(cx, label, &initial);
        let photo = self.avatar_photo(&peer.channel);
        bind_avatar_photo(cx, face, photo);
        face.as_view().set_uniform(cx, live_id!(seen), &[f32::from(u8::from(!peer.unseen))]);
    }
}

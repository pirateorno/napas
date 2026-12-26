//! The boxes of the composer's "+" menu that send a location (typed or picked on
//! the map) or a contact (own, picked or typed).

use super::*;
#[cfg(all(windows, feature = "link-inspector"))]
use crate::map_view::{MapAction, MapViewWidgetRefExt};
use napas_telegram::SharedMedia;

impl App {
    pub(super) fn share_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if !self.can_compose_telegram() {
            return false;
        }
        let menu_open = self.ui.view(cx, ids!(attach_options)).visible();
        let location = menu_open && self.ui.button(cx, ids!(attach_location)).clicked(actions);
        if location || menu_open && self.ui.button(cx, ids!(attach_contact)).clicked(actions) {
            self.ui.view(cx, ids!(attach_options)).set_visible(cx, false);
            self.clear_share(cx);
            if location {
                #[cfg(all(windows, feature = "link-inspector"))]
                self.open_map();
                self.open_modal(cx, overlays::Modal::Location);
            } else {
                self.open_modal(cx, overlays::Modal::Contact);
                let loading = if self.chat.contacts.is_empty() { "Загружаю контакты…" } else { "" };
                self.contact_note(cx, loading);
                self.queue_telegram_action(cx, Request::Account(crate::chat_worker::AccountRequest::Contacts));
            }
            self.chat.schedule_open = false;
            self.close_stickers(cx);
            self.refresh_chat(cx);
            return true;
        }
        false
    }

    /// Sends and closes the box, but only once the message is really on its way.
    /// The box covers the status line, so it has to say itself what went wrong.
    fn share(&mut self, cx: &mut Cx, media: Result<SharedMedia, &str>) -> Result<(), String> {
        let media = media?;
        let before = self.chat.pending.len();
        self.submit_message(cx, &media.preview(), Some(compose::Special::Shared(media)));
        if self.chat.pending.len() == before {
            return Err(self.ui.label(cx, ids!(status)).text());
        }
        self.clear_share(cx);
        self.refresh_chat(cx);
        Ok(())
    }

    /// The location box.
    pub(super) fn location_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        #[cfg(all(windows, feature = "link-inspector"))]
        if self.map_actions(cx, actions) {
            return true;
        }
        if !self.ui.button(cx, ids!(location_send)).clicked(actions) {
            return false;
        }
        let lat = self.ui.text_input(cx, ids!(location_lat)).text();
        let lon = self.ui.text_input(cx, ids!(location_lon)).text();
        let media = SharedMedia::location(&lat, &lon)
            .ok_or("Широта от −90 до 90, долгота от −180 до 180, например 55.7558 и 37.6173");
        if let Err(reason) = self.share(cx, media) {
            self.location_error(cx, &reason);
        }
        true
    }

    fn location_error(&self, cx: &mut Cx, text: &str) {
        self.ui.label(cx, ids!(location_error)).set_text(cx, text);
    }

    /// Closes either box and forgets what was typed or picked in it.
    pub(super) fn clear_share(&mut self, cx: &mut Cx) {
        if matches!(self.chat.modal, Some(overlays::Modal::Location | overlays::Modal::Contact)) {
            self.chat.modal = None;
            self.render_overlays(cx);
        }
        self.location_error(cx, "");
        #[cfg(all(windows, feature = "link-inspector"))]
        {
            self.chat.map = None;
            self.ui.map_view(cx, ids!(location_map)).clear(cx);
        }
        for id in [
            ids!(location_lat),
            ids!(location_lon),
            ids!(contact_search),
            ids!(contact_phone),
            ids!(contact_first),
            ids!(contact_last),
        ] {
            self.ui.text_input(cx, id).set_text(cx, "");
        }
    }

    pub(super) fn contact_note(&mut self, cx: &mut Cx, text: &str) {
        self.ui.label(cx, ids!(contact_note)).set_text(cx, text);
    }

    /// Places in `contacts` of those the open box lists: all, or the ones the search found.
    pub(super) fn share_contacts(&self, cx: &Cx) -> Vec<usize> {
        if !matches!(self.chat.modal, Some(overlays::Modal::Contact)) {
            return Vec::new();
        }
        let query = self.ui.text_input(cx, ids!(contact_search)).text().trim().to_lowercase();
        let found = |contact: &napas_telegram::Contact| {
            contact.channel.name.to_lowercase().contains(&query)
                || contact.phone.as_ref().is_some_and(|phone| phone.contains(&query))
        };
        (0..self.chat.contacts.len()).filter(|&at| found(&self.chat.contacts[at])).collect()
    }

    /// The contact box. Picking a contact fills the fields: they can still be changed before sending.
    pub(super) fn contact_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let list = self.ui.portal_list(cx, ids!(share_contacts));
        if self.ui.text_input(cx, ids!(contact_search)).changed(actions).is_some() {
            let nobody = !self.chat.contacts.is_empty() && self.share_contacts(cx).is_empty();
            self.contact_note(cx, if nobody { "Никого не найдено" } else { "" });
            list.set_first_id_and_scroll(0, 0.0);
            list.redraw(cx);
            return true;
        }
        for (index, item) in list.items_with_actions(actions) {
            if !item.button(cx, ids!(share_pick)).clicked(actions) {
                continue;
            }
            let shown = self.share_contacts(cx);
            let Some(contact) = shown.get(index).and_then(|&at| self.chat.contacts.get(at)).cloned() else { continue };
            for (id, text) in [
                (ids!(contact_phone), contact.phone.as_deref().unwrap_or_default()),
                (ids!(contact_first), &contact.first_name),
                (ids!(contact_last), &contact.last_name),
            ] {
                self.ui.text_input(cx, id).set_text(cx, text);
            }
            let hidden = contact.phone.is_none();
            self.contact_note(cx, if hidden { "Telegram не показывает этот номер: введите его сами" } else { "" });
            return true;
        }
        let media = if self.ui.button(cx, ids!(contact_send)).clicked(actions) {
            let text = |id| self.ui.text_input(cx, id).text();
            SharedMedia::contact(
                &text(ids!(contact_phone)),
                &text(ids!(contact_first)),
                &text(ids!(contact_last)),
            )
            .ok_or("Нужны номер (5–15 цифр) и имя")
        } else if self.ui.button(cx, ids!(contact_own)).clicked(actions) {
            self.chat
                .own_profile
                .as_ref()
                .and_then(|own| SharedMedia::contact(&own.phone, &own.first_name, &own.last_name))
                .ok_or("Номер своего аккаунта неизвестен")
        } else {
            return false;
        };
        if let Err(reason) = self.share(cx, media) {
            self.contact_note(cx, &reason);
        }
        true
    }

    /// Hides the "+" menu when the composer cannot send.
    pub(super) fn render_share(&mut self, cx: &mut Cx, available: bool) {
        if !available {
            self.ui.view(cx, ids!(attach_options)).set_visible(cx, false);
        }
        let own = self
            .chat
            .own_profile
            .as_ref()
            .is_some_and(|own| !own.phone.trim().is_empty());
        self.ui.button(cx, ids!(contact_own)).set_visible(cx, own);
    }
}

#[cfg(all(windows, feature = "link-inspector"))]
impl App {
    fn open_map(&mut self) {
        let folder = self.persona_directory().join("map");
        let proxy = self.persona_passport().proxy;
        self.chat.map = Some(crate::map_worker::start(folder, proxy, self.chat.map_incoming.sender()));
    }

    fn map_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let map = self.ui.map_view(cx, ids!(location_map));
        for action in actions.filter_widget_actions_cast::<MapAction>(map.widget_uid()) {
            match action {
                MapAction::Picked(latitude, longitude) => {
                    // Six digits are about ten centimetres.
                    for (id, value) in [(ids!(location_lat), latitude), (ids!(location_lon), longitude)] {
                        self.ui.text_input(cx, id).set_text(cx, &format!("{value:.6}"));
                    }
                }
                MapAction::Wanted(tiles) => {
                    self.location_error(cx, "");
                    if let Some(worker) = &self.chat.map {
                        let _ = worker.send(tiles);
                    }
                }
                MapAction::None => {}
            }
        }
        for (button, by) in [(ids!(map_zoom_in), 1.0), (ids!(map_zoom_out), -1.0)] {
            if self.ui.button(cx, button).clicked(actions) {
                map.zoom(cx, by);
                return true;
            }
        }
        if self.ui.button(cx, ids!(map_credit)).clicked(actions) {
            self.open_web_link(cx, "https://www.openstreetmap.org/copyright");
            return true;
        }
        let (lat, lon) = (self.ui.text_input(cx, ids!(location_lat)), self.ui.text_input(cx, ids!(location_lon)));
        if (lat.changed(actions).is_some() || lon.changed(actions).is_some())
            && let Some(SharedMedia::Location { latitude, longitude }) = SharedMedia::location(&lat.text(), &lon.text())
        {
            map.show(cx, latitude, longitude);
        }
        false
    }

    pub(super) fn drain_map(&mut self, cx: &mut Cx) {
        while let Ok(loaded) = self.chat.map_incoming.try_recv() {
            // The box may have closed since.
            if self.chat.map.is_none() {
                continue;
            }
            let map = self.ui.map_view(cx, ids!(location_map));
            match loaded {
                Ok((tile, picture)) => map.set_picture(cx, tile, picture),
                Err(error) => {
                    map.set_failed();
                    self.location_error(cx, &format!("Карта не загрузилась: {error}. Сдвиньте её, чтобы повторить"));
                }
            }
        }
    }
}

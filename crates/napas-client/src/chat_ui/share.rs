//! Sending a typed location or contact from the composer's "+" menu.

use super::*;
use napas_telegram::SharedMedia;

/// Which form is open above the composer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    Location,
    Contact,
}

impl App {
    pub(super) fn share_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if !self.can_compose_telegram() {
            return false;
        }
        let menu_open = self.ui.view(cx, ids!(attach_options)).visible();
        for (item, form) in [
            (ids!(attach_location), Form::Location),
            (ids!(attach_contact), Form::Contact),
        ] {
            if menu_open && self.ui.button(cx, item).clicked(actions) {
                self.ui.view(cx, ids!(attach_options)).set_visible(cx, false);
                self.chat.share = Some(form);
                self.chat.schedule_open = false;
                self.close_stickers(cx);
                self.refresh_chat(cx);
                return true;
            }
        }
        let Some(form) = self.chat.share else {
            return false;
        };
        if self.ui.button(cx, ids!(location_cancel)).clicked(actions)
            || self.ui.button(cx, ids!(contact_cancel)).clicked(actions)
        {
            self.close_share(cx);
            return true;
        }
        let media = if form == Form::Location
            && self.ui.button(cx, ids!(location_send)).clicked(actions)
        {
            let lat = self.ui.text_input(cx, ids!(location_lat)).text();
            let lon = self.ui.text_input(cx, ids!(location_lon)).text();
            SharedMedia::location(&lat, &lon).ok_or(
                "Широта от −90 до 90, долгота от −180 до 180, например 55.7558 и 37.6173",
            )
        } else if form == Form::Contact && self.ui.button(cx, ids!(contact_send)).clicked(actions) {
            let text = |id| self.ui.text_input(cx, id).text();
            SharedMedia::contact(
                &text(ids!(contact_phone)),
                &text(ids!(contact_first)),
                &text(ids!(contact_last)),
            )
            .ok_or("Нужны номер (5–15 цифр) и имя")
        } else if form == Form::Contact && self.ui.button(cx, ids!(contact_own)).clicked(actions) {
            self.chat
                .own_profile
                .as_ref()
                .and_then(|own| SharedMedia::contact(&own.phone, &own.first_name, &own.last_name))
                .ok_or("Номер своего аккаунта неизвестен")
        } else {
            return false;
        };
        match media {
            Ok(media) => {
                // The form stays until the message is really on its way.
                let before = self.chat.pending.len();
                self.submit_message(cx, &media.preview(), Some(compose::Special::Shared(media)));
                if self.chat.pending.len() > before {
                    self.close_share(cx);
                }
            }
            Err(reason) => self.status(cx, reason),
        }
        true
    }

    fn close_share(&mut self, cx: &mut Cx) {
        self.chat.share = None;
        for id in [
            ids!(location_lat),
            ids!(location_lon),
            ids!(contact_phone),
            ids!(contact_first),
            ids!(contact_last),
        ] {
            self.ui.text_input(cx, id).set_text(cx, "");
        }
        self.refresh_chat(cx);
    }

    /// Shows the open form; hides both when the composer cannot send.
    pub(super) fn render_share(&mut self, cx: &mut Cx, available: bool) {
        let form = self.chat.share.filter(|_| available);
        if !available {
            self.ui.view(cx, ids!(attach_options)).set_visible(cx, false);
        }
        self.ui
            .view(cx, ids!(location_bar))
            .set_visible(cx, form == Some(Form::Location));
        self.ui
            .view(cx, ids!(contact_bar))
            .set_visible(cx, form == Some(Form::Contact));
        let own = self
            .chat
            .own_profile
            .as_ref()
            .is_some_and(|own| !own.phone.trim().is_empty());
        self.ui.button(cx, ids!(contact_own)).set_visible(cx, own);
    }
}

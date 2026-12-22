//! The account's contacts and active sessions: two pages of the settings box.

use super::*;
use crate::chat_worker::AccountRequest;

impl App {
    /// Shows the contacts (`true`) or sessions page instead of the settings list.
    fn show_account_list(&mut self, cx: &mut Cx, contacts: bool, status: &str) {
        self.show_account_page(cx, false);
        self.ui.view(cx, ids!(settings_home)).set_visible(cx, false);
        self.ui.view(cx, ids!(settings_contacts_page)).set_visible(cx, contacts);
        self.ui.view(cx, ids!(settings_sessions_page)).set_visible(cx, !contacts);
        self.account_status(cx, status);
        self.render_overlays(cx);
    }

    fn account_status(&self, cx: &mut Cx, text: &str) {
        self.ui.label(cx, ids!(contacts_status)).set_text(cx, text);
        self.ui.label(cx, ids!(sessions_status)).set_text(cx, text);
    }

    pub(super) fn account_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.ui.button(cx, ids!(settings_contacts)).clicked(actions) {
            self.chat.confirm_contact = None;
            if self.queue_telegram_action(cx, Request::Account(AccountRequest::Contacts)) {
                self.show_account_list(cx, true, "Загружаю контакты…");
            }
            return true;
        }
        if self.ui.button(cx, ids!(settings_sessions)).clicked(actions) {
            self.chat.confirm_session = None;
            if self.queue_telegram_action(cx, Request::Account(AccountRequest::Sessions)) {
                self.show_account_list(cx, false, "Загружаю сеансы…");
            }
            return true;
        }
        if self.ui.button(cx, ids!(contacts_back)).clicked(actions)
            || self.ui.button(cx, ids!(sessions_back)).clicked(actions)
        {
            self.show_account_page(cx, false);
            return true;
        }
        let list = self.ui.portal_list(cx, ids!(contact_list));
        for (index, item) in list.items_with_actions(actions) {
            let Some(contact) = self.chat.contacts.get(index) else { continue };
            let (id, name) = (contact.channel.id.clone(), contact.channel.name.clone());
            if item.button(cx, ids!(contact_open)).clicked(actions) {
                if self.chat.snapshot.channels.iter().any(|channel| channel.id == id) {
                    self.close_modal(cx);
                    self.open_chat(cx, id, None);
                } else {
                    let channel = contact.channel.clone();
                    self.queue_telegram_action(cx, Request::Account(AccountRequest::OpenContact(channel)));
                }
                return true;
            }
            if item.button(cx, ids!(contact_delete)).clicked(actions) {
                // The first click asks, the second removes.
                if self.chat.confirm_contact.as_ref() == Some(&id) {
                    self.chat.confirm_contact = None;
                    if self.queue_telegram_action(cx, Request::Account(AccountRequest::SetContact(id, name, false))) {
                        self.account_status(cx, "Удаляю контакт…");
                    }
                } else {
                    self.account_status(cx, &format!("Нажмите ещё раз, чтобы удалить {name}"));
                    self.chat.confirm_contact = Some(id);
                }
                return true;
            }
        }
        let list = self.ui.portal_list(cx, ids!(session_list));
        for (index, item) in list.items_with_actions(actions) {
            let Some(session) = self.chat.sessions.get(index) else { continue };
            if !session.current && item.button(cx, ids!(session_end)).clicked(actions) {
                let hash = session.hash;
                if self.chat.confirm_session == Some(hash) {
                    self.chat.confirm_session = None;
                    if self.queue_telegram_action(cx, Request::Account(AccountRequest::EndSession(hash))) {
                        self.account_status(cx, "Завершаю сеанс…");
                    }
                } else {
                    self.chat.confirm_session = Some(hash);
                    self.account_status(cx, "Нажмите «Точно?», чтобы завершить сеанс");
                }
                list.redraw(cx);
                return true;
            }
        }
        false
    }

    pub(super) fn contacts_response(&mut self, cx: &mut Cx, result: Result<Vec<napas_telegram::Contact>, String>) {
        match result {
            Ok(contacts) => {
                let status = if contacts.is_empty() { "Контактов нет" } else { "" };
                self.chat.contacts = contacts;
                self.account_status(cx, status);
            }
            Err(error) => {
                let text = format!("Контакты не загружены: {error}");
                self.account_status(cx, &text);
                self.ui.label(cx, ids!(new_chat_error)).set_text(cx, &text);
            }
        }
        self.ui.portal_list(cx, ids!(contact_list)).redraw(cx);
        self.ui.portal_list(cx, ids!(new_chat_contacts)).redraw(cx);
    }

    pub(super) fn contact_set_response(&mut self, cx: &mut Cx, user: EntityId, added: bool) {
        if !added {
            self.chat.contacts.retain(|contact| contact.channel.id != user);
            self.ui.portal_list(cx, ids!(contact_list)).redraw(cx);
        }
        self.account_status(cx, if added { "Контакт добавлен" } else { "Контакт удалён" });
        if self.profile_channel().as_ref() == Some(&user) {
            self.chat.profile_contact = Some(added);
            self.render_profile_contact(cx);
        }
    }

    pub(super) fn contact_opened(&mut self, cx: &mut Cx, id: EntityId) {
        if matches!(self.chat.modal, Some(overlays::Modal::Settings | overlays::Modal::NewChat(_))) {
            self.close_modal(cx);
        }
        self.open_chat(cx, id, None);
    }

    pub(super) fn sessions_response(&mut self, cx: &mut Cx, result: Result<Vec<napas_telegram::AccountSession>, String>) {
        match result {
            Ok(sessions) => {
                self.chat.sessions = sessions;
                self.account_status(cx, "");
            }
            Err(error) => self.account_status(cx, &format!("Сеансы не загружены: {error}")),
        }
        self.ui.portal_list(cx, ids!(session_list)).redraw(cx);
    }

    pub(super) fn session_ended(&mut self, cx: &mut Cx, hash: i64) {
        self.chat.sessions.retain(|session| session.hash != hash);
        self.account_status(cx, "Сеанс завершён");
        self.ui.portal_list(cx, ids!(session_list)).redraw(cx);
    }

    /// The «В контакты» button of a person's profile card.
    pub(super) fn render_profile_contact(&self, cx: &mut Cx) {
        let button = self.ui.button(cx, ids!(profile_contact));
        button.set_visible(cx, self.chat.profile_contact.is_some());
        button.set_text(cx, if self.chat.profile_contact == Some(true) { "Из контактов" } else { "В контакты" });
    }

    /// The profile card's add/remove click; the card's name becomes the contact's.
    pub(super) fn toggle_profile_contact(&mut self, cx: &mut Cx, user: EntityId) {
        let Some(added) = self.chat.profile_contact else { return };
        let name = self.ui.label(cx, ids!(profile_name)).text();
        self.queue_telegram_action(cx, Request::Account(AccountRequest::SetContact(user, name, !added)));
    }
}

pub(super) fn contact_text(contact: &napas_telegram::Contact, now: i64) -> String {
    match presence_label(contact.presence, now) {
        Some(presence) => format!("{} · {presence}", contact.channel.name),
        None => contact.channel.name.clone(),
    }
}

pub(super) fn session_text(session: &napas_telegram::AccountSession) -> String {
    let active = if session.current {
        "Этот сеанс".to_owned()
    } else {
        format!("Активен: {}", dialog_time(session.active_at * 1_000))
    };
    [session.device.as_str(), session.app.as_str(), session.place.as_str(), active.as_str()]
        .into_iter()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

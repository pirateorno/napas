//! «Новый…»: the box for writing to someone or making a group or a channel.

use napas_telegram::{NewChat, TelegramLink};

use super::overlays::Modal;
use super::*;
use crate::chat_worker::AccountRequest;

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum Tab {
    #[default]
    Write,
    Group,
    Channel,
}

/// The open box; texts live in the inputs.
#[derive(Default)]
pub(crate) struct NewChatForm {
    tab: Tab,
    /// The group's members.
    pub(super) picked: Vec<EntityId>,
    /// A creation is on its way: a second click must not make a second chat.
    busy: bool,
}

impl App {
    fn new_chat_error(&self, cx: &mut Cx, text: &str) {
        self.ui.label(cx, ids!(new_chat_error)).set_text(cx, text);
    }

    pub(super) fn open_new_chat(&mut self, cx: &mut Cx) {
        for input in [ids!(new_chat_username), ids!(new_chat_title), ids!(new_chat_about)] {
            self.ui.text_input(cx, input).set_text(cx, "");
        }
        self.ui.check_box(cx, ids!(new_chat_supergroup)).set_active(cx, false, Animate::No);
        self.new_chat_error(cx, "");
        self.open_modal(cx, Modal::NewChat(NewChatForm::default()));
        self.queue_telegram_action(cx, Request::Account(AccountRequest::Contacts));
        self.ui.widget(cx, ids!(new_chat_username)).set_key_focus(cx);
    }

    pub(super) fn render_new_chat(&self, cx: &mut Cx) {
        let Some(Modal::NewChat(form)) = &self.chat.modal else { return };
        let tab = form.tab;
        for (id, own) in [
            (ids!(new_chat_write_tab), Tab::Write),
            (ids!(new_chat_group_tab), Tab::Group),
            (ids!(new_chat_channel_tab), Tab::Channel),
        ] {
            set_selected(cx, self.ui.button(cx, id), tab == own, Animate::No);
        }
        self.ui.view(cx, ids!(new_chat_write)).set_visible(cx, tab == Tab::Write);
        self.ui.widget(cx, ids!(new_chat_title)).set_visible(cx, tab != Tab::Write);
        self.ui.view(cx, ids!(new_chat_channel)).set_visible(cx, tab == Tab::Channel);
        self.ui.view(cx, ids!(new_chat_people)).set_visible(cx, tab != Tab::Channel);
        self.ui.button(cx, ids!(new_chat_create)).set_visible(cx, tab != Tab::Write);
        self.ui.portal_list(cx, ids!(new_chat_contacts)).redraw(cx);
    }

    pub(super) fn new_chat_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let Some(Modal::NewChat(form)) = &mut self.chat.modal else { return false };
        for (id, tab) in [
            (ids!(new_chat_write_tab), Tab::Write),
            (ids!(new_chat_group_tab), Tab::Group),
            (ids!(new_chat_channel_tab), Tab::Channel),
        ] {
            if self.ui.button(cx, id).clicked(actions) {
                form.tab = tab;
                self.new_chat_error(cx, "");
                self.render_overlays(cx);
                return true;
            }
        }
        let tab = form.tab;
        let list = self.ui.portal_list(cx, ids!(new_chat_contacts));
        for (index, item) in list.items_with_actions(actions) {
            if !item.button(cx, ids!(new_chat_pick)).clicked(actions) {
                continue;
            }
            let Some(contact) = self.chat.contacts.get(index) else { continue };
            let channel = contact.channel.clone();
            if tab == Tab::Group {
                if let Some(Modal::NewChat(form)) = &mut self.chat.modal {
                    match form.picked.iter().position(|id| id == &channel.id) {
                        Some(at) => {
                            form.picked.remove(at);
                        }
                        None => form.picked.push(channel.id),
                    }
                }
                list.redraw(cx);
            } else if self.chat.snapshot.channels.iter().any(|known| known.id == channel.id) {
                self.close_modal(cx);
                self.open_chat(cx, channel.id, None);
            } else {
                self.queue_telegram_action(cx, Request::Account(AccountRequest::OpenContact(channel)));
            }
            return true;
        }
        if self.ui.button(cx, ids!(new_chat_open)).clicked(actions)
            || self.ui.text_input(cx, ids!(new_chat_username)).returned(actions).is_some()
        {
            let typed = self.ui.text_input(cx, ids!(new_chat_username)).text();
            let name = typed.trim().trim_start_matches('@');
            let url = format!("https://t.me/{name}");
            // The link parser also knows what a username may look like.
            if matches!(TelegramLink::parse(&url), Some(TelegramLink::Username { name: parsed, .. }) if parsed == name) {
                self.close_modal(cx);
                self.follow_link(cx, &url);
            } else {
                self.new_chat_error(cx, "Это не похоже на имя пользователя");
            }
            return true;
        }
        if self.ui.button(cx, ids!(new_chat_create)).clicked(actions) {
            self.create_new_chat(cx);
            return true;
        }
        false
    }

    fn create_new_chat(&mut self, cx: &mut Cx) {
        let Some(Modal::NewChat(form)) = &self.chat.modal else { return };
        if form.busy {
            return;
        }
        let title = self.ui.text_input(cx, ids!(new_chat_title)).text();
        let new = match form.tab {
            Tab::Write => return,
            Tab::Group => NewChat::Group { title, members: form.picked.clone() },
            Tab::Channel => NewChat::Channel {
                title,
                about: self.ui.text_input(cx, ids!(new_chat_about)).text(),
                supergroup: self.ui.check_box(cx, ids!(new_chat_supergroup)).active(cx),
            },
        };
        if let Err(reason) = new.validate() {
            self.new_chat_error(cx, reason);
            return;
        }
        if self.chat.creating_chat {
            self.new_chat_error(cx, "Предыдущий чат ещё создаётся");
            return;
        }
        if !self.chat.send(Request::CreateChat(new)) {
            self.new_chat_error(cx, "Не удалось поставить создание в очередь");
            return;
        }
        if let Some(Modal::NewChat(form)) = &mut self.chat.modal {
            form.busy = true;
            self.chat.creating_chat = true;
        }
        self.new_chat_error(cx, "Создаю…");
    }

    pub(super) fn chat_created(&mut self, cx: &mut Cx, result: Result<(napas_core::model::UnifiedChannel, usize), String>) {
        self.chat.creating_chat = false;
        // The box may have been closed since, and another one opened.
        let own = matches!(&self.chat.modal, Some(Modal::NewChat(form)) if form.busy);
        match result {
            Ok((channel, missing)) => {
                if own {
                    self.close_modal(cx);
                }
                if self.chat.modal.is_none() {
                    self.open_chat(cx, channel.id, None);
                } else {
                    self.status(cx, &format!("Создан чат «{}»", channel.name));
                }
                if missing > 0 {
                    self.status(cx, &format!("Настройки приватности не дали добавить людей: {missing}"));
                }
            }
            Err(error) => {
                let text = format!("Не удалось создать: {error}");
                if let Some(Modal::NewChat(form)) = self.chat.modal.as_mut().filter(|_| own) {
                    form.busy = false;
                    self.new_chat_error(cx, &text);
                } else {
                    self.status(cx, &text);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_chat_box_shows_its_tabs_and_explains_bad_input() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        app.chat.service = Service::Telegram;
        app.open_new_chat(&mut cx);
        assert!(app.ui.view(&cx, ids!(new_chat_page)).visible());
        assert!(app.ui.view(&cx, ids!(new_chat_write)).visible());
        assert!(!app.ui.view(&cx, ids!(new_chat_channel)).visible());

        let Some(Modal::NewChat(form)) = &mut app.chat.modal else { panic!("no box") };
        form.tab = Tab::Channel;
        app.render_overlays(&mut cx);
        assert!(app.ui.view(&cx, ids!(new_chat_channel)).visible());
        assert!(!app.ui.view(&cx, ids!(new_chat_people)).visible());
        app.create_new_chat(&mut cx);
        assert_eq!(app.ui.label(&cx, ids!(new_chat_error)).text(), "Введите название");

        app.chat_created(&mut cx, Err("чужой ответ".into()));
        assert_eq!(app.ui.label(&cx, ids!(new_chat_error)).text(), "Введите название", "another box's answer");

        let Some(Modal::NewChat(form)) = &mut app.chat.modal else { panic!("no box") };
        form.busy = true;
        app.chat_created(&mut cx, Err("нет сети".into()));
        assert_eq!(app.ui.label(&cx, ids!(new_chat_error)).text(), "Не удалось создать: нет сети");
    }
}

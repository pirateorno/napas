//! «Переслать»: the box that picks one or several chats and an optional comment.

use super::overlays::Modal;
use super::*;

pub(crate) struct ForwardPicker {
    pub(super) source: EntityId,
    pub(super) messages: Vec<EntityId>,
    /// Every writable dialog; `dialogs` is the part matching the search.
    all: Vec<(EntityId, String)>,
    dialogs: Vec<(EntityId, String)>,
    /// In the order they were clicked; only the send button forwards.
    picked: Vec<EntityId>,
}

impl ForwardPicker {
    fn search(&mut self, query: &str) {
        let query = query.trim().to_lowercase();
        self.dialogs = self.all.iter().filter(|(_, name)| name.to_lowercase().contains(&query)).cloned().collect();
    }

    fn toggle(&mut self, index: usize) {
        let Some((id, _)) = self.dialogs.get(index) else { return };
        if let Some(at) = self.picked.iter().position(|picked| picked == id) {
            self.picked.remove(at);
        } else {
            self.picked.push(id.clone());
        }
    }
}

impl App {
    fn forward_picker(&mut self) -> Option<&mut ForwardPicker> {
        match &mut self.chat.modal {
            Some(Modal::Forward(picker)) => Some(picker),
            _ => None,
        }
    }

    pub(super) fn open_forward_picker(&mut self, cx: &mut Cx, source: EntityId, messages: Vec<EntityId>) {
        let dialogs: Vec<_> = self
            .chat
            .snapshot
            .channels
            .iter()
            .filter(|channel| channel.id.service == source.service && self.chat.can_write(channel))
            .map(|channel| (channel.id.clone(), channel.name.clone()))
            .collect();
        if dialogs.is_empty() {
            self.status(cx, "Нет доступных чатов для пересылки");
            return;
        }
        self.close_edit_history(cx);
        let quote = match messages.as_slice() {
            [id] => self.chat.rows.iter().find(|row| &row.message.id == id).map(|row| preview(&row.message.body)),
            _ => Some(format!("Сообщений: {}", messages.len())),
        };
        let quote = quote.filter(|text| !text.trim().is_empty()).unwrap_or_else(|| "Вложение".into());
        self.ui.label(cx, ids!(forward_quote)).set_text(cx, &quote);
        for id in [ids!(forward_search), ids!(forward_comment)] {
            self.ui.text_input(cx, id).set_text(cx, "");
        }
        self.ui.check_box(cx, ids!(forward_drop_author)).set_active(cx, false, Animate::No);
        self.ui.portal_list(cx, ids!(forward_dialogs)).set_first_id_and_scroll(0, 0.0);
        let picker = ForwardPicker { source, messages, all: dialogs.clone(), dialogs, picked: Vec::new() };
        self.open_modal(cx, Modal::Forward(picker));
    }

    /// The end of a forward. What was not delivered stays at hand: the box opens again with the
    /// same chats and comment, and a comment that alone failed goes to that chat's draft.
    pub(super) fn forwarded(&mut self, cx: &mut Cx, outcome: crate::chat_worker::Forwarded) {
        if !outcome.comment.is_empty() {
            for channel in &outcome.uncommented {
                self.return_text(cx, channel, &outcome.comment);
            }
        }
        if !outcome.failed.is_empty() && self.chat.modal.is_none() {
            self.open_forward_picker(cx, outcome.from, outcome.messages);
        } else if let Some(channel) = outcome.failed.first().filter(|_| !outcome.comment.is_empty()) {
            self.return_text(cx, channel, &outcome.comment);
            self.status(cx, &outcome.status);
            return;
        } else {
            self.status(cx, &outcome.status);
            return;
        }
        if let Some(picker) = self.forward_picker() {
            picker.picked = outcome.failed;
            self.ui.text_input(cx, ids!(forward_comment)).set_text(cx, &outcome.comment);
            self.ui.check_box(cx, ids!(forward_drop_author)).set_active(cx, outcome.drop_author, Animate::No);
            self.render_overlays(cx);
        }
        self.status(cx, &outcome.status);
    }

    pub(super) fn close_forward_picker(&mut self, cx: &mut Cx) {
        if matches!(self.chat.modal, Some(Modal::Forward(_))) {
            self.close_modal(cx);
        }
    }

    pub(super) fn render_forward(&self, cx: &mut Cx, picker: &ForwardPicker) {
        let send = self.ui.button(cx, ids!(forward_send));
        let count = picker.picked.len();
        send.set_text(cx, &if count > 1 { format!("Отправить · {count}") } else { "Отправить".into() });
        send.set_enabled(cx, count > 0);
    }

    pub(super) fn forward_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.forward_picker().is_none() {
            return false;
        }
        let list = self.ui.portal_list(cx, ids!(forward_dialogs));
        if let Some(query) = self.ui.text_input(cx, ids!(forward_search)).changed(actions) {
            if let Some(picker) = self.forward_picker() {
                picker.search(&query);
            }
            list.set_first_id_and_scroll(0, 0.0);
            self.render_overlays(cx);
            return true;
        }
        for (index, item) in list.items_with_actions(actions) {
            if item.button(cx, ids!(forward_to)).clicked(actions) {
                if let Some(picker) = self.forward_picker() {
                    picker.toggle(index);
                }
                self.render_overlays(cx);
                return true;
            }
        }
        let comment = self.ui.text_input(cx, ids!(forward_comment));
        if !self.ui.button(cx, ids!(forward_send)).clicked(actions) && comment.returned(actions).is_none() {
            return false;
        }
        let comment = comment.text().trim().to_owned();
        let limit = self.chat.message_limit();
        if comment.chars().count() > limit {
            self.status(cx, &format!("Максимум {limit} символов"));
            return true;
        }
        let drop_author = self.ui.check_box(cx, ids!(forward_drop_author)).active(cx);
        let Some(Modal::Forward(picker)) = &self.chat.modal else { return true };
        if picker.picked.is_empty() {
            return true;
        }
        // Rights may have changed while the box was open.
        let writable = |id: &EntityId| {
            self.chat.snapshot.channels.iter().any(|channel| &channel.id == id && self.chat.can_write(channel))
        };
        if !picker.picked.iter().all(writable) {
            self.status(cx, "Нет прав на отправку в один из выбранных чатов");
            return true;
        }
        let request = Request::Forward {
            from_channel: picker.source.clone(),
            messages: picker.messages.clone(),
            to_channels: picker.picked.clone(),
            comment,
            drop_author,
        };
        if self.queue_telegram_action(cx, request) {
            self.close_forward_picker(cx);
            self.clear_selection(cx);
        }
        true
    }

    /// Draws the chats of the box; returns whether `next` was its list.
    pub(super) fn draw_forward(&mut self, cx: &mut Cx2d, next: &WidgetRef) -> bool {
        let dialogs = self.ui.portal_list(cx, ids!(forward_dialogs));
        let Some(mut list) = dialogs.borrow_mut_if_eq(next) else { return false };
        let Some(Modal::Forward(picker)) = &self.chat.modal else { return true };
        list.set_item_range(cx, 0, picker.dialogs.len());
        while let Some(index) = list.next_visible_item(cx) {
            let Some((id, name)) = picker.dialogs.get(index) else { continue };
            let item = list.item(cx, index, id!(ForwardDialog));
            let target = item.widget(cx, ids!(forward_to));
            set_content(cx, target, name);
            let mark = item.widget(cx, ids!(forward_mark));
            set_visibility(cx, mark, picker.picked.contains(id));
            item.draw_all(cx, &mut Scope::empty());
        }
        true
    }
}

#[cfg(test)]
#[test]
fn search_keeps_the_picked_chats() {
    let id = |n: u64| EntityId { service: napas_core::model::ServiceId("telegram".into()), remote: format!("chat:{n}") };
    let all = vec![(id(1), "Мама".to_owned()), (id(2), "Работа".to_owned())];
    let mut picker =
        ForwardPicker { source: id(1), messages: vec![id(9)], all: all.clone(), dialogs: all.clone(), picked: vec![] };
    picker.toggle(1);
    picker.search(" мам ");
    assert_eq!(picker.dialogs, all[..1]);
    picker.toggle(0);
    assert_eq!(picker.picked, [id(2), id(1)]);
    picker.search("");
    assert_eq!(picker.dialogs, all);
    picker.toggle(1);
    assert_eq!(picker.picked, [id(1)]);
}

#[cfg(all(test, windows, feature = "fixture-preview", feature = "telegram"))]
mod outcome_tests {
    use super::*;
    use crate::chat_worker::Forwarded;

    fn id(remote: &str) -> EntityId {
        EntityId { service: napas_core::model::ServiceId("telegram".into()), remote: remote.into() }
    }

    fn app(cx: &mut Cx) -> App {
        let mut app = crate::test_app(cx);
        app.chat.service = Service::Telegram;
        for name in ["a", "b"] {
            app.chat.snapshot.channels.push(napas_core::model::UnifiedChannel {
                id: id(name),
                guild: None,
                parent: None,
                name: name.into(),
                kind: ChannelKind::Direct,
                participants: vec![],
                position: None,
                topic: None,
            });
        }
        app
    }

    fn outcome(failed: &[&str], uncommented: &[&str]) -> Forwarded {
        Forwarded {
            from: id("source"),
            messages: vec![id("m")],
            comment: "глянь".into(),
            drop_author: true,
            failed: failed.iter().map(|name| id(name)).collect(),
            uncommented: uncommented.iter().map(|name| id(name)).collect(),
            status: "готово".into(),
        }
    }

    #[test]
    fn a_failed_forward_opens_again_with_the_same_choice() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = app(&mut cx);
        app.forwarded(&mut cx, outcome(&["b"], &[]));
        assert_eq!(app.ui.text_input(&cx, ids!(forward_comment)).text(), "глянь");
        assert!(app.ui.check_box(&cx, ids!(forward_drop_author)).active(&cx));
        let picker = app.forward_picker().expect("the box is open");
        assert_eq!(picker.picked, [id("b")], "the chat that got it is not picked again");
        assert_eq!(picker.messages, [id("m")]);
    }

    #[test]
    fn a_comment_that_alone_failed_becomes_a_draft() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = app(&mut cx);
        app.forwarded(&mut cx, outcome(&[], &["a"]));
        assert!(app.chat.modal.is_none(), "the messages arrived, nothing to forward again");
        assert_eq!(app.chat.drafts.get(&id("a")).map(String::as_str), Some("глянь"));
    }
}

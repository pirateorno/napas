//! «Новый опрос»: the box behind the composer's "+" menu.

use napas_telegram::PollDraft;

use super::overlays::Modal;
use super::*;

const ROWS: [&[LiveId]; 10] = [
    ids!(poll_row_0), ids!(poll_row_1), ids!(poll_row_2), ids!(poll_row_3), ids!(poll_row_4),
    ids!(poll_row_5), ids!(poll_row_6), ids!(poll_row_7), ids!(poll_row_8), ids!(poll_row_9),
];

/// The poll being written; option texts live in the inputs.
/// Polls on their way to Telegram, and those it refused, by chat: the form opens with them again.
#[derive(Default)]
pub(crate) struct Polls {
    pending: HashMap<EntityId, PollDraft>,
    refused: HashMap<EntityId, PollDraft>,
}

impl Polls {
    pub(super) fn add(&mut self, id: EntityId, draft: PollDraft) {
        self.pending.insert(id, draft);
    }

    #[cfg(test)]
    pub(super) fn refused(&self, channel: &EntityId) -> bool {
        self.refused.contains_key(channel)
    }

    /// The answer to a sent poll; returns whether it was one and it was refused.
    pub(super) fn settle(&mut self, id: &EntityId, channel: &EntityId, failed: bool) -> bool {
        let Some(draft) = self.pending.remove(id).filter(|_| failed) else { return false };
        self.refused.insert(channel.clone(), draft);
        true
    }
}

pub(crate) struct PollForm {
    channel: EntityId,
    rows: usize,
    /// The quiz's correct option.
    correct: Option<usize>,
}

impl App {
    /// Polls go to groups, channels and Saved Messages, like Telegram Desktop.
    pub(super) fn can_create_poll(&self) -> bool {
        // shortcut: private chats with bots are left out too, until the client knows which peers are bots.
        self.can_compose_telegram()
            && self.chat.channel.as_ref().is_some_and(|id| {
                self.chat.saved_messages_id() == Some(id)
                    || self
                        .chat
                        .snapshot
                        .channels
                        .iter()
                        .any(|channel| &channel.id == id && channel.kind != ChannelKind::Direct)
            })
    }

    pub(super) fn show_poll_button(&self, cx: &mut Cx) {
        self.ui.button(cx, ids!(create_poll)).set_visible(cx, self.can_create_poll());
    }

    fn option_text(&self, cx: &mut Cx, row: usize) -> String {
        self.ui.view(cx, ROWS[row]).text_input(cx, ids!(poll_option)).text()
    }

    fn set_option_text(&self, cx: &mut Cx, row: usize, text: &str) {
        self.ui.view(cx, ROWS[row]).text_input(cx, ids!(poll_option)).set_text(cx, text);
    }

    pub(super) fn poll_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.ui.button(cx, ids!(create_poll)).clicked(actions) && self.can_create_poll() {
            self.ui.view(cx, ids!(attach_options)).set_visible(cx, false);
            let Some(channel) = self.chat.channel.clone() else { return true };
            self.ui.text_input(cx, ids!(poll_question)).set_text(cx, "");
            for row in 0..ROWS.len() {
                self.set_option_text(cx, row, "");
            }
            // Telegram's defaults: anonymous, one answer, not a quiz.
            self.ui.check_box(cx, ids!(poll_anonymous)).set_active(cx, true, Animate::No);
            self.ui.check_box(cx, ids!(poll_multiple)).set_active(cx, false, Animate::No);
            self.ui.check_box(cx, ids!(poll_quiz)).set_active(cx, false, Animate::No);
            self.ui.label(cx, ids!(poll_error)).set_text(cx, "");
            let mut form = PollForm { rows: 2, correct: None, channel };
            if let Some(draft) = self.chat.polls.refused.remove(&form.channel) {
                self.ui.text_input(cx, ids!(poll_question)).set_text(cx, &draft.question);
                for (row, text) in draft.options.iter().enumerate().take(ROWS.len()) {
                    self.set_option_text(cx, row, text);
                }
                self.ui.check_box(cx, ids!(poll_anonymous)).set_active(cx, draft.anonymous, Animate::No);
                self.ui.check_box(cx, ids!(poll_multiple)).set_active(cx, draft.multiple, Animate::No);
                self.ui.check_box(cx, ids!(poll_quiz)).set_active(cx, draft.quiz.is_some(), Animate::No);
                form.rows = draft.options.len().clamp(2, ROWS.len());
                form.correct = draft.quiz;
            }
            self.open_modal(cx, Modal::Poll(form));
            self.ui.widget(cx, ids!(poll_question)).set_key_focus(cx);
            return true;
        }
        let Some(Modal::Poll(form)) = &self.chat.modal else { return false };
        let (rows, correct) = (form.rows, form.correct);
        // A quiz has one right answer, so it cannot take several.
        for (toggle, other) in [(ids!(poll_quiz), ids!(poll_multiple)), (ids!(poll_multiple), ids!(poll_quiz))] {
            if let Some(on) = self.ui.check_box(cx, toggle).changed(actions) {
                if on {
                    self.ui.check_box(cx, other).set_active(cx, false, Animate::No);
                }
                self.render_poll(cx);
                return true;
            }
        }
        if self.ui.button(cx, ids!(poll_add)).clicked(actions) && rows < ROWS.len() {
            self.poll_form(|form| form.rows += 1);
            self.render_poll(cx);
            self.ui.view(cx, ROWS[rows]).widget(cx, ids!(poll_option)).set_key_focus(cx);
            return true;
        }
        for row in 0..rows {
            let view = self.ui.view(cx, ROWS[row]);
            if let Some(on) = view.check_box(cx, ids!(poll_correct)).changed(actions) {
                self.poll_form(|form| form.correct = on.then_some(row));
                self.render_poll(cx);
                return true;
            }
            if view.button(cx, ids!(poll_remove)).clicked(actions) && rows > 2 {
                for next in row + 1..rows {
                    let text = self.option_text(cx, next);
                    self.set_option_text(cx, next - 1, &text);
                }
                self.set_option_text(cx, rows - 1, "");
                self.poll_form(|form| {
                    form.rows -= 1;
                    form.correct = match correct {
                        Some(index) if index == row => None,
                        Some(index) if index > row => Some(index - 1),
                        other => other,
                    };
                });
                self.render_poll(cx);
                return true;
            }
        }
        if self.ui.button(cx, ids!(poll_send)).clicked(actions) {
            self.send_poll(cx);
            return true;
        }
        false
    }

    fn poll_form(&mut self, change: impl FnOnce(&mut PollForm)) {
        if let Some(Modal::Poll(form)) = &mut self.chat.modal {
            change(form);
        }
    }

    pub(super) fn render_poll(&self, cx: &mut Cx) {
        let Some(Modal::Poll(form)) = &self.chat.modal else { return };
        let quiz = self.ui.check_box(cx, ids!(poll_quiz)).active(cx);
        for (row, id) in ROWS.iter().enumerate() {
            let view = self.ui.view(cx, id);
            view.set_visible(cx, row < form.rows);
            let mark = view.check_box(cx, ids!(poll_correct));
            mark.set_visible(cx, quiz);
            mark.set_active(cx, form.correct == Some(row), Animate::No);
            view.button(cx, ids!(poll_remove)).set_visible(cx, form.rows > 2);
        }
        self.ui.button(cx, ids!(poll_add)).set_visible(cx, form.rows < ROWS.len());
        self.ui.label(cx, ids!(poll_hint)).set_visible(cx, quiz);
    }

    fn send_poll(&mut self, cx: &mut Cx) {
        let Some(Modal::Poll(form)) = &self.chat.modal else { return };
        let (channel, rows, correct) = (form.channel.clone(), form.rows, form.correct);
        let quiz = self.ui.check_box(cx, ids!(poll_quiz)).active(cx);
        let draft = PollDraft {
            question: self.ui.text_input(cx, ids!(poll_question)).text(),
            options: (0..rows).map(|row| self.option_text(cx, row)).collect(),
            anonymous: self.ui.check_box(cx, ids!(poll_anonymous)).active(cx),
            multiple: self.ui.check_box(cx, ids!(poll_multiple)).active(cx),
            quiz: quiz.then_some(correct.unwrap_or(usize::MAX)),
        };
        let error = self.ui.label(cx, ids!(poll_error));
        if let Err(reason) = draft.validate() {
            error.set_text(cx, reason);
            return;
        }
        if self.legend_asleep(cx, &channel) {
            error.set_text(cx, &self.ui.label(cx, ids!(status)).text());
            return;
        }
        let Some(author) = self.chat.snapshot.users.first().map(|user| user.id.clone()) else {
            return;
        };
        let time = unix_millis();
        let id = compose::local_message_id(&channel, time);
        let row: ChatMessage = UnifiedMessage {
            id: id.clone(),
            channel: channel.clone(),
            author,
            sent_at_unix_ms: time,
            body: draft.question.trim().to_owned(),
            attachments: Vec::new(),
        }
        .into();
        if !self.chat.send(Request::SendPoll(row.clone(), draft.clone())) {
            error.set_text(cx, "Не удалось поставить опрос в очередь");
            return;
        }
        self.close_modal(cx);
        self.chat.polls.add(id.clone(), draft);
        self.chat.pending.insert(id, row.clone());
        if self.chat.channel.as_ref() == Some(&channel) {
            self.chat.rows.push(row);
            let list = self.ui.portal_list(cx, ids!(chat));
            list.set_tail_range(true);
            list.set_first_id_and_scroll(self.chat.rows.len() - 1, 0.0);
        }
        self.ui.redraw(cx);
    }
}

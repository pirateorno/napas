//! Basic group moderation from a page of the message menu: mute, lift
//! restrictions, promote and remove its author.

use prism_telegram::{Moderation, split_topic};

use super::*;

impl ChatUi {
    /// The group a chat moderates: a forum topic or comment thread acts on
    /// its forum or discussion group.
    fn moderated_group(channel: &EntityId) -> EntityId {
        split_topic(channel).map_or_else(|| channel.clone(), |(group, _)| group)
    }

    /// Whether the account may moderate `author` in `channel`: an admin with
    /// ban rights, acting on another person (channels post anonymously).
    pub(super) fn can_moderate(&self, channel: &EntityId, author: &EntityId) -> bool {
        self.is_telegram()
            && self
                .dialog_state(&Self::moderated_group(channel))
                .can_moderate
            && author.remote.parse::<i64>().is_ok_and(|id| id > 0)
            && !self.owned(author)
    }
}

impl App {
    /// Handles a moderation item of the message menu. Removing asks for a
    /// second click. Returns None when none of them was clicked.
    pub(super) fn moderation_clicked(&mut self, cx: &mut Cx, actions: &Actions) -> Option<bool> {
        let menu = self.chat.message_menu.as_ref()?;
        let (message, cursor, workspace) = (menu.message.clone(), menu.cursor, menu.workspace);
        let clicked = |app: &Self, cx: &mut Cx, id| app.ui.button(cx, id).clicked(actions);
        for (id, members) in [(ids!(menu_members), true), (ids!(menu_back), false)] {
            if clicked(self, cx, id) {
                self.open_message_menu(cx, &message, cursor, workspace, members);
                return Some(true);
            }
        }
        let action = if clicked(self, cx, ids!(menu_mute)) {
            Moderation::Mute
        } else if clicked(self, cx, ids!(menu_unrestrict)) {
            Moderation::Unrestrict
        } else if clicked(self, cx, ids!(menu_promote)) {
            Moderation::Promote
        } else if clicked(self, cx, ids!(menu_kick)) {
            if self.chat.confirm_kick.as_ref() != Some(&message) {
                self.chat.confirm_kick = Some(message);
                self.ui
                    .button(cx, ids!(menu_kick))
                    .set_text(cx, "Нажмите ещё раз");
                self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
                return Some(true);
            }
            Moderation::Kick
        } else {
            return None;
        };
        let row = self
            .chat
            .rows
            .iter()
            .find(|row| row.message.id == message)
            .map(|row| (row.message.channel.clone(), row.message.author.clone()));
        self.dismiss_message_menu(cx);
        if let Some((channel, author)) = row
            && self.chat.can_moderate(&channel, &author)
            && self.queue_telegram_action(
                cx,
                Request::Moderate(ChatUi::moderated_group(&channel), author, action),
            )
        {
            self.status(cx, "Меняю права участника…");
        }
        Some(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prism_core::model::{ServiceId, UnifiedUser};

    #[test]
    fn admins_moderate_other_people_in_groups_and_their_topics() {
        let id = |remote: &str| EntityId {
            service: ServiceId("telegram".into()),
            remote: remote.into(),
        };
        let mut chat = ChatUi {
            service: Service::Telegram,
            ..Default::default()
        };
        chat.snapshot.users.push(UnifiedUser {
            id: id("1"),
            display_name: "Я".into(),
            avatar_url: None,
        });
        let group = id("-1000000000042");
        let topic = id("-1000000000042:topic:7");
        assert!(
            !chat.can_moderate(&group, &id("5")),
            "members are not admins"
        );
        chat.telegram_dialogs.insert(
            group.clone(),
            prism_telegram::DialogState {
                can_moderate: true,
                ..Default::default()
            },
        );
        assert!(chat.can_moderate(&group, &id("5")));
        assert!(chat.can_moderate(&topic, &id("5")));
        assert!(!chat.can_moderate(&group, &id("1")), "not oneself");
        assert!(
            !chat.can_moderate(&group, &id("-1000000000077")),
            "a channel posting in the group is no member"
        );
        assert_eq!(ChatUi::moderated_group(&topic), group);
    }
}

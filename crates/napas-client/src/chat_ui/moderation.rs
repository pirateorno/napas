//! Basic group moderation in a box opened from the message menu: mute,
//! lift restrictions, promote and remove the message's author.

use napas_telegram::split_topic;

use super::*;

impl ChatUi {
    /// The group a chat moderates: a forum topic or comment thread acts on
    /// its forum or discussion group.
    pub(super) fn moderated_group(channel: &EntityId) -> EntityId {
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
    /// "Модерация" in the message menu opens a box for the message's author.
    pub(super) fn moderation_clicked(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if !self.ui.button(cx, ids!(menu_members)).clicked(actions) {
            return false;
        }
        let Some(row) = self.chat.message_menu.as_ref().and_then(|menu| {
            self.chat.rows.iter().find(|row| row.message.id == menu.message)
        }) else {
            return false;
        };
        let (channel, author) = (row.message.channel.clone(), row.message.author.clone());
        if !self.chat.can_moderate(&channel, &author) {
            return false;
        }
        let name = self.chat.user_name(&author).to_owned();
        self.open_modal(
            cx,
            overlays::Modal::Moderation { group: ChatUi::moderated_group(&channel), author, name },
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use napas_core::model::{ServiceId, UnifiedUser};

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
            napas_telegram::DialogState {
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
        let mut row: ChatMessage = UnifiedMessage {
            id: id("message:-1000000000042:13"),
            channel: topic,
            author: id("5"),
            sent_at_unix_ms: 1,
            body: "test".into(),
            attachments: vec![],
        }.into();
        assert!(!chat.can_delete_message(&row), "ban rights alone are insufficient");
        chat.telegram_dialogs.get_mut(&group).unwrap().can_delete_messages = true;
        assert!(chat.can_delete_message(&row));
        row.message.channel = id("5");
        assert!(!chat.can_delete_message(&row));
        row.message.author = id("1");
        assert!(chat.can_delete_message(&row));
    }
}

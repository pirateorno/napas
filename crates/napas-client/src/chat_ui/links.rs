//! t.me links and @usernames opened inside Napas: chats the account is in
//! open directly, public chats open for reading with a join bar, invites ask
//! before joining. The worker resolves and joins; other links go to the browser.

use std::collections::HashMap;

use napas_telegram::{LinkTarget, TelegramLink};

use super::*;

#[derive(Default)]
pub(super) struct LinkUi {
    /// Public chats opened from links that the account has not joined, with their link.
    previews: HashMap<EntityId, String>,
    /// An invite waiting for "Вступить": its link and description.
    invite: Option<(String, String)>,
    /// The link being resolved or joined.
    pending: Option<String>,
    /// The chat that was open when `pending` was asked for.
    from: Option<EntityId>,
}

impl LinkUi {
    pub(super) fn preview(&self, channel: &EntityId) -> bool {
        self.previews.contains_key(channel)
    }
}

fn members(count: i32) -> String {
    let count = count.max(0);
    let word = match (count % 10, count % 100) {
        (1, 11) | (2..=4, 12..=14) | (0 | 5..=9, _) => "участников",
        (1, _) => "участник",
        _ => "участника",
    };
    format!("{count} {word}")
}

impl App {
    /// Opens a t.me link inside Napas. Returns false for links that belong in the browser.
    pub(super) fn follow_link(&mut self, cx: &mut Cx, url: &str) -> bool {
        if !self.chat.is_telegram() || TelegramLink::parse(url).is_none() {
            return false;
        }
        if self.chat.links.pending.as_deref() == Some(url) {
            self.chat.links.from = self.chat.channel.clone();
            return true;
        }
        if !self.chat.send(Request::OpenLink(url.to_owned())) {
            self.status(cx, "Не удалось поставить переход по ссылке в очередь");
            return true;
        }
        self.chat.links.pending = Some(url.to_owned());
        self.chat.links.from = self.chat.channel.clone();
        self.status(cx, "Открываю ссылку…");
        true
    }

    pub(super) fn link_resolved(
        &mut self,
        cx: &mut Cx,
        url: String,
        result: Result<LinkTarget, String>,
    ) {
        if self.chat.links.pending.as_ref() != Some(&url) {
            return;
        }
        self.chat.links.pending = None;
        // A slow answer must not pull the user out of a chat opened since.
        let moved = self.chat.links.from.take() != self.chat.channel;
        match result {
            Ok(LinkTarget::Chat {
                channel,
                member,
                message,
            }) => {
                self.chat.links.invite = None;
                if member {
                    self.chat.links.previews.remove(&channel.id);
                } else {
                    self.chat.links.previews.insert(channel.id.clone(), url);
                }
                if moved {
                    self.status(cx, "Чат по ссылке найден, но вы уже в другом чате");
                    self.refresh_chat(cx);
                } else {
                    self.status(cx, "");
                    self.open_chat(cx, channel.id, message);
                }
            }
            Ok(LinkTarget::Invite { .. }) if moved => {
                self.status(cx, "Ссылка не открыта: вы уже в другом чате");
            }
            Ok(LinkTarget::Invite {
                title,
                members: count,
                broadcast,
                request,
            }) => {
                let kind = if broadcast {
                    "Канал"
                } else {
                    "Группа"
                };
                let approval = if request {
                    " · вступление после одобрения"
                } else {
                    ""
                };
                self.chat.links.invite = Some((
                    url,
                    format!("{kind} «{title}» · {}{approval}", members(count)),
                ));
                self.status(cx, "");
                self.refresh_chat(cx);
            }
            Ok(LinkTarget::Requested) => {
                self.chat.links.invite = None;
                self.status(cx, "Заявка на вступление отправлена администраторам");
                self.refresh_chat(cx);
            }
            Err(error) => self.status(cx, &format!("Не удалось открыть ссылку: {error}")),
        }
    }

    pub(super) fn link_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.ui.button(cx, ids!(link_join_cancel)).clicked(actions) {
            self.chat.links.invite = None;
            self.refresh_chat(cx);
            return true;
        }
        if !self.ui.button(cx, ids!(link_join)).clicked(actions) {
            return false;
        }
        let link = self
            .chat
            .links
            .invite
            .as_ref()
            .map(|(url, _)| url.clone())
            .or_else(|| {
                let channel = self.chat.channel.as_ref()?;
                self.chat.links.previews.get(channel).cloned()
            });
        let Some(link) = link else {
            return true;
        };
        if self.chat.links.pending.is_some() {
            return true;
        }
        if self.chat.send(Request::JoinLink(link.clone())) {
            self.chat.links.pending = Some(link);
            self.chat.links.from = self.chat.channel.clone();
            self.status(cx, "Вступаю…");
        } else {
            self.status(cx, "Не удалось поставить вступление в очередь");
        }
        true
    }

    /// The bar above the composer: an invite to accept or a chat to join.
    pub(super) fn show_link_bar(&mut self, cx: &mut Cx, searching: bool) {
        let links = &self.chat.links;
        let preview = self
            .chat
            .channel
            .as_ref()
            .is_some_and(|channel| links.preview(channel));
        let text = match &links.invite {
            Some((_, label)) => Some(label.as_str()),
            None if preview && !searching => Some("Вы не состоите в этом чате"),
            None => None,
        };
        self.ui
            .view(cx, ids!(link_join_bar))
            .set_visible(cx, text.is_some());
        if let Some(text) = text {
            self.ui.label(cx, ids!(link_join_label)).set_text(cx, text);
        }
        self.ui
            .button(cx, ids!(link_join_cancel))
            .set_visible(cx, links.invite.is_some());
    }
}

#[cfg(test)]
mod tests {
    use napas_core::model::{ChannelKind, UnifiedChannel};

    use super::*;

    #[test]
    fn member_counts_take_the_russian_plural() {
        assert_eq!(members(1), "1 участник");
        assert_eq!(members(3), "3 участника");
        assert_eq!(members(11), "11 участников");
        assert_eq!(members(22), "22 участника");
        assert_eq!(members(105), "105 участников");
    }

    #[test]
    fn links_open_chats_preview_public_ones_and_ask_before_invites() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        let url = "https://t.me/durov".to_string();
        // Not on Telegram: the browser keeps the link.
        assert!(!app.follow_link(&mut cx, &url));
        app.chat.service = Service::Telegram;
        assert!(!app.follow_link(&mut cx, "https://example.com/durov"));
        // Answers to links nobody asked for are ignored.
        app.chat.links.pending = None;
        app.link_resolved(&mut cx, url.clone(), Ok(LinkTarget::Requested));
        assert!(app.chat.links.invite.is_none());

        let channel = UnifiedChannel {
            id: EntityId {
                service: napas_core::model::ServiceId("telegram".into()),
                remote: "-1001".into(),
            },
            guild: None,
            parent: None,
            name: "Durov".into(),
            kind: ChannelKind::Announcement,
            participants: Vec::new(),
            position: None,
            topic: None,
        };
        app.chat.snapshot.channels.push(channel.clone());
        app.chat.links.pending = Some(url.clone());
        app.link_resolved(
            &mut cx,
            url.clone(),
            Ok(LinkTarget::Chat {
                channel: channel.clone(),
                member: false,
                message: None,
            }),
        );
        assert!(app.chat.links.preview(&channel.id));
        assert!(!app.chat.can_write(&channel));

        let invite = "https://t.me/+AbCd".to_string();
        app.chat.links.pending = Some(invite.clone());
        app.link_resolved(
            &mut cx,
            invite.clone(),
            Ok(LinkTarget::Invite {
                title: "Клуб".into(),
                members: 21,
                broadcast: false,
                request: false,
            }),
        );
        let (link, label) = app.chat.links.invite.clone().unwrap();
        assert_eq!(link, invite);
        assert_eq!(label, "Группа «Клуб» · 21 участник");

        // Joining makes the chat a member chat again.
        app.chat.links.pending = Some(url.clone());
        app.link_resolved(
            &mut cx,
            url,
            Ok(LinkTarget::Chat {
                channel: channel.clone(),
                member: true,
                message: None,
            }),
        );
        assert!(!app.chat.links.preview(&channel.id));
        assert!(app.chat.links.invite.is_none());
    }

    #[test]
    fn a_late_link_does_not_leave_the_chat_opened_since() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        let (send, receive) = std::sync::mpsc::sync_channel(8);
        app.chat.outgoing = Some(send);
        app.chat.service = Service::Telegram;
        let id = |remote: &str| EntityId {
            service: napas_core::model::ServiceId("telegram".into()),
            remote: remote.into(),
        };
        let channel = UnifiedChannel {
            id: id("linked"),
            guild: None,
            parent: None,
            name: "Клуб".into(),
            kind: ChannelKind::Direct,
            participants: Vec::new(),
            position: None,
            topic: None,
        };
        app.chat.snapshot.channels.push(channel.clone());
        app.chat.channel = Some(id("before"));
        let url = "https://t.me/durov".to_string();
        assert!(app.follow_link(&mut cx, &url));
        app.chat.channel = Some(id("since"));
        let target = LinkTarget::Chat { channel, member: true, message: None };
        app.link_resolved(&mut cx, url, Ok(target));
        assert_eq!(app.chat.channel, Some(id("since")));
        assert!(!receive.try_iter().any(|request| matches!(request, Request::Open(..))));
    }
}

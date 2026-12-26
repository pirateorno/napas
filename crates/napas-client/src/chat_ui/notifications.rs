//! Windows Toast activation lives only as long as the originating Telegram session.
use super::*;
use ::windows::{
    Data::Xml::Dom::XmlDocument,
    Foundation::{IPropertyValue, TypedEventHandler},
    UI::Notifications::{ToastActivatedEventArgs, ToastNotification, ToastNotificationManager},
    core::{IInspectable, Interface, Result},
};
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Notifications {
    /// The chat of a message; `None` for a reminder, which reading the chat does not settle.
    active: VecDeque<(Option<EntityId>, ToastNotification)>,
    actions: ToUIReceiver<(EntityId, EntityId, Option<String>, bool)>,
}

fn document(title: &str, text: &str, reply: bool) -> Result<XmlDocument> {
    let actions = if reply {
        r#"<actions><input id="body" type="text" placeHolderContent="Ответить"/>
        <action content="Отправить" arguments="reply" hint-inputId="body"/></actions>"#
    } else {
        ""
    };
    let xml = XmlDocument::new()?;
    xml.LoadXml(&format!(r#"<toast><visual><binding template="ToastGeneric"><text/><text/></binding></visual>{actions}</toast>"#).into())?;
    let lines = xml.GetElementsByTagName(&"text".into())?;
    for (i, line) in [title, text].iter().enumerate() {
        let clean: String = line
            .chars()
            .filter(|c| !c.is_control() && !matches!(c, '\u{fffe}' | '\u{ffff}'))
            .collect();
        lines.Item(i as u32)?.SetInnerText(&clean.into())?;
    }
    Ok(xml)
}

impl Notifications {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    fn show(
        &mut self,
        channel: EntityId,
        target: EntityId,
        title: &str,
        text: &str,
        reply: bool,
        reminder: bool,
    ) -> Result<()> {
        let notifier =
            ToastNotificationManager::CreateToastNotifierWithId(&crate::tray::APP_ID.into())?;
        let toast = ToastNotification::CreateToastNotification(&document(title, text, reply)?)?;
        toast.SetExpiresOnReboot(true)?;
        let sender = self.actions.sender();
        let chat = (!reminder).then(|| channel.clone());
        toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
            move |_, args| {
                let args = args.ok()?.cast::<ToastActivatedEventArgs>()?;
                let body = if reply && args.Arguments()? == "reply" {
                    let value = args
                        .UserInput()?
                        .Lookup(&"body".into())?
                        .cast::<IPropertyValue>()?;
                    Some(value.GetString()?.to_string())
                } else {
                    None
                };
                let _ = sender.send((channel.clone(), target.clone(), body, reminder));
                Ok(())
            },
        ))?;
        notifier.Show(&toast)?;
        self.active.push_back((chat, toast));
        if self.active.len() > 20
            && let Some((_, old)) = self.active.pop_front()
        {
            let _ = notifier.Hide(&old);
        }
        Ok(())
    }

    /// Takes back what was shown about a chat's messages.
    pub(super) fn dismiss(&mut self, channel: &EntityId) {
        let of_chat = |chat: &Option<EntityId>| chat.as_ref() == Some(channel);
        if !self.active.iter().any(|(chat, _)| of_chat(chat)) {
            return;
        }
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(&crate::tray::APP_ID.into());
        self.active.retain(|(chat, toast)| {
            if of_chat(chat) && let Ok(notifier) = &notifier {
                let _ = notifier.Hide(toast);
            }
            !of_chat(chat)
        });
    }
}

impl Drop for Notifications {
    fn drop(&mut self) {
        if self.active.is_empty() {
            return;
        }
        let id = crate::tray::APP_ID.into();
        if let Ok(notifier) = ToastNotificationManager::CreateToastNotifierWithId(&id) {
            for (_, toast) in &self.active {
                let _ = notifier.Hide(toast);
            }
        }
        if let Ok(history) = ToastNotificationManager::History() {
            let _ = history.ClearWithId(&id);
        }
    }
}

impl App {
    pub(crate) fn set_anonymous(&mut self, cx: &mut Cx, on: bool) {
        self.ui.view(cx, ids!(anonymous_card)).set_visible(cx, true);
        let toggle = self.ui.check_box(cx, ids!(anonymous_enabled));
        toggle.set_active(cx, on, Animate::No);
        toggle.set_text(if on { "Вкл" } else { "Выкл" });
        self.chat.island.anonymous = on;
        self.chat.notifications.clear();
        self.chat.island.chat = None;
        self.update_island(cx);
    }

    pub(super) fn notify_windows(
        &mut self,
        cx: &mut Cx,
        channel: &EntityId,
        target: &EntityId,
        title: &str,
        text: &str,
        reminder: bool,
    ) {
        // Tests must not put made-up messages on the user's screen.
        if cfg!(test) {
            return;
        }
        if self
            .chat
            .notifications
            .show(
                channel.clone(),
                target.clone(),
                title,
                text,
                !reminder && !self.chat.island.anonymous,
                reminder,
            )
            .is_err()
        {
            self.status(cx, "Windows не удалось показать уведомление");
        }
    }

    pub(super) fn drain_notifications(&mut self, cx: &mut Cx) {
        while let Ok((channel, target, body, reminder)) = self.chat.notifications.actions.try_recv()
        {
            if self.vault_locked()
                || (!reminder && !self.chat.is_telegram())
                || !self.chat.enabled(Service::Telegram)
            {
                continue;
            }
            if reminder {
                self.ui.window(cx, ids!(main_window)).set_visible(cx, true);
                crate::island_window::raise_main();
                self.open_in_service(cx, channel, Some(target));
                continue;
            }
            if let Some(body) = body.filter(|s| !s.trim().is_empty())
                && let Some(mut row) = self.outgoing_row(channel.clone(), body.trim())
            {
                row.reply_to = Some(target);
                row.reply_preview = None;
                let id = row.message.id.clone();
                self.chat.pending.insert(id.clone(), row.clone());
                if self.chat.send(Request::Send(row)) {
                    continue;
                }
                self.chat_response(
                    cx,
                    Response::Saved(
                        id,
                        channel.clone(),
                        Err("Очередь занята. Ответ не отправлен".into()),
                    ),
                );
            }
            self.ui.window(cx, ids!(main_window)).set_visible(cx, true);
            crate::island_window::raise_main();
            if self.chat.home {
                self.show_home(cx, false);
            }
            self.open_chat(cx, channel, None);
        }
    }
}

#[test]
fn quick_reply_uses_original_chat_and_expires_with_session() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    let id = |remote: &str| EntityId {
        service: napas_core::model::ServiceId("telegram".into()),
        remote: remote.into(),
    };
    app.chat.service = Service::Telegram;
    app.chat
        .snapshot
        .users
        .push(napas_core::model::UnifiedUser {
            id: id("me"),
            display_name: "Me".into(),
            avatar_url: None,
        });
    app.chat.channel = Some(id("other"));
    app.chat.compose = Some(Compose::Reply(id("other-message")));
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    app.chat.outgoing = Some(tx);
    let sender = app.chat.notifications.actions.sender();
    let action = (id("chat"), id("message:2"), Some(" hello ".into()), false);
    sender.send(action.clone()).unwrap();
    app.drain_notifications(&mut cx);
    let Request::Send(row) = rx.try_recv().unwrap() else {
        panic!("expected reply")
    };
    assert_eq!(row.message.channel, id("chat"));
    assert_eq!(row.reply_to, Some(id("message:2")));
    assert_eq!(row.message.body, "hello");
    assert!(
        matches!(&app.chat.compose, Some(Compose::Reply(target)) if target == &id("other-message"))
    );
    app.chat.notifications.clear();
    assert!(sender.send(action).is_err());
}

#[test]
fn toast_keeps_message_markup_inert() {
    let xml = document("A & B", "<input/>\0", true).unwrap();
    assert_eq!(
        xml.GetElementsByTagName(&"input".into())
            .unwrap()
            .Length()
            .unwrap(),
        1
    );
    let lines = xml.GetElementsByTagName(&"text".into()).unwrap();
    assert_eq!(lines.Item(1).unwrap().InnerText().unwrap(), "<input/>");
    let private = document("Napas", "Новое сообщение", false).unwrap();
    assert_eq!(
        private
            .GetElementsByTagName(&"actions".into())
            .unwrap()
            .Length()
            .unwrap(),
        0
    );
}

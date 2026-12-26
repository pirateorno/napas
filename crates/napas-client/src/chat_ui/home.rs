//! «Главная»: unread chats of both services, reminders to come and the current track.

use super::*;
use crate::chat_worker::Unread;

pub(super) const UNREAD: [&[LiveId]; 6] =
    [ids!(unread_0), ids!(unread_1), ids!(unread_2), ids!(unread_3), ids!(unread_4), ids!(unread_5)];
#[cfg(feature = "telegram")]
const REMINDERS: [&[LiveId]; 4] = [ids!(reminder_0), ids!(reminder_1), ids!(reminder_2), ids!(reminder_3)];

/// A stored reminder: when it is due, its chat, its message and the message's text.
#[cfg(feature = "telegram")]
pub(crate) type Reminder = (i64, EntityId, EntityId, String);

/// What the page knows about the service that is not open.
#[cfg(feature = "telegram")]
#[derive(Default)]
pub(super) struct Away {
    unread: Vec<Unread>,
    /// Telegram's mute defaults by chat type, kept from when it was open.
    /// shortcut: unknown until Telegram was opened once; load them in the worker if that matters.
    notify: Option<[napas_telegram::NotifyDefault; 3]>,
}

impl ChatUi {
    /// Chats with unread messages of both services, newest first. Muted chats stay out.
    fn unread_chats(&self) -> Vec<Unread> {
        let mut unread = chat_worker::unread_chats(&self.snapshot);
        #[cfg(feature = "telegram")]
        {
            let now = unix_millis() / 1000;
            let telegram = self.is_telegram();
            unread.retain(|chat| !telegram || !self.chat_muted(&chat.channel, now));
            if self.enabled(if telegram { Service::Discord } else { Service::Telegram }) {
                unread.extend(self.away.unread.iter().filter(|chat| telegram || !self.away.muted(chat, now)).cloned());
            }
        }
        unread.sort_by_key(|chat| std::cmp::Reverse(chat.at));
        unread
    }

    /// Before another service opens: its list replaces this one, the worker of the closed one sends its own.
    #[cfg(feature = "telegram")]
    pub(crate) fn leave_service(&mut self) {
        self.away.unread.clear();
        if self.is_telegram() {
            self.away.notify = self.account.notify;
        }
    }
}

#[cfg(feature = "telegram")]
impl Away {
    fn muted(&self, chat: &Unread, now: i64) -> bool {
        match chat.mute_until {
            Some(until) if until != napas_telegram::DialogState::MUTE_DEFAULT => i64::from(until) > now,
            _ => self.notify.is_some_and(|all| all[account_settings::scope(Some(&chat.kind)) as usize].muted),
        }
    }
}

impl App {
    #[cfg(feature = "telegram")]
    pub(super) fn show_away_unread(&mut self, cx: &mut Cx, unread: Vec<Unread>) {
        self.chat.away.unread = unread;
        if self.chat.home {
            self.render_home(cx);
            self.ui.redraw(cx);
        }
    }

    pub(super) fn render_home(&mut self, cx: &mut Cx) {
        let mut unread = self.chat.unread_chats();
        // The service is worth a word only when the list mixes both.
        let mixed = unread.iter().any(|chat| chat.channel.service != unread[0].channel.service);
        let more = unread.len().saturating_sub(UNREAD.len());
        let note = match (unread.is_empty(), more) {
            (true, _) if self.chat.snapshot.channels.is_empty() => "Чаты ещё не загружены".to_owned(),
            (true, _) => "Всё прочитано".to_owned(),
            (_, 0) => String::new(),
            (_, more) => format!("И ещё чатов: {more}"),
        };
        let label = self.ui.label(cx, ids!(unread_note));
        label.set_text(cx, &note);
        label.set_visible(cx, !note.is_empty());
        unread.truncate(UNREAD.len());
        for (index, id) in UNREAD.into_iter().enumerate() {
            let row = self.ui.view(cx, id);
            row.set_visible(cx, index < unread.len());
            let Some(chat) = unread.get(index) else { continue };
            let initial: String = chat.name.chars().next().map_or("?".into(), |ch| ch.to_uppercase().collect());
            row.label(cx, ids!(avatar)).set_text(cx, &initial);
            let service = if chat.channel.service.0 == "telegram" { "Telegram" } else { "Discord" };
            let title = if mixed { format!("{} · {service}", chat.name) } else { chat.name.clone() };
            row.label(cx, ids!(home_title)).set_text(cx, &title);
            row.label(cx, ids!(home_preview)).set_text(cx, &preview(&chat.body));
            row.label(cx, ids!(home_count)).set_text(cx, &chat.count.to_string());
        }
        self.chat.home_unread = unread.into_iter().map(|chat| chat.channel).collect();
        #[cfg(feature = "telegram")]
        {
            let reminders = &self.chat.reminders;
            self.ui.view(cx, ids!(reminders_box)).set_visible(cx, !reminders.is_empty());
            let today = jiff::ZonedDateTime::now().date();
            for (index, id) in REMINDERS.into_iter().enumerate() {
                let row = self.ui.view(cx, id);
                row.set_visible(cx, index < reminders.len());
                let Some((due, _, _, text)) = reminders.get(index) else { continue };
                let when = local_time(*due).map_or_else(String::new, |at| {
                    at.strftime(if at.date() == today { "сегодня в %H:%M" } else { "%d.%m в %H:%M" }).to_string()
                });
                row.label(cx, ids!(home_title)).set_text(cx, text);
                row.label(cx, ids!(home_preview)).set_text(cx, &when);
            }
        }
    }

    /// Photos arrive after the rows, so they are bound on every draw like the chat list's.
    #[cfg(feature = "telegram")]
    pub(super) fn draw_home_photos(&mut self, cx: &mut Cx) {
        for (index, channel) in self.chat.home_unread.clone().iter().enumerate() {
            let photo = self.chat.avatar_photo(channel);
            let row = self.ui.widget(cx, UNREAD[index]);
            bind_avatar_photo(cx, &row, photo);
        }
    }

    pub(super) fn home_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        for (index, channel) in self.chat.home_unread.iter().enumerate() {
            if self.ui.view(cx, UNREAD[index]).button(cx, ids!(home_pick)).clicked(actions) {
                let channel = channel.clone();
                #[cfg(feature = "telegram")]
                self.open_in_service(cx, channel, None);
                #[cfg(not(feature = "telegram"))]
                {
                    self.show_home(cx, false);
                    self.open_chat(cx, channel, None);
                }
                return true;
            }
        }
        #[cfg(feature = "telegram")]
        for (id, (_, channel, message, _)) in REMINDERS.into_iter().zip(&self.chat.reminders) {
            if self.ui.view(cx, id).button(cx, ids!(home_pick)).clicked(actions) {
                let (channel, message) = (channel.clone(), message.clone());
                self.open_in_service(cx, channel, Some(message));
                return true;
            }
        }
        false
    }
}

#[cfg(all(test, feature = "telegram"))]
#[test]
fn unread_chats_are_newest_first_without_read_ones() {
    use napas_core::model::{ReadState, ServiceId, UnifiedChannel};
    let id = |n: u64| EntityId { service: ServiceId("telegram".into()), remote: format!("user:{n}") };
    let mut chat = ChatUi { service: Service::Telegram, ..Default::default() };
    for (n, count) in [(1, 2), (2, 0), (3, 5)] {
        chat.snapshot.channels.push(UnifiedChannel {
            id: id(n),
            guild: None,
            parent: None,
            name: format!("Чат {n}"),
            kind: ChannelKind::Direct,
            position: None,
            participants: vec![],
            topic: None,
        });
        chat.snapshot.read_states.push(ReadState {
            channel: id(n),
            last_read_message: None,
            unread_count: Some(count),
            mention_count: 0,
        });
        chat.snapshot.recent_messages.push(UnifiedMessage {
            id: id(n + 10),
            channel: id(n),
            author: id(n),
            sent_at_unix_ms: n as i64,
            body: "Привет".into(),
            attachments: vec![],
        });
    }
    let unread: Vec<_> = chat.unread_chats().into_iter().map(|chat| (chat.channel, chat.count)).collect();
    assert_eq!(unread, [(id(3), 5), (id(1), 2)]);
}

#[cfg(all(test, feature = "telegram"))]
#[test]
fn the_closed_service_adds_its_unread_chats_without_muted_ones() {
    use napas_core::model::ServiceId;
    let chat = |n: i64, mute_until| Unread {
        channel: EntityId { service: ServiceId("telegram".into()), remote: format!("user:{n}") },
        name: n.to_string(),
        body: String::new(),
        count: 1,
        at: n,
        kind: ChannelKind::Direct,
        mute_until,
    };
    let muted = napas_telegram::NotifyDefault { muted: true, ..Default::default() };
    let mut ui = ChatUi { service: Service::Discord, ..Default::default() };
    ui.away.unread = vec![chat(1, None), chat(2, Some(0)), chat(3, Some(i32::MAX))];
    let names = |ui: &ChatUi| ui.unread_chats().into_iter().map(|chat| chat.name).collect::<Vec<_>>();
    assert_eq!(names(&ui), ["2", "1"], "a chat muted by itself stays out");
    ui.away.notify = Some([muted; 3]);
    assert_eq!(names(&ui), ["2"], "the default mutes chats without their own setting");
    ui.disabled[Service::Telegram.index()] = true;
    assert!(names(&ui).is_empty(), "a switched-off module shows nothing");
    ui.disabled = Default::default();
    ui.leave_service();
    assert!(names(&ui).is_empty(), "the opened service must not list its chats twice");
}

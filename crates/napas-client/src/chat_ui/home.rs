//! «Главная»: unread chats of the open service, reminders to come and the current track.

use super::*;

const UNREAD: [&[LiveId]; 6] =
    [ids!(unread_0), ids!(unread_1), ids!(unread_2), ids!(unread_3), ids!(unread_4), ids!(unread_5)];
#[cfg(feature = "telegram")]
const REMINDERS: [&[LiveId]; 4] = [ids!(reminder_0), ids!(reminder_1), ids!(reminder_2), ids!(reminder_3)];

/// A stored reminder: when it is due, its chat, its message and the message's text.
#[cfg(feature = "telegram")]
pub(crate) type Reminder = (i64, EntityId, EntityId, String);

struct Unread {
    channel: EntityId,
    name: String,
    preview: String,
    count: u32,
    at: i64,
}

impl ChatUi {
    /// Chats with unread messages, newest first. Muted chats and topics (their forum counts them) stay out.
    fn unread_chats(&self) -> Vec<Unread> {
        let mut unread: Vec<Unread> = self
            .snapshot
            .read_states
            .iter()
            .filter_map(|read| {
                let count = read.unread_count.unwrap_or(0).max(read.mention_count);
                #[cfg(feature = "telegram")]
                if self.is_telegram()
                    && (napas_telegram::split_topic(&read.channel).is_some()
                        || self.chat_muted(&read.channel, unix_millis() / 1000))
                {
                    return None;
                }
                let channel = self.snapshot.channels.iter().find(|channel| count > 0 && channel.id == read.channel)?;
                let last = self
                    .snapshot
                    .recent_messages
                    .iter()
                    .filter(|message| message.channel == channel.id)
                    .max_by_key(|message| message.sent_at_unix_ms);
                Some(Unread {
                    channel: channel.id.clone(),
                    name: channel.name.clone(),
                    preview: last.map(|message| preview(&message.body)).unwrap_or_default(),
                    count,
                    at: last.map_or(0, |message| message.sent_at_unix_ms),
                })
            })
            .collect();
        unread.sort_by_key(|chat| std::cmp::Reverse(chat.at));
        unread
    }
}

impl App {
    pub(super) fn render_home(&mut self, cx: &mut Cx) {
        let mut unread = self.chat.unread_chats();
        let service = if self.chat.is_telegram() { "TELEGRAM" } else { "DISCORD" };
        self.ui.label(cx, ids!(unread_title)).set_text(cx, &format!("НЕПРОЧИТАННОЕ · {service}"));
        let more = unread.len().saturating_sub(UNREAD.len());
        let note = match (unread.is_empty(), more) {
            _ if self.chat.snapshot.channels.is_empty() => "Чаты ещё не загружены".to_owned(),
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
            row.label(cx, ids!(home_title)).set_text(cx, &chat.name);
            row.label(cx, ids!(home_preview)).set_text(cx, &chat.preview);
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
                self.show_home(cx, false);
                self.open_chat(cx, channel, None);
                return true;
            }
        }
        #[cfg(feature = "telegram")]
        for (id, (_, channel, message, _)) in REMINDERS.into_iter().zip(&self.chat.reminders) {
            if self.ui.view(cx, id).button(cx, ids!(home_pick)).clicked(actions) {
                let (channel, message) = (channel.clone(), message.clone());
                self.open_reminder(cx, channel, message);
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

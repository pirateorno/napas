use super::*;

#[derive(Clone, Copy)]
pub(super) enum Delay {
    Minutes(i64),
    Tomorrow,
}

pub(super) fn choice(ui: &WidgetRef, cx: &Cx, actions: &Actions) -> Option<Delay> {
    [
        (ids!(remind_20), Delay::Minutes(20)),
        (ids!(remind_60), Delay::Minutes(60)),
        (ids!(remind_180), Delay::Minutes(180)),
        (ids!(remind_tomorrow), Delay::Tomorrow),
    ]
    .into_iter()
    .find(|(id, _)| ui.button(cx, *id).clicked(actions))
    .map(|(_, delay)| delay)
}

fn due_ms(now: &jiff::ZonedDateTime, delay: Delay) -> Option<i64> {
    match delay {
        Delay::Minutes(minutes) => now
            .timestamp()
            .as_millisecond()
            .checked_add(minutes * 60_000),
        Delay::Tomorrow => {
            let morning = now.date().tomorrow().ok()?.at(9, 0, 0, 0);
            Some(now.time_zone().to_timestamp(morning).ok()?.as_millisecond())
        }
    }
}

impl App {
    /// Opens a chat of either service, switching to its service first when needed.
    pub(super) fn open_in_service(&mut self, cx: &mut Cx, channel: EntityId, id: Option<EntityId>) {
        let service = if channel.service.0 == "telegram" { Service::Telegram } else { Service::Discord };
        if self.vault_locked() || !self.chat.enabled(service) {
            return;
        }
        self.close_lightbox(cx);
        if self.chat.service != service || self.chat.reopen_service {
            self.select_service(cx, service);
            if self.chat.service == service {
                self.chat.reminder_target = Some((channel, id));
            }
        } else {
            if self.chat.home {
                self.show_home(cx, false);
            }
            self.open_chat(cx, channel, id);
        }
    }

    pub(super) fn set_reminder(&mut self, cx: &mut Cx, id: EntityId, delay: Delay) {
        let Some(due) = due_ms(&jiff::ZonedDateTime::now(), delay) else {
            self.status(cx, "Не удалось определить время напоминания");
            return;
        };
        let Some(row) = self.chat.rows.iter().find(|row| row.message.id == id) else {
            return;
        };
        let mut text = preview(&row.message.body);
        if text.is_empty() {
            text = row.message.attachments.first().map_or_else(
                || "Сообщение".into(),
                |file| file.filename.chars().take(100).collect(),
            );
        }
        if !self
            .chat
            .send(Request::Remind(row.message.channel.clone(), id, due, text))
        {
            self.status(cx, "Очередь занята. Напоминание не сохранено");
        }
    }
}

#[test]
fn reminders_use_elapsed_minutes_and_local_calendar_morning() {
    let now: jiff::ZonedDateTime = "2026-03-07T23:30:00-05:00[America/New_York]"
        .parse()
        .unwrap();
    let start = now.timestamp().as_millisecond();
    for minutes in [20, 60, 180] {
        assert_eq!(
            due_ms(&now, Delay::Minutes(minutes)),
            Some(start + minutes * 60_000)
        );
    }
    // Spring forward removes one hour between 23:30 and 09:00.
    assert_eq!(due_ms(&now, Delay::Tomorrow), Some(start + 510 * 60_000));
}

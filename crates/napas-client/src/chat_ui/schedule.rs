use super::*;

use jiff::civil::{Date, DateTime};

const FORMAT: &str = "%d.%m.%Y %H:%M";
const HEIGHT: f64 = 330.0;
const WIDTH: f64 = 430.0;
const WEEKS: [&[LiveId]; 6] =
    [ids!(week_0), ids!(week_1), ids!(week_2), ids!(week_3), ids!(week_4), ids!(week_5)];
const DAYS: [&[LiveId]; 7] =
    [ids!(day_0), ids!(day_1), ids!(day_2), ids!(day_3), ids!(day_4), ids!(day_5), ids!(day_6)];
const MONTHS: [&str; 12] = [
    "Январь", "Февраль", "Март", "Апрель", "Май", "Июнь", "Июль", "Август", "Сентябрь", "Октябрь", "Ноябрь", "Декабрь",
];

/// The calendar's picked day and shown month; the time lives in its input.
#[derive(Default)]
pub(crate) struct Calendar {
    day: Date,
    /// First day of the shown month.
    pub(super) month: Date,
    /// A time from the send menu, used instead of the calendar.
    /// The local time to show and the moment itself.
    quick: Option<(DateTime, i64)>,
}

/// The day in a cell of the month's grid; weeks start on Monday.
fn cell_day(month: Date, cell: usize) -> Option<Date> {
    let first = month.weekday().to_monday_zero_offset() as usize;
    let day = cell.checked_sub(first)? + 1;
    Date::new(month.year(), month.month(), i8::try_from(day).ok()?).ok()
}

fn clock(index: usize) -> String {
    format!("{:02}:{:02}", index / 2, index % 2 * 30)
}

pub(super) struct Pending {
    pub(super) channel: EntityId,
    pub(super) text: String,
    reply: Option<EntityId>,
    pub(super) attachment: Option<MediaDraft>,
    date: String,
}

fn timestamp(local: DateTime, now: i64) -> Option<i64> {
    // Reject non-existent or ambiguous local times around DST changes.
    let zone = jiff::tz::TimeZone::system();
    let at = zone.to_ambiguous_timestamp(local).unambiguous().ok()?.as_second();
    (at >= now.saturating_add(60) && at < i64::from(i32::MAX - 1)).then_some(at)
}

impl App {
    pub(super) fn schedule_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if !self.can_compose_telegram() {
            return false;
        }
        if self.ui.button(cx, ids!(quiet_send)).clicked(actions)
            && self.ui.view(cx, ids!(send_options)).visible()
        {
            self.ui.view(cx, ids!(send_options)).set_visible(cx, false);
            self.chat.quiet = true;
            self.submit(cx, &self.ui.text_input(cx, ids!(draft)).text());
            self.chat.quiet = false;
            return true;
        }
        for id in [ids!(send_hour), ids!(send_tomorrow)] {
            if !self.ui.button(cx, id).clicked(actions) {
                continue;
            }
            self.ui.view(cx, ids!(send_options)).set_visible(cx, false);
            let now = jiff::ZonedDateTime::now();
            // An hour is an hour even when the clock changes meanwhile.
            let at = if id == ids!(send_hour) {
                now.checked_add(jiff::SignedDuration::from_hours(1)).ok().map(|at| (at.datetime(), at.timestamp().as_second()))
            } else {
                now.date().tomorrow().ok().and_then(|day| {
                    let local = day.at(9, 0, 0, 0);
                    let at = now.time_zone().to_ambiguous_timestamp(local).compatible().ok()?;
                    Some((local, at.as_second()))
                })
            };
            let text = self.ui.text_input(cx, ids!(draft)).text();
            let attached = self.chat.channel.as_ref().is_some_and(|id| self.chat.attachment_drafts.contains_key(id));
            if text.trim().is_empty() && !attached {
                self.status(cx, "Сначала напишите сообщение");
                return true;
            }
            self.chat.calendar.quick = at;
            self.chat.schedule_open = true;
            self.submit(cx, &text);
            self.chat.schedule_open = false;
            self.chat.calendar.quick = None;
            self.refresh_chat(cx);
            return true;
        }
        if self.ui.button(cx, ids!(schedule_toggle)).clicked(actions) {
            self.ui.view(cx, ids!(send_options)).set_visible(cx, false);
            self.chat.schedule_open = !self.chat.schedule_open;
            if self.chat.schedule_open {
                self.open_calendar(cx);
            }
            self.refresh_chat(cx);
            return true;
        }
        if !self.chat.schedule_open {
            return false;
        }
        if self.ui.button(cx, ids!(schedule_submit)).clicked(actions) {
            let text = self.ui.text_input(cx, ids!(draft)).text();
            let attached = self.chat.channel.as_ref().is_some_and(|id| self.chat.attachment_drafts.contains_key(id));
            if text.trim().is_empty() && !attached {
                self.ui.label(cx, ids!(schedule_note)).set_text(cx, "Сначала напишите сообщение");
                return true;
            }
            self.submit(cx, &text);
            return true;
        }
        for (id, months) in [(ids!(schedule_prev), -1), (ids!(schedule_next), 1)] {
            if self.ui.button(cx, id).clicked(actions) {
                if let Ok(month) = self.chat.calendar.month.checked_add(jiff::Span::new().months(months)) {
                    self.chat.calendar.month = month;
                }
                self.render_calendar(cx);
                return true;
            }
        }
        for cell in 0..42 {
            let day = self.ui.view(cx, WEEKS[cell / 7]).button(cx, DAYS[cell % 7]);
            if day.clicked(actions) {
                if let Some(day) = cell_day(self.chat.calendar.month, cell) {
                    self.chat.calendar.day = day;
                }
                self.render_calendar(cx);
                return true;
            }
        }
        let times = self.ui.portal_list(cx, ids!(schedule_times));
        for (index, item) in times.items_with_actions(actions) {
            if item.button(cx, ids!(pick)).clicked(actions) {
                self.ui.text_input(cx, ids!(schedule_time)).set_text(cx, &clock(index));
                self.render_calendar(cx);
                return true;
            }
        }
        if self.ui.text_input(cx, ids!(schedule_time)).changed(actions).is_some() {
            self.render_calendar(cx);
        }
        false
    }

    fn open_calendar(&mut self, cx: &mut Cx) {
        self.close_stickers(cx);
        let now = unix_millis() / 1000;
        // The legend's wake-up time when sending was stopped because it sleeps, then the time
        // picked before the calendar was closed, then the next half hour from an hour on.
        let wake = self
            .chat
            .sleep_wake
            .filter(|wake| *wake > now + 60)
            .and_then(|wake| local_time(wake * 1000))
            .map(|at| at.datetime());
        let kept = self.picked(cx).filter(|at| timestamp(*at, now).is_some());
        let at = wake.or(kept).or_else(|| local_time((now + 3600 + 1799) / 1800 * 1_800_000).map(|at| at.datetime()));
        let Some(at) = at else { return };
        self.chat.calendar.day = at.date();
        self.chat.calendar.month = at.date().first_of_month();
        self.ui.text_input(cx, ids!(schedule_time)).set_text(cx, &at.strftime("%H:%M").to_string());
        let row = usize::from(at.hour().unsigned_abs()) * 2 + usize::from(at.minute() >= 30);
        self.ui.portal_list(cx, ids!(schedule_times)).set_first_id_and_scroll(row.saturating_sub(2), 0.0);
        let composer = self.ui.view(cx, ids!(composer)).area();
        if composer.is_valid(cx) {
            let rect = composer.clipped_rect(cx);
            let x = (rect.pos.x + rect.size.x - WIDTH - 12.0).max(8.0);
            if let Some(mut view) = self.ui.view(cx, ids!(schedule_menu)).borrow_mut() {
                view.walk.abs_pos = Some(dvec2(x, (rect.pos.y - HEIGHT).max(8.0)));
            }
        }
        self.render_calendar(cx);
    }

    fn picked(&self, cx: &Cx) -> Option<DateTime> {
        let text = self.ui.text_input(cx, ids!(schedule_time)).text();
        let time = jiff::civil::Time::strptime("%H:%M", text.trim()).ok()?;
        Some(self.chat.calendar.day.to_datetime(time))
    }

    fn render_calendar(&mut self, cx: &mut Cx) {
        let (day, month) = (self.chat.calendar.day, self.chat.calendar.month);
        let today = jiff::ZonedDateTime::now().date();
        let title = format!("{} {}", MONTHS[month.month().unsigned_abs() as usize - 1], month.year());
        self.ui.label(cx, ids!(schedule_month)).set_text(cx, &title);
        self.ui.button(cx, ids!(schedule_prev)).set_enabled(cx, month > today);
        for cell in 0..42 {
            let button = self.ui.view(cx, WEEKS[cell / 7]).button(cx, DAYS[cell % 7]);
            let date = cell_day(month, cell);
            button.set_text(cx, &date.map(|date| date.day().to_string()).unwrap_or_default());
            button.set_enabled(cx, date.is_some_and(|date| date >= today));
            set_selected(cx, button, date == Some(day), Animate::No);
        }
        let note = match self.picked(cx) {
            None => "Время в виде 09:00".to_owned(),
            Some(at) if timestamp(at, unix_millis() / 1000).is_none() => "Это время не подходит".into(),
            Some(at) => format!("Отправится {}", at.strftime("%d.%m в %H:%M")),
        };
        self.ui.label(cx, ids!(schedule_note)).set_text(cx, &note);
        self.ui.redraw(cx);
    }

    /// Draws the calendar's time list; returns whether `next` was it.
    pub(super) fn draw_schedule(&mut self, cx: &mut Cx2d, next: &WidgetRef) -> bool {
        let times = self.ui.portal_list(cx, ids!(schedule_times));
        let Some(mut list) = times.borrow_mut_if_eq(next) else { return false };
        let picked = self.ui.text_input(cx, ids!(schedule_time)).text();
        list.set_item_range(cx, 0, 48);
        while let Some(index) = list.next_visible_item(cx) {
            if index >= 48 {
                continue;
            }
            let item = list.item(cx, index, id!(TimeRow));
            let pick = item.widget(cx, ids!(pick));
            set_content(cx, pick, &clock(index));
            let pick = item.button(cx, ids!(pick));
            set_selected(cx, pick, picked.trim() == clock(index), Animate::No);
            item.draw_all(cx, &mut Scope::empty());
        }
        true
    }

    /// A press outside the calendar, or Escape, closes it; the picked time stays for the next opening.
    pub(super) fn calendar_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        if !self.chat.schedule_open {
            return false;
        }
        let close = match event {
            Event::MouseDown(mouse) => {
                !area_contains(cx, self.ui.view(cx, ids!(schedule_menu)).area(), mouse.abs)
            }
            Event::KeyDown(key) => key.key_code == KeyCode::Escape,
            _ => false,
        };
        if close {
            self.chat.schedule_open = false;
            self.refresh_chat(cx);
        }
        close
    }

    /// Before sending while the active Persona's legend sleeps: warns once per chat and
    /// prefills scheduled sending with the wake-up time. Returns whether sending must stop.
    pub(super) fn legend_asleep(&mut self, cx: &mut Cx, channel: &EntityId) -> bool {
        let now = unix_millis() / 1000;
        let local = local_offset_seconds();
        let passport = self.persona_passport();
        let Some(wake) = passport.asleep_until(now, local) else {
            return false;
        };
        // The second press confirms this chat for this night only.
        if self.chat.sleep_confirmed.as_ref() == Some(channel) && self.chat.sleep_wake == Some(wake) {
            return false;
        }
        self.chat.sleep_confirmed = Some(channel.clone());
        self.chat.sleep_wake = Some(wake);
        let offset = i64::from(passport.offset_seconds(now, local));
        let legend = (now + offset).rem_euclid(86_400) / 60;
        self.status(
            cx,
            &format!(
                "По легенде персона спит (у неё {:02}:{:02}). «Отправить» ещё раз — отправить сейчас; «Выбрать дату…» у стрелки — время пробуждения уже подставлено",
                legend / 60,
                legend % 60
            ),
        );
        true
    }

    pub(super) fn schedule(
        &mut self,
        cx: &mut Cx,
        row: ChatMessage,
        attachment: Option<MediaDraft>,
    ) {
        let picked = || self.picked(cx).and_then(|local| Some((local, timestamp(local, unix_millis() / 1000)?)));
        let Some((local, at)) = self.chat.calendar.quick.or_else(picked) else {
            self.status(cx, "Выберите время минимум на минуту вперёд");
            return;
        };
        let date = local.strftime(FORMAT).to_string();
        let id = row.message.id.clone();
        let pending = Pending {
            channel: row.message.channel.clone(),
            text: self.ui.text_input(cx, ids!(draft)).text(),
            reply: row.reply_to.clone(),
            attachment: attachment.clone(),
            date,
        };
        if self.queue_telegram_action(cx, Request::Schedule(row, attachment, at)) {
            self.chat.scheduled.insert(id, pending);
            self.stop_typing(cx);
            self.refresh_chat(cx);
        }
    }

    pub(super) fn schedule_complete(&mut self, cx: &mut Cx, pending: Pending) {
        let channel = &pending.channel;
        if self.chat.channel.as_ref() == Some(channel) {
            let draft = self.ui.text_input(cx, ids!(draft));
            let same_reply = match &self.chat.compose {
                Some(Compose::Edit(_)) => false,
                Some(Compose::Reply(id)) => Some(id) == pending.reply.as_ref(),
                None => pending.reply.is_none(),
            };
            if same_reply && draft.text() == pending.text {
                draft.set_text(cx, "");
                self.cancel_compose(cx);
                // The worker's copy goes too, or it comes back with the next draft list.
                self.save_open_draft(cx);
            }
            self.chat.schedule_open = false;
        } else if self.chat.drafts.get(channel) == Some(&pending.text) {
            self.chat.drafts.remove(channel);
            self.store_draft(channel, "");
        }
        if self.chat.attachment_drafts.get(channel) == pending.attachment.as_ref() {
            self.chat.attachment_drafts.remove(channel);
        }
        self.status(cx, &format!("Отправка запланирована на {}", pending.date));
    }
}

#[test]
fn schedule_uses_local_time_and_rejects_invalid_or_out_of_range_dates() {
    let date: DateTime = "2030-01-12T15:45".parse().unwrap();
    let at = timestamp(date, 0).unwrap();
    assert_eq!(local_time(at * 1000).unwrap().datetime(), date);
    assert_eq!(timestamp(date, at - 59), None);
    assert_eq!(timestamp("2100-01-01T12:00".parse().unwrap(), 0), None);
}

#[test]
fn calendar_weeks_start_on_monday() {
    // 1 August 2026 is a Saturday, and the month spreads over six weeks.
    let month: Date = "2026-08-01".parse().unwrap();
    assert_eq!(cell_day(month, 4), None);
    assert_eq!(cell_day(month, 5), Some(month));
    assert_eq!(cell_day(month, 35).unwrap().day(), 31);
    assert_eq!(cell_day(month, 36), None);
}

#[cfg(all(test, windows, feature = "fixture-preview", feature = "telegram"))]
#[test]
fn a_scheduled_text_leaves_the_stored_draft_too() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    let (send, receive) = std::sync::mpsc::sync_channel(8);
    app.chat.outgoing = Some(send);
    app.chat.service = Service::Telegram;
    let channel = EntityId { service: napas_core::model::ServiceId("telegram".into()), remote: "topic".into() };
    app.chat.drafts.insert(channel.clone(), "завтра".into());
    app.chat.stored_drafts.insert(channel.clone(), "завтра".into());
    // The chat was left before the server confirmed.
    let pending =
        Pending { channel: channel.clone(), text: "завтра".into(), reply: None, attachment: None, date: "24.12".into() };
    app.schedule_complete(&mut cx, pending);
    assert!(!app.chat.drafts.contains_key(&channel));
    let cleared = |request| matches!(request, Request::SaveDraft(at, body) if at == channel && body.is_empty());
    assert!(receive.try_iter().any(cleared), "the worker's copy is cleared as well");
}

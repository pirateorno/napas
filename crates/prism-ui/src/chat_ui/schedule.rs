use super::*;
use chrono::{Local, NaiveDateTime};

const FORMAT: &str = "%d.%m.%Y %H:%M";

pub(super) struct Pending {
    pub(super) channel: EntityId,
    text: String,
    reply: Option<EntityId>,
    attachment: Option<MediaDraft>,
    date: String,
}

fn timestamp(date: &str, now: i64) -> Option<i64> {
    let local = NaiveDateTime::parse_from_str(date.trim(), FORMAT).ok()?;
    // Reject non-existent or ambiguous local times around DST changes.
    let at = local.and_local_timezone(Local).single()?.timestamp();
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
        if self.ui.button(cx, ids!(schedule_toggle)).clicked(actions)
            || self.ui.button(cx, ids!(schedule_cancel)).clicked(actions)
        {
            self.ui.view(cx, ids!(send_options)).set_visible(cx, false);
            self.chat.schedule_open = !self.chat.schedule_open;
            if self.chat.schedule_open {
                self.close_stickers(cx);
                let default = Local::now() + chrono::Duration::minutes(11);
                self.ui
                    .text_input(cx, ids!(schedule_date))
                    .set_text(cx, &default.format(FORMAT).to_string());
            }
            self.refresh_chat(cx);
            return true;
        }
        if self.chat.schedule_open && self.ui.button(cx, ids!(schedule_submit)).clicked(actions) {
            self.submit(cx, &self.ui.text_input(cx, ids!(draft)).text());
            return true;
        }
        false
    }

    pub(super) fn schedule(
        &mut self,
        cx: &mut Cx,
        row: ChatMessage,
        attachment: Option<MediaDraft>,
    ) {
        let date = self.ui.text_input(cx, ids!(schedule_date)).text();
        let Some(at) = timestamp(&date, unix_millis() / 1000) else {
            self.status(
                cx,
                "Введите ДД.ММ.ГГГГ ЧЧ:ММ по местному времени, минимум на минуту вперёд",
            );
            return;
        };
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
            }
            self.chat.schedule_open = false;
        } else if self.chat.drafts.get(channel) == Some(&pending.text) {
            self.chat.drafts.remove(channel);
        }
        if self.chat.attachment_drafts.get(channel) == pending.attachment.as_ref() {
            self.chat.attachment_drafts.remove(channel);
        }
        self.status(cx, &format!("Отправка запланирована на {}", pending.date));
    }
}

#[test]
fn schedule_uses_local_time_and_rejects_invalid_or_out_of_range_dates() {
    let date = "12.01.2030 15:45";
    let at = timestamp(date, 0).unwrap();
    assert_eq!(
        local_time(at * 1000).unwrap().format(FORMAT).to_string(),
        date
    );
    assert_eq!(timestamp(date, at - 59), None);
    assert_eq!(timestamp("31.02.2030 15:00", 0), None);
    assert_eq!(timestamp("01.01.2100 12:00", 0), None);
}

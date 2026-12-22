//! Creating polls: `messages.sendMedia` with `inputMediaPoll`.

use super::*;

/// Telegram's limits for a new poll (`inputMediaPoll`, `poll`).
pub const POLL_QUESTION_MAX: usize = 255;
pub const POLL_OPTION_MAX: usize = 100;
pub const POLL_OPTIONS: std::ops::RangeInclusive<usize> = 2..=10;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PollDraft {
    pub question: String,
    pub options: Vec<String>,
    pub anonymous: bool,
    pub multiple: bool,
    /// Index of the correct option: the poll is a quiz.
    pub quiz: Option<usize>,
}

impl PollDraft {
    /// Checks the limits Telegram enforces, so a bad draft never reaches the network.
    pub fn validate(&self) -> std::result::Result<(), &'static str> {
        let question = self.question.trim();
        if question.is_empty() {
            return Err("Введите вопрос");
        }
        if question.chars().count() > POLL_QUESTION_MAX {
            return Err("Вопрос: до 255 символов");
        }
        if !POLL_OPTIONS.contains(&self.options.len()) {
            return Err("В опросе от 2 до 10 вариантов");
        }
        for (index, option) in self.options.iter().enumerate() {
            let option = option.trim();
            if option.is_empty() {
                return Err("Заполните все варианты ответа");
            }
            if option.chars().count() > POLL_OPTION_MAX {
                return Err("Вариант ответа: до 100 символов");
            }
            if self.options[..index].iter().any(|other| other.trim() == option) {
                return Err("Варианты ответа повторяются");
            }
        }
        match self.quiz {
            Some(_) if self.multiple => Err("В викторине только один ответ"),
            Some(correct) if correct >= self.options.len() => Err("Выберите правильный ответ"),
            _ => Ok(()),
        }
    }

    fn input_media(&self) -> tl::enums::InputMedia {
        let text = |text: &str| {
            tl::enums::TextWithEntities::Entities(tl::types::TextWithEntities {
                text: text.trim().to_owned(),
                entities: Vec::new(),
            })
        };
        let answers = self
            .options
            .iter()
            .map(|option| {
                tl::enums::PollAnswer::InputPollAnswer(tl::types::InputPollAnswer {
                    text: text(option),
                    media: None,
                })
            })
            .collect();
        let poll = tl::types::Poll {
            id: 0,
            closed: false,
            public_voters: !self.anonymous,
            multiple_choice: self.multiple,
            quiz: self.quiz.is_some(),
            open_answers: false,
            revoting_disabled: false,
            shuffle_answers: false,
            hide_results_until_close: false,
            creator: false,
            subscribers_only: false,
            question: text(&self.question),
            answers,
            close_period: None,
            close_date: None,
            countries_iso2: None,
            hash: 0,
        };
        tl::types::InputMediaPoll {
            poll: poll.into(),
            // Layer 233 names the correct answer by its index.
            correct_answers: self.quiz.map(|index| vec![index as i32]),
            attached_media: None,
            solution: None,
            solution_entities: None,
            solution_media: None,
        }
        .into()
    }
}

impl TelegramClient {
    pub fn send_poll(
        &self,
        row: &ChatMessage,
        draft: PollDraft,
    ) -> impl Future<Output = Result<ChatMessage>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let own_id = self.account.id();
        let channel = row.message.channel.clone();
        let reply = row.reply_to.clone();
        async move {
            draft.validate().map_err(TelegramError::InvalidPoll)?;
            let peer = peer_ref(&session, &channel).await?;
            let reply = crate::convert::reply_target(peer.id, &channel, reply.as_ref())?;
            let input = InputMessage::new().media(draft.input_media()).reply_to(reply);
            let message = client.send_message(peer, input).await?;
            message_model(&message, own_id)
                .map(|row| crate::convert::in_topic(row, &channel))
                .ok_or(TelegramError::MessageNotFound)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(options: &[&str]) -> PollDraft {
        PollDraft {
            question: "Куда идём?".into(),
            options: options.iter().map(|&option| option.into()).collect(),
            ..PollDraft::default()
        }
    }

    #[test]
    fn poll_limits_are_checked_before_sending() {
        assert!(draft(&["Кино", "Парк"]).validate().is_ok());
        assert!(draft(&["Кино"]).validate().is_err());
        assert!(draft(&["x"; 11]).validate().is_err());
        assert!(draft(&["Кино", " "]).validate().is_err());
        assert!(draft(&["Кино", " Кино "]).validate().is_err());
        assert!(draft(&["Кино", &"я".repeat(100)]).validate().is_ok());
        assert!(draft(&["Кино", &"я".repeat(101)]).validate().is_err());
        let mut long = draft(&["Кино", "Парк"]);
        long.question = "я".repeat(255);
        assert!(long.validate().is_ok());
        long.question.push('я');
        assert!(long.validate().is_err());
        long.question = "  ".into();
        assert!(long.validate().is_err());

        let mut quiz = draft(&["Кино", "Парк"]);
        quiz.quiz = Some(1);
        assert!(quiz.validate().is_ok());
        quiz.multiple = true;
        assert!(quiz.validate().is_err());
        quiz.multiple = false;
        quiz.quiz = Some(2);
        assert!(quiz.validate().is_err());
    }

    #[test]
    fn quiz_marks_the_correct_answer_by_index() {
        let mut quiz = draft(&["Кино", "Парк", "Дом"]);
        quiz.quiz = Some(2);
        let tl::enums::InputMedia::Poll(media) = quiz.input_media() else {
            panic!("not a poll");
        };
        assert_eq!(media.correct_answers, Some(vec![2]));
        let tl::enums::Poll::Poll(poll) = media.poll;
        assert!(poll.quiz && poll.public_voters && !poll.multiple_choice);
        assert_eq!(poll.answers.len(), 3);
    }
}

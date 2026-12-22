//! Sending a typed location or contact (messages.sendMedia).

use super::*;
use crate::convert::{contact_markdown, location_markdown};

/// Longest first or last name Telegram keeps.
const MAX_NAME_CHARS: usize = 64;

/// A location or contact typed by hand: Napas never asks the OS where it is.
#[derive(Clone, Debug, PartialEq)]
pub enum SharedMedia {
    Location { latitude: f64, longitude: f64 },
    Contact { phone: String, first_name: String, last_name: String },
}

impl SharedMedia {
    /// Decimal degrees, with a dot or a comma: latitude −90..90, longitude −180..180.
    pub fn location(latitude: &str, longitude: &str) -> Option<Self> {
        let parse = |value: &str, limit: f64| {
            value
                .trim()
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite() && value.abs() <= limit)
        };
        Some(Self::Location { latitude: parse(latitude, 90.0)?, longitude: parse(longitude, 180.0)? })
    }

    /// A phone of 5–15 digits (spaces, dashes and brackets dropped) and a first name.
    pub fn contact(phone: &str, first_name: &str, last_name: &str) -> Option<Self> {
        let phone = phone.trim();
        let plus = phone.starts_with('+');
        let digits: String = phone
            .strip_prefix('+')
            .unwrap_or(phone)
            .chars()
            .filter(|ch| !matches!(ch, ' ' | '-' | '(' | ')'))
            .collect();
        let (first_name, last_name) = (first_name.trim(), last_name.trim());
        let name_ok = |name: &str| name.chars().count() <= MAX_NAME_CHARS;
        ((5..=15).contains(&digits.len())
            && digits.bytes().all(|byte| byte.is_ascii_digit())
            && !first_name.is_empty()
            && name_ok(first_name)
            && name_ok(last_name))
        .then(|| Self::Contact {
            phone: if plus { format!("+{digits}") } else { digits },
            first_name: first_name.to_owned(),
            last_name: last_name.to_owned(),
        })
    }

    /// The body Napas shows for this media, the same as for a received one.
    pub fn preview(&self) -> String {
        match self {
            Self::Location { latitude, longitude } => location_markdown(*latitude, *longitude),
            Self::Contact { phone, first_name, last_name } => {
                contact_markdown(phone, first_name, last_name)
            }
        }
    }

    fn input(self) -> tl::enums::InputMedia {
        match self {
            Self::Location { latitude, longitude } => tl::types::InputMediaGeoPoint {
                geo_point: tl::types::InputGeoPoint { lat: latitude, long: longitude, accuracy_radius: None }
                    .into(),
            }
            .into(),
            Self::Contact { phone, first_name, last_name } => tl::types::InputMediaContact {
                phone_number: phone,
                first_name,
                last_name,
                vcard: String::new(),
            }
            .into(),
        }
    }
}

impl TelegramClient {
    pub fn send_shared(
        &self,
        row: &ChatMessage,
        media: SharedMedia,
    ) -> impl Future<Output = Result<ChatMessage>> + use<> {
        let client = self.client.clone();
        let session = self.session.clone();
        let own_id = self.account.id();
        let channel = row.message.channel.clone();
        let reply = row.reply_to.clone();
        async move {
            let peer = peer_ref(&session, &channel).await?;
            let reply = crate::convert::reply_target(peer.id, &channel, reply.as_ref())?;
            let input = InputMessage::new().media(media.input()).reply_to(reply);
            let message = client.send_message(peer, input).await?;
            message_model(&message, own_id)
                .map(|row| in_topic(row, &channel))
                .ok_or(TelegramError::MessageNotFound)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SharedMedia;

    #[test]
    fn coordinates_take_a_comma_and_stay_on_the_globe() {
        assert_eq!(
            SharedMedia::location(" 55,7558 ", "-37.6173"),
            Some(SharedMedia::Location { latitude: 55.7558, longitude: -37.6173 })
        );
        assert!(SharedMedia::location("90", "180").is_some());
        assert!(SharedMedia::location("-90", "-180").is_some());
        for (lat, lon) in [("90.01", "0"), ("0", "180.5"), ("NaN", "0"), ("0", "inf"), ("", "1"), ("a", "1")] {
            assert_eq!(SharedMedia::location(lat, lon), None, "{lat} {lon}");
        }
    }

    #[test]
    fn contacts_need_a_phone_and_a_first_name() {
        assert_eq!(
            SharedMedia::contact("+7 (999) 123-45-67", " Иван ", ""),
            Some(SharedMedia::Contact {
                phone: "+79991234567".into(),
                first_name: "Иван".into(),
                last_name: String::new(),
            })
        );
        assert!(SharedMedia::contact("12345", "A", "B").is_some());
        assert_eq!(SharedMedia::contact("1234", "A", ""), None);
        assert_eq!(SharedMedia::contact("1234567890123456", "A", ""), None);
        assert_eq!(SharedMedia::contact("+7 999 12x 45", "A", ""), None);
        assert_eq!(SharedMedia::contact("++79991234567", "A", ""), None);
        assert_eq!(SharedMedia::contact("+79991234567", "  ", "B"), None);
        assert_eq!(SharedMedia::contact("+79991234567", &"я".repeat(65), ""), None);
    }

    #[test]
    fn previews_link_the_map_and_escape_names() {
        let place = SharedMedia::Location { latitude: 55.7558, longitude: -37.6173 };
        assert_eq!(
            place.preview(),
            "📍 [55.75580, -37.61730](https://www.openstreetmap.org/?mlat=55.755800&mlon=-37.617300#map=16/55.755800/-37.617300)"
        );
        let card = SharedMedia::contact("+79991234567", "*Иван*", "").unwrap();
        assert_eq!(card.preview(), "👤 \\*Иван\\*\\, \\+79991234567");
    }
}

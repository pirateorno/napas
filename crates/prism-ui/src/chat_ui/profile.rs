//! The profile card of the open Telegram chat: who or what it is, its
//! counts and, for groups, its first members.

use prism_telegram::{ProfileCard, ProfileKind};

use super::*;

impl App {
    /// "Профиль" in the dialog options and the card's own close button.
    pub(super) fn profile_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.ui.button(cx, ids!(close_profile)).clicked(actions) {
            self.close_profile(cx);
            return true;
        }
        let Some(channel) = self
            .chat
            .channel
            .clone()
            .filter(|_| self.chat.dialog_options && self.chat.is_telegram())
        else {
            return false;
        };
        if !self.ui.button(cx, ids!(show_profile)).clicked(actions) {
            return false;
        }
        if self.queue_telegram_action(cx, Request::Profile(channel.clone())) {
            self.chat.profile = Some((channel, None));
            self.chat.dialog_options = false;
            self.refresh_chat(cx);
        }
        true
    }

    /// Closes the card; returns whether one was open.
    pub(super) fn close_profile(&mut self, cx: &mut Cx) -> bool {
        if self.chat.profile.take().is_none() {
            return false;
        }
        self.refresh_chat(cx);
        true
    }

    pub(super) fn profile_response(
        &mut self,
        cx: &mut Cx,
        channel: EntityId,
        card: Result<Box<ProfileCard>, String>,
    ) {
        let Some((open, text)) = &mut self.chat.profile else {
            return;
        };
        // A topic or comment thread asks for its forum or discussion group.
        if open != &channel
            && prism_telegram::split_topic(open).is_none_or(|(owner, _)| owner != channel)
        {
            return;
        }
        *text = Some(match card {
            Ok(card) => profile_text(&card, unix_millis() / 1000),
            Err(error) => format!("Не удалось загрузить профиль: {error}"),
        });
        self.refresh_chat(cx);
    }

    /// Shows the card while its chat is open.
    pub(super) fn render_profile(&self, cx: &mut Cx) {
        let shown = self
            .chat
            .profile
            .as_ref()
            .filter(|(channel, _)| self.chat.channel.as_ref() == Some(channel));
        self.ui
            .view(cx, ids!(chat_profile))
            .set_visible(cx, shown.is_some());
        let Some((channel, text)) = shown else {
            return;
        };
        let title = self
            .chat
            .snapshot
            .channels
            .iter()
            .find(|item| &item.id == channel)
            .map_or("Профиль", |item| item.name.as_str());
        self.ui.label(cx, ids!(profile_title)).set_text(cx, title);
        self.ui
            .label(cx, ids!(profile_body))
            .set_text(cx, text.as_deref().unwrap_or("Загружаю профиль…"));
    }
}

/// The card as text, one fact per line.
fn profile_text(card: &ProfileCard, now: i64) -> String {
    let mut lines = Vec::new();
    lines.push(
        match card.kind {
            ProfileKind::Person => "Пользователь",
            ProfileKind::Bot => "Бот",
            ProfileKind::Group => "Группа",
            ProfileKind::Channel => "Канал",
        }
        .to_owned(),
    );
    if let Some(username) = &card.username {
        lines.push(format!("@{username} · t.me/{username}"));
    }
    if let Some(phone) = &card.phone {
        lines.push(phone.clone());
    }
    if let Some(presence) = card
        .presence
        .and_then(|presence| presence_label(presence, now))
    {
        lines.push(presence);
    }
    if let Some(about) = &card.about {
        lines.push(String::new());
        lines.push(about.trim().to_owned());
        lines.push(String::new());
    }
    let mut counts = Vec::new();
    if let Some(members) = card.members {
        counts.push(format!(
            "{}: {members}",
            if card.kind == ProfileKind::Channel {
                "Подписчики"
            } else {
                "Участники"
            }
        ));
    }
    if let Some(admins) = card.admins {
        counts.push(format!("Администраторы: {admins}"));
    }
    if let Some(online) = card.online {
        counts.push(format!("В сети: {online}"));
    }
    if let Some(common) = card.common_chats {
        counts.push(format!("Общие чаты: {common}"));
    }
    if let Some(photos) = card.photos.filter(|&photos| photos > 0) {
        counts.push(format!("Фото профиля: {photos}"));
    }
    if !counts.is_empty() {
        lines.push(counts.join(" · "));
    }
    if let Some(role) = card.own_role {
        lines.push(role.to_owned());
    }
    if !card.participants.is_empty() {
        lines.push(String::new());
        lines.push("Участники:".to_owned());
        for member in &card.participants {
            let mut line = member.user.display_name.clone();
            if let Some(role) = &member.role {
                line.push_str(&format!(" — {role}"));
            }
            if let Some(presence) = presence_label(member.presence, now) {
                line.push_str(&format!(" · {presence}"));
            }
            lines.push(line);
        }
        let more = card
            .members
            .and_then(|members| usize::try_from(members).ok())
            .map_or(0, |members| members.saturating_sub(card.participants.len()));
        if more > 0 {
            lines.push(format!("и ещё {more}"));
        }
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use prism_core::model::{ServiceId, UnifiedUser};
    use prism_telegram::{ProfileMember, UserPresence};

    fn id(remote: &str) -> EntityId {
        EntityId {
            service: ServiceId("telegram".into()),
            remote: remote.into(),
        }
    }

    #[test]
    fn a_group_card_lists_counts_roles_and_the_rest_of_its_members() {
        let member = |name: &str, role: Option<&str>| ProfileMember {
            user: UnifiedUser {
                id: id(name),
                display_name: name.into(),
                avatar_url: None,
            },
            role: role.map(str::to_owned),
            presence: UserPresence::OnlineUntil(200),
        };
        let card = ProfileCard {
            channel: id("-1001"),
            kind: ProfileKind::Group,
            title: "Rust".into(),
            username: Some("rust_ru".into()),
            phone: None,
            about: Some("  Про Rust \n".into()),
            presence: None,
            members: Some(5),
            admins: Some(1),
            online: None,
            common_chats: None,
            photos: None,
            own_role: Some("Вы администратор"),
            participants: vec![member("Аня", Some("Создатель")), member("Борис", None)],
        };
        assert_eq!(
            profile_text(&card, 100),
            "Группа\n@rust_ru · t.me/rust_ru\n\nПро Rust\n\n\
             Участники: 5 · Администраторы: 1\nВы администратор\n\n\
             Участники:\nАня — Создатель · Онлайн\nБорис · Онлайн\nи ещё 3"
        );
    }
}

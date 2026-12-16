//! The profile box of a Telegram chat: who or what it is, its counts and,
//! for groups, its first members.

use prism_telegram::{ProfileCard, ProfileKind};

use super::*;

impl App {
    /// Opens the profile box of a chat, from its header avatar or title.
    pub(super) fn open_profile(&mut self, cx: &mut Cx, channel: EntityId) {
        if self.queue_telegram_action(cx, Request::Profile(channel.clone())) {
            self.chat.profile_photos.clear();
            self.show_profile_photo(cx);
            self.open_modal(cx, overlays::Modal::Profile(channel, None));
        }
    }

    /// Whether an answer for `channel` belongs to the open profile box.
    fn profile_open_for(&self, channel: &EntityId) -> bool {
        let Some(overlays::Modal::Profile(open, _)) = &self.chat.modal else {
            return false;
        };
        // A topic or comment thread asks for its forum or discussion group.
        open == channel
            || prism_telegram::split_topic(open).is_some_and(|(owner, _)| &owner == channel)
    }

    pub(super) fn profile_photos_response(
        &mut self,
        cx: &mut Cx,
        channel: EntityId,
        images: Vec<makepad_widgets::image_cache::ImageBuffer>,
    ) {
        if !self.profile_open_for(&channel) {
            return;
        }
        self.chat.profile_photos = images.into_iter().map(|i| i.into_new_texture(cx)).collect();
        self.chat.profile_photo_at = 0;
        self.show_profile_photo(cx);
    }

    fn show_profile_photo(&mut self, cx: &mut Cx) {
        let photos = &self.chat.profile_photos;
        let at = self.chat.profile_photo_at.min(photos.len().saturating_sub(1));
        self.ui.view(cx, ids!(profile_header)).set_visible(cx, !photos.is_empty());
        self.ui
            .image(cx, ids!(profile_photo))
            .set_texture(cx, photos.get(at).cloned());
        let many = photos.len() > 1;
        self.ui.button(cx, ids!(profile_prev)).set_visible(cx, many && at > 0);
        self.ui.button(cx, ids!(profile_next)).set_visible(cx, many && at + 1 < photos.len());
        self.ui.label(cx, ids!(profile_photo_count)).set_text(
            cx,
            &if many { format!("{} из {}", at + 1, photos.len()) } else { String::new() },
        );
        self.ui.widget(cx, ids!(modal)).redraw(cx);
    }

    pub(super) fn profile_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let step: isize = if self.ui.button(cx, ids!(profile_prev)).clicked(actions) {
            -1
        } else if self.ui.button(cx, ids!(profile_next)).clicked(actions) {
            1
        } else {
            return false;
        };
        if let Some(at) = self
            .chat
            .profile_photo_at
            .checked_add_signed(step)
            .filter(|&at| at < self.chat.profile_photos.len())
        {
            self.chat.profile_photo_at = at;
            self.show_profile_photo(cx);
        }
        true
    }

    pub(super) fn profile_response(
        &mut self,
        cx: &mut Cx,
        channel: EntityId,
        card: Result<Box<ProfileCard>, String>,
    ) {
        if !self.profile_open_for(&channel) {
            return;
        }
        let Some(overlays::Modal::Profile(_, text)) = &mut self.chat.modal else {
            return;
        };
        *text = Some(match card {
            Ok(card) => profile_text(&card, unix_millis() / 1000),
            Err(error) => format!("Не удалось загрузить профиль: {error}"),
        });
        self.render_overlays(cx);
    }
}

/// "Мой профиль" in the settings: name, username, bio and photo.
impl App {
    pub(super) fn own_profile_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        use crate::chat_worker::OwnProfileEdit;
        if self.ui.button(cx, ids!(settings_profile)).clicked(actions) {
            self.show_account_page(cx, true);
            self.edit_own_profile(cx, OwnProfileEdit::Load, "Загружаю профиль…");
            return true;
        }
        if self.ui.button(cx, ids!(settings_back)).clicked(actions) {
            self.show_account_page(cx, false);
            return true;
        }
        if self.ui.button(cx, ids!(settings_folders_open)).clicked(actions) {
            let folders = self.ui.view(cx, ids!(settings_folders));
            folders.set_visible(cx, !folders.visible());
            self.ui.widget(cx, ids!(modal)).redraw(cx);
            return true;
        }
        if self.ui.button(cx, ids!(own_save)).clicked(actions) {
            let Some(old) = self.chat.own_profile.clone() else {
                return true;
            };
            let field = |id| self.ui.text_input(cx, id).text().trim().to_owned();
            let profile = prism_telegram::OwnProfile {
                first_name: field(ids!(own_first)),
                last_name: field(ids!(own_last)),
                about: field(ids!(own_about)),
                username: field(ids!(own_username)).trim_start_matches('@').to_owned(),
                phone: old.phone.clone(),
            };
            if profile.first_name.is_empty() {
                self.own_status(cx, "Имя не может быть пустым");
            } else {
                self.chat.own_profile = Some(profile.clone());
                self.edit_own_profile(cx, OwnProfileEdit::Save(profile, old.username), "Сохраняю…");
            }
            return true;
        }
        if self.ui.button(cx, ids!(own_photo_delete)).clicked(actions) {
            self.edit_own_profile(cx, OwnProfileEdit::Photo(None), "Удаляю фото…");
            return true;
        }
        #[cfg(not(target_os = "android"))]
        if self.ui.button(cx, ids!(own_photo)).clicked(actions) {
            self.desktop_job(cx, || {
                DesktopResult::ProfilePhoto(
                    rfd::FileDialog::new()
                        .set_title("Новое фото профиля")
                        .add_filter("Изображения", &["jpg", "jpeg", "png", "webp"])
                        .pick_file(),
                )
            });
            return true;
        }
        false
    }

    /// Switches the settings box between its list and "Мой аккаунт".
    pub(super) fn show_account_page(&mut self, cx: &mut Cx, open: bool) {
        self.ui.view(cx, ids!(settings_home)).set_visible(cx, !open);
        self.ui.view(cx, ids!(own_profile_form)).set_visible(cx, open);
        self.ui.view(cx, ids!(settings_folders)).set_visible(cx, false);
        self.render_overlays(cx);
    }

    /// The account header of the settings box and the avatar of "Мой аккаунт".
    pub(super) fn render_settings_header(&self, cx: &mut Cx) {
        let user = self.chat.snapshot.users.first().filter(|_| self.chat.is_telegram());
        let name = user.map_or("", |user| user.display_name.as_str());
        // draw_chat already asks for the account photo; read what is cached.
        let photo = user.and_then(|user| self.chat.photos.get(&user.id).cloned().flatten());
        let initial: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
        for id in [ids!(settings_avatar), ids!(own_avatar)] {
            let avatar = self.ui.widget(cx, id);
            avatar.label(cx, ids!(avatar)).set_text(cx, &initial);
            bind_avatar_photo(cx, &avatar, photo.clone());
        }
        let own = self.chat.own_profile.as_ref();
        self.ui.label(cx, ids!(settings_name)).set_text(cx, name);
        self.ui.label(cx, ids!(own_name)).set_text(cx, name);
        self.ui
            .label(cx, ids!(settings_phone))
            .set_text(cx, own.map_or("", |own| own.phone.as_str()));
        self.ui.label(cx, ids!(settings_username)).set_text(
            cx,
            &own.filter(|own| !own.username.is_empty())
                .map_or(String::new(), |own| format!("@{}", own.username)),
        );
        self.ui
            .label(cx, ids!(own_phone))
            .set_text(cx, own.map_or("", |own| own.phone.as_str()));
    }

    pub(super) fn edit_own_profile(
        &mut self,
        cx: &mut Cx,
        edit: crate::chat_worker::OwnProfileEdit,
        status: &str,
    ) {
        if self.queue_telegram_action(cx, Request::OwnProfile(edit)) {
            self.own_status(cx, status);
        }
    }

    fn own_status(&self, cx: &mut Cx, text: &str) {
        self.ui.label(cx, ids!(own_status)).set_text(cx, text);
        self.ui.widget(cx, ids!(modal)).redraw(cx);
    }

    pub(super) fn own_profile_response(
        &mut self,
        cx: &mut Cx,
        result: Result<Option<prism_telegram::OwnProfile>, String>,
    ) {
        match result {
            Ok(Some(profile)) => {
                for (id, text) in [
                    (ids!(own_first), &profile.first_name),
                    (ids!(own_last), &profile.last_name),
                    (ids!(own_username), &profile.username),
                    (ids!(own_about), &profile.about),
                ] {
                    self.ui.text_input(cx, id).set_text(cx, text);
                }
                self.chat.own_profile = Some(profile);
                self.own_status(cx, "");
                self.render_settings_header(cx);
            }
            Ok(None) => {
                self.own_status(cx, "Сохранено");
                self.render_settings_header(cx);
            }
            Err(error) => self.own_status(cx, &format!("Не удалось: {error}")),
        }
    }
}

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

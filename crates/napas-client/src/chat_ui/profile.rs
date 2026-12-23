//! The side panel of a Telegram chat: who or what it is, its counts and,
//! for groups, its first members.

use napas_core::storage::OnlineSpan;
use napas_telegram::{ProfileCard, ProfileKind};

use super::*;

pub(super) const PANEL_WIDTH: f64 = 320.0;

impl App {
    /// Opens the side panel of a chat, from its header avatar or title.
    pub(super) fn open_profile(&mut self, cx: &mut Cx, channel: EntityId) {
        if self.queue_telegram_action(cx, Request::Profile(channel.clone())) {
            self.select_gallery(cx, None);
            self.chat.profile_photos.clear();
            self.chat.profile_photo_at = 0;
            for id in [ids!(profile_phone_row), ids!(profile_about_row), ids!(profile_username_row)] {
                self.ui.view(cx, id).set_visible(cx, false);
            }
            self.ui.label(cx, ids!(profile_status)).set_text(cx, "");
            self.ui.button(cx, ids!(profile_watch)).set_visible(cx, false);
            self.chat.profile_contact = None;
            self.render_profile_contact(cx);
            self.ui.label(cx, ids!(profile_presence)).set_visible(cx, false);
            self.close_stickers(cx);
            self.ui.label(cx, ids!(profile_body)).set_text(cx, "Загружаю профиль…");
            self.chat.profile = Some(channel);
            self.render_profile_header(cx);
            self.refresh_chat(cx);
        }
    }

    pub(super) fn close_profile(&mut self, cx: &mut Cx) -> bool {
        if self.chat.profile.take().is_none() {
            return false;
        }
        self.refresh_chat(cx);
        true
    }

    /// Shows the panel next to an open chat; a narrow window gives it the whole chat area.
    pub(super) fn render_profile_panel(&self, cx: &mut Cx) {
        let chat = &self.chat;
        let open = chat.is_telegram() && chat.channel.is_some() && chat.profile.is_some();
        self.ui.view(cx, ids!(conversation)).set_visible(cx, !(open && chat.compact));
        let panel = self.ui.view(cx, ids!(profile_panel));
        if let Some(mut panel) = panel.borrow_mut() {
            panel.walk.width = if chat.compact { Size::fill() } else { Size::Fixed(PANEL_WIDTH) };
        }
        panel.set_visible(cx, open);
        let other = chat.profile.as_ref().is_some_and(|id| chat.channel.as_ref() != Some(id));
        self.ui.button(cx, ids!(profile_message)).set_visible(cx, other);
    }

    /// Whether an answer for `channel` belongs to the open profile box.
    fn profile_open_for(&self, channel: &EntityId) -> bool {
        let Some(open) = &self.chat.profile else {
            return false;
        };
        // A topic or comment thread asks for its forum or discussion group.
        open == channel
            || napas_telegram::split_topic(open).is_some_and(|(owner, _)| &owner == channel)
    }

    pub(super) fn profile_channel(&self) -> Option<EntityId> {
        self.chat.profile.clone()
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
        self.render_profile_header(cx);
    }

    /// Avatar, name and the mute label of the open profile.
    fn render_profile_header(&mut self, cx: &mut Cx) {
        let Some(channel) = self.profile_channel() else { return };
        let name = self
            .chat
            .snapshot
            .channels
            .iter()
            .find(|item| item.id == channel)
            .map_or(String::new(), |item| item.name.clone());
        let photo = self
            .chat
            .profile_photos
            .first()
            .cloned()
            .or_else(|| self.chat.photos.get(&channel).cloned().flatten());
        let avatar = self.ui.widget(cx, ids!(profile_big_avatar));
        let initial: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
        avatar.label(cx, ids!(avatar)).set_text(cx, &initial);
        bind_avatar_photo(cx, &avatar, photo);
        self.ui.label(cx, ids!(profile_name)).set_text(cx, &name);
        let muted = self.chat.chat_muted(&channel, unix_millis() / 1000);
        let mute = self.ui.button(cx, ids!(profile_mute));
        mute.set_text(cx, if muted { "Включить звук" } else { "Без звука" });
        // Muting works for whole chats, not for a forum topic.
        mute.set_visible(cx, napas_telegram::split_topic(&channel).is_none());
        self.ui.widget(cx, ids!(profile_panel)).redraw(cx);
    }

    /// Opens the profile photos full screen, newest first.
    fn open_profile_photos(&mut self, cx: &mut Cx) {
        let Some(texture) = self.chat.profile_photos.first().cloned() else { return };
        let Some(channel) = self.profile_channel() else { return };
        self.chat.profile_photo_at = 0;
        self.chat.lightbox = Some(Lightbox {
            #[cfg(not(target_os = "android"))]
            channel: channel.clone(),
            #[cfg(not(target_os = "android"))]
            message: channel,
            #[cfg(not(target_os = "android"))]
            revealed: None,
            filename: String::new(),
            video: None,
            album: Vec::new(),
            at: 0,
            profile: true,
        });
        self.ui.button(cx, ids!(lightbox_save)).set_visible(cx, false);
        self.ui.view(cx, ids!(lightbox)).set_visible(cx, true);
        self.show_profile_lightbox(cx, texture);
    }

    pub(super) fn step_profile_photo(&mut self, cx: &mut Cx, step: isize) {
        let Some(at) = self
            .chat
            .profile_photo_at
            .checked_add_signed(step)
            .filter(|&at| at < self.chat.profile_photos.len())
        else {
            return;
        };
        self.chat.profile_photo_at = at;
        let texture = self.chat.profile_photos[at].clone();
        self.show_profile_lightbox(cx, texture);
    }

    fn show_profile_lightbox(&mut self, cx: &mut Cx, texture: Texture) {
        let (at, count) = (self.chat.profile_photo_at, self.chat.profile_photos.len());
        self.ui.image(cx, ids!(lightbox_image)).set_texture(cx, Some(texture));
        // Arrows only where there is a photo to go to.
        self.ui.button(cx, ids!(lightbox_prev)).set_visible(cx, at > 0);
        self.ui.button(cx, ids!(lightbox_next)).set_visible(cx, at + 1 < count);
        self.lightbox_status(cx, &format!("Фото профиля · {} из {count}", at + 1));
        self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
    }

    pub(super) fn profile_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let Some(channel) = self.profile_channel() else { return false };
        if self.ui.button(cx, ids!(profile_close)).clicked(actions) {
            return self.close_profile(cx);
        }
        if self.gallery_actions(cx, actions) { return true; }
        if self.ui.button(cx, ids!(profile_avatar_open)).clicked(actions) {
            self.open_profile_photos(cx);
            return true;
        }
        if self.ui.button(cx, ids!(profile_message)).clicked(actions) {
            if self.chat.channel.as_ref() != Some(&channel) {
                self.open_chat(cx, channel, None);
            }
            self.ui.text_input(cx, ids!(draft)).set_key_focus(cx);
            return true;
        }
        if self.ui.button(cx, ids!(profile_contact)).clicked(actions) {
            self.toggle_profile_contact(cx, channel);
            return true;
        }
        if self.ui.button(cx, ids!(profile_mute)).clicked(actions) {
            let muted = self.chat.chat_muted(&channel, unix_millis() / 1000);
            // The label follows the server's answer.
            self.queue_telegram_action(cx, Request::MuteChat(channel, if muted { 0 } else { i32::MAX }));
            return true;
        }
        if self.ui.button(cx, ids!(profile_watch)).clicked(actions) {
            let watched = self.chat.profile_watched == Some(true);
            self.queue_telegram_action(cx, Request::Presence(channel, Some(!watched)));
            return true;
        }
        let more = self.ui.button(cx, ids!(profile_more));
        if more.clicked(actions) {
            let rect = more.area().rect(cx);
            self.open_dialog_menu(cx, channel, rect.pos + dvec2(0.0, rect.size.y + 4.0), true);
            return true;
        }
        false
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
        if let Ok(card) = &card {
            if card.kind == ProfileKind::Person {
                self.queue_telegram_action(cx, Request::Presence(channel.clone(), None));
            }
            self.chat.profile_contact = card.contact;
            self.render_profile_contact(cx);
            let now = unix_millis() / 1000;
            let status = card.presence.and_then(|p| presence_label(p, now)).or_else(|| {
                card.members.map(|n| {
                    let word = if card.kind == ProfileKind::Channel { "подписчиков" } else { "участников" };
                    format!("{n} {word}")
                })
            });
            self.ui.label(cx, ids!(profile_status)).set_text(cx, &status.unwrap_or_default());
            let username = card.username.as_ref().map(|u| format!("@{u}"));
            for (row, label, value) in [
                (ids!(profile_phone_row), ids!(profile_phone), card.phone.clone()),
                (ids!(profile_about_row), ids!(profile_about), card.about.as_ref().map(|a| a.trim().to_owned())),
                (ids!(profile_username_row), ids!(profile_username), username),
            ] {
                self.ui.view(cx, row).set_visible(cx, value.is_some());
                self.ui.label(cx, label).set_text(cx, value.as_deref().unwrap_or(""));
            }
        }
        let text = match card {
            Ok(card) => profile_text(&card, unix_millis() / 1000),
            Err(error) => format!("Не удалось загрузить профиль: {error}"),
        };
        self.ui.label(cx, ids!(profile_body)).set_text(cx, &text);
        self.render_profile_header(cx);
    }
}

impl App {
    /// The presence tracker's answer for the open profile: watch button and the last day.
    pub(super) fn presence_response(&mut self, cx: &mut Cx, user: EntityId, watched: bool, spans: Vec<OnlineSpan>) {
        if !self.profile_open_for(&user) {
            return;
        }
        self.chat.profile_watched = Some(watched);
        let watch = self.ui.button(cx, ids!(profile_watch));
        watch.set_visible(cx, true);
        watch.set_text(cx, if watched { "Не следить" } else { "Следить" });
        let summary = presence_summary(&spans, unix_millis() / 1000, local_offset_seconds());
        let label = self.ui.label(cx, ids!(profile_presence));
        label.set_visible(cx, watched || !spans.is_empty());
        label.set_text(cx, &summary);
        self.ui.redraw(cx);
    }
}

/// «Онлайн за сутки: 2 раза, 1 ч 05 мин. Последний: 14:05–14:30» (local time).
fn presence_summary(spans: &[OnlineSpan], now: i64, local_offset: i32) -> String {
    if spans.is_empty() {
        return "За сутки в сети не замечен (журнал пишется, пока Napas открыт)".into();
    }
    let since = now - 86_400;
    let total: i64 = spans.iter().map(|span| span.to.unwrap_or(now).min(now) - span.from.max(since)).map(|s| s.max(0)).sum();
    let clock = |at: i64| {
        let minute = (at + i64::from(local_offset)).rem_euclid(86_400) / 60;
        format!("{:02}:{:02}", minute / 60, minute % 60)
    };
    let last = spans.last().unwrap();
    let last = match last.to {
        Some(to) => format!("{}–{}", clock(last.from), clock(to)),
        None => format!("с {} и сейчас", clock(last.from)),
    };
    let (hours, minutes) = (total / 3600, total % 3600 / 60);
    let time = if hours > 0 { format!("{hours} ч {minutes:02} мин") } else { format!("{minutes} мин") };
    format!("Онлайн за сутки: {} раз(а), {time}. Последний: {last}", spans.len())
}

#[cfg(test)]
mod presence_tests {
    use super::*;

    #[test]
    fn summarizes_the_last_day() {
        let now = 100_000;
        let spans = [
            OnlineSpan { from: now - 90_000, to: Some(now - 86_000) },
            OnlineSpan { from: now - 3_600, to: Some(now - 1_800) },
            OnlineSpan { from: now - 60, to: None },
        ];
        // The first span is cut to the last 24 hours: 400 s + 1800 s + 60 s = 37 min.
        assert_eq!(
            presence_summary(&spans, now, 0),
            "Онлайн за сутки: 3 раз(а), 37 мин. Последний: с 03:45 и сейчас"
        );
        assert!(presence_summary(&[], now, 0).starts_with("За сутки"));
    }
}

/// "Мой профиль" in the settings: name, username, bio and photo.
/// The profile form: first name, last name, username, about.
pub(super) const OWN_FIELDS: [&[LiveId]; 4] = [ids!(own_first), ids!(own_last), ids!(own_username), ids!(own_about)];

impl App {
    pub(super) fn own_profile_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        use crate::chat_worker::OwnProfileEdit;
        if self.ui.button(cx, ids!(own_save)).clicked(actions) {
            let Some(old) = self.chat.own_profile.clone() else {
                return true;
            };
            let field = |id| self.ui.text_input(cx, id).text().trim().to_owned();
            let profile = napas_telegram::OwnProfile {
                first_name: field(ids!(own_first)),
                last_name: field(ids!(own_last)),
                about: field(ids!(own_about)),
                username: field(ids!(own_username)).trim_start_matches('@').to_owned(),
                phone: old.phone.clone(),
                birthday: old.birthday.clone(),
            };
            if profile.first_name.is_empty() {
                self.own_status(cx, "Имя не может быть пустым");
            } else {
                // The confirmed profile changes only when the server answers.
                self.chat.own_shown = OWN_FIELDS.map(|id| self.ui.text_input(cx, id).text());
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

    /// The profile button of the rail: the account's card over the chats.
    pub(super) fn open_my_profile(&mut self, cx: &mut Cx) {
        self.chat.modal = Some(super::overlays::Modal::Me);
        self.ui.label(cx, ids!(me_status)).set_visible(cx, false);
        self.edit_own_profile(cx, crate::chat_worker::OwnProfileEdit::Load, "Загружаю профиль…");
        self.render_overlays(cx);
    }

    pub(super) fn render_my_profile(&self, cx: &mut Cx) {
        let user = self.chat.snapshot.users.first();
        let name = user.map_or("", |user| user.display_name.as_str());
        let avatar = self.ui.widget(cx, ids!(me_avatar));
        let initial: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
        avatar.label(cx, ids!(avatar)).set_text(cx, &initial);
        bind_avatar_photo(cx, &avatar, user.and_then(|user| self.chat.photos.get(&user.id).cloned().flatten()));
        self.ui.label(cx, ids!(me_name)).set_text(cx, name);
        let own = self.chat.own_profile.clone().unwrap_or_default();
        let username = if own.username.is_empty() { String::new() } else { format!("@{}", own.username) };
        let id = user.map_or(String::new(), |user| user.id.remote.rsplit(':').next().unwrap_or_default().to_owned());
        for (label, text) in [
            (ids!(me_phone), own.phone),
            (ids!(me_username), username),
            (ids!(me_birthday), own.birthday),
            (ids!(me_about), own.about),
            (ids!(me_id), id),
        ] {
            let label = self.ui.label(cx, label);
            label.set_text(cx, if text.is_empty() { "—" } else { &text });
        }
        self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
    }

    pub(super) fn my_profile_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if !matches!(self.chat.modal, Some(super::overlays::Modal::Me)) {
            return false;
        }
        for (button, page) in [
            (ids!(me_edit), super::settings::SettingsPage::Profile),
            (ids!(me_settings), super::settings::SettingsPage::Look),
        ] {
            if self.ui.button(cx, button).clicked(actions) {
                self.close_modal(cx);
                self.open_settings(cx, page);
                return true;
            }
        }
        if self.ui.button(cx, ids!(me_saved)).clicked(actions) {
            self.close_modal(cx);
            self.open_saved_messages(cx);
            return true;
        }
        false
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
        self.ui.widget(cx, ids!(settings_screen)).redraw(cx);
    }

    pub(super) fn own_profile_response(
        &mut self,
        cx: &mut Cx,
        result: Result<Option<napas_telegram::OwnProfile>, String>,
    ) {
        match result {
            Ok(Some(profile)) => {
                let server = [&profile.first_name, &profile.last_name, &profile.username, &profile.about].map(String::clone);
                for ((id, text), shown) in OWN_FIELDS.into_iter().zip(&server).zip(&self.chat.own_shown) {
                    let input = self.ui.text_input(cx, id);
                    // Typed since the request left: the answer must not erase it.
                    if input.text() == *shown {
                        input.set_text(cx, text);
                    }
                }
                self.chat.own_shown = server;
                self.chat.own_profile = Some(profile);
                self.own_status(cx, "");
                self.render_settings_header(cx);
                self.render_my_profile(cx);
            }
            Ok(None) => {
                self.own_status(cx, "Сохранено");
                self.render_settings_header(cx);
            }
            Err(error) => {
                let text = format!("Не удалось: {error}");
                let status = self.ui.label(cx, ids!(me_status));
                status.set_text(cx, &text);
                status.set_visible(cx, true);
                self.own_status(cx, &text);
            }
        }
    }
}

/// What the rows above do not show: kind, counts, role and members.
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
    use napas_core::model::{ServiceId, UnifiedUser};
    use napas_telegram::{ProfileMember, UserPresence};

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
            contact: None,
            participants: vec![member("Аня", Some("Создатель")), member("Борис", None)],
        };
        assert_eq!(
            profile_text(&card, 100),
            "Группа\n\
             Участники: 5 · Администраторы: 1\nВы администратор\n\n\
             Участники:\nАня — Создатель · Онлайн\nБорис · Онлайн\nи ещё 3"
        );
    }
}

#[cfg(all(test, windows, feature = "fixture-preview", feature = "telegram"))]
#[test]
fn an_answer_does_not_erase_what_was_typed_since() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    let profile = |first: &str, about: &str| {
        Ok(Some(napas_telegram::OwnProfile { first_name: first.into(), about: about.into(), ..Default::default() }))
    };
    let text = |app: &App, cx: &Cx, id| app.ui.text_input(cx, id).text();
    app.own_profile_response(&mut cx, profile("Аня", "старое"));
    assert_eq!(text(&app, &cx, ids!(own_first)), "Аня");
    app.ui.text_input(&cx, ids!(own_about)).set_text(&mut cx, "печатаю");
    app.own_profile_response(&mut cx, profile("Анна", "старое"));
    assert_eq!(text(&app, &cx, ids!(own_first)), "Анна", "an untouched field follows the server");
    assert_eq!(text(&app, &cx, ids!(own_about)), "печатаю");
}

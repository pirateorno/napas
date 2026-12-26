//! The profile box of a Telegram chat: who or what it is, what it holds and,
//! for groups, its first members.

use napas_core::storage::OnlineSpan;
use napas_telegram::{ProfileCard, ProfileKind};

use super::*;

const PANEL_WIDTH: f64 = 420.0;
const PANEL_HEIGHT: f64 = 760.0;

impl App {
    /// Opens the box of a chat, from its header avatar or title.
    pub(super) fn open_profile(&mut self, cx: &mut Cx, channel: EntityId) {
        if self.queue_telegram_action(cx, Request::Profile(channel.clone())) {
            self.select_gallery(cx, None);
            self.chat.profile_photos.clear();
            self.chat.profile_photo_at = 0;
            self.chat.profile_card = None;
            self.render_card(cx);
            self.show_stories(cx, Vec::new());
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

    /// The box is as tall as what it holds, within the window; a narrow window gives it the width.
    pub(super) fn render_profile_panel(&self, cx: &mut Cx) {
        let chat = &self.chat;
        let open = chat.is_telegram() && chat.profile.is_some();
        let height = if chat.window_height > 0.0 { (chat.window_height - 60.0).clamp(240.0, PANEL_HEIGHT) } else { PANEL_HEIGHT };
        // The rest is the title line and the padding.
        let content = height - 76.0;
        if let Some(mut view) = self.ui.view(cx, ids!(profile_scroll)).borrow_mut() {
            view.walk.height = Size::Fit { min: None, max: Some(FitBound::Abs(content)) };
        }
        if let Some(mut view) = self.ui.view(cx, ids!(gallery_panel)).borrow_mut() {
            view.walk.height = Size::Fixed(content);
        }
        let panel = self.ui.view(cx, ids!(profile_panel));
        if let Some(mut panel) = panel.borrow_mut() {
            panel.walk.width = if chat.compact { Size::fill() } else { Size::Fixed(PANEL_WIDTH) };
        }
        let layer = self.ui.view(cx, ids!(profile_layer));
        if layer.visible() != open {
            layer.set_visible(cx, open);
            self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
        }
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
            .map(|item| item.name.clone())
            .or_else(|| self.chat.profile_card.as_ref().map(|card| card.title.clone()))
            .unwrap_or_default();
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
            stories: Vec::new(),
        });
        self.ui.button(cx, ids!(lightbox_save)).set_visible(cx, false);
        self.ui.view(cx, ids!(lightbox)).set_visible(cx, true);
        self.show_profile_lightbox(cx, texture);
    }

    fn show_stories(&mut self, cx: &mut Cx, stories: Vec<napas_telegram::Story>) {
        let button = self.ui.button(cx, ids!(profile_stories));
        button.set_visible(cx, !stories.is_empty());
        button.set_text(cx, &format!("Смотреть истории: {}", stories.len()));
        self.chat.profile_stories = stories;
    }

    /// Shows one story full screen.
    pub(super) fn open_story(
        &mut self,
        cx: &mut Cx,
        (channel, name): (EntityId, String),
        stories: Vec<napas_telegram::Story>,
        at: usize,
    ) {
        let Some(story) = stories.get(at).cloned() else { return };
        self.chat.story_peer = Some((channel.clone(), name.clone()));
        // Also stops the video of the story before.
        self.close_lightbox(cx);
        self.chat.lightbox_revision += 1;
        let count = stories.len();
        let mut title = format!("История {} из {count} · {}", at + 1, dialog_time(story.sent_at_ms));
        if !story.caption.is_empty() {
            title += " · ";
            title += &story.caption.split_whitespace().collect::<Vec<_>>().join(" ");
        }
        self.chat.lightbox = Some(Lightbox {
            #[cfg(not(target_os = "android"))]
            channel: channel.clone(),
            #[cfg(not(target_os = "android"))]
            message: channel.clone(),
            #[cfg(not(target_os = "android"))]
            revealed: None,
            filename: title,
            video: story.video.then_some(VideoKind::Plain),
            album: Vec::new(),
            at,
            profile: false,
            stories,
        });
        self.ui.button(cx, ids!(lightbox_prev)).set_visible(cx, at > 0);
        self.ui.button(cx, ids!(lightbox_next)).set_visible(cx, at + 1 < count);
        self.ui.button(cx, ids!(lightbox_save)).set_visible(cx, false);
        if story.video {
            self.show_video_panel(cx, &name);
        }
        self.ui.view(cx, ids!(lightbox)).set_visible(cx, true);
        let sent = self.chat.send(Request::Story(self.chat.lightbox_revision, channel, story.id, story.video));
        self.lightbox_status(cx, if sent { "Загружаю историю…" } else { "История недоступна" });
        self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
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
        let link = actions.iter().filter_map(|action| action.as_widget_action()).find_map(|action| {
            // Links of messages belong to their list.
            match action.cast::<HtmlLinkAction>() {
                HtmlLinkAction::Clicked { url, .. } if action.group.is_none() => Some(url),
                _ => None,
            }
        });
        if let Some(url) = link.filter(|url| markdown::is_web_link(url)) {
            if !self.follow_link(cx, &url) {
                self.open_web_link(cx, &url);
            }
            return true;
        }
        let picked = self.ui.flat_list(cx, ids!(member_list)).items_with_actions(actions).into_iter()
            .find_map(|(at, item)| item.button(cx, ids!(member_open)).clicked(actions).then_some(at.0 as usize));
        if let Some(at) = picked
            && let Some(user) = self.chat.profile_card.as_ref().and_then(|card| card.participants.get(at)).map(|member| member.user.id.clone())
        {
            self.open_profile(cx, user);
            return true;
        }
        if self.ui.button(cx, ids!(profile_id)).clicked(actions) {
            cx.copy_to_clipboard(&shown_id(&channel));
            self.ui.label(cx, ids!(profile_id_note)).set_text(cx, "Скопировано");
            self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
            return true;
        }
        let leave = self.ui.button(cx, ids!(profile_leave));
        if leave.clicked(actions) {
            if self.chat.remove_dialog.as_ref() == Some(&channel) {
                self.chat.remove_dialog = None;
                self.close_profile(cx);
                self.queue_telegram_action(cx, Request::DeleteDialog(channel));
            } else {
                self.chat.remove_dialog = Some(channel);
                leave.set_text(cx, "Точно?");
            }
            return true;
        }
        if self.ui.button(cx, ids!(profile_avatar_open)).clicked(actions) {
            self.open_profile_photos(cx);
            return true;
        }
        if self.ui.button(cx, ids!(profile_stories)).clicked(actions) {
            let name = self.ui.label(cx, ids!(profile_name)).text();
            self.open_story(cx, (channel, name), self.chat.profile_stories.clone(), 0);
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
            self.show_stories(cx, card.stories.clone());
            self.chat.profile_contact = card.contact;
            self.render_profile_contact(cx);
            let now = unix_millis() / 1000;
            let status = card.presence.and_then(|p| presence_label(p, now)).or_else(|| {
                card.members.map(|n| {
                    let count = u32::try_from(n).unwrap_or(0);
                    let word = if card.kind == ProfileKind::Channel {
                        super::rows::plural(count, "подписчик", "подписчика", "подписчиков")
                    } else {
                        super::rows::plural(count, "участник", "участника", "участников")
                    };
                    match card.online {
                        Some(online) => format!("{n} {word}, {online} в сети"),
                        None => format!("{n} {word}"),
                    }
                })
            });
            let status = status.or_else(|| (card.kind == ProfileKind::Bot).then(|| "бот".into()));
            self.ui.label(cx, ids!(profile_status)).set_text(cx, &status.unwrap_or_default());
            let username = card.username.as_ref().map(|u| format!("@{u}"));
            for (row, label, value) in [
                (ids!(profile_phone_row), ids!(profile_phone), card.phone.clone()),
                (ids!(profile_username_row), ids!(profile_username), username),
            ] {
                self.ui.view(cx, row).set_visible(cx, value.is_some());
                self.ui.label(cx, label).set_text(cx, value.as_deref().unwrap_or(""));
            }
            self.ui.view(cx, ids!(profile_about_row)).set_visible(cx, card.about.is_some());
            let about = card.about.as_deref().map(|about| linked(about.trim())).unwrap_or_default();
            self.ui.widget(cx, ids!(profile_about)).set_text(cx, &about);
            let person = matches!(card.kind, ProfileKind::Person | ProfileKind::Bot);
            self.ui.label(cx, ids!(profile_about_note)).set_text(cx, if person { "О себе" } else { "Описание" });
        }
        let text = match &card {
            Ok(card) => profile_text(card),
            Err(error) => format!("Не удалось загрузить профиль: {error}"),
        };
        let body = self.ui.label(cx, ids!(profile_body));
        body.set_visible(cx, !text.is_empty());
        body.set_text(cx, &text);
        self.chat.profile_card = card.ok();
        self.render_card(cx);
        self.render_profile_header(cx);
    }
}

impl App {
    /// The presence tracker's answer for the open profile: watch button and the last day.
    pub(super) fn presence_response(&mut self, cx: &mut Cx, user: EntityId, watched: bool, mut spans: Vec<OnlineSpan>) {
        if !self.profile_open_for(&user) {
            return;
        }
        let day_ago = unix_millis() / 1000 - 86_400;
        spans.retain(|span| span.to.is_none_or(|to| to >= day_ago));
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
/// The number people know the chat by; a topic has its forum's.
fn shown_id(channel: &EntityId) -> String {
    let owner = napas_telegram::split_topic(channel).map_or_else(|| channel.clone(), |(owner, _)| owner);
    owner.remote.rsplit(':').next().unwrap_or_default().to_owned()
}

/// Plain text as markup with its links and @names clickable.
fn linked(text: &str) -> String {
    use napas_core::entities::{Kind, extract};
    let escape = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\n', "<br />");
    let mut html = String::new();
    let mut done = 0;
    for found in extract(text) {
        if found.range.start < done {
            continue;
        }
        let range = found.range;
        let shown = &text[range.clone()];
        let url = match found.kind {
            Kind::Username if shown.starts_with('@') => format!("https://t.me/{}", &shown[1..]),
            Kind::Url | Kind::Invite | Kind::Domain | Kind::Username if shown.contains("://") => shown.to_owned(),
            Kind::Url | Kind::Invite | Kind::Domain | Kind::Username => format!("https://{shown}"),
            _ => String::new(),
        };
        html += &escape(&text[done..range.start]);
        if markdown::is_web_link(&url) {
            html += &format!("<a href=\"{}\">{}</a>", escape(&url), escape(shown));
        } else {
            html += &escape(shown);
        }
        done = range.end;
    }
    html + &escape(&text[done..])
}

impl App {
    /// What the box shows of the card below the name: the id, counts and members.
    fn render_card(&mut self, cx: &mut Cx) {
        self.chat.remove_dialog = None;
        let card = self.chat.profile_card.as_deref();
        self.ui.view(cx, ids!(profile_id_row)).set_visible(cx, card.is_some());
        if let Some(card) = card {
            self.ui.button(cx, ids!(profile_id)).set_text(cx, &shown_id(&card.channel));
            // Where Telegram's data centers are, from its documentation.
            let place = match card.dc {
                Some(dc @ (1 | 3)) => format!("ID · DC{dc}, Майами"),
                Some(dc @ (2 | 4)) => format!("ID · DC{dc}, Амстердам"),
                Some(5) => "ID · DC5, Сингапур".into(),
                _ => "ID".into(),
            };
            self.ui.label(cx, ids!(profile_id_note)).set_text(cx, &place);
        }
        self.render_counts(cx);
        let group = card.is_some_and(|card| matches!(card.kind, ProfileKind::Group | ProfileKind::Channel));
        let leave = self.ui.button(cx, ids!(profile_leave));
        leave.set_visible(cx, group);
        leave.set_text(cx, "Покинуть");
        let people = card.map_or(&[][..], |card| &card.participants);
        let shown = people.len();
        let total = card.and_then(|card| card.members).and_then(|count| usize::try_from(count).ok()).unwrap_or(shown);
        // A big group that hides its members still names its admins.
        let admins = total > shown && people.iter().all(|member| member.role.is_some());
        self.ui.view(cx, ids!(profile_members)).set_visible(cx, shown > 0);
        self.ui.label(cx, ids!(members_title)).set_text(cx, if admins { "АДМИНИСТРАТОРЫ" } else { "УЧАСТНИКИ" });
        let more = self.ui.label(cx, ids!(members_more));
        more.set_visible(cx, total > shown && !admins);
        more.set_text(cx, &format!("и ещё {}", total.saturating_sub(shown)));
        self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
    }

    pub(super) fn draw_members(&mut self, cx: &mut Cx2d, scope: &mut Scope, list: &mut FlatList) {
        let Some(card) = self.chat.profile_card.take() else { return };
        let now = unix_millis() / 1000;
        for (at, member) in card.participants.iter().enumerate() {
            let Some(item) = list.item(cx, LiveId(at as u64), id!(MemberRow)) else { continue };
            let name = &member.user.display_name;
            let presence = presence_label(member.presence, now).unwrap_or_else(|| "не в сети".into());
            let initial: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
            for (label, text) in [
                (ids!(contact_name), name.as_str()),
                (ids!(contact_presence), &presence),
                (ids!(member_role), member.role.as_deref().unwrap_or("")),
                (ids!(avatar), &initial),
            ] {
                let label = item.widget(cx, label);
                set_content(cx, label, text);
            }
            let photo = self.chat.avatar_photo(&member.user.id);
            bind_avatar_photo(cx, &item, photo);
            item.draw_all(cx, scope);
        }
        self.chat.profile_card = Some(card);
    }
}

/// What has no line of its own in the box.
fn profile_text(card: &ProfileCard) -> String {
    let mut parts = Vec::new();
    parts.extend(card.own_role.map(str::to_owned));
    parts.extend(card.admins.map(|admins| format!("Администраторы: {admins}")));
    parts.extend(card.common_chats.map(|common| format!("Общие чаты: {common}")));
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use napas_core::model::ServiceId;

    fn id(remote: &str) -> EntityId {
        EntityId {
            service: ServiceId("telegram".into()),
            remote: remote.into(),
        }
    }

    #[test]
    fn a_description_keeps_its_links_and_nothing_else_of_markup() {
        assert_eq!(
            linked("Канал: @khmlv_live\nПравила: telegra.ph/Pravila-chatu-03-15 <b> & a@b.com"),
            "Канал: <a href=\"https://t.me/khmlv_live\">@khmlv_live</a><br />\
             Правила: <a href=\"https://telegra.ph/Pravila-chatu-03-15\">telegra.ph/Pravila-chatu-03-15</a> &lt;b&gt; &amp; a@b.com"
        );
        assert_eq!(linked("https://example.com/a?b=1&c=2"), "<a href=\"https://example.com/a?b=1&amp;c=2\">https://example.com/a?b=1&amp;c=2</a>");
        for link in ["https://t.me/durov", "https://etherscan.io/address/0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed"] {
            assert_eq!(linked(link), format!("<a href=\"{link}\">{link}</a>"));
        }
        assert_eq!(linked("t.me/durov"), "<a href=\"https://t.me/durov\">t.me/durov</a>");
        assert_eq!(shown_id(&id("-1001")), "-1001");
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

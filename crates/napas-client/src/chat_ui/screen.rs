//! Screen-level state: service switching, the home page and the chat chrome refresh.

use super::*;

impl App {
    pub(crate) fn status(&self, cx: &mut Cx, text: &str) {
        let label = self.ui.label(cx, ids!(status));
        label.set_text(cx, text);
        // An empty line would still push the composer away from the last message.
        label.set_visible(cx, !text.is_empty());
    }

    pub(crate) fn show_home(&mut self, cx: &mut Cx, visible: bool) {
        self.chat.home = visible;
        self.chat.settings = None;
        self.finish_note(cx);
        self.close_board_menu(cx);
        self.chat.board.open = false;
        #[cfg(all(windows, feature = "spotify"))]
        {
            self.chat.music.open = false;
        }
        self.refresh_screen(cx);
        if visible {
            self.stop_typing(cx);
            self.request_cache(cx, false);
        }
        self.refresh_chat(cx);
        #[cfg(feature = "telegram")]
        self.update_island(cx);
    }

    pub(crate) fn refresh_screen(&mut self, cx: &mut Cx) {
        #[cfg(all(windows, feature = "spotify"))]
        let music = self.chat.home && self.chat.music.open;
        #[cfg(not(all(windows, feature = "spotify")))]
        let music = false;
        self.ui.view(cx, ids!(music_screen)).set_visible(cx, music);
        let board = self.chat.home && self.chat.board.open;
        let home = self.chat.home;
        let settings = self.chat.settings.is_some();
        self.ui.view(cx, ids!(settings_screen)).set_visible(cx, settings);
        let telegram = self.chat.is_telegram();
        let discord_login = !home && !telegram && self.login.screen_visible;
        #[cfg(feature = "telegram")]
        let telegram_login = !home && telegram && self.chat.telegram.screen_visible;
        #[cfg(not(feature = "telegram"))]
        let telegram_login = false;
        if home || discord_login || telegram_login {
            self.clear_message_pointer(cx);
        }
        self.ui.view(cx, ids!(home_screen)).set_visible(cx, home && !music && !board && !settings);
        self.ui.view(cx, ids!(board_screen)).set_visible(cx, board && !settings);
        self.ui
            .view(cx, ids!(login_screen))
            .set_visible(cx, discord_login);
        self.ui
            .view(cx, ids!(telegram_screen))
            .set_visible(cx, telegram_login);
        self.ui
            .view(cx, ids!(chat_root))
            .set_visible(cx, !home && !discord_login && !telegram_login);
        self.ui.redraw(cx);
    }

    pub(crate) fn request_cache(&mut self, cx: &mut Cx, clear: bool) {
        if !self.chat.cache_pending && self.chat.send(Request::Cache(clear)) {
            self.chat.cache_pending = true;
            self.ui.button(cx, ids!(clear_cache)).set_enabled(cx, false);
            self.ui.label(cx, ids!(cache_size)).set_text(
                cx,
                if clear {
                    "Очищаю…"
                } else {
                    "Вычисляю размер…"
                },
            );
        }
    }

    pub(crate) fn toggle_module(&mut self, cx: &mut Cx, service: Service, enabled: bool) {
        if self.chat.enabled(service) != enabled
            && self.chat.send(Request::SetModule(service, enabled))
        {
            self.chat.disabled[service.index()] = !enabled;
            if service == self.chat.service && !enabled {
                self.chat.reopen_service = true;
            }
            if service == Service::Discord {
                if enabled {
                    self.start_login(cx);
                } else {
                    self.stop_login(cx);
                }
            }
            #[cfg(feature = "telegram")]
            if service == Service::Telegram && !enabled {
                self.chat.telegram_name = None;
            }
        }
        self.refresh_chat(cx);
    }

    pub(crate) fn refresh_chat(&mut self, cx: &mut Cx) {
        #[cfg(feature = "telegram")]
        self.render_stories(cx);
        if let Some(requested) = &mut self.chat.deferred_refresh {
            *requested = true;
            return;
        }
        if self.chat.home {
            self.render_home(cx);
        }
        #[cfg(feature = "telegram")]
        if self.chat.picker.open && !self.can_pick_sticker() {
            self.close_stickers(cx);
        }
        #[cfg(feature = "telegram")]
        self.sync_suggestions(cx);
        let align_top = !self.chat.query.is_empty() || self.chat.tab == Tab::Friends;
        if self.chat.align_chat_top != align_top {
            self.chat.align_chat_top = align_top;
            {
                let mut target = self.ui.widget(cx, ids!(chat)).clone();
                script_apply_eval!(cx,target,{align_top_when_empty: #(align_top)});
            }
            self.ui
                .portal_list(cx, ids!(chat))
                .set_tail_range(!align_top && self.chat.anchor.is_none());
        }
        let chat = &self.chat;
        let telegram = chat.is_telegram();
        let unread = chat.open_unread_count();
        let badge = self.ui.widget(cx, ids!(down_badge));
        set_visibility(cx, badge, unread > 0);
        if unread > 0 {
            let label = self.ui.widget(cx, ids!(down_count));
            set_content(cx, label, &unread.to_string());
        }
        self.ui.button(cx, ids!(attach_file)).set_visible(cx, cfg!(not(target_os = "android")));
        self.ui.button(cx, ids!(attach_open)).set_visible(
            cx,
            cfg!(feature = "telegram")
                && telegram
                && chat.channel.is_some()
                && !matches!(chat.compose, Some(Compose::Edit(_))),
        );
        #[cfg(feature = "telegram")]
        self.show_poll_button(cx);
        #[cfg(feature = "telegram")]
        self.show_upload(cx);
        let chat = &self.chat;
        #[cfg(feature = "telegram")]
        {
            let attachment = chat
                .channel
                .as_ref()
                .and_then(|channel| chat.attachment_drafts.get(channel))
                .filter(|_| {
                    !matches!(chat.compose, Some(Compose::Edit(_)))
                        && telegram
                        && chat.query.is_empty()
                });
            set_visibility(
                cx,
                self.ui.widget(cx, ids!(attachment_draft)),
                attachment.is_some(),
            );
            if let Some(attachment) = attachment {
                let mode = if !attachment.extra.is_empty() {
                    format!(
                        "Альбом · {} {}",
                        attachment.extra.len() + 1,
                        if attachment.as_photo {
                            "фото"
                        } else {
                            "файлов"
                        }
                    )
                } else if attachment.as_photo {
                    "Фото".into()
                } else {
                    "Файл".into()
                };
                set_content(
                    cx,
                    self.ui.widget(cx, ids!(attachment_name)),
                    &format!("{mode} · {}", attachment.filename),
                );
                let switch = self.ui.button(cx, ids!(attachment_mode));
                switch.set_visible(cx, attachment.can_send_as_photo);
                switch.set_text(
                    cx,
                    if attachment.as_photo {
                        "Как файл"
                    } else {
                        "Как фото"
                    },
                );
            }
        }
        #[cfg(feature = "telegram")]
        {
            let pinned = chat.pinned.as_ref().filter(|_| telegram);
            set_visibility(cx, self.ui.widget(cx, ids!(pinned_bar)), pinned.is_some());
            if let Some(row) = pinned {
                set_content(
                    cx,
                    self.ui.widget(cx, ids!(pinned_preview)),
                    // A pinned file shows its name, not the "[Файл]" placeholder.
                    &telegram_document(row)
                        .filter(|_| row.message.body == "[Файл]")
                        .map_or_else(|| preview(&row.message.body), |file| file.filename.clone()),
                );
            }
        }
        let discord_enabled = chat.enabled(Service::Discord);
        #[cfg(feature = "telegram")]
        let telegram_enabled = chat.enabled(Service::Telegram);
        #[cfg(not(feature = "telegram"))]
        let telegram_enabled = false;
        self.ui
            .button(cx, ids!(discord_service))
            .set_visible(cx, discord_enabled);
        self.ui
            .button(cx, ids!(telegram_service))
            .set_visible(cx, telegram_enabled);
        self.ui
            .view(cx, ids!(telegram_module))
            .set_visible(cx, cfg!(feature = "telegram"));
        self.ui
            .view(cx, ids!(telegram_rail))
            .set_visible(cx, telegram);
        self.ui
            .view(cx, ids!(discord_account))
            .set_visible(cx, !telegram);
        for (id, enabled) in [
            (ids!(discord_enabled), discord_enabled),
            (ids!(telegram_enabled), telegram_enabled),
        ] {
            let toggle = self.ui.check_box(cx, id);
            if toggle.active(cx) != enabled {
                toggle.set_active(cx, enabled, Animate::No);
            }
            toggle.set_text(if enabled { "Вкл" } else { "Выкл" });
        }
        #[cfg(all(windows, feature = "spotify"))]
        let music = chat.home && chat.music.open;
        #[cfg(not(all(windows, feature = "spotify")))]
        let music = false;
        let board = chat.home && chat.board.open;
        set_selected(cx, self.ui.button(cx, ids!(board_service)), board && chat.settings.is_none(), Animate::Yes);
        self.ui
            .button(cx, ids!(music_service))
            .set_visible(cx, cfg!(all(windows, feature = "telegram")));
        set_selected(cx, self.ui.button(cx, ids!(music_service)), music, Animate::Yes);
        set_selected(
            cx,
            self.ui.button(cx, ids!(home_service)),
            chat.home && !music && !board && chat.settings.is_none(),
            Animate::Yes,
        );
        self.ui.label(cx, ids!(profile_discord)).set_text(
            cx,
            self.login
                .account
                .as_ref()
                .map_or("Локальный профиль", |account| &account.name),
        );
        self.ui
            .view(cx, ids!(profile_telegram_row))
            .set_visible(cx, cfg!(feature = "telegram"));
        self.ui.label(cx, ids!(profile_telegram)).set_text(
            cx,
            chat.telegram_name
                .as_deref()
                .unwrap_or("Открыть для подключения"),
        );
        self.ui.button(cx, ids!(new_chat)).set_visible(cx, telegram);
        self.ui
            .view(cx, ids!(discord_tabs))
            .set_visible(cx, !telegram);
        for (id, tab) in service_tabs(telegram) {
            set_selected(cx, self.ui.button(cx, id), chat.tab == *tab, Animate::Yes);
        }
        set_selected(
            cx,
            self.ui.button(cx, ids!(discord_service)),
            !chat.home && !telegram,
            Animate::Yes,
        );
        set_selected(
            cx,
            self.ui.button(cx, ids!(telegram_service)),
            !chat.home && telegram,
            Animate::Yes,
        );
        self.ui
            .button(cx, ids!(logout))
            .set_visible(cx, !telegram && self.login.account.is_some());
        self.ui
            .button(cx, ids!(telegram_logout))
            .set_visible(cx, telegram && !chat.snapshot.users.is_empty());
        let account = if telegram {
            chat.snapshot
                .users
                .first()
                .map_or("", |user| user.display_name.as_str())
        } else {
            self.login
                .account
                .as_ref()
                .map_or("Local", |account| account.name.as_str())
        };
        self.ui
            .label(cx, ids!(account_badge))
            .set_text(cx, &shorten_label(account, if telegram { 54 } else { 128 }));
        if !telegram {
            self.ui
                .label(cx, ids!(discord_account_badge))
                .set_text(cx, &shorten_label(account, 128));
        }
        let searching = chat.searching_messages();
        let channel = chat.channel.as_ref().and_then(|id| {
            chat.snapshot
                .channels
                .iter()
                .find(|channel| &channel.id == id)
        });
        let title = if searching {
            "Результаты поиска"
        } else if chat.tab == Tab::Friends {
            "Друзья"
        } else {
            channel.map_or("Выберите чат", |channel| channel.name.as_str())
        };
        self.ui.label(cx, ids!(channel_title)).set_text(cx, title);
        let kind = channel.map(|channel| &channel.kind);
        let icon = match kind {
            Some(ChannelKind::Direct | ChannelKind::GroupDirect) => channel
                .and_then(|channel| channel.name.trim_start().chars().next())
                .map(|initial| initial.to_uppercase().collect::<String>())
                .unwrap_or_default(),
            Some(_) => "#".into(),
            None => String::new(),
        };
        let channel_icon = self.ui.view(cx, ids!(channel_icon));
        channel_icon.label(cx, ids!(avatar)).set_text(cx, &icon);
        let context = channel
            .and_then(|channel| channel.topic.as_deref())
            .filter(|topic| !topic.trim().is_empty())
            .unwrap_or(match (telegram, kind) {
                (true, Some(ChannelKind::Direct)) => "Личный чат",
                (true, Some(ChannelKind::GroupDirect)) => "Группа Telegram",
                (true, Some(ChannelKind::Forum)) => "Форум Telegram",
                (true, Some(ChannelKind::Announcement)) => "Канал Telegram",
                (true, _) => "Telegram",
                (false, _) => "Discord / Локальный режим",
            });
        #[cfg(feature = "telegram")]
        let live_context = if telegram && chat.telegram_connecting {
            Some("Соединение…".into())
        } else if telegram
            && !searching
            && let Some(channel) = channel
            && channel.kind == ChannelKind::Announcement
        {
            chat.dialog_state(&channel.id)
                .subscribers
                .map(|count| format!("Подписчики · {count}"))
        } else if telegram
            && !searching
            && let Some(channel) = channel
            && channel.topic.is_none()
            && let Some(forum) = channel
                .parent
                .as_ref()
                .and_then(|forum| chat.snapshot.channels.iter().find(|item| &item.id == forum))
        {
            Some(if forum.kind == ChannelKind::Forum {
                format!("Тема форума «{}»", forum.name)
            } else {
                format!("Комментарии к посту в «{}»", forum.name)
            })
        } else if telegram
            && !searching
            && let Some(channel) = channel
            && channel.kind == ChannelKind::Direct
        {
            if chat.saved_messages_id() == Some(&channel.id) {
                Some("Личные заметки".into())
            } else {
                chat.presence
                    .get(&channel.id)
                    .and_then(|presence| presence_label(*presence, unix_millis() / 1000))
            }
        } else {
            None
        };
        #[cfg(feature = "telegram")]
        let context = live_context.as_deref().unwrap_or(context);
        self.ui
            .label(cx, ids!(channel_context))
            .set_text(cx, context);
        #[cfg(feature = "telegram")]
        {
            let saved = chat.saved_messages_id().filter(|_| telegram);
            self.ui
                .button(cx, ids!(saved_messages))
                .set_visible(cx, saved.is_some());
            set_selected(
                cx,
                self.ui.button(cx, ids!(saved_messages)),
                saved.is_some() && saved == chat.channel.as_ref(),
                Animate::No,
            );
            let options = channel.filter(|_| telegram && !searching);
            self.ui
                .button(cx, ids!(dialog_options_toggle))
                .set_visible(cx, options.is_some());
        }
        self.ui
            .view(cx, ids!(navigation))
            .set_visible(cx, !chat.compact || chat.nav_open);
        #[cfg(feature = "telegram")]
        self.render_profile_panel(cx);
        self.ui
            .button(cx, ids!(nav_toggle))
            .set_visible(cx, chat.compact);
        let narrow_nav = chat.compact && chat.nav_open;
        let header_width = if !chat.compact || narrow_nav {
            chat.window_width - if telegram { 443.0 } else { 367.0 }
        } else {
            chat.window_width - 16.0
        };
        let short_header = chat.window_width > 0.0 && header_width < 450.0;
        #[cfg(feature = "telegram")]
        {
            let post = channel.filter(|_| telegram && !searching)
                .and_then(|thread| chat.comment_posts.get(&thread.id));
            let jump = self.ui.button(cx, ids!(comment_post));
            jump.set_visible(cx, post.is_some());
            if let Some(post) = post {
                let text = format!("Исходный пост · {}", preview(&post.body));
                let width = if chat.window_width > 0.0 { (header_width - 28.0) as u32 } else { 480 };
                jump.set_text(cx, &shorten_label(&text, width));
            }
        }
        channel_icon.set_visible(cx, !short_header && !icon.is_empty());
        self.ui
            .button(cx, ids!(clear_search))
            .set_visible(cx, searching);
        let in_chat = telegram && channel.is_some() && chat.search_scope.is_some();
        self.ui.widget(cx, ids!(chat_search)).set_visible(cx, in_chat);
        self.ui.widget(cx, ids!(chat_identity)).set_visible(cx, !in_chat);
        self.ui.button(cx, ids!(clear_search)).set_visible(cx, searching || in_chat);
        self.ui.button(cx, ids!(focus_search)).set_visible(cx, !in_chat);
        let read_only = channel.is_some_and(|channel| !chat.can_write(channel));
        let composing = channel.is_some() && chat.tab != Tab::Friends && !searching && !read_only;
        #[cfg(feature = "telegram")]
        let joinable = channel.is_some_and(|channel| chat.links.preview(&channel.id));
        #[cfg(not(feature = "telegram"))]
        let joinable = false;
        self.ui
            .view(cx, ids!(read_only_bar))
            .set_visible(cx, read_only && !searching && !joinable);
        self.ui.view(cx, ids!(composer)).set_visible(cx, composing);
        #[cfg(feature = "telegram")]
        {
            let available = composing && self.can_compose_telegram();
            let scheduling = available && chat.schedule_open;
            let pending = chat
                .scheduled
                .values()
                .any(|item| Some(&item.channel) == chat.channel.as_ref());
            if !available || scheduling {
                self.ui.view(cx, ids!(send_options)).set_visible(cx, false);
            }
            self.ui
                .view(cx, ids!(schedule_menu))
                .set_visible(cx, scheduling);
            self.ui.button(cx, ids!(send)).set_visible(cx, !chat.voice.recording() || chat.voice.reviewing());
            self.ui
                .button(cx, ids!(send_more))
                .set_visible(cx, available && !chat.voice.recording());
            // Rounded on the right only when the arrow is not there.
            let right = if available && !chat.voice.recording() { 1.0 } else { 10.0 };
            let mut send = self.ui.widget(cx, ids!(send));
            script_apply_eval!(cx, send, { draw_bg +: { right: #(right) } });
            self.ui
                .button(cx, ids!(schedule_submit))
                .set_enabled(cx, !pending);
            self.render_share(cx, available);
        }
        #[cfg(feature = "telegram")]
        {
            let recording = self.chat.voice.recording();
            self.ui
                .button(cx, ids!(choose_sticker))
                .set_visible(cx, composing && !recording && self.can_pick_sticker());
            // Voice notes take no scheduling, silent mode or attachment.
            let attachment = self
                .chat
                .channel
                .as_ref()
                .is_some_and(|channel| self.chat.attachment_drafts.contains_key(channel));
            let can_record = self.can_pick_sticker() && !attachment && !self.chat.quiet;
            self.ui
                .button(cx, ids!(record_voice))
                .set_visible(cx, composing && !self.chat.voice.reviewing() && (recording || can_record));
        }
        self.ui
            .view(cx, ids!(compose_context))
            .set_visible(cx, composing && self.chat.compose.is_some());
        #[cfg(feature = "telegram")]
        self.show_recording(cx);
        #[cfg(feature = "telegram")]
        self.show_link_bar(cx, searching);
        let chat = &self.chat;
        let typing = self.ui.label(cx, ids!(typing));
        let indicator = if let Some(peer) = &chat.peer_typing {
            format!("{} печатает…", chat.user_name(peer))
        } else {
            String::new()
        };
        typing.set_text(cx, &indicator);
        self.ui
            .view(cx, ids!(typing_indicator))
            .set_visible(cx, composing && !indicator.is_empty());
        let nav = self.ui.portal_list(cx, ids!(nav_list));
        if nav.first_id() >= chat.nav.len() {
            nav.set_first_id_and_scroll(chat.nav.len().saturating_sub(1), 0.0);
        }
        #[cfg(feature = "telegram")]
        self.schedule_telegram_status_refresh(cx);
        self.ui.redraw(cx);
    }

    #[cfg(feature = "telegram")]
    pub(crate) fn schedule_telegram_status_refresh(&mut self, cx: &mut Cx) {
        let chat = &mut self.chat;
        let now_ms = unix_millis();
        let deadline = if chat.is_telegram() {
            let online_until = chat
                .channel
                .as_ref()
                .and_then(|id| match chat.presence.get(id) {
                    Some(napas_telegram::UserPresence::OnlineUntil(until)) => Some(*until),
                    _ => None,
                });
            online_until
                .into_iter()
                .chain(
                    chat.telegram_dialogs
                        .values()
                        .map(|dialog| dialog.mute_until),
                )
                .filter(|&until| until < i32::MAX)
                .map(|until| i64::from(until) * 1000)
                .filter(|&until| until > now_ms)
                .min()
        } else {
            None
        };
        if deadline != chat.telegram_status_deadline {
            cx.stop_timer(chat.telegram_status_timer);
            chat.telegram_status_deadline = deadline;
            chat.telegram_status_timer = deadline.map_or(Timer::default(), |until| {
                cx.start_timeout(((until - now_ms) as f64 / 1000.0).clamp(0.02, 86_400.0))
            });
        }
    }
}

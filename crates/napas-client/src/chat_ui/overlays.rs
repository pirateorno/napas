//! Popups over the whole window, like Telegram Desktop: a chat's menu (right
//! click in the list, or ⋯ in the header) and boxes for settings, a profile
//! and moderating a member.

use napas_telegram::{FolderEdit, Moderation};

use super::folders::DIALOG_FOLDERS;
use super::*;

pub(crate) struct DialogMenu {
    channel: EntityId,
    bounds: Rect,
    /// Opened from the header of the open chat, not from the list.
    header: bool,
    /// Shows the "Добавить в папку" page.
    folders: bool,
    /// Shows the "Выключить уведомления" durations.
    mute: bool,
}

pub(crate) enum Modal {
    Moderation { group: EntityId, author: EntityId, name: String },
    Poll(super::polls::PollForm),
    NewChat(super::new_chat::NewChatForm),
    /// A place to send to the open chat.
    Location,
    /// A contact to send to the open chat.
    Contact,
    Forward(super::forward::ForwardPicker),
    /// The account's own card.
    Me,
    /// Link inspector for this web link.
    #[cfg(all(windows, feature = "link-inspector"))]
    Link(String),
}

const MENU_WIDTH: f64 = 240.0;

impl App {
    /// Input routing while a popup is open. Returns true when the event was
    /// consumed.
    pub(crate) fn overlay_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        if self.chat.modal.is_some() {
            return match event {
                Event::KeyDown(key) if key.key_code == KeyCode::Escape => {
                    self.close_modal(cx);
                    true
                }
                Event::MouseDown(mouse)
                    if !area_contains(cx, self.ui.view(cx, ids!(modal_card)).area(), mouse.abs) =>
                {
                    self.close_modal(cx);
                    true
                }
                Event::MouseDown(_)
                | Event::MouseUp(_)
                | Event::MouseMove(_)
                | Event::Scroll(_)
                | Event::KeyDown(_)
                | Event::KeyUp(_)
                | Event::TextInput(_)
                | Event::TextCopy(_)
                | Event::TextCut(_) => {
                    self.ui
                        .widget(cx, ids!(message_overlay))
                        .handle_event(cx, event, &mut Scope::empty());
                    true
                }
                _ => false,
            };
        }
        if self.chat.profile.is_some() && self.chat.dialog_menu.is_none() {
            return match event {
                Event::KeyDown(key) if key.key_code == KeyCode::Escape => {
                    if self.chat.gallery.tab.is_some() {
                        self.select_gallery(cx, None);
                    } else {
                        self.close_profile(cx);
                    }
                    true
                }
                Event::MouseDown(mouse) if !area_contains(cx, self.ui.view(cx, ids!(profile_panel)).area(), mouse.abs) => {
                    self.close_profile(cx);
                    true
                }
                Event::MouseDown(_) | Event::MouseUp(_) | Event::MouseMove(_) | Event::Scroll(_)
                | Event::KeyDown(_) | Event::KeyUp(_) | Event::TextInput(_) | Event::TextCopy(_) | Event::TextCut(_) => {
                    self.ui.widget(cx, ids!(message_overlay)).handle_event(cx, event, &mut Scope::empty());
                    true
                }
                _ => false,
            };
        }
        match event {
            Event::MouseDown(mouse) if self.chat.dialog_menu.is_some() => {
                if self.chat.dialog_menu.as_ref().is_some_and(|menu| menu.bounds.contains(mouse.abs)) {
                    self.ui
                        .widget(cx, ids!(message_overlay))
                        .handle_event(cx, event, &mut Scope::empty());
                    return true;
                }
                self.close_dialog_menu(cx);
                // A click on ⋯ closes its own menu instead of reopening it.
                // Behind the profile box nothing is clickable.
                self.chat.profile.is_some()
                    || area_contains(cx, self.ui.widget(cx, ids!(dialog_options_toggle)).area(), mouse.abs)
            }
            Event::MouseDown(mouse)
                if mouse.button.is_secondary()
                    && self.chat.is_telegram()
                    && self.ui.view(cx, ids!(chat_root)).visible() =>
            {
                let Some(channel) = self
                    .chat
                    .dialog_areas
                    .iter()
                    .find_map(|(id, area)| area_contains(cx, *area, mouse.abs).then(|| id.clone()))
                else {
                    return false;
                };
                self.open_dialog_menu(cx, channel, mouse.abs, false);
                true
            }
            Event::MouseUp(_) | Event::MouseMove(_) | Event::KeyDown(_) | Event::KeyUp(_) | Event::TextInput(_)
                if self.chat.dialog_menu.is_some() =>
            {
                if let Event::KeyDown(key) = event
                    && key.key_code == KeyCode::Escape
                {
                    self.close_dialog_menu(cx);
                    return true;
                }
                self.ui
                    .widget(cx, ids!(message_overlay))
                    .handle_event(cx, event, &mut Scope::empty());
                matches!(event, Event::MouseUp(_) | Event::KeyDown(_) | Event::TextInput(_))
            }
            Event::Scroll(_) | Event::WindowGeomChange(_) | Event::WindowLostFocus(_) => {
                self.close_dialog_menu(cx);
                false
            }
            _ => false,
        }
    }

    pub(crate) fn open_dialog_menu(&mut self, cx: &mut Cx, channel: EntityId, at: DVec2, header: bool) {
        self.dismiss_message_menu(cx);
        self.chat.remove_dialog = None;
        self.chat.confirm_unpin_all = false;
        self.chat.confirm_clear_history = false;
        self.chat.dialog_menu = Some(DialogMenu {
            channel,
            bounds: Rect { pos: at, size: dvec2(MENU_WIDTH, 0.0) },
            header,
            folders: false,
            mute: false,
        });
        self.rerender_dialog_menu(cx);
    }

    pub(crate) fn close_dialog_menu(&mut self, cx: &mut Cx) -> bool {
        if self.chat.dialog_menu.take().is_none() {
            return false;
        }
        self.ui.view(cx, ids!(dialog_menu)).set_visible(cx, false);
        self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
        true
    }

    /// Lays out the chat menu for its current page and places it next to
    /// the cursor (or under ⋯), inside the window.
    fn render_dialog_menu(&mut self, cx: &mut Cx, workspace: Rect) {
        let Some(menu) = self.chat.dialog_menu.as_ref() else { return };
        let chat = &self.chat;
        let id = &menu.channel;
        let Some(channel) = chat.snapshot.channels.iter().find(|item| &item.id == id) else {
            return;
        };
        let state = chat.dialog_state(id);
        let topic = napas_telegram::split_topic(id).is_some();
        let main = !menu.folders && !menu.mute;
        let open = chat.channel.as_ref() == Some(id);
        let pin = chat.dialog_pin(id).filter(|_| !menu.header);
        let folders: Vec<_> = chat.editable_folders().map(|f| (f.id, f.title.clone())).collect();
        let removing = chat.remove_dialog.as_ref() == Some(id);
        let shown = [
            (ids!(pin_dialog), main && !topic && pin.is_some()),
            (ids!(archive_dialog), main && !topic && !menu.header && !chat.owned(id)),
            (ids!(mute_dialog), main && !topic),
            (ids!(mark_read), main && chat.is_telegram() && chat.has_unread(id)),
            (ids!(mark_unread), main && !topic && chat.is_telegram() && !chat.has_unread(id)),
            (ids!(clear_mentions), main && !topic && chat.has_mentions(id)),
            (ids!(unpin_all), main && !topic && open && chat.pinned.is_some()),
            (ids!(dialog_board), main && !topic),
            (ids!(dialog_folders), main && !topic && !menu.header && !folders.is_empty()),
            (ids!(dialog_back), !main),
            (ids!(mute_hour), menu.mute),
            (ids!(mute_8h), menu.mute),
            (ids!(mute_2d), menu.mute),
            (ids!(mute_forever), menu.mute),
            (ids!(latest), main && menu.header),
            (ids!(view_profile), main && menu.header && chat.is_telegram()),
            (ids!(clear_history), main && menu.header && chat.is_telegram() && channel.kind == ChannelKind::Direct && !chat.owned(id)),
            (ids!(remove_dialog), main && !topic && !chat.owned(id)),
        ];
        let in_forum = channel.parent.as_ref().is_some_and(|parent| chat.is_forum(parent));
        let topic_row = main && topic && open && in_forum;
        let mut rows = shown.iter().filter(|(_, on)| *on).count() + usize::from(topic_row);
        for (index, slot) in DIALOG_FOLDERS.into_iter().enumerate() {
            let folder = folders.get(index).filter(|_| menu.folders);
            let button = self.ui.button(cx, slot);
            button.set_visible(cx, folder.is_some());
            if let Some((folder, title)) = folder {
                rows += 1;
                button.set_text(cx, &shorten_label(title, 170));
                let mut target = button.widget(cx, &[]);
                if chat.folder_has(*folder, id) {
                    script_apply_eval!(cx, target, { draw_icon +: { svg: mod.res.crate_resource("self:resources/icons/folder-check.svg"), color: #(vec4(0.36, 0.73, 1.0, 1.0)) } });
                } else {
                    script_apply_eval!(cx, target, { draw_icon +: { svg: mod.res.crate_resource("self:resources/icons/folder.svg"), color: #(vec4(0.62, 0.68, 0.76, 1.0)) } });
                }
            }
        }
        for (button, on) in shown {
            self.ui.button(cx, button).set_visible(cx, on);
        }
        self.ui.view(cx, ids!(topic_create_row)).set_visible(cx, topic_row);
        let muted = chat.chat_muted(id, unix_millis() / 1000);
        self.ui.button(cx, ids!(mute_dialog)).set_text(
            cx,
            if muted { "Включить уведомления" } else { "Выключить уведомления" },
        );
        self.ui
            .button(cx, ids!(archive_dialog))
            .set_text(cx, if state.archived() { "Из архива" } else { "В архив" });
        self.ui.button(cx, ids!(pin_dialog)).set_text(
            cx,
            match pin {
                Some((Some(_), true)) => "Открепить в папке",
                Some((Some(_), false)) => "Закрепить в папке",
                Some((None, true)) => "Открепить",
                _ => "Закрепить",
            },
        );
        self.ui.button(cx, ids!(unpin_all)).set_text(
            cx,
            if chat.confirm_unpin_all { "Нажмите ещё раз" } else { "Открепить все сообщения" },
        );
        self.ui.button(cx, ids!(clear_history)).set_text(
            cx,
            if chat.confirm_clear_history { "Нажмите ещё раз" } else { "Очистить историю" },
        );
        let remove = match channel.kind {
            ChannelKind::Direct => "Удалить чат",
            ChannelKind::Announcement => "Покинуть канал",
            _ => "Покинуть группу",
        };
        self.ui
            .button(cx, ids!(remove_dialog))
            .set_text(cx, if removing { "Нажмите ещё раз" } else { remove });
        let height = 16.0 + rows as f64 * 32.0 + rows.saturating_sub(1) as f64 * 4.0;
        let menu = self.chat.dialog_menu.as_mut().expect("checked above");
        let at = menu.bounds.pos;
        menu.bounds = if menu.header {
            // Under ⋯, right-aligned to it.
            let x = (at.x - MENU_WIDTH).max(workspace.pos.x + 8.0);
            Rect { pos: dvec2(x, at.y), size: dvec2(MENU_WIDTH, height) }
        } else {
            menu::message_menu_bounds(workspace, at, dvec2(MENU_WIDTH, height))
        };
        let view = self.ui.view(cx, ids!(dialog_menu));
        if let Some(mut inner) = view.borrow_mut() {
            inner.walk.abs_pos = Some(menu.bounds.pos);
            inner.walk.height = Size::Fixed(height);
        }
        view.set_visible(cx, true);
        self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
    }

    fn rerender_dialog_menu(&mut self, cx: &mut Cx) {
        let workspace = self.ui.view(cx, ids!(workspace)).area();
        // Before the first draw (tests) the window has no rect yet: don't clamp.
        let workspace = if workspace.is_valid(cx) {
            workspace.clipped_rect(cx)
        } else {
            Rect { pos: DVec2::default(), size: dvec2(1e6, 1e6) }
        };
        self.render_dialog_menu(cx, workspace);
    }

    pub(crate) fn dialog_menu_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.ui.button(cx, ids!(dialog_options_toggle)).clicked(actions)
            && let Some(channel) = self.chat.channel.clone()
        {
            let area = self.ui.widget(cx, ids!(dialog_options_toggle)).area().clipped_rect(cx);
            self.open_dialog_menu(cx, channel, area.pos + dvec2(area.size.x, area.size.y + 4.0), true);
            return true;
        }
        let Some(menu) = self.chat.dialog_menu.as_ref() else { return false };
        let (channel, header) = (menu.channel.clone(), menu.header);
        let clicked = |app: &Self, cx: &mut Cx, id| app.ui.button(cx, id).clicked(actions);
        if clicked(self, cx, ids!(dialog_board)) {
            self.close_dialog_menu(cx);
            self.pin_dialog(cx, &channel);
            return true;
        }
        for (button, folders) in [(ids!(dialog_folders), true), (ids!(dialog_back), false)] {
            if clicked(self, cx, button) {
                if let Some(menu) = self.chat.dialog_menu.as_mut() {
                    menu.folders = folders;
                    menu.mute = false;
                }
                self.rerender_dialog_menu(cx);
                return true;
            }
        }
        let folders: Vec<_> = self.chat.editable_folders().map(|f| (f.id, f.title.clone())).collect();
        for (slot, (id, title)) in DIALOG_FOLDERS.into_iter().zip(folders) {
            if clicked(self, cx, slot) {
                let include = !self.chat.folder_has(id, &channel);
                self.queue_telegram_action(
                    cx,
                    Request::EditFolder(FolderEdit::Membership(id, title, channel, include)),
                );
                self.close_dialog_menu(cx);
                return true;
            }
        }
        if self.ui.button(cx, ids!(topic_create)).clicked(actions) {
            if self.topic_actions(cx, &channel) {
                self.close_dialog_menu(cx);
            }
            return true;
        }
        let state = self.chat.dialog_state(&channel);
        let request = if clicked(self, cx, ids!(remove_dialog)) && !self.chat.owned(&channel) {
            if self.chat.remove_dialog.as_ref() != Some(&channel) {
                self.chat.remove_dialog = Some(channel);
                self.rerender_dialog_menu(cx);
                return true;
            }
            Request::DeleteDialog(channel)
        } else if clicked(self, cx, ids!(latest)) {
            self.close_dialog_menu(cx);
            self.open_latest(cx, channel);
            return true;
        } else if clicked(self, cx, ids!(view_profile)) {
            self.close_dialog_menu(cx);
            #[cfg(feature = "telegram")]
            self.open_profile(cx, channel);
            return true;
        } else if clicked(self, cx, ids!(clear_history)) {
            if !self.chat.confirm_clear_history {
                self.chat.confirm_clear_history = true;
                self.rerender_dialog_menu(cx);
                return true;
            }
            Request::ClearHistory(channel)
        } else if clicked(self, cx, ids!(mute_dialog)) {
            let now = unix_millis() / 1000;
            if self.chat.chat_muted(&channel, now) {
                Request::MuteChat(channel, 0)
            } else {
                if let Some(menu) = self.chat.dialog_menu.as_mut() {
                    menu.mute = true;
                }
                self.rerender_dialog_menu(cx);
                return true;
            }
        } else if let Some(secs) = [
            (ids!(mute_hour), 3600),
            (ids!(mute_8h), 8 * 3600),
            (ids!(mute_2d), 2 * 86400),
            (ids!(mute_forever), 0),
        ]
        .into_iter()
        .find_map(|(id, secs)| clicked(self, cx, id).then_some(secs))
        {
            let until = if secs == 0 { i32::MAX } else { (unix_millis() / 1000) as i32 + secs };
            Request::MuteChat(channel, until)
        } else if clicked(self, cx, ids!(pin_dialog))
            && !header
            && let Some((folder, pinned)) = self.chat.dialog_pin(&channel)
        {
            Request::PinDialog(channel, folder, !pinned)
        } else if clicked(self, cx, ids!(archive_dialog)) {
            Request::ArchiveChat(channel, !state.archived())
        } else if clicked(self, cx, ids!(mark_read)) && self.chat.has_unread(&channel) {
            Request::MarkRead(channel)
        } else if clicked(self, cx, ids!(mark_unread)) && !self.chat.has_unread(&channel) {
            Request::MarkUnread(channel)
        } else if clicked(self, cx, ids!(clear_mentions)) && self.chat.has_mentions(&channel) {
            Request::ClearMentions(channel)
        } else if clicked(self, cx, ids!(unpin_all)) && self.chat.pinned.is_some() {
            if !self.chat.confirm_unpin_all {
                self.chat.confirm_unpin_all = true;
                self.rerender_dialog_menu(cx);
                return true;
            }
            Request::UnpinAll(channel)
        } else {
            return false;
        };
        self.queue_telegram_action(cx, request);
        self.close_dialog_menu(cx);
        self.refresh_chat(cx);
        true
    }

    pub(crate) fn open_modal(&mut self, cx: &mut Cx, modal: Modal) {
        self.close_dialog_menu(cx);
        self.dismiss_message_menu(cx);
        self.chat.settings_folder = None;
        self.chat.confirm_folder_delete = false;
        self.chat.confirm_kick = None;
        self.close_modal(cx);
        self.chat.modal = Some(modal);
        self.render_overlays(cx);
    }

    pub(crate) fn close_modal(&mut self, cx: &mut Cx) -> bool {
        match self.chat.modal.take() {
            None => return false,
            Some(Modal::Location | Modal::Contact) => self.clear_share(cx),
            Some(_) => {}
        }
        self.render_overlays(cx);
        true
    }

    /// Shows the open box, or hides it; keeps the settings page up to date too.
    pub(crate) fn render_overlays(&self, cx: &mut Cx) {
        let modal = self.chat.modal.as_ref();
        self.ui.view(cx, ids!(modal)).set_visible(cx, modal.is_some());
        self.ui.view(cx, ids!(moderation_page)).set_visible(cx, matches!(modal, Some(Modal::Moderation { .. })));
        self.ui.view(cx, ids!(poll_page)).set_visible(cx, matches!(modal, Some(Modal::Poll(_))));
        self.ui.view(cx, ids!(new_chat_page)).set_visible(cx, matches!(modal, Some(Modal::NewChat(_))));
        self.ui.view(cx, ids!(contact_page)).set_visible(cx, matches!(modal, Some(Modal::Contact)));
        let location = matches!(modal, Some(Modal::Location));
        self.ui.view(cx, ids!(location_page)).set_visible(cx, location);
        if let Some(mut card) = self.ui.view(cx, ids!(modal_card)).borrow_mut() {
            // A map needs room; without one the box is as wide as the others.
            card.walk.width = if location && cfg!(all(windows, feature = "link-inspector")) {
                Size::Rel { base: Base::Vw, factor: 0.8 }
            } else {
                Size::Fixed(480.0)
            };
        }
        #[cfg(all(windows, feature = "link-inspector"))]
        self.ui.view(cx, ids!(location_map_box)).set_visible(cx, true);
        self.ui.view(cx, ids!(me_page)).set_visible(cx, matches!(modal, Some(Modal::Me)));
        self.ui.view(cx, ids!(forward_page)).set_visible(cx, matches!(modal, Some(Modal::Forward(_))));
        #[cfg(all(windows, feature = "link-inspector"))]
        self.ui.view(cx, ids!(link_page)).set_visible(cx, matches!(modal, Some(Modal::Link(_))));
        let title = match modal {
            Some(Modal::Moderation { name, author, group }) => {
                let promote = self.chat.dialog_state(group).can_promote;
                self.ui.button(cx, ids!(menu_promote)).set_visible(cx, promote);
                self.ui.button(cx, ids!(menu_kick)).set_text(
                    cx,
                    if self.chat.confirm_kick.as_ref() == Some(author) {
                        "Нажмите ещё раз"
                    } else {
                        "Исключить из группы"
                    },
                );
                name.clone()
            }
            #[cfg(all(windows, feature = "link-inspector"))]
            Some(Modal::Link(link)) => {
                self.ui.label(cx, ids!(link_report)).set_text(cx, &self.link_report(link));
                "Проверка ссылки".to_owned()
            }
            Some(Modal::Poll(_)) => {
                self.render_poll(cx);
                "Новый опрос".to_owned()
            }
            Some(Modal::NewChat(_)) => {
                self.render_new_chat(cx);
                "Новый чат".to_owned()
            }
            Some(Modal::Location) => "Геопозиция".to_owned(),
            Some(Modal::Contact) => "Контакт".to_owned(),
            Some(Modal::Me) => {
                self.render_my_profile(cx);
                "Мой профиль".to_owned()
            }
            Some(Modal::Forward(picker)) => {
                self.render_forward(cx, picker);
                "Переслать".to_owned()
            }
            None => String::new(),
        };
        self.ui.label(cx, ids!(modal_title)).set_text(cx, &title);
        self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
        self.render_settings(cx);
    }

    pub(crate) fn modal_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.my_profile_actions(cx, actions) {
            return true;
        }
        #[cfg(all(windows, feature = "link-inspector"))]
        if self.inspector_actions(cx, actions) {
            return true;
        }
        if self.forward_actions(cx, actions) || self.poll_actions(cx, actions) {
            return true;
        }
        if self.ui.button(cx, ids!(open_profile)).clicked(actions)
            && let Some(channel) = self.chat.channel.clone()
            && self.chat.is_telegram()
        {
            self.open_profile(cx, channel);
            return true;
        }
        if self.profile_actions(cx, actions) {
            return true;
        }
        if self.ui.button(cx, ids!(new_chat)).clicked(actions) && self.chat.is_telegram() {
            self.open_new_chat(cx);
            return true;
        }
        if self.ui.button(cx, ids!(modal_close)).clicked(actions) {
            return self.close_modal(cx);
        }
        match self.chat.modal {
            Some(Modal::Moderation { .. }) => self.moderation_actions(cx, actions),
            Some(Modal::NewChat(_)) => self.new_chat_actions(cx, actions),
            Some(Modal::Location) => self.location_actions(cx, actions),
            Some(Modal::Contact) => self.contact_actions(cx, actions),
            _ => false,
        }
    }

    fn moderation_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let Some(Modal::Moderation { group, author, .. }) = self.chat.modal.as_ref() else {
            return false;
        };
        let (group, author) = (group.clone(), author.clone());
        let clicked = |app: &Self, cx: &mut Cx, id| app.ui.button(cx, id).clicked(actions);
        let action = if clicked(self, cx, ids!(menu_mute)) {
            Moderation::Mute
        } else if clicked(self, cx, ids!(menu_unrestrict)) {
            Moderation::Unrestrict
        } else if clicked(self, cx, ids!(menu_promote)) && self.chat.dialog_state(&group).can_promote {
            Moderation::Promote
        } else if clicked(self, cx, ids!(menu_kick)) {
            if self.chat.confirm_kick.as_ref() != Some(&author) {
                self.chat.confirm_kick = Some(author);
                self.render_overlays(cx);
                return true;
            }
            Moderation::Kick
        } else {
            return false;
        };
        self.close_modal(cx);
        if self.queue_telegram_action(cx, Request::Moderate(group, author, action)) {
            self.status(cx, "Меняю права участника…");
        }
        true
    }
}

//! Drawing of the chat PortalLists: dialog list, folder rail and message rows.

use super::*;

impl App {
    #[cfg(feature = "telegram")]
    fn read_visible_tail(&mut self, at_end: bool) {
        let Some(id) = &self.chat.pending_read else { return };
        if !at_end
            || !self.main_focused
            || self.vault_locked()
            || self.chat.home
            || !self.chat.is_telegram()
            || self.chat.searching_messages()
            || self.chat.anchor.is_some()
            || self.personas.persona(&self.personas.active).is_none_or(|(_, p)| p.passport.ghost)
        {
            return;
        }
        let Some(channel) = &self.chat.channel else { return };
        if !self.chat.rows.iter().rev().any(|row| {
            &row.message.id == id && &row.message.channel == channel && row.deleted_at_ms.is_none()
        }) {
            return;
        }
        let count = self.chat.open_unread_count();
        if count == 0 || self.chat.send(Request::ReadThrough(channel.clone(), id.clone(), count)) {
            self.chat.pending_read = None;
        }
    }

    pub(crate) fn draw_chat(&mut self, cx: &mut Cx2d) {
        #[cfg(feature = "telegram")]
        self.sync_keyboard(cx);
        // A style reload resets the marks.
        if self.chat.settings.is_some() {
            self.mark_skin(cx);
        }
        #[cfg(feature = "telegram")]
        {
            let profile = self.ui.widget(cx, ids!(profile_avatar));
            let account = self
                .chat
                .snapshot
                .users
                .first()
                .filter(|_| self.chat.is_telegram())
                .map(|u| u.id.clone());
            let photo = account.as_ref().and_then(|id| self.chat.avatar_photo(id));
            set_visibility(cx, profile.clone(), account.is_some());
            if let Some(id) = &account {
                let initial = self.chat.user_name(id).chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
                let target = profile.widget(cx, ids!(avatar));
                set_content(cx, target, &initial);
            }
            bind_avatar_photo(cx, &profile, photo);
            let header = self.ui.widget(cx, ids!(channel_icon));
            let peer = self.chat.channel.clone();
            let photo = peer
                .filter(|_| header.visible())
                .and_then(|peer| self.chat.avatar_photo(&peer));
            bind_avatar_photo(cx, &header, photo);
        }
        #[cfg(feature = "telegram")]
        if self.chat.home {
            self.draw_home_photos(cx);
        }
        let mut scope = Scope::empty();
        let chat = self.ui.portal_list(cx, ids!(chat));
        let navigation = self.ui.portal_list(cx, ids!(nav_list));
        #[cfg(feature = "telegram")]
        let folders = self.ui.portal_list(cx, ids!(folder_list));
        #[cfg(feature = "telegram")]
        let contact_list = self.ui.portal_list(cx, ids!(contact_list));
        #[cfg(feature = "telegram")]
        let session_list = self.ui.portal_list(cx, ids!(session_list));
        #[cfg(feature = "telegram")]
        let new_chat_list = self.ui.portal_list(cx, ids!(new_chat_contacts));
        #[cfg(feature = "telegram")]
        let (share_list, share_shown) = (self.ui.portal_list(cx, ids!(share_contacts)), self.share_contacts(cx));
        #[cfg(feature = "telegram")]
        let emoji_grid = self.ui.portal_list(cx, ids!(emoji_grid));
        let count = if self.chat.searching_messages() {
            self.chat.hits.len()
        } else if self.chat.tab == Tab::Friends {
            self.chat
                .snapshot
                .relationships
                .iter()
                .filter(|user| user.kind == RelationshipKind::Friend)
                .count()
        } else {
            self.chat.rows.len()
        };
        if chat.first_id() > 0 && chat.first_id() >= count {
            chat.set_first_id_and_scroll(count.saturating_sub(1), 0.0);
        }
        #[cfg(feature = "telegram")]
        let gallery = self.ui.portal_list(cx, ids!(gallery_list));
        #[cfg(feature = "telegram")]
        let (story_list, member_list) = (self.ui.portal_list(cx, ids!(story_list)), self.ui.flat_list(cx, ids!(member_list)));
        #[cfg(feature = "telegram")]
        let tiles = self.ui.portal_list(cx, ids!(sticker_tiles));
        #[cfg(feature = "telegram")]
        let mut load_more_stickers = false;
        while let Some(next) = self.ui.draw(cx, &mut scope).step() {
            #[cfg(feature = "telegram")]
            if self.draw_schedule(cx, &next) || self.draw_forward(cx, &next) {
                continue;
            }
            if self.draw_personas(cx, &next) {
                continue;
            }
            #[cfg(feature = "telegram")]
            if let Some(mut list) = story_list.borrow_mut_if_eq(&next) {
                self.draw_stories(cx, &mut scope, &mut list);
            }
            #[cfg(feature = "telegram")]
            if let Some(mut list) = member_list.borrow_mut_if_eq(&next) {
                self.draw_members(cx, &mut scope, &mut list);
            }
            #[cfg(feature = "telegram")]
            if let Some(mut list) = folders.borrow_mut_if_eq(&next) {
                let entries = self.chat.rail_folders();
                let badges = self.chat.folder_badges(&entries, unix_millis() / 1000);
                list.set_item_range(cx, 0, entries.len());
                while let Some(index) = list.next_visible_item(cx) {
                    let Some(&(folder, title)) = entries.get(index) else {
                        continue;
                    };
                    let item = list.item(cx, index, id!(RailFolder));
                    let pick = item.widget(cx, ids!(folder_pick));
                    pick.set_action_data(folder);
                    let target = item.button(cx, ids!(folder_pick));
                    set_selected(cx, target, self.chat.folder == folder, Animate::No);

                    let accent = if self.chat.folder == folder {
                        crate::skin::color(0x8fd0ff, 0x1f5fc4, 0x40e0ff, 0x000080, 0x8cc4ff, 0x0066cc)
                    } else {
                        crate::skin::color(0x8096ad, 0x4a5568, 0xb0b0b0, 0x404040, 0xa6b6cc, 0x5a6779)
                    };
                    {
                        let mut target = pick.clone();
                        if fresh(target.widget_uid(), &[accent.x, accent.y, accent.z]) {
                            script_apply_eval!(cx, target, { draw_text +: { color: #(accent) } });
                        }
                    }
                    {
                        let mut target = item.widget(cx, ids!(folder_symbol));
                        let kind = match folder {
                            TelegramFolder::All | TelegramFolder::Direct => 0.0,
                            TelegramFolder::Archive => 1.0,
                            _ => 2.0,
                        };
                        if fresh(target.widget_uid(), &[kind, accent.x, accent.y, accent.z, accent.w]) { match folder {
                            TelegramFolder::All | TelegramFolder::Direct => script_apply_eval!(cx, target, { draw_icon +: { svg: mod.res.crate_resource("self:resources/icons/message-circle.svg"), color: #(accent) } }),
                            TelegramFolder::Archive => script_apply_eval!(cx, target, { draw_icon +: { svg: mod.res.crate_resource("self:resources/icons/archive.svg"), color: #(accent) } }),
                            _ => script_apply_eval!(cx, target, { draw_icon +: { svg: mod.res.crate_resource("self:resources/icons/folder.svg"), color: #(accent) } }),
                        } }
                    }
                    set_content(cx, pick, &shorten_label(title, 78));
                    let (unread, muted) = badges[index];
                    let has_badge = unread != 0;
                    let color = if muted {
                        vec4(0.46, 0.55, 0.63, 1.0)
                    } else {
                        vec4(0.32, 0.69, 0.98, 1.0)
                    };
                    {
                        let mut target = item.widget(cx, ids!(folder_badge));
                        if fresh(target.widget_uid(), &[color.x, color.y, color.z, color.w]) {
                            script_apply_eval!(cx,target,{draw_bg +: {color: #(color)}});
                        }
                    }
                    let count = if unread > 999 {
                        "999+".to_owned()
                    } else {
                        unread.to_string()
                    };
                    let target = item.widget(cx, ids!(folder_badge));
                    set_visibility(cx, target, has_badge);
                    let target = item.widget(cx, ids!(folder_count));
                    set_content(cx, target, &count);
                    item.draw_all(cx, &mut scope);
                }
            }
            if let Some(mut list) = navigation.borrow_mut_if_eq(&next) {
                #[cfg(feature = "telegram")]
                self.chat.dialog_areas.clear();
                list.set_item_range(cx, 0, self.chat.nav.len());
                while let Some(index) = list.next_visible_item(cx) {
                    if let Some(entry) = self.chat.nav.get(index) {
                        let dialog = matches!(entry.target, Destination::Channel(_));
                        #[cfg(feature = "telegram")]
                        let dialog_id = match &entry.target {
                            Destination::Channel(id) => Some(id.clone()),
                            _ => None,
                        };
                        let item =
                            list.item(cx, index, if dialog { id!(DialogRow) } else { id!(NavRow) });
                        let selected = match &entry.target {
                            Destination::Channel(id) => self.chat.channel.as_ref() == Some(id),
                            Destination::Guild(id) => self.chat.guild.as_ref() == Some(id),
                            Destination::Folder(_) => false,
                            #[cfg(feature = "telegram")]
                            Destination::Public(_) => false,
                        };
                        item.widget(cx, ids!(nav_pick))
                            .set_action_data(entry.target.clone());
                        let target = item.button(cx, ids!(nav_pick));
                        set_selected(cx, target, selected, Animate::No);
                        if let Destination::Channel(channel) = &entry.target {
                            #[cfg(feature = "telegram")]
                            let receipt = entry
                                .outgoing_id
                                .map(|id| id <= self.chat.dialog_state(channel).read_outbox_max_id);
                            #[cfg(not(feature = "telegram"))]
                            let receipt: Option<bool> = None;
                            let target = item.widget(cx, ids!(nav_sent));
                            set_visibility(cx, target, receipt == Some(false));
                            let target = item.widget(cx, ids!(nav_read));
                            set_visibility(cx, target, receipt == Some(true));
                            let meta = label_width(&entry.counts).saturating_add(16).max(
                                label_width(&entry.time) + if receipt.is_some() { 20 } else { 0 },
                            );
                            let budget =
                                292_u32.saturating_sub(meta + if entry.pinned { 14 } else { 0 });
                            let target = item.widget(cx, ids!(nav_pin));
                            set_visibility(cx, target, entry.pinned);
                            let initial: String = entry
                                .label
                                .trim_start_matches(['#', ' '])
                                .chars()
                                .next()
                                .map_or('?'.into(), |ch| ch.to_uppercase().collect());
                            // Color emoji ignore the transparent text color of the hit target.
                            let target = item.widget(cx, ids!(nav_pick));
                            set_content(cx, target, "");
                            let target = item.widget(cx, ids!(avatar));
                            set_content(cx, target, &initial);
                            let target = item.widget(cx, ids!(nav_title));
                            set_content(cx, target, &shorten_label(&entry.label, budget));
                            let target = item.widget(cx, ids!(nav_preview));
                            set_content(cx, target, &shorten_label(&entry.preview, budget));
                            let target = item.widget(cx, ids!(nav_time));
                            set_content(cx, target, &entry.time);
                            #[cfg(feature = "telegram")]
                            let muted = self.chat.is_telegram()
                                && self.chat.chat_muted(channel, unix_millis() / 1000);
                            #[cfg(not(feature = "telegram"))]
                            let muted = false;
                            let count = if muted {
                                ids!(nav_muted_count)
                            } else {
                                ids!(nav_count)
                            };
                            let target = item.widget(cx, count);
                            set_content(cx, target, &entry.counts);
                            let target = item.widget(cx, ids!(nav_badge));
                            set_visibility(cx, target, !entry.counts.is_empty() && !muted);
                            let target = item.widget(cx, ids!(nav_muted_badge));
                            set_visibility(cx, target, !entry.counts.is_empty() && muted);
                            #[cfg(feature = "telegram")]
                            {
                                let peer = channel.clone();
                                let photo = self.chat.avatar_photo(&peer);
                                bind_avatar_photo(cx, &item, photo);
                            }
                            #[cfg(not(feature = "telegram"))]
                            let _ = channel;
                        } else {
                            let target = item.widget(cx, ids!(nav_pick));
                            set_content(cx, target, &shorten_label(&entry.label, 228));
                        }
                        item.draw_all(cx, &mut scope);
                        #[cfg(feature = "telegram")]
                        if let Some(channel) = dialog_id {
                            self.chat.dialog_areas.push((channel, item.area()));
                        }
                    }
                }
            }
            #[cfg(feature = "telegram")]
            if let Some(mut list) = contact_list.borrow_mut_if_eq(&next) {
                let now = unix_millis() / 1000;
                list.set_item_range(cx, 0, self.chat.contacts.len());
                while let Some(index) = list.next_visible_item(cx) {
                    if let Some(contact) = self.chat.contacts.get(index) {
                        let item = list.item(cx, index, id!(ContactRow));
                        let presence = presence_label(contact.presence, now);
                        self.chat.fill_contact(cx, &item, index, presence.as_deref().unwrap_or("не в сети"));
                        item.draw_all(cx, &mut scope);
                    }
                }
            }
            #[cfg(feature = "telegram")]
            if let Some(mut list) = new_chat_list.borrow_mut_if_eq(&next) {
                let now = unix_millis() / 1000;
                let picked: &[EntityId] = match &self.chat.modal {
                    Some(super::overlays::Modal::NewChat(form)) => &form.picked,
                    _ => &[],
                };
                list.set_item_range(cx, 0, self.chat.contacts.len());
                while let Some(index) = list.next_visible_item(cx) {
                    if let Some(contact) = self.chat.contacts.get(index) {
                        let item = list.item(cx, index, id!(NewChatRow));
                        let w = item.widget(cx, ids!(new_chat_pick));
                        set_content(cx, w, &super::account::contact_text(contact, now));
                        let w = item.widget(cx, ids!(new_chat_mark));
                        set_visibility(cx, w, picked.contains(&contact.channel.id));
                        item.draw_all(cx, &mut scope);
                    }
                }
            }
            #[cfg(feature = "telegram")]
            if let Some(mut list) = share_list.borrow_mut_if_eq(&next) {
                list.set_item_range(cx, 0, share_shown.len());
                while let Some(index) = list.next_visible_item(cx) {
                    if let Some((at, contact)) = share_shown.get(index).and_then(|&at| Some((at, self.chat.contacts.get(at)?))) {
                        let item = list.item(cx, index, id!(ShareContactRow));
                        let phone = contact.phone.clone();
                        self.chat.fill_contact(cx, &item, at, phone.as_deref().unwrap_or("номер скрыт"));
                        item.draw_all(cx, &mut scope);
                    }
                }
            }
            #[cfg(feature = "telegram")]
            if let Some(mut list) = session_list.borrow_mut_if_eq(&next) {
                list.set_item_range(cx, 0, self.chat.sessions.len());
                while let Some(index) = list.next_visible_item(cx) {
                    if let Some(session) = self.chat.sessions.get(index) {
                        let item = list.item(cx, index, id!(SessionRow));
                        let w = item.widget(cx, ids!(session_text));
                        set_content(cx, w, &super::account::session_text(session));
                        let w = item.widget(cx, ids!(session_end));
                        set_visibility(cx, w, !session.current);
                        let confirm = self.chat.confirm_session == Some(session.hash);
                        let w = item.widget(cx, ids!(session_end));
                        set_content(cx, w, if confirm { "Точно?" } else { "Завершить" });
                        item.draw_all(cx, &mut scope);
                    }
                }
            }
            if let Some(mut list) = chat.borrow_mut_if_eq(&next) {
                self.draw_rows(cx, &mut scope, &mut list);
                #[cfg(feature = "telegram")]
                self.read_visible_tail(list.is_at_end());
            }
            #[cfg(feature = "telegram")]
            if let Some(mut list) = gallery.borrow_mut_if_eq(&next) {
                self.draw_gallery(cx, &mut scope, &mut list);
            }
            #[cfg(feature = "telegram")]
            if let Some(mut list) = tiles.borrow_mut_if_eq(&next) {
                load_more_stickers |= self.draw_stickers(cx, &mut scope, &mut list);
            }
            #[cfg(feature = "telegram")]
            if self.chat.picker.open
                && self.chat.picker.tab == stickers::Tab::Emoji
                && let Some(mut list) = emoji_grid.borrow_mut_if_eq(&next)
            {
                self.draw_emoji(cx, &mut scope, &mut list);
            }
        }
        // PortalList finalizes is_at_end after the draw pass. Anchored pages end at the target.
        let show = !self.chat.rows.is_empty()
            && !self.chat.searching_messages()
            && self.chat.tab != Tab::Friends
            && self.chat.channel.is_some()
            && (!chat.is_at_end() || self.chat.anchor.is_some());
        let overlay = self.ui.widget(cx, ids!(down_overlay));
        if overlay.visible() != show {
            overlay.set_visible(cx, show);
            chat.redraw(cx);
        }
        // Updating the pack status redraws sticker_tiles and must happen after
        // the PortalList borrow and the entire widget draw pass have ended.
        #[cfg(feature = "telegram")]
        if load_more_stickers {
            self.fetch_next_pack(cx);
        }
        #[cfg(feature = "telegram")]
        if self.chat.is_telegram() && !self.chat.searching_messages() {
            // Observe crossings during a fling even without another wheel event.
            // Avoid retrying failed requests on every animation frame.
            if chat.visible_items() > 0
                && !self.chat.rows.is_empty()
                && self.chat.older_history.near_start != near_history_start(&chat)
            {
                self.maybe_load_older_history(cx, &chat);
            }
        }
        if std::mem::take(&mut self.chat.focus_search) {
            self.ui.widget(cx, ids!(search)).set_key_focus(cx);
        }
    }

    pub(crate) fn draw_rows(&mut self, cx: &mut Cx2d, scope: &mut Scope, list: &mut PortalList) {
        self.chat.message_areas.clear();
        let insets = self.chat.chat_insets;
        if self.chat.searching_messages() {
            list.set_item_range(cx, 0, self.chat.hits.len());
            while let Some(index) = list.next_visible_item(cx) {
                if let Some(hit) = self.chat.hits.get(index) {
                    let channel = self
                        .chat
                        .snapshot
                        .channels
                        .iter()
                        .find(|channel| channel.id == hit.channel);
                    let channel = channel.map_or("Канал", |channel| &channel.name);
                    let item = list.item(cx, index, id!(SearchRow));
                    insets.apply_to_row(&item, index, self.chat.hits.len(), 6.0, 0.0);
                    let target = item.widget(cx, ids!(result));
                    set_content(
                        cx,
                        target,
                        &format!("{channel}  ·  {}", preview(&hit.snippet)),
                    );
                    item.draw_all(cx, scope);
                }
            }
            return;
        }
        if self.chat.tab == Tab::Friends {
            let friends: Vec<_> = self
                .chat
                .snapshot
                .relationships
                .iter()
                .filter(|user| user.kind == RelationshipKind::Friend)
                .collect();
            list.set_item_range(cx, 0, friends.len());
            while let Some(index) = list.next_visible_item(cx) {
                if let Some(friend) = friends.get(index) {
                    let item = list.item(cx, index, id!(FriendRow));
                    insets.apply_to_row(&item, index, friends.len(), 5.0, 5.0);
                    let status = match friend.presence {
                        PresenceStatus::Online => "В сети",
                        PresenceStatus::Idle => "Неактивен",
                        PresenceStatus::DoNotDisturb => "Не беспокоить",
                        PresenceStatus::Offline => "Не в сети",
                        PresenceStatus::Unknown => "Статус неизвестен",
                    };
                    let status = friend
                        .custom_status
                        .as_ref()
                        .map_or_else(|| status.into(), |custom| format!("{status} · {custom}"));
                    let target = item.widget(cx, ids!(friend));
                    set_content(cx, target, self.chat.user_name(&friend.user));
                    let target = item.widget(cx, ids!(presence));
                    set_content(cx, target, &status);
                    item.draw_all(cx, scope);
                }
            }
            return;
        }
        let channel = self
            .chat
            .snapshot
            .channels
            .iter()
            .find(|channel| Some(&channel.id) == self.chat.channel.as_ref());
        let direct = channel.is_some_and(|channel| channel.kind == ChannelKind::Direct);
        let telegram = self.chat.is_telegram();
        let broadcast =
            telegram && channel.is_some_and(|channel| channel.kind == ChannelKind::Announcement);
        let channel_name = channel
            .map(|channel| channel.name.clone())
            .unwrap_or_default();
        list.set_item_range(cx, 0, self.chat.rows.len());
        while let Some(index) = list.next_visible_item(cx) {
            #[cfg(feature = "telegram")]
            if telegram && index < self.chat.rows.len() {
                self.chat.request_original(index);
            }
            let Some(row) = self.chat.rows.get(index) else {
                continue;
            };
            let album = if telegram {
                albums::span(&self.chat.rows, index)
            } else {
                index..index + 1
            };
            let joined = album.len() > 1;
            let files = joined && !albums::photo(row);
            let mosaic = joined && !files;
            if album.start != index {
                list.item(cx, index, id!(AlbumContinuation))
                    .draw_all(cx, scope);
                continue;
            }
            #[cfg(feature = "telegram")]
            if mosaic {
                for other in &self.chat.rows[album.clone()] {
                    let m = &other.message;
                    if self.chat.pending_previews.len() >= 6 {
                        break;
                    }
                    if self.chat.wants_preview(&m.id, true)
                        && self.chat.send(Request::PostPreview(
                            self.chat.photo_generation,
                            m.channel.clone(),
                            m.id.clone(),
                            None,
                            None,
                            Some(autoload_media(other)),
                        ))
                    {
                        self.chat.pending_previews.insert(m.id.clone());
                    }
                }
            }
            let message = &row.message;
            let body = if telegram && message.body.trim().is_empty() {
                "Вложение или служебное сообщение"
            } else {
                &message.body
            };
            let mine = self.chat.owned(&message.author);
            let time = local_time(message.sent_at_unix_ms);
            let date = time.as_ref().map(|time| time.date());
            let previous = index
                .checked_sub(1)
                .map(|index| &self.chat.rows[index].message);
            let new_day = date.is_some()
                && date
                    != previous
                        .and_then(|message| local_time(message.sent_at_unix_ms))
                        .map(|time| time.date());
            let grouped = !new_day && index > 0 && grouped_rows(&self.chat.rows[index - 1], row);
            let local = mine && !broadcast;
            let right = local && (!telegram || crate::menu_prefs::on(crate::menu_prefs::OWN_RIGHT));
            let show_author = !direct && !local && (broadcast || !grouped);
            let group_end = joined
                || !self.chat.rows.get(index + 1).is_some_and(|next| {
                    grouped_rows(row, next)
                        && date == local_time(next.message.sent_at_unix_ms).map(|t| t.date())
                });
            let busy = self.chat.pending.contains_key(&message.id)
                || self.chat.saving.contains(&message.id);
            let item = list.item(
                cx,
                index,
                if local {
                    id!(LocalRow)
                } else {
                    id!(MessageRow)
                },
            );
            insets.apply_to_row(&item, index, self.chat.rows.len(), 0.0, 0.0);
            let viewport_width = cx.turtle().inner_size().x;
            let lane_width = if telegram {
                viewport_width.min(544.0)
            } else {
                viewport_width.min(960.0)
            };
            let side_inset = if telegram {
                14.0
            } else {
                20.0 + (viewport_width - lane_width) * 0.5
            };
            let target = item.widget(cx, ids!(date_line));
            set_visibility(cx, target, new_day);
            if new_day && let Some(mut line) = item.view(cx, ids!(date_line)).borrow_mut() {
                line.walk.width = if telegram {
                    Size::Fixed(lane_width)
                } else {
                    Size::fill()
                };
            }
            if let Some(date) = date.filter(|_| new_day) {
                let target = item.widget(cx, ids!(date_text));
                set_content(cx, target, &date_title(date));
            }
            {
                let mut lane = item.widget(cx, ids!(message_lane));
                let highlighted = self.chat.highlight.is_some() && self.chat.rows[album.clone()]
                    .iter().any(|row| Some(&row.message.id) == self.chat.anchor.as_ref());
                let tint = if highlighted || self.chat.selected.contains(&message.id) {
                    crate::skin::rgba(0x358ad566, 0x358ad552, 0x0000806e, 0x00008052, 0x3c7fb166, 0x3c7fb152)
                } else {
                    vec4(0.0, 0.0, 0.0, 0.0)
                };
                if fresh(lane.widget_uid(), &[tint.x, tint.y, tint.z, tint.w]) {
                    script_apply_eval!(cx, lane, { draw_bg +: { color: #(tint) } });
                }
            }
            if let Some(mut view) = item.view(cx, ids!(message_lane)).borrow_mut() {
                view.layout.align.x = if right { 1.0 } else { 0.0 };
                view.layout.align.y = 1.0;
                view.layout.padding.left = side_inset;
                view.layout.padding.right = side_inset;
                // 4 px inside a sender's run, 10 px between runs.
                view.layout.padding.top = if grouped { 2.0 } else { 8.0 };
                view.layout.padding.bottom = 2.0;
                view.layout.spacing = if direct && !telegram { 0.0 } else { 8.0 };
            }
            if !local {
                let target = item.widget(cx, ids!(share_post));
                set_visibility(
                    cx,
                    target,
                    broadcast && !busy && row.deleted_at_ms.is_none(),
                );
            }
            let horizontal_gutters = if local && telegram {
                80.0
            } else if broadcast {
                72.0
            } else if local || (direct && !telegram) {
                40.0
            } else {
                80.0
            };
            let available =
                (lane_width - horizontal_gutters).clamp(1.0, if broadcast { 456.0 } else { 660.0 });
            let mut details =
                time.map_or_else(String::new, |time| time.strftime("%H:%M").to_string());
            if !joined && row.grouped_id.is_some() && !grouped {
                details.insert_str(0, "Альбом · ");
            }
            if row.edited_at_ms.is_some() && !row.extras.edit_hidden {
                details.push_str(" · ред.");
            }
            if row.deleted_at_ms.is_some() {
                details.push_str(" · удалено");
            }
            #[cfg(feature = "telegram")]
            if let Some((_, _, Some(why))) = self.chat.failed_previews.get(&message.id) {
                details.push_str(&format!(" · не загрузилось: {}", why.chars().take(60).collect::<String>()));
            }
            if busy {
                details.push_str(" · Сохраняю…");
            }
            #[cfg(feature = "telegram")]
            let receipt = if telegram && local && !busy && row.deleted_at_ms.is_none() {
                telegram_receipt(message, self.chat.dialog_state(&message.channel))
            } else {
                None
            };
            #[cfg(not(feature = "telegram"))]
            let receipt: Option<bool> = None;
            if local {
                let target = item.widget(cx, ids!(sent_check));
                set_visibility(cx, target, receipt == Some(false));
                let target = item.widget(cx, ids!(read_check));
                set_visibility(cx, target, receipt == Some(true));
            }
            let hidden = telegram && self.chat.media_hidden(message);
            let sticker = telegram.then(|| sticker_id(message)).flatten();
            let gif = body == "[GIF]"
                || message.attachments.iter().any(|f| {
                    f.id.remote.starts_with("gif:")
                        || f.id.remote.ends_with(":gif")
                        || f.content_type.as_deref() == Some("image/gif")
                });
            let video = if telegram && !gif {
                video_kind(message)
            } else {
                None
            };
            let previewable = gif
                || video.is_some()
                || body == "[Фото]"
                || message.attachments.iter().any(|file| {
                    matches!(
                        file.content_type.as_deref(),
                        Some("image/jpeg" | "image/png" | "image/webp")
                    )
                });
            let retry = telegram
                && !hidden
                && !mosaic
                && (sticker.is_some() || previewable)
                && self
                    .chat
                    .post_previews
                    .get(&message.id)
                    .is_some_and(Option::is_none);
            let receipt_width = if receipt.is_some() { 21.0 } else { 0.0 };
            #[cfg(feature = "telegram")]
            if telegram
                && !busy
                && !hidden
                && (sticker.is_some()
                    || previewable
                    || body.contains("https://")
                    || body.contains("http://"))
                && self.chat.wants_preview(&message.id, sticker.is_some() || previewable)
                && self.chat.send(Request::PostPreview(
                    self.chat.photo_generation,
                    message.channel.clone(),
                    message.id.clone(),
                    sticker,
                    spoiler_id(message),
                    Some(autoload_media(row)),
                ))
            {
                self.chat.pending_previews.insert(message.id.clone());
            }
            let post = self
                .chat
                .post_previews
                .get(&message.id)
                .filter(|_| !hidden)
                .and_then(Option::as_ref);
            let link = post.and_then(|post| post.link.as_ref());
            let photo = post.and_then(|post| post.photo.as_ref());
            let document = if telegram && !hidden && !gif && video.is_none() {
                telegram_document(row)
            } else {
                None
            };
            let mut formatted =
                self.chat.formatted.remove(&message.id).unwrap_or_else(|| {
                    FormattedBody::new(body, self.chat.revealed.get(&message.id))
                });
            let plain = formatted.plain.as_str();
            let display_body = !((mosaic && (body == "[Фото]" || message.body.is_empty()))
                || ((hidden || retry) && matches!(body, "[Фото]" | "[Файл]" | "[Видео]" | "[Кружок]" | "[GIF]"))
                || link.is_some_and(|link| {
                    markdown::is_web_link(&link.url) && plain.trim() == link.url
                })
                || (photo.is_some()
                    && (matches!(body, "[Фото]" | "[GIF]")
                        || (gif && body == "[Видео]")
                        || (video.is_some() && matches!(body, "[Видео]" | "[Кружок]"))
                        || (sticker.is_some() && body == "[Стикер]")))
                // The card or the player already says what the file is.
                // Older Napas builds sent "[Голосовое]" as a real caption, escaped by Markdown.
                || (document.is_some()
                    && matches!(plain.trim(), "[Файл]" | "[Голосовое]"))
                // The poll card shows the question itself.
                || (row.extras.poll.is_some() && plain.trim() == "[Опрос]"));
            let text = item.html(cx, ids!(message));
            let (body_width, details_width) = if let Some(mut html) = text.borrow_mut() {
                html.draw_text.text_style.font_size = html.font_size;
                let font_size = f64::from(html.font_size);
                let width = match formatted.width {
                    Some((size, width)) if size == font_size => width,
                    _ => {
                        let width = text_layout_width(cx, &html.draw_text, plain.trim_end());
                        formatted.width = Some((font_size, width));
                        width
                    }
                };
                html.draw_text.text_style.font_size = 9.5;
                let details_width =
                    text_layout_width(cx, &html.draw_text, &details).ceil() + receipt_width;
                html.draw_text.text_style.font_size = html.font_size;
                (width.ceil(), details_width)
            } else {
                (
                    f64::from(body.lines().map(label_width).max().unwrap_or(0)),
                    f64::from(label_width(&details)) + receipt_width,
                )
            };
            let reply_preview = self.chat.reply_quote(row);
            let inline = telegram
                && !mosaic
                && !broadcast
                && !busy
                && row.deleted_at_ms.is_none()
                && row.reactions.is_empty()
                && reply_preview.is_none()
                // The «Переслано от» line sits above the text, not in its row.
                && row.extras.forwarded.is_none()
                && !(hidden || retry)
                && post.is_none()
                && document.is_none()
                && display_body
                && !plain.trim_end().contains(['\n', '\r'])
                && body_width + details_width + 44.0 <= available;
            let text_width = if inline {
                body_width + details_width + 8.0
            } else {
                body_width.max(details_width)
            };
            let quote_width = reply_preview.as_ref().map_or(0.0, |(author, text)| {
                (f64::from(label_width(text).max(label_width(author))) + 22.0).clamp(112.0, 336.0)
            });
            let forward_line = self.chat.forward_line(row);
            // The «Переслано от» line widens the bubble like a quote does.
            let quote_width = forward_line.as_deref().map_or(quote_width, |line| {
                quote_width.max((f64::from(label_width(line)) + 4.0).min(336.0))
            });
            let compact = (mosaic || photo.is_some())
                && !display_body
                && link.is_none()
                && reply_preview.is_none()
                && !broadcast;
            // Like Telegram, a photo spans its bubble edge to edge; a caption
            // only adds text below it.
            let captioned = !compact && (mosaic || photo.is_some()) && link.is_none();
            let media_padding = if compact || captioned { 0.0 } else { 22.0 };
            let post_width = if mosaic {
                430.0 + media_padding
            } else if hidden || retry {
                240.0
            } else if link.is_some() {
                388.0
            } else {
                photo.map_or(0.0, |photo| {
                    inline_media_size(photo.aspect, 364.0, sticker.is_some()).x + media_padding
                })
            };
            let heading_width = if broadcast && show_author {
                f64::from(label_width(&channel_name)).min(248.0) + 24.0
            } else {
                0.0
            };
            let comments = row
                .comments
                .filter(|_| telegram && broadcast && !local && !busy && row.deleted_at_ms.is_none())
                .map(comments_label);
            if !local {
                let target = item.widget(cx, ids!(post_comments));
                set_visibility(cx, target.clone(), comments.is_some());
                if let Some(label) = &comments {
                    set_content(cx, target, label);
                }
            }
            let bubble_width = post_width
                .max(heading_width)
                .max(if comments.is_some() { 200.0 } else { 0.0 })
                .max(if document.is_some() {
                    let names = self.chat.rows[album.clone()].iter().filter_map(telegram_document);
                    let widest = names.map(|file| label_width(&file.filename)).max().unwrap_or(0);
                    if row.voice_waveform.is_some() { 255.0 } else { (f64::from(widest) * NAME_BOLD + FILE_ROOM).max(255.0) }
                } else {
                    0.0
                })
                .max(if row.extras.poll.is_some() { 300.0 } else { 0.0 })
                .max(if row.extras.inline_buttons().is_empty() { 0.0 } else { 260.0 })
                // A caption wraps to its photo's width, as in Telegram.
                .max(if captioned { quote_width + 26.0 } else { text_width.max(quote_width).ceil() + 26.0 })
                .max(if telegram && !row.reactions.is_empty() {
                    // Room for the time on the last chip row, as in Telegram.
                    30.0 + details_width + row
                        .reactions
                        .iter()
                        .map(|reaction| 42.0 + 7.0 * f64::from(reaction.count.max(1).ilog10()))
                        .sum::<f64>()
                } else {
                    0.0
                })
                .min(available);
            let show_avatar = if local {
                let target = item.widget(cx, ids!(own_slot));
                set_visibility(cx, target, !right);
                let visible = !right && group_end;
                let target = item.widget(cx, ids!(own_avatar));
                set_visibility(cx, target, visible);
                visible
            } else {
                incoming_sender(
                    cx,
                    &item,
                    telegram,
                    direct,
                    broadcast,
                    show_author,
                    group_end,
                )
            };
            let author = (show_avatar || (!broadcast && show_author))
                .then(|| self.chat.user_name(&message.author));
            let author_width = author
                .filter(|_| show_author)
                .map_or(0.0, |author| f64::from(label_width(author)));
            if let Some(mut column) = item.view(cx, ids!(message_column)).borrow_mut() {
                column.walk.width = Size::Fixed(bubble_width.max(author_width).min(available));
            }
            let bubble = item.view(cx, ids!(bubble));
            if let Some(mut view) = bubble.borrow_mut() {
                view.walk.width = Size::Fixed(bubble_width);
                // A bare photo is its own bubble; the glass behind it would peek out at the corners.
                view.show_bg = !(compact && sticker.is_none());
                view.layout.padding.left = if compact { 0.0 } else { 11.0 };
                view.layout.padding.right = view.layout.padding.left;
                // Telegram's msgPadding: 11 px at the sides, 8 px above and below.
                view.layout.padding.top = if compact { 0.0 } else { 8.0 };
                view.layout.padding.bottom = view.layout.padding.top;
                view.layout.flow = if inline { Flow::right() } else { Flow::Down };
                view.layout.align.y = if inline { 0.5 } else { 0.0 };
                view.layout.spacing = if inline { 7.0 } else { 4.0 };
            }
            if let Some(mut view) = item.view(cx, ids!(message_body)).borrow_mut() {
                view.walk.width = if inline {
                    Size::Fixed(body_width + 4.0)
                } else {
                    Size::fill()
                };
            }
            // Over a bare photo the time sits on the image in a dark pill.
            let overlay = compact && sticker.is_none();
            // With reactions the time shares the last chip row instead of adding a line.
            let beside_reactions = telegram && !overlay && !row.reactions.is_empty();
            // Like Telegram, the time rides on the last text line when it has room.
            let inner = bubble_width - 22.0;
            let beside_text = telegram
                && !inline
                && !overlay
                && display_body
                && row.reactions.is_empty()
                && text.borrow_mut().is_some_and(|html| {
                    let font_size = f64::from(html.font_size);
                    let last = match formatted.last_row {
                        Some((size, width, last)) if size == font_size && width == inner => last,
                        _ => {
                            let laid = html.draw_text.layout(
                                cx,
                                0.0,
                                0.0,
                                Some(inner as f32),
                                true,
                                Align::default(),
                                plain.trim_end(),
                            );
                            let last = laid.rows.last().map(|last| {
                                f64::from(last.width_in_lpxs - last.hanging_width_in_lpxs)
                            });
                            formatted.last_row = Some((font_size, inner, last));
                            last
                        }
                    };
                    last.is_some_and(|last| last + details_width + 10.0 <= inner)
                });
            if let Some(mut strip) = item.widget(cx, ids!(reactions)).borrow_mut::<ReactionStrip>() {
                strip.layout.padding.right = if beside_reactions { details_width + 8.0 } else { 0.0 };
            }
            if let Some(mut view) = item.view(cx, ids!(metadata)).borrow_mut() {
                view.walk.width = if inline { Size::fit() } else { Size::fill() };
                // Lifts the pill (26 px tall) 6 px above the photo edge, adding no height.
                // Beside reactions: up by the 4 px spacing plus the 25 px chip, centred on it.
                view.walk.margin.top = if overlay {
                    -32.0
                } else if beside_reactions {
                    -23.0
                } else if beside_text {
                    -18.0
                } else {
                    0.0
                };
                view.walk.margin.bottom = if overlay { 6.0 } else { 0.0 };
                view.layout.padding.right = if overlay { 6.0 } else { 0.0 };
            }
            let pill = item.view(cx, ids!(meta_pill));
            if let Some(mut view) = pill.borrow_mut() {
                let (x, y) = if overlay { (6.0, 2.0) } else { (0.0, 0.0) };
                view.layout.padding = Inset { left: x, right: x, top: y, bottom: y };
            }
            let mut target = item.widget(cx, ids!(meta_pill));
            let shade = if overlay { vec4(0.03, 0.05, 0.09, 0.62) } else { vec4(0.0, 0.0, 0.0, 0.0) };
            if fresh(target.widget_uid(), &[shade.x, shade.y, shade.z, shade.w]) {
                script_apply_eval!(cx, target, { draw_bg +: { color: #(shade) } });
            }
            if !local {
                let target = item.widget(cx, ids!(post_header));
                set_visibility(cx, target, broadcast && show_author);
                if broadcast && show_author {
                    let target = item.widget(cx, ids!(post_author));
                    set_content(
                        cx,
                        target,
                        &shorten_label(&channel_name, (bubble_width - 24.0) as u32),
                    );
                }
            }
            let target = item.widget(cx, ids!(message_body));
            set_visibility(cx, target, display_body);
            if let Some(mut view) = item.view(cx, ids!(media)).borrow_mut() {
                // Cancels the bubble's 11 × 8 padding.
                let side = if captioned { -11.0 } else { 0.0 };
                view.walk.margin.left = side;
                view.walk.margin.right = side;
                // Only when nothing sits above the photo inside the bubble.
                let first = captioned && reply_preview.is_none() && !(broadcast && show_author);
                view.walk.margin.top = if first { -8.0 } else { 0.0 };
            }
            let target = item.widget(cx, ids!(media));
            set_visibility(
                cx,
                target,
                mosaic
                    || hidden
                    || retry
                    || link.is_some()
                    || photo.is_some()
                    || document.is_some()
                    || row.extras.poll.is_some(),
            );
            let target = item.widget(cx, ids!(reveal_media));
            set_visibility(cx, target, hidden || retry);
            let film = (video.is_some() && !hidden).then(|| {
                let size = message.attachments.iter().map(|file| file.size_bytes).sum();
                format!("Смотреть видео · {}", file_size(size))
            });
            if hidden || retry {
                let target = item.widget(cx, ids!(reveal_media));
                set_content(
                    cx,
                    target,
                    if let Some(film) = &film {
                        film
                    } else if retry {
                        "Загрузить"
                    } else {
                        "Спойлер · Показать"
                    },
                );
            }
            draw_extras(cx, &item, &row.extras);
            let target = item.widget(cx, ids!(post_link));
            set_visibility(cx, target, link.is_some());
            let target = item.widget(cx, ids!(document_card));
            set_visibility(cx, target, document.is_some());
            if let Some(file) = document {
                let wave = row.voice_waveform.as_deref().filter(|v| !v.is_empty());
                let target = item.widget(cx, ids!(document_name));
                set_visibility(cx, target.clone(), wave.is_none());
                if wave.is_none() {
                    set_content(
                        cx,
                        target,
                        &shorten_label(&file.filename, ((bubble_width - FILE_ROOM) / NAME_BOLD).max(60.0) as u32),
                    );
                }
                let target = item.widget(cx, ids!(voice_wave));
                set_visibility(cx, target, wave.is_some());
                #[cfg(feature = "telegram")]
                let voice_state = row
                    .voice_waveform
                    .is_some()
                    .then(|| self.chat.voice.row(&message.id));
                if let Some(wave) = wave {
                    let l = wave_levels(wave);
                    let p = |k: usize| f32::from(l[2 * k]) * 32.0 + f32::from(l[2 * k + 1]);
                    #[cfg(feature = "telegram")]
                    let progress = voice_state.as_ref().map_or(0.0, |state| state.progress);
                    #[cfg(not(feature = "telegram"))]
                    let progress = 0.0f32;
                    let mut target = item.widget(cx, ids!(voice_wave));
                    let mut values: Vec<f32> = (0..16).map(p).collect();
                    values.push(progress);
                    if fresh(target.widget_uid(), &values) {
                        script_apply_eval!(cx, target, {
                            draw_bg +: {
                                w0: #(vec4(p(0), p(1), p(2), p(3))) w1: #(vec4(p(4), p(5), p(6), p(7)))
                                w2: #(vec4(p(8), p(9), p(10), p(11))) w3: #(vec4(p(12), p(13), p(14), p(15)))
                                progress: #(progress)
                            }
                        });
                    }
                }
                #[cfg(feature = "telegram")]
                let voice_label = voice_state.as_ref().and_then(|state| state.label.clone());
                #[cfg(not(feature = "telegram"))]
                let voice_label: Option<String> = None;
                let target = item.widget(cx, ids!(voice_play));
                #[cfg(feature = "telegram")]
                set_visibility(
                    cx,
                    target,
                    voice_state.is_some() && !busy && row.deleted_at_ms.is_none(),
                );
                #[cfg(not(feature = "telegram"))]
                set_visibility(cx, target, false);
                #[cfg(feature = "telegram")]
                let speed = voice_state.as_ref().and_then(|state| state.speed.as_deref());
                #[cfg(not(feature = "telegram"))]
                let speed: Option<&str> = None;
                let target = item.widget(cx, ids!(voice_speed));
                set_visibility(cx, target.clone(), speed.is_some() && !busy && row.deleted_at_ms.is_none());
                if let Some(speed) = speed {
                    set_content(cx, target, speed);
                }
                #[cfg(feature = "telegram")]
                if let Some(state) = &voice_state {
                    let mut target = item.widget(cx, ids!(voice_play));
                    let changed = fresh(target.widget_uid(), &[f32::from(u8::from(state.playing))]);
                    if changed && state.playing {
                        script_apply_eval!(cx, target, { draw_icon +: { svg: mod.res.crate_resource("self:resources/icons/pause.svg") } });
                    } else if changed {
                        script_apply_eval!(cx, target, { draw_icon +: { svg: mod.res.crate_resource("self:resources/icons/play.svg") } });
                    }
                }
                let target = item.widget(cx, ids!(document_size));
                match voice_label {
                    Some(label) => set_content(cx, target, &label),
                    // Like Telegram: length first, then size.
                    None => match row.voice_duration.filter(|_| wave.is_some()) {
                        Some(s) => set_content(
                            cx,
                            target,
                            &format!("{}:{:02} · {}", s / 60, s % 60, file_size(file.size_bytes)),
                        ),
                        None => set_content(cx, target, &file_size(file.size_bytes)),
                    },
                }
                let target = item.widget(cx, ids!(file_slot));
                set_visibility(cx, target, cfg!(not(target_os = "android")) && row.voice_waveform.is_none());
                let target = item.widget(cx, ids!(document_save));
                set_visibility(
                    cx,
                    target,
                    cfg!(not(target_os = "android"))
                        && wave.is_none()
                        && !busy
                        && row.deleted_at_ms.is_none(),
                );
            }
            albums::draw_files(cx, &item, &self.chat, if files { album.clone() } else { index..index + 1 }, bubble_width);
            albums::draw(cx, &item, &self.chat, if mosaic { album } else { index..index + 1 }, bubble_width - media_padding);
            let inline_photo = photo.filter(|_| !mosaic && link.is_none());
            let frame = item.view(cx, ids!(post_photo_frame));
            frame.set_visible(cx, inline_photo.is_some());
            let target = item.widget(cx, ids!(post_photo_open));
            set_visibility(cx, target, sticker.is_none());
            if let Some(photo) = inline_photo
                && let Some(mut view) = frame.borrow_mut()
            {
                let size = if video == Some(VideoKind::Round) {
                    let side = (bubble_width - media_padding).clamp(0.0, ROUND_SIDE);
                    dvec2(side, side)
                } else {
                    inline_media_size(
                        photo.aspect,
                        bubble_width - media_padding,
                        sticker.is_some(),
                    )
                };
                view.walk.width = Size::Fixed(size.x);
                view.walk.height = Size::Fixed(size.y);
                drop(view);
                // Round videos are circles. A captioned photo takes the bubble's top
                // corners when it is the first thing in it, the album's ones otherwise.
                let round = video == Some(VideoKind::Round);
                let first = reply_preview.is_none() && !(broadcast && show_author);
                let (top, bottom) = if round {
                    (size.x / 2.0, size.x / 2.0)
                } else if compact {
                    (8.0, 8.0)
                } else if captioned && first {
                    (7.0, 6.0)
                } else {
                    (6.0, 6.0)
                };
                let mut target = item.widget(cx, ids!(post_photo));
                if fresh(target.widget_uid(), &[top as f32, bottom as f32]) {
                    script_apply_eval!(cx, target, {
                        draw_bg +: { border_radius: #(top) bottom_radius: #(bottom) }
                    });
                }
            }
            let target = item.widget(cx, ids!(post_play));
            set_visibility(cx, target, inline_photo.is_some() && video.is_some());
            post_image(
                cx,
                &item,
                ids!(post_photo),
                inline_photo.map(|photo| &photo.texture),
            );
            post_image(
                cx,
                &item,
                ids!(post_link_photo),
                photo.filter(|_| link.is_some()).map(|photo| &photo.texture),
            );
            if let Some(link) = link {
                let text_width =
                    (bubble_width - if photo.is_some() { 116.0 } else { 40.0 }).max(0.0) as u32;
                let target = item.widget(cx, ids!(post_link_site));
                set_content(cx, target, &shorten_label(&link.site, text_width));
                let title = if link.title.is_empty() {
                    &link.url
                } else {
                    &link.title
                };
                let target = item.widget(cx, ids!(post_link_title));
                set_content(cx, target, &shorten_label(title, text_width));
                let target = item.widget(cx, ids!(post_link_summary));
                set_content(cx, target, &link.description);
            }
            if let Some(author) = author {
                let initial = author
                    .chars()
                    .next()
                    .map_or("", |c| &author[..c.len_utf8()]);
                let target = item.widget(cx, ids!(avatar));
                set_content(cx, target, initial);
                if show_author {
                    let mut target = item.widget(cx, ids!(author));
                    let color = author_color(&message.author.remote);
                    if fresh(target.widget_uid(), &[color.x, color.y, color.z, color.w]) {
                        script_apply_eval!(cx, target, { draw_text +: { color: #(color) } });
                    }
                    set_content(cx, target, &shorten_label(author, available as u32));
                }
            }
            let label = item.widget(cx, ids!(details));
            if let Some(mut strip) = item
                .widget(cx, ids!(reactions))
                .borrow_mut::<ReactionStrip>()
            {
                #[cfg(feature = "telegram")]
                let interactive = telegram
                    && !busy
                    && row.deleted_at_ms.is_none()
                    && !self.chat.pending_reactions.contains(&message.id);
                #[cfg(not(feature = "telegram"))]
                let interactive = false;
                strip.update(cx, if telegram { &row.reactions } else { &[] }, interactive);
            }
            if label.text() != details {
                let color = if row.deleted_at_ms.is_some() {
                    crate::skin::color(0xf7ba91, 0xc62828, 0xff6060, 0xc00000, 0xff8a80, 0xc42b1c)
                } else if local {
                    crate::skin::color(0xadd4f5, 0x4a6a95, 0xb0b0b0, 0x404040, 0x9cc0e8, 0x4d6a8f)
                } else {
                    crate::skin::color(0x8fabc7, 0x8a93a3, 0x909090, 0x808080, 0x8094ad, 0x8a96a6)
                };
                {
                    let mut target = label.clone();
                    if fresh(target.widget_uid(), &[color.x, color.y, color.z, color.w]) {
                        script_apply_eval!(cx,target,{draw_text +: { color: #(color) }});
                    }
                }
                label.set_text(cx, &details);
            }
            let forward = forward_line;
            let target = item.widget(cx, ids!(forwarded));
            set_visibility(cx, target.clone(), forward.is_some());
            if let Some(line) = &forward {
                let budget = (bubble_width - 22.0).max(0.0) as u32;
                set_content(cx, target, &shorten_label(line, budget));
            }
            let target = item.widget(cx, ids!(quote));
            set_visibility(cx, target, reply_preview.is_some());
            if let Some((author, text)) = reply_preview {
                let budget = (bubble_width - 46.0).max(0.0) as u32;
                let target = item.widget(cx, ids!(quote_author));
                set_content(cx, target, &shorten_label(author, budget));
                let target = item.widget(cx, ids!(quote_body));
                set_content(cx, target, &shorten_label(&text, budget));
            }
            let target = item.widget(cx, ids!(message));
            set_content(cx, target, &formatted.html);
            let id = message.id.clone();
            self.chat.formatted.insert(id.clone(), formatted);
            #[cfg(feature = "telegram")]
            if show_avatar {
                let peer = message.author.clone();
                let photo = self.chat.avatar_photo(&peer);
                bind_avatar_photo(cx, &item, photo);
            }
            item.draw_all(cx, scope);
            self.chat.message_areas.push((id, bubble.area()));
        }
    }
}

#[cfg(all(test, feature = "telegram"))]
#[test]
fn receipt_requires_a_visible_focused_unlocked_chat_without_ghost_mode() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    let (tx, rx) = std::sync::mpsc::sync_channel(4);
    app.chat.outgoing = Some(tx);
    app.chat.service = Service::Telegram;
    app.chat.home = false;
    let id = |remote: &str| EntityId {
        service: napas_core::model::ServiceId("telegram".into()),
        remote: remote.into(),
    };
    app.chat.channel = Some(id("5"));
    app.chat.snapshot.read_states.push(napas_core::model::ReadState {
        channel: id("5"), unread_count: Some(2), last_read_message: None, mention_count: 0,
    });
    for n in ["message:1", "message:2"] {
        let row: ChatMessage = UnifiedMessage {
            id: id(n), channel: id("5"), author: id("5"), body: "hello".into(),
            sent_at_unix_ms: 1, attachments: vec![],
        }.into();
        app.chat.rows.push(row.clone());
        app.chat_response(&mut cx, Response::Incoming(row));
    }
    app.read_visible_tail(true);
    app.main_focused = true;
    app.read_visible_tail(false);
    app.session = true;
    app.read_visible_tail(true);
    app.session = false;
    let persona = app.personas.active.clone();
    app.personas.set_ghost(&persona, true).unwrap();
    app.read_visible_tail(true);
    app.personas.set_ghost(&persona, false).unwrap();
    assert!(rx.try_recv().is_err());
    app.read_visible_tail(true);
    app.read_visible_tail(true);
    assert!(matches!(rx.try_recv(), Ok(Request::ReadThrough(channel, last, 2))
        if channel == id("5") && last == id("message:2")));
    assert!(rx.try_recv().is_err());

    // A chat opened with unread messages, not by the user.
    app.chat_response(&mut cx, Response::HistorySynced(app.chat.page_revision));
    app.read_visible_tail(true);
    assert!(matches!(rx.try_recv(), Ok(Request::ReadThrough(_, last, 2)) if last == id("message:2")));
}

pub(crate) fn spoiler_id(message: &UnifiedMessage) -> Option<i64> {
    message.attachments.iter().find_map(|file| {
        let (id, kind) = file.id.remote.strip_prefix("spoiler:")?.split_once(':')?;
        if matches!(kind, "photo" | "document" | "gif") {
            id.parse().ok()
        } else {
            None
        }
    })
}

pub(crate) fn sticker_id(message: &UnifiedMessage) -> Option<i64> {
    message
        .attachments
        .iter()
        .find_map(|file| file.id.remote.strip_prefix("sticker:")?.parse().ok())
}

#[cfg(feature = "telegram")]
/// Aspect ratio of a preview. Animated media use the frame size, unless a
/// malformed frame has no area: a zero or NaN ratio would break the row layout.
pub(crate) fn media_aspect(image: (usize, usize), frame: Option<(usize, usize)>) -> f64 {
    let ratio = |(width, height): (usize, usize)| width as f64 / height as f64;
    frame
        .map(ratio)
        .filter(|aspect| aspect.is_finite() && *aspect > 0.0)
        .unwrap_or_else(|| ratio(image))
}

/// Side of a round video message in the chat.
const ROUND_SIDE: f64 = 220.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum VideoKind {
    Plain,
    Round,
}

/// Videos and round video messages; GIFs are drawn as animations elsewhere.
pub(crate) fn video_kind(message: &UnifiedMessage) -> Option<VideoKind> {
    message.attachments.iter().find_map(|file| {
        if file.id.remote.ends_with(":round") {
            Some(VideoKind::Round)
        } else if file.id.remote.ends_with(":document")
            && file
                .content_type
                .as_deref()
                .is_some_and(|mime| mime.starts_with("video/"))
        {
            Some(VideoKind::Plain)
        } else {
            None
        }
    })
}

pub(crate) fn inline_media_size(aspect: f64, max_width: f64, sticker: bool) -> DVec2 {
    let width = if sticker {
        max_width.clamp(0.0, 180.0).min(180.0 * aspect)
    } else {
        max_width.max(0.0).min(260.0 * aspect)
    };
    dvec2(width, width / aspect)
}

/// Telegram counts in whole seconds, so a quick answer may share one with the question.
pub(super) fn row_order(row: &ChatMessage) -> (i64, i64) {
    let number = row.message.id.remote.strip_prefix("message:").and_then(|id| id.rsplit(':').next()?.parse().ok());
    (row.message.sent_at_unix_ms, number.unwrap_or(i64::MAX))
}

/// The row whose keyboard is under the composer now.
#[cfg(feature = "telegram")]
fn keyboard_row(rows: &[ChatMessage], own: impl Fn(&EntityId) -> bool) -> Option<&ChatMessage> {
    use napas_core::model::Keyboard;
    let mut answered = false;
    for row in rows.iter().rev().filter(|row| row.deleted_at_ms.is_none()) {
        match row.extras.keyboard() {
            Some(Keyboard::Hide) => return None,
            Some(Keyboard::Once) if answered => return None,
            Some(_) => return Some(row),
            None => answered |= own(&row.message.author),
        }
    }
    None
}

// shortcut: shows at most 10 rows of 8 keys, and only a keyboard among the loaded messages;
// ask the store for an older one if a bot sends it once and then talks for long.
#[cfg(feature = "telegram")]
const KEY_ROWS: [&[LiveId]; 10] = [
    ids!(key_row0), ids!(key_row1), ids!(key_row2), ids!(key_row3), ids!(key_row4),
    ids!(key_row5), ids!(key_row6), ids!(key_row7), ids!(key_row8), ids!(key_row9),
];
#[cfg(feature = "telegram")]
const KEYS: [&[LiveId]; 8] =
    [ids!(key0), ids!(key1), ids!(key2), ids!(key3), ids!(key4), ids!(key5), ids!(key6), ids!(key7)];

#[cfg(feature = "telegram")]
impl App {
    pub(super) fn sync_keyboard(&mut self, cx: &mut Cx) {
        let chat = &self.chat;
        let kept = chat.keyboard.as_ref().is_some_and(|(channel, ..)| Some(channel) == chat.channel.as_ref());
        // An old page says nothing about now, and an empty one is still loading.
        if !(kept && (chat.anchor.is_some() || chat.rows.is_empty())) {
            let row = chat.channel.as_ref().filter(|_| chat.is_telegram() && chat.anchor.is_none())
                .and_then(|_| keyboard_row(&chat.rows, |author| chat.owned(author)));
            let old = chat.keyboard.as_ref().map(|(_, message, rows)| (message, rows));
            if row.map(|row| (&row.message.id, &row.extras.buttons)) != old {
                let next = row.map(|row| (row.message.channel.clone(), row.message.id.clone(), row.extras.buttons.clone()));
                let rows = next.as_ref().map_or(&[][..], |(.., rows)| rows);
                let panel = self.ui.view(cx, ids!(bot_keys));
                for (r, id) in KEY_ROWS.into_iter().enumerate() {
                    let line = panel.view(cx, id);
                    line.set_visible(cx, r < rows.len());
                    for (c, id) in KEYS.into_iter().enumerate() {
                        let key = rows.get(r).and_then(|row| row.get(c));
                        let button = line.button(cx, id);
                        button.set_visible(cx, key.is_some());
                        if let Some(key) = key {
                            button.set_text(cx, &key.text);
                        }
                    }
                }
                if let Some(mut panel) = panel.borrow_mut() {
                    panel.walk.height = Size::Fixed((rows.len().min(5) * 42) as f64);
                }
                self.chat.keyboard = next;
                self.ui.redraw(cx);
            }
        }
        let panel = self.ui.widget(cx, ids!(bot_keys));
        let show = self.chat.keyboard.is_some() && self.ui.view(cx, ids!(composer)).visible();
        if panel.visible() != show {
            panel.set_visible(cx, show);
            self.ui.redraw(cx);
        }
    }

    pub(super) fn keyboard_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        let Some((channel, message, rows)) = &self.chat.keyboard else { return false };
        let panel = self.ui.view(cx, ids!(bot_keys));
        let pressed = rows.iter().zip(KEY_ROWS).find_map(|(row, line)| {
            let line = panel.view(cx, line);
            row.iter().zip(KEYS).find(|(_, id)| line.button(cx, id).clicked(actions)).map(|(key, _)| key.action.clone())
        });
        let Some(action) = pressed else { return false };
        let (channel, message) = (channel.clone(), message.clone());
        self.press_bot_button(cx, channel, message, &action);
        true
    }
}

#[cfg(all(test, feature = "telegram"))]
#[test]
fn the_keyboard_is_the_newest_one_that_still_applies() {
    use napas_core::model::{ButtonAction, Keyboard, MessageButton};
    let row = |n: i32, author: &str, keyboard: Option<Keyboard>| {
        let id = |remote: String| EntityId { service: napas_core::model::ServiceId("telegram".into()), remote };
        let mut row = ChatMessage::from(UnifiedMessage {
            id: id(format!("message:{n}")),
            channel: id("bot".into()),
            author: id(author.into()),
            sent_at_unix_ms: 0,
            body: String::new(),
            attachments: vec![],
        });
        row.extras.keyboard = keyboard;
        if keyboard.is_some_and(|keyboard| keyboard != Keyboard::Hide) {
            row.extras.buttons = vec![vec![MessageButton { text: "1".into(), action: ButtonAction::Text("1".into()) }]];
        }
        row
    };
    let shown = |rows: &[ChatMessage]| keyboard_row(rows, |author| author.remote == "me").map(|row| row.message.id.remote.clone());
    let stay = row(1, "bot", Some(Keyboard::Stay));
    assert!(stay.extras.inline_buttons().is_empty());
    assert_eq!(shown(&[stay.clone(), row(2, "me", None), row(3, "bot", None)]).as_deref(), Some("message:1"));
    assert_eq!(shown(&[stay.clone(), row(2, "bot", Some(Keyboard::Hide))]), None);
    let once = row(2, "bot", Some(Keyboard::Once));
    assert_eq!(shown(&[stay.clone(), once.clone()]).as_deref(), Some("message:2"));
    assert_eq!(shown(&[stay, once, row(3, "me", None)]), None);
}

pub(crate) fn telegram_document(
    row: &ChatMessage,
) -> Option<&napas_core::model::UnifiedAttachment> {
    row.message
        .attachments
        .iter()
        .find(|file| file.id.remote.ends_with(":document"))
}

pub(crate) fn file_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} Б")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} КиБ", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} МиБ", bytes as f64 / (1024.0 * 1024.0))
    }
}

pub(crate) fn post_image(cx: &mut Cx, row: &WidgetRef, id: &[LiveId], texture: Option<&Texture>) {
    if let Some(mut image) = row.image(cx, id).borrow_mut() {
        image.set_texture(texture.cloned(), 0);
    }
    set_visibility(cx, row.widget(cx, id), texture.is_some());
}

#[cfg(feature = "telegram")]
const PREVIEW_AGAIN: std::time::Duration = std::time::Duration::from_secs(if cfg!(test) { 0 } else { 10 });
/// Bubble padding, the round button and the space after it.
pub(super) const FILE_ROOM: f64 = 74.0;
/// How much wider a bold file name is than `label_width` says.
pub(super) const NAME_BOLD: f64 = 1.15;

#[cfg(feature = "telegram")]
const PREVIEW_TRIES: u8 = 8;
/// 10 s, 30 s, 90 s, then every 4.5 minutes: a bad connection may take a while to recover.
#[cfg(feature = "telegram")]
fn preview_pause(tries: u8) -> std::time::Duration {
    PREVIEW_AGAIN * 3u32.pow(u32::from(tries.clamp(1, 4)) - 1)
}

#[cfg(feature = "telegram")]
impl ChatUi {
    /// `media`: the message is a picture, so a missing one is a failure worth a few more tries.
    pub(super) fn wants_preview(&self, id: &EntityId, media: bool) -> bool {
        self.pending_previews.len() < 6
            && !self.pending_previews.contains(id)
            && match self.post_previews.get(id) {
                None => true,
                Some(_) => {
                    media
                        && self.failed_previews.get(id).is_some_and(|(tries, at, _)| {
                            *tries < PREVIEW_TRIES && at.elapsed() >= preview_pause(*tries)
                        })
                }
            }
    }

    pub(super) fn preview_came(&mut self, cx: &mut Cx, id: &EntityId, loaded: bool, why: Option<String>) {
        if loaded {
            self.failed_previews.remove(id);
            return;
        }
        let failed = self.failed_previews.entry(id.clone()).or_insert((0, std::time::Instant::now(), None));
        *failed = (failed.0.saturating_add(1), std::time::Instant::now(), why);
        let tries = failed.0;
        if tries < PREVIEW_TRIES {
            cx.stop_timer(self.preview_timer);
            self.preview_timer = cx.start_timeout(preview_pause(tries).as_secs_f64() + 0.1);
        }
    }

    /// The photo, the name and a line under it in a row of a contact list.
    fn fill_contact(&mut self, cx: &mut Cx, row: &WidgetRef, at: usize, line: &str) {
        let Some(contact) = self.contacts.get(at) else { return };
        let (name, peer) = (contact.channel.name.clone(), contact.channel.id.clone());
        let w = row.widget(cx, ids!(contact_name));
        set_content(cx, w, &name);
        let w = row.widget(cx, ids!(contact_presence));
        set_content(cx, w, line);
        let avatar = row.widget(cx, ids!(contact_avatar));
        let initial: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
        let w = avatar.widget(cx, ids!(avatar));
        set_content(cx, w, &initial);
        let photo = self.avatar_photo(&peer);
        bind_avatar_photo(cx, &avatar, photo);
    }
}

#[cfg(feature = "telegram")]
pub(crate) fn bind_avatar_photo(cx: &mut Cx, widget: &WidgetRef, texture: Option<Texture>) {
    let has_photo = texture.is_some();
    if let Some(mut image) = widget.image(cx, ids!(avatar_photo)).borrow_mut() {
        image.set_texture(texture, 0);
    }
    set_visibility(cx, widget.widget(cx, ids!(avatar_fallback)), !has_photo);
    set_visibility(cx, widget.widget(cx, ids!(avatar_photo)), has_photo);
}

#[cfg(feature = "telegram")]
pub(crate) fn telegram_receipt(
    message: &UnifiedMessage,
    dialog: napas_telegram::DialogState,
) -> Option<bool> {
    receipt_id(message).map(|id| id <= dialog.read_outbox_max_id)
}

pub(crate) fn incoming_sender(
    cx: &mut Cx,
    item: &WidgetRef,
    telegram: bool,
    direct: bool,
    broadcast: bool,
    show_author: bool,
    group_end: bool,
) -> bool {
    let direct_avatar = telegram && direct;
    let group = !direct && !broadcast;
    let header = group && show_author;
    set_visibility(
        cx,
        item.widget(cx, ids!(avatar_slot)),
        direct_avatar || group,
    );
    let visible = if telegram {
        (direct_avatar || group) && group_end
    } else {
        header
    };
    set_visibility(cx, item.widget(cx, ids!(sender_avatar)), visible);
    set_visibility(cx, item.widget(cx, ids!(author_header)), header);
    visible
}

pub(crate) fn text_layout_width(cx: &mut Cx, draw: &DrawText, text: &str) -> f64 {
    f64::from(
        draw.layout(cx, 0.0, 0.0, None, false, Align::default(), text)
            .size_in_lpxs
            .width,
    )
}

pub(crate) fn grouped_rows(a: &ChatMessage, b: &ChatMessage) -> bool {
    match (a.grouped_id, b.grouped_id) {
        (None, None) => same_message_group(&a.message, &b.message),
        (Some(x), Some(y)) => {
            x == y && a.message.channel == b.message.channel && a.message.author == b.message.author
        }
        _ => false,
    }
}

pub(crate) fn same_message_group(previous: &UnifiedMessage, current: &UnifiedMessage) -> bool {
    previous.author == current.author
        && current
            .sent_at_unix_ms
            .saturating_sub(previous.sent_at_unix_ms)
            <= 300_000
}

#[cfg(feature = "telegram")]
pub(crate) fn drawn_height(cx: &Cx, area: Area) -> f64 {
    if area.is_valid(cx) {
        area.rect(cx).size.y
    } else {
        0.0
    }
}

/// Telegram's 5-bit voice levels (0..=31) squeezed to the 32 bars the wave
/// draws. Each bar takes the loudest sample of its span, so short peaks survive.
fn wave_levels(wave: &[u8]) -> [u8; 32] {
    let mut bars = [0; 32];
    for (i, bar) in bars.iter_mut().enumerate() {
        let start = (i * wave.len() / 32).min(wave.len() - 1);
        let end = ((i + 1) * wave.len() / 32).clamp(start + 1, wave.len());
        *bar = wave[start..end].iter().copied().max().unwrap_or(0).min(31);
    }
    bars
}

#[test]
fn voice_levels_fill_all_bars() {
    assert!(wave_levels(&[31; 100]).iter().all(|&l| l == 31));
    // Fewer samples than bars still lights every bar.
    let levels = wave_levels(&[0, 31]);
    assert_eq!(levels[0], 0);
    assert_eq!(levels[31], 31);
}

/// The label of a channel post's comments button.
pub(crate) fn comments_label(count: u32) -> String {
    let word = match (count % 10, count % 100) {
        _ if count == 0 => return "Прокомментировать".into(),
        (1, 11) | (2..=4, 12..=14) | (0 | 5..=9, _) => "комментариев",
        (1, _) => "комментарий",
        _ => "комментария",
    };
    format!("{count} {word}")
}

#[test]
fn comment_counts_read_naturally() {
    assert_eq!(comments_label(0), "Прокомментировать");
    assert_eq!(comments_label(1), "1 комментарий");
    assert_eq!(comments_label(3), "3 комментария");
    assert_eq!(comments_label(11), "11 комментариев");
    assert_eq!(comments_label(21), "21 комментарий");
    assert_eq!(comments_label(112), "112 комментариев");
}

/// A stable name colour per sender, like Telegram's seven peer colours.
fn author_color(id: &str) -> Vec4 {
    const PALETTE: [Vec4; 7] = [
        vec4(1.00, 0.56, 0.53, 1.0),
        vec4(1.00, 0.70, 0.45, 1.0),
        vec4(0.78, 0.62, 1.00, 1.0),
        vec4(0.51, 0.85, 0.56, 1.0),
        vec4(0.45, 0.83, 0.90, 1.0),
        vec4(0.45, 0.71, 1.00, 1.0),
        vec4(1.00, 0.57, 0.79, 1.0),
    ];
    let hash = id.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    PALETTE[hash as usize % PALETTE.len()]
}

#[cfg(test)]
mod author_color_tests {
    #[test]
    fn same_sender_same_colour() {
        assert_eq!(super::author_color("42"), super::author_color("42"));
        assert_ne!(super::author_color("1"), super::author_color("2"));
    }
}

pub(super) const POLL_OPTIONS: [&[LiveId]; 10] = [
    ids!(poll_opt0), ids!(poll_opt1), ids!(poll_opt2), ids!(poll_opt3), ids!(poll_opt4),
    ids!(poll_opt5), ids!(poll_opt6), ids!(poll_opt7), ids!(poll_opt8), ids!(poll_opt9),
];
const BOT_ROWS: [&[LiveId]; 6] =
    [ids!(bot_row0), ids!(bot_row1), ids!(bot_row2), ids!(bot_row3), ids!(bot_row4), ids!(bot_row5)];
pub(super) const BOT_BUTTONS: [[&[LiveId]; 4]; 6] = [
    [ids!(bot_btn00), ids!(bot_btn01), ids!(bot_btn02), ids!(bot_btn03)],
    [ids!(bot_btn10), ids!(bot_btn11), ids!(bot_btn12), ids!(bot_btn13)],
    [ids!(bot_btn20), ids!(bot_btn21), ids!(bot_btn22), ids!(bot_btn23)],
    [ids!(bot_btn30), ids!(bot_btn31), ids!(bot_btn32), ids!(bot_btn33)],
    [ids!(bot_btn40), ids!(bot_btn41), ids!(bot_btn42), ids!(bot_btn43)],
    [ids!(bot_btn50), ids!(bot_btn51), ids!(bot_btn52), ids!(bot_btn53)],
];

/// The poll and the inline keyboard under a message.
// shortcut: shows at most 10 poll answers and 6×4 bot buttons; Telegram allows more, page them if bots need it.
fn draw_extras(cx: &mut Cx, item: &WidgetRef, extras: &napas_core::model::MessageExtras) {
    let poll = extras.poll.as_ref();
    set_visibility(cx, item.widget(cx, ids!(poll_card)), poll.is_some());
    if let Some(poll) = poll {
        set_content(cx, item.widget(cx, ids!(poll_question)), &poll.question);
        let kind = match (poll.quiz, poll.multiple, poll.closed) {
            (_, _, true) => "Опрос завершён",
            (true, _, _) => "Викторина",
            (_, true, _) => "Опрос · несколько ответов",
            _ => "Опрос",
        };
        set_content(cx, item.widget(cx, ids!(poll_kind)), kind);
        let answered = poll.answered();
        for (index, id) in POLL_OPTIONS.into_iter().enumerate() {
            let mut option = item.button(cx, id);
            let answer = poll.answers.get(index);
            option.set_visible(cx, answer.is_some());
            let Some(answer) = answer else { continue };
            let percent = (answer.voters * 100).checked_div(poll.total).unwrap_or(0);
            let mark = if answer.correct && answered {
                "✓ "
            } else if answer.chosen {
                "● "
            } else {
                ""
            };
            let text = if answered {
                format!("{percent}%  {mark}{}", answer.text)
            } else {
                answer.text.clone()
            };
            option.set_text(cx, &text);
            let share = if answered { percent as f32 / 100.0 } else { 0.0 };
            let chosen = if answer.chosen { 1.0 } else { 0.0 };
            if fresh(option.widget_uid(), &[share, chosen]) {
                script_apply_eval!(cx, option, {
                    draw_bg +: { share: #(share) chosen: #(chosen) }
                });
            }
        }
        let voters = match poll.total {
            0 => "Ещё никто не голосовал".to_owned(),
            n => format!("{n} {}", plural(n, "голос", "голоса", "голосов")),
        };
        let hint = if answered && !poll.closed && !poll.quiz {
            " · нажмите свой вариант, чтобы отменить"
        } else {
            ""
        };
        set_content(cx, item.widget(cx, ids!(poll_footer)), &format!("{voters}{hint}"));
    }
    let rows = extras.inline_buttons();
    set_visibility(cx, item.widget(cx, ids!(bot_buttons)), !rows.is_empty());
    for (r, row_id) in BOT_ROWS.into_iter().enumerate() {
        let row = rows.get(r);
        set_visibility(cx, item.widget(cx, row_id), row.is_some());
        for (c, id) in BOT_BUTTONS[r].into_iter().enumerate() {
            let button = item.button(cx, id);
            let data = row.and_then(|row| row.get(c));
            button.set_visible(cx, data.is_some());
            if let Some(data) = data {
                let arrow = if matches!(data.action, napas_core::model::ButtonAction::Url(_)) {
                    " ↗"
                } else {
                    ""
                };
                button.set_text(cx, &format!("{}{arrow}", data.text));
            }
        }
    }
}

pub(super) fn plural(n: u32, one: &'static str, few: &'static str, many: &'static str) -> &'static str {
    match (n % 10, n % 100) {
        (1, r) if r != 11 => one,
        (2..=4, r) if !(12..=14).contains(&r) => few,
        _ => many,
    }
}

#[cfg(test)]
#[test]
fn vote_counts_take_russian_plurals() {
    let word = |n| plural(n, "голос", "голоса", "голосов");
    assert_eq!([word(1), word(3), word(5), word(11), word(21), word(112)], [
        "голос", "голоса", "голосов", "голосов", "голос", "голосов"
    ]);
}

thread_local! {
    static APPLIED: std::cell::RefCell<HashMap<WidgetUid, u64>> = Default::default();
}

/// A style reload puts the script's own values back into every widget.
pub(super) fn forget_applied() {
    APPLIED.with_borrow_mut(HashMap::clear);
}

/// `script_apply_eval!` runs the script VM on each call, and rows draw every frame while a list
/// scrolls: skip it when this widget already holds these values (PortalList reuses widgets, so
/// a reused row with new values still gets them).
pub(super) fn fresh(widget: WidgetUid, values: &[f32]) -> bool {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    for value in values {
        value.to_bits().hash(&mut hash);
    }
    let key = hash.finish();
    APPLIED.with_borrow_mut(|applied| {
        // Rows of closed chats leave uids behind; a reset only costs one re-apply each.
        if applied.len() > 8192 {
            applied.clear();
        }
        applied.insert(widget, key) != Some(key)
    })
}

#[cfg(feature = "telegram")]
pub(super) fn autoload_media(row: &ChatMessage) -> (napas_core::storage::MediaKind, u64) {
    use napas_core::storage::MediaKind::*;
    let Some(file) = row.message.attachments.first() else {
        return (Photo, 0);
    };
    let kind = if row.voice_duration.is_some() || file.id.remote.ends_with(":round") {
        Voice
    } else if file.id.remote.ends_with(":photo") {
        Photo
    } else if file.id.remote.starts_with("gif:")
        || file
            .content_type
            .as_deref()
            .is_some_and(|mime| mime.starts_with("video/") || mime == "image/gif")
    {
        Video
    } else {
        File
    };
    (kind, file.size_bytes)
}

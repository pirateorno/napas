//! Telegram media in the chat: attachments, clipboard paste, Lightbox and file saving.

use super::*;

impl App {
    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    pub(crate) fn attachment_target(&self, cx: &Cx) -> bool {
        self.accepts_files(cx) && cx.has_key_focus(self.ui.text_input(cx, ids!(draft)).area())
    }

    /// The open chat can take a file into its composer (paste, drop).
    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    fn accepts_files(&self, cx: &Cx) -> bool {
        self.chat.is_telegram()
            && self.chat.channel.is_some()
            && !self.chat.read_only()
            && self.chat.query.is_empty()
            && !matches!(self.chat.compose, Some(Compose::Edit(_)))
            && self.chat.lightbox.is_none()
            && self.ui.view(cx, ids!(chat_root)).visible()
    }

    #[cfg(feature = "telegram")]
    pub(crate) fn telegram_media_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        if self.chat.lightbox.is_some() {
            if self.video_seek_event(cx, event) {
                return true;
            }
            match event {
                Event::KeyDown(key) if key.key_code == KeyCode::Escape => {
                    self.close_lightbox(cx);
                    return true;
                }
                Event::KeyDown(key) if key.key_code == KeyCode::Space => {
                    self.toggle_video(cx);
                    return true;
                }
                Event::KeyDown(key)
                    if matches!(key.key_code, KeyCode::ArrowLeft | KeyCode::ArrowRight) =>
                {
                    let step = if key.key_code == KeyCode::ArrowLeft { -1 } else { 1 };
                    self.step_lightbox(cx, step);
                    return true;
                }
                Event::MouseDown(mouse)
                    if mouse.button.is_primary()
                        // The poster is under its video, which knows its own place.
                        && !(if self.ui.button(cx, ids!(lightbox_toggle)).visible() {
                            self.over_video(cx, mouse.abs)
                        } else {
                            area_contains(cx, self.ui.widget(cx, ids!(lightbox_image)).area(), mouse.abs)
                        })
                        && ![
                            ids!(video_panel),
                            ids!(lightbox_toolbar),
                            ids!(lightbox_prev),
                            ids!(lightbox_next),
                        ]
                        .into_iter()
                        .any(|id| area_contains(cx, self.ui.widget(cx, id).area(), mouse.abs)) =>
                {
                    self.close_lightbox(cx);
                    return true;
                }
                Event::MouseDown(_)
                | Event::MouseUp(_)
                | Event::MouseMove(_)
                | Event::TouchUpdate(_)
                | Event::Scroll(_)
                | Event::KeyDown(_)
                | Event::KeyUp(_)
                | Event::TextInput(_) => {
                    self.ui
                        .widget(cx, ids!(lightbox))
                        .handle_event(cx, event, &mut Scope::empty());
                    return true;
                }
                _ => {}
            }
        }
        // Files dragged from Explorer: accepted over the main window, staged like picked ones.
        #[cfg(not(target_os = "android"))]
        match event {
            Event::Drag(drag)
                if dropped_files(&drag.items).next().is_some()
                    && self.ui.window(cx, ids!(main_window)).window_id() == Some(drag.window_id)
                    && self.accepts_files(cx) =>
            {
                *drag.response.lock().unwrap() = DragResponse::Copy;
                return true;
            }
            Event::Drop(drop)
                if self.ui.window(cx, ids!(main_window)).window_id() == Some(drop.window_id)
                    && self.accepts_files(cx) =>
            {
                let paths: Vec<_> = dropped_files(&drop.items).collect();
                if !paths.is_empty() {
                    self.desktop_job(cx, move || drafts_from_paths(paths));
                    return true;
                }
            }
            _ => {}
        }
        #[cfg(not(target_os = "android"))]
        if let Event::KeyDown(key) = event {
            #[cfg(windows)]
            let redirected =
                key.key_code == KeyCode::F12 && telegram_media::windows_paste::take_image_paste();
            #[cfg(not(windows))]
            let redirected = false;
            let paste = key.key_code == KeyCode::KeyV
                && (key.modifiers.control || key.modifiers.is_primary());
            if !key.is_repeat && (redirected || paste) && self.attachment_target(cx) {
                self.desktop_job(cx, || {
                    DesktopResult::Draft(telegram_media::clipboard_image().map(|source| {
                        source.map(|source| MediaDraft {
                            extra: vec![],
                            size_bytes: match &source {
                                napas_telegram::MediaSource::Bytes(bytes) => bytes.len() as u64,
                                napas_telegram::MediaSource::Path(path) => {
                                    std::fs::metadata(path).map_or(0, |file| file.len())
                                }
                            },
                            source,
                            filename: "clipboard.png".into(),
                            as_photo: true,
                            can_send_as_photo: true,
                        })
                    }))
                });
            }
            if redirected {
                return true;
            }
        }
        false
    }

    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    pub(crate) fn stage_attachment(&mut self, cx: &mut Cx, draft: MediaDraft) {
        if let Some(channel) = &self.chat.channel {
            match self.chat.attachment_drafts.get_mut(channel) {
                Some(staged) => {
                    if staged.append(draft).is_err() {
                        self.status(
                            cx,
                            &format!(
                                "В альбоме может быть до {} файлов",
                                crate::chat_worker::MAX_ALBUM
                            ),
                        );
                        return;
                    }
                }
                None => {
                    self.chat.attachment_drafts.insert(channel.clone(), draft);
                }
            }
            self.refresh_chat(cx);
            self.ui.widget(cx, ids!(draft)).set_key_focus(cx);
        }
    }

    /// The oldest upload of the open chat, its percent and how many run there.
    #[cfg(feature = "telegram")]
    fn shown_upload(&self) -> Option<(EntityId, u8, usize)> {
        let chat = &self.chat;
        let mut active: Vec<_> = chat
            .upload_progress
            .iter()
            .filter_map(|(id, percent)| {
                let row = chat.pending.get(id)?;
                (chat.channel.as_ref() == Some(&row.message.channel))
                    .then_some((row.message.sent_at_unix_ms, id, *percent))
            })
            .collect();
        active.sort_by_key(|(at, ..)| *at);
        let count = active.len();
        active.first().map(|(_, id, percent)| ((*id).clone(), *percent, count))
    }

    /// The progress strip above the composer: only it redraws on each progress update.
    #[cfg(feature = "telegram")]
    pub(crate) fn show_upload(&mut self, cx: &mut Cx) {
        let shown = self.shown_upload();
        set_visibility(cx, self.ui.widget(cx, ids!(upload_strip)), shown.is_some());
        if let Some((_, percent, count)) = shown {
            let more = if count > 1 { format!(" · ещё {}", count - 1) } else { String::new() };
            set_content(
                cx,
                self.ui.widget(cx, ids!(upload_label)),
                &format!("Отправка… {percent}%{more}"),
            );
            self.ui
                .view(cx, ids!(upload_bar))
                .set_uniform(cx, live_id!(progress), &[f32::from(percent) / 100.0]);
        }
    }

    #[cfg(feature = "telegram")]
    pub(crate) fn telegram_attachment_actions(&mut self, cx: &mut Cx, actions: &Actions) -> bool {
        if self.ui.button(cx, ids!(upload_cancel)).clicked(actions) {
            if let Some((id, ..)) = self.shown_upload() {
                self.queue_telegram_action(cx, Request::CancelUpload(id));
            }
            return true;
        }
        if !self.chat.is_telegram()
            || !self.chat.query.is_empty()
            || matches!(self.chat.compose, Some(Compose::Edit(_)))
        {
            return false;
        }
        let Some(channel) = &self.chat.channel else {
            return false;
        };
        if self.ui.button(cx, ids!(attachment_remove)).clicked(actions) {
            self.chat.attachment_drafts.remove(channel);
            self.refresh_chat(cx);
            return true;
        }
        if self.ui.button(cx, ids!(attachment_mode)).clicked(actions)
            && let Some(draft) = self.chat.attachment_drafts.get_mut(channel)
            && draft.can_send_as_photo
        {
            draft.as_photo = !draft.as_photo;
            self.refresh_chat(cx);
            return true;
        }
        #[cfg(not(target_os = "android"))]
        if self.ui.button(cx, ids!(attach_file)).clicked(actions) {
            self.ui.view(cx, ids!(attach_options)).set_visible(cx, false);
            #[cfg(windows)]
            telegram_media::windows_paste::set_draft_focused(false);
            self.desktop_job(cx, || {
                let Some(paths) = rfd::FileDialog::new()
                    .set_title("Файлы или альбом до 10 элементов")
                    .pick_files()
                else {
                    return DesktopResult::Draft(Ok(None));
                };
                drafts_from_paths(paths)
            });
            return true;
        }
        false
    }

    #[cfg(feature = "telegram")]
    pub(crate) fn telegram_media_row_action(
        &mut self,
        cx: &mut Cx,
        actions: &Actions,
        widget: &WidgetRef,
        row: &ChatMessage,
    ) -> bool {
        if !self.chat.is_telegram()
            || self.chat.pending.contains_key(&row.message.id)
            || self.chat.saving.contains(&row.message.id)
        {
            return false;
        }
        let clicked = albums::clicked(cx, &self.chat, row, widget, actions);
        let row = clicked.as_ref().unwrap_or(row);
        let revealed = spoiler_id(&row.message);
        if let Some(media) = revealed {
            if widget.button(cx, ids!(reveal_media)).clicked(actions) {
                let id = &row.message.id;
                self.chat.media_reveals.insert(id.clone(), media);
                self.chat.post_previews.remove(id);
                self.chat.preview_order.retain(|item| item != id);
                self.ui.portal_list(cx, ids!(chat)).redraw(cx);
                return true;
            }
            if self.chat.media_hidden(&row.message) {
                return false;
            }
        }
        if sticker_id(&row.message).is_some() && widget.button(cx, ids!(reveal_media)).clicked(actions) {
            // Forgetting the failure makes the next draw ask for the sticker again.
            self.chat.post_previews.remove(&row.message.id);
            self.chat.preview_order.retain(|item| *item != row.message.id);
            self.ui.portal_list(cx, ids!(chat)).redraw(cx);
            return true;
        }
        if row.voice_waveform.is_some() && widget.button(cx, ids!(voice_play)).clicked(actions) {
            self.toggle_voice(cx, row);
            return true;
        }
        if row.voice_waveform.is_some() && widget.button(cx, ids!(voice_speed)).clicked(actions) {
            self.cycle_voice_speed(cx);
            return true;
        }
        #[cfg(not(target_os = "android"))]
        let asked = if widget.button(cx, ids!(document_save)).clicked(actions) {
            Some(row.clone())
        } else {
            albums::file_clicked(cx, &self.chat, row, widget, actions)
        };
        #[cfg(not(target_os = "android"))]
        if let Some(row) = &asked
            && row.deleted_at_ms.is_none()
            && let Some(file) = telegram_document(row)
        {
            self.save_telegram_file(
                cx,
                &row.message.channel,
                &row.message.id,
                &file.filename,
                revealed,
            );
            return true;
        }
        if (clicked.is_some()
            || widget.button(cx, ids!(post_photo_open)).clicked(actions)
            || widget.button(cx, ids!(reveal_media)).clicked(actions))
            && sticker_id(&row.message).is_none()
        {
            let preview = self
                .chat
                .post_previews
                .get(&row.message.id)
                .and_then(Option::as_ref);
            if preview.is_some_and(|p| p.link.is_some()) {
                return false;
            }
            let texture = preview
                .and_then(|p| p.photo.as_ref())
                .map(|p| p.texture.clone());
            if texture.is_none()
                && row
                    .message
                    .attachments
                    .iter()
                    .any(|f| f.id.remote.starts_with("gif:"))
            {
                let m = &row.message;
                self.queue_telegram_action(
                    cx,
                    Request::PostPreview(
                        self.chat.photo_generation,
                        m.channel.clone(),
                        m.id.clone(),
                        None,
                        revealed,
                        None,
                    ),
                );
                return true;
            }
            if let Some(kind) = video_kind(&row.message) {
                let row = row.clone();
                self.open_video(cx, &row, kind, texture, revealed);
                return true;
            }
            let album = self
                .chat
                .rows
                .iter()
                .position(|r| r.message.id == row.message.id)
                .map(|index| albums::span(&self.chat.rows, index))
                .filter(|range| range.len() > 1)
                .map_or_else(Vec::new, |range| {
                    self.chat.rows[range].iter().map(|r| r.message.id.clone()).collect()
                });
            self.dismiss_message_menu(cx);
            let row = row.clone();
            self.show_photo(cx, &row, texture, revealed, album);
            self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
            return true;
        }
        false
    }

    #[cfg(feature = "telegram")]
    pub(super) fn show_photo(
        &mut self,
        cx: &mut Cx,
        row: &ChatMessage,
        texture: Option<Texture>,
        revealed: Option<i64>,
        album: Vec<EntityId>,
    ) {
        let filename = row
            .message
            .attachments
            .first()
            .map_or("photo.jpg", |file| file.filename.as_str());
        let at = album.iter().position(|id| id == &row.message.id).unwrap_or(0);
        let filename = if album.len() > 1 {
            format!("{} из {} · {filename}", at + 1, album.len())
        } else {
            filename.into()
        };
        self.chat.lightbox_revision += 1;
        let revision = self.chat.lightbox_revision;
        #[cfg(target_os = "android")]
        let _ = revealed;
        self.chat.lightbox = Some(Lightbox {
            #[cfg(not(target_os = "android"))]
            channel: row.message.channel.clone(),
            #[cfg(not(target_os = "android"))]
            message: row.message.id.clone(),
            #[cfg(not(target_os = "android"))]
            revealed,
            filename,
            video: None,
            album,
            at,
            profile: false,
            stories: Vec::new(),
        });
        let many = self.chat.lightbox.as_ref().is_some_and(|l| l.album.len() > 1);
        self.ui.button(cx, ids!(lightbox_prev)).set_visible(cx, many);
        self.ui.button(cx, ids!(lightbox_next)).set_visible(cx, many);
        self.ui.image(cx, ids!(lightbox_image)).set_texture(cx, texture);
        self.ui
            .button(cx, ids!(lightbox_save))
            .set_visible(cx, cfg!(not(target_os = "android")));
        self.ui.view(cx, ids!(lightbox)).set_visible(cx, true);
        let request = Request::FullPhoto(
            revision,
            row.message.channel.clone(),
            row.message.id.clone(),
            revealed,
        );
        let status = if self.chat.send(request) {
            "Загружаю фото в полном размере…"
        } else {
            "Фото в полном размере недоступно"
        };
        self.lightbox_status(cx, status);
        self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
    }

    /// Steps to the neighbouring photo of the open album.
    #[cfg(feature = "telegram")]
    pub(crate) fn step_lightbox(&mut self, cx: &mut Cx, step: isize) {
        let Some(lightbox) = &self.chat.lightbox else { return };
        if lightbox.profile {
            self.step_profile_photo(cx, step);
            return;
        }
        if !lightbox.stories.is_empty() {
            let (stories, at) = (lightbox.stories.clone(), lightbox.at.checked_add_signed(step));
            if let Some(at) = at.filter(|&at| at < stories.len()) {
                if let Some(peer) = self.chat.story_peer.clone() {
                    self.open_story(cx, peer, stories, at);
                }
            }
            return;
        }
        let Some(next) = lightbox
            .at
            .checked_add_signed(step)
            .and_then(|i| lightbox.album.get(i))
            .and_then(|id| self.chat.rows.iter().find(|r| &r.message.id == id))
            .cloned()
        else {
            return;
        };
        let album = lightbox.album.clone();
        let texture = self
            .chat
            .post_previews
            .get(&next.message.id)
            .and_then(Option::as_ref)
            .and_then(|p| p.photo.as_ref())
            .map(|p| p.texture.clone());
        let revealed = spoiler_id(&next.message);
        self.show_photo(cx, &next, texture, revealed, album);
    }

    #[cfg(feature = "telegram")]
    pub(crate) fn lightbox_status(&self, cx: &mut Cx, status: &str) {
        let label = self.ui.label(cx, ids!(lightbox_status));
        let name = self
            .chat
            .lightbox
            .as_ref()
            .map_or("", |photo| photo.filename.as_str());
        let text = if status.is_empty() { name } else { status };
        label.set_text(cx, text);
        self.ui.label(cx, ids!(video_title)).set_text(cx, text);
    }

    #[cfg(feature = "telegram")]
    pub(crate) fn close_lightbox(&mut self, cx: &mut Cx) {
        if let Some(closed) = self.chat.lightbox.take() {
            if !closed.stories.is_empty() {
                // The rings follow what was seen.
                self.reload_stories(cx, 2.0);
            }
            self.stop_lightbox_video(cx);
            self.ui
                .image(cx, ids!(lightbox_image))
                .set_texture(cx, None);
            self.ui.view(cx, ids!(lightbox)).set_visible(cx, false);
            self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
        }
    }

    #[cfg(feature = "telegram")]
    pub(crate) fn lightbox_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        self.video_actions(cx, actions);
        if self.ui.button(cx, ids!(lightbox_close)).clicked(actions) || self.ui.button(cx, ids!(video_close)).clicked(actions) {
            self.close_lightbox(cx);
        }
        if self.ui.button(cx, ids!(lightbox_prev)).clicked(actions) {
            self.step_lightbox(cx, -1);
        }
        if self.ui.button(cx, ids!(lightbox_next)).clicked(actions) {
            self.step_lightbox(cx, 1);
        }
        #[cfg(not(target_os = "android"))]
        if (self.ui.button(cx, ids!(lightbox_save)).clicked(actions) || self.ui.button(cx, ids!(video_save)).clicked(actions))
            && let Some(photo) = &self.chat.lightbox
        {
            self.save_telegram_file(
                cx,
                &photo.channel,
                &photo.message,
                &photo.filename,
                photo.revealed,
            );
        }
    }

    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    pub(crate) fn save_telegram_file(
        &self,
        cx: &mut Cx,
        channel: &EntityId,
        id: &EntityId,
        filename: &str,
        revealed: Option<i64>,
    ) {
        #[cfg(windows)]
        telegram_media::windows_paste::set_draft_focused(false);
        let name = filename.rsplit(['/', '\\']).next().unwrap_or_default();
        let name = name
            .chars()
            .take(180)
            .map(|ch| {
                if ch.is_control() || "<>:\"|?*".contains(ch) {
                    '_'
                } else {
                    ch
                }
            })
            .collect::<String>();
        let name = name.trim_matches(['.', ' ']);
        let name = if name.is_empty() { "download" } else { name };
        let (channel, id, name) = (channel.clone(), id.clone(), name.to_owned());
        self.desktop_job(cx, move || {
            let path = rfd::FileDialog::new()
                .set_title("Сохранить как…")
                .set_file_name(name)
                .save_file();
            DesktopResult::Save(channel, id, path, revealed)
        });
    }

    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    pub(super) fn desktop_job(
        &self,
        cx: &mut Cx,
        job: impl FnOnce() -> DesktopResult + Send + 'static,
    ) {
        if self.chat.desktop_pending.replace(true) {
            self.status(cx, "Завершите предыдущую операцию с файлом");
            return;
        }
        let revision = self.chat.page_revision;
        let output = self.chat.desktop_results.sender();
        if let Err(error) = std::thread::Builder::new().spawn(move || {
            let _ = output.send((revision, job()));
        }) {
            self.chat.desktop_pending.set(false);
            self.status(cx, &error.to_string());
        }
    }

    #[cfg(all(feature = "telegram", not(target_os = "android")))]
    pub(super) fn finish_desktop_job(&mut self, cx: &mut Cx, revision: u64, result: DesktopResult) {
        self.chat.desktop_pending.set(false);
        if revision != self.chat.page_revision
            || !self.chat.is_telegram()
            || !self.chat.enabled(Service::Telegram)
        {
            return;
        }
        match result {
            DesktopResult::Draft(Ok(Some(draft)))
                if !matches!(self.chat.compose, Some(Compose::Edit(_))) =>
            {
                self.stage_attachment(cx, draft);
            }
            DesktopResult::Draft(Err(error)) => {
                self.status(cx, &format!("Не удалось вставить картинку: {error}"))
            }
            DesktopResult::Save(channel, id, Some(path), revealed) => {
                self.queue_telegram_action(cx, Request::DownloadFile(channel, id, path, revealed));
            }
            DesktopResult::ProfilePhoto(Some(path)) => self.edit_own_profile(
                cx,
                crate::chat_worker::OwnProfileEdit::Photo(Some(path)),
                "Загружаю фото…",
            ),
            _ => {}
        }
    }
}

/// Dropped paths that are files from outside Napas.
#[cfg(all(feature = "telegram", not(target_os = "android")))]
fn dropped_files(items: &[DragItem]) -> impl Iterator<Item = std::path::PathBuf> + '_ {
    items.iter().filter_map(|item| match item {
        DragItem::FilePath { path, internal_id: None } => Some(path.into()),
        _ => None,
    })
}

/// A composer draft (one file or an album) from picked or dropped paths. Reads file sizes.
#[cfg(all(feature = "telegram", not(target_os = "android")))]
fn drafts_from_paths(mut paths: Vec<std::path::PathBuf>) -> DesktopResult {
    // A dropped folder is not sent.
    paths.retain(|path| path.is_file());
    if paths.len() > 10 {
        return DesktopResult::Draft(Err("В альбоме может быть до 10 файлов".into()));
    }
    let mut files = paths.into_iter().map(|path| {
        let filename = path.file_name().map_or_else(
            || "document".into(),
            |name| name.to_string_lossy().into_owned(),
        );
        let is_image = path.extension().is_some_and(|extension| {
            matches!(
                extension.to_string_lossy().to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "png" | "webp"
            )
        });
        let size_bytes = std::fs::metadata(&path).map(|file| file.len());
        let can_send_as_photo = is_image
            && size_bytes
                .as_ref()
                .is_ok_and(|size| *size <= napas_telegram::MAX_PHOTO_BYTES as u64);
        MediaDraft {
            extra: vec![],
            size_bytes: size_bytes.unwrap_or_default(),
            source: napas_telegram::MediaSource::Path(path),
            filename,
            as_photo: can_send_as_photo,
            can_send_as_photo,
        }
    });

    let mut draft = files.next();
    if let Some(first) = &mut draft {
        for file in files {
            // At most 10 paths reach here.
            let _ = first.append(file);
        }
    }
    DesktopResult::Draft(Ok(draft))
}

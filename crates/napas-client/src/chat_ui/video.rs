//! Videos and round video messages in the Lightbox. Makepad's `Video` widget
//! decodes through the platform (Media Foundation on Windows, MediaCodec on
//! Android); the file comes from the worker as bytes.

use std::rc::Rc;

use super::*;

fn seek_fraction(x: f64, width: f64) -> f64 {
    if width > 0.0 {
        (x / width).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[test]
fn seek_clamps_drags_outside_the_track() {
    assert_eq!(seek_fraction(30.0, 120.0), 0.25);
    assert_eq!(seek_fraction(-1.0, 120.0), 0.0);
    assert_eq!(seek_fraction(130.0, 120.0), 1.0);
    assert_eq!(seek_fraction(1.0, 0.0), 0.0);
}

/// Where a whole picture of this size, turned by quarters, sits centred in the frame.
/// An unknown size counts as the whole frame.
fn picture_rect(frame: Rect, (width, height): (usize, usize), turn: u8) -> Rect {
    let (width, height) = if turn % 2 == 1 { (height, width) } else { (width, height) };
    if width == 0 || height == 0 {
        return frame;
    }
    let picture = dvec2(width as f64, height as f64);
    let size = picture * (frame.size.x / picture.x).min(frame.size.y / picture.y);
    Rect { pos: frame.pos + (frame.size - size) * 0.5, size }
}

#[test]
fn a_turned_picture_leaves_other_sides_empty() {
    let frame = Rect { pos: dvec2(10.0, 0.0), size: dvec2(400.0, 200.0) };
    let tall = Rect { pos: dvec2(160.0, 0.0), size: dvec2(100.0, 200.0) };
    assert_eq!(picture_rect(frame, (50, 100), 0), tall);
    assert_eq!(picture_rect(frame, (50, 100), 1), frame);
    assert_eq!(picture_rect(frame, (100, 50), 3), tall);
    assert_eq!(picture_rect(frame, (0, 0), 1), frame);
}

impl App {
    /// Whether the place is on the picture of the open video, not on the empty room around it.
    pub(super) fn over_video(&self, cx: &Cx, at: DVec2) -> bool {
        match self.chat.lightbox.as_ref().and_then(|open| open.video) {
            Some(VideoKind::Plain) => {
                let frame = self.ui.view(cx, ids!(lightbox_video_frame)).area();
                let size = self.lightbox_player(cx, VideoKind::Plain).video_size();
                frame.is_valid(cx) && picture_rect(frame.rect(cx), size, self.chat.video_turn).contains(at)
            }
            Some(VideoKind::Round) => area_contains(cx, self.ui.view(cx, ids!(lightbox_round)).area(), at),
            None => false,
        }
    }

    fn show_turn(&self, cx: &mut Cx, kind: VideoKind) {
        let turn = f64::from(self.chat.video_turn);
        let mut player = self.ui.widget(cx, match kind {
            VideoKind::Plain => ids!(lightbox_video),
            VideoKind::Round => ids!(lightbox_round_video),
        });
        script_apply_eval!(cx, player, { draw_bg +: { turn: #(turn) } });
        player.redraw(cx);
    }

    fn video_progress(&self, cx: &mut Cx, position: u128, duration: u128) {
        if duration == 0 {
            return;
        }
        let position = position.min(duration);
        let clock = |ms: u128| format!("{}:{:02}", ms / 60000, ms / 1000 % 60);
        self.ui.view(cx, ids!(lightbox_seek)).set_visible(cx, true);
        self.ui.view(cx, ids!(video_progress)).set_uniform(
            cx,
            live_id!(progress),
            &[position as f32 / duration as f32],
        );
        for (label, text) in [
            (ids!(video_time), clock(position)),
            (ids!(video_left), format!("−{}", clock(duration - position))),
        ] {
            let label = self.ui.label(cx, label);
            if label.text() != text {
                label.set_text(cx, &text);
            }
        }
    }

    /// The panel under a video in place of the bar above a photo: `about` says where it is from.
    pub(super) fn show_video_panel(&mut self, cx: &mut Cx, about: &str) {
        let wide = self.chat.window_width == 0.0 || self.chat.window_width >= 900.0;
        let saves = cfg!(not(target_os = "android")) && self.chat.lightbox.as_ref().is_some_and(|open| open.stories.is_empty());
        self.ui.view(cx, ids!(lightbox_toolbar)).set_visible(cx, false);
        self.ui.view(cx, ids!(video_panel)).set_visible(cx, true);
        self.ui.view(cx, ids!(video_about)).set_visible(cx, wide);
        self.ui.label(cx, ids!(video_from)).set_text(cx, about);
        self.ui.button(cx, ids!(video_save)).set_visible(cx, saves);
        self.chat.video_turn = 0;
        self.show_sound(cx);
        self.show_playing(cx, false);
    }

    /// The chat's name and the time of a message, for the video panel.
    fn video_origin(&self, row: &ChatMessage) -> String {
        let chat = self.chat.snapshot.channels.iter().find(|channel| channel.id == row.message.channel);
        let name = chat.map_or("", |channel| channel.name.as_str());
        format!("{name} · {}", dialog_time(row.message.sent_at_unix_ms))
    }

    fn show_playing(&self, cx: &mut Cx, playing: bool) {
        let mut button = self.ui.widget(cx, ids!(video_play));
        if !fresh(button.widget_uid(), &[f32::from(u8::from(playing))]) {
            return;
        }
        if playing {
            script_apply_eval!(cx, button, { draw_icon +: { svg: mod.res.crate_resource("self:resources/icons/pause.svg") } });
        } else {
            script_apply_eval!(cx, button, { draw_icon +: { svg: mod.res.crate_resource("self:resources/icons/play.svg") } });
        }
    }

    /// Gives the player and the panel the chosen volume and speed.
    fn show_sound(&self, cx: &mut Cx) {
        let volume = if self.chat.video_muted { 0.0 } else { self.chat.video_volume.unwrap_or(1.0) };
        let rate = self.chat.video_rate.unwrap_or(1.0);
        if let Some(kind) = self.chat.lightbox.as_ref().and_then(|open| open.video) {
            let player = self.lightbox_player(cx, kind);
            player.set_volume(cx, volume);
            if !player.is_unprepared() {
                player.set_playback_rate(cx, rate);
            }
        }
        self.ui.view(cx, ids!(volume_level)).set_uniform(cx, live_id!(progress), &[volume as f32]);
        self.ui.button(cx, ids!(video_speed)).set_text(cx, &format!("{rate}×"));
        let mut button = self.ui.widget(cx, ids!(video_mute));
        if fresh(button.widget_uid(), &[f32::from(u8::from(volume > 0.0))]) {
            if volume > 0.0 {
                script_apply_eval!(cx, button, { draw_icon +: { svg: mod.res.crate_resource("self:resources/icons/volume-2.svg") } });
            } else {
                script_apply_eval!(cx, button, { draw_icon +: { svg: mod.res.crate_resource("self:resources/icons/volume-x.svg") } });
            }
        }
        self.ui.widget(cx, ids!(video_panel)).redraw(cx);
    }

    pub(super) fn toggle_video(&mut self, cx: &mut Cx) {
        let Some(kind) = self.chat.lightbox.as_ref().and_then(|open| open.video) else { return };
        let player = self.lightbox_player(cx, kind);
        if player.is_playing() {
            player.pause_playback(cx);
            self.show_playing(cx, false);
        } else if player.is_paused() || player.has_completed() {
            if player.has_completed() {
                player.seek_to(cx, 0);
            }
            player.resume_playback(cx);
            self.show_playing(cx, true);
            self.lightbox_status(cx, "");
        }
    }

    fn set_video_fullscreen(&mut self, cx: &mut Cx, on: bool) {
        let Some(window) = self.ui.window(cx, ids!(main_window)).window_id() else { return };
        if on == self.chat.video_fullscreen.is_some() {
            return;
        }
        if on {
            self.chat.video_fullscreen = Some(cx.windows[window].window_geom.is_maximized);
            cx.push_unique_platform_op(CxOsOp::FullscreenWindow(window));
        } else {
            let maximized = self.chat.video_fullscreen.take() == Some(true);
            cx.push_unique_platform_op(if maximized { CxOsOp::MaximizeWindow(window) } else { CxOsOp::NormalizeWindow(window) });
        }
    }

    fn panel_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.ui.button(cx, ids!(video_play)).clicked(actions) {
            self.toggle_video(cx);
        }
        if self.ui.button(cx, ids!(video_mute)).clicked(actions) {
            self.chat.video_muted = !self.chat.video_muted;
            if !self.chat.video_muted && self.chat.video_volume == Some(0.0) {
                self.chat.video_volume = None;
            }
            self.show_sound(cx);
        }
        if self.ui.button(cx, ids!(video_speed)).clicked(actions) {
            self.chat.video_rate = match self.chat.video_rate {
                None => Some(1.5),
                Some(1.5) => Some(2.0),
                Some(2.0) => Some(0.5),
                Some(_) => None,
            };
            self.show_sound(cx);
        }
        if self.ui.button(cx, ids!(video_turn)).clicked(actions)
            && let Some(kind) = self.chat.lightbox.as_ref().and_then(|open| open.video)
        {
            self.chat.video_turn = (self.chat.video_turn + 1) % 4;
            self.show_turn(cx, kind);
        }
        if self.ui.button(cx, ids!(video_full)).clicked(actions) {
            self.set_video_fullscreen(cx, self.chat.video_fullscreen.is_none());
        }
    }

    pub(super) fn video_seek_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        let Some(kind) = self
            .chat
            .lightbox
            .as_ref()
            .and_then(|lightbox| lightbox.video)
        else {
            return false;
        };
        let track = self.ui.view(cx, ids!(volume_track)).area();
        match event.hits(cx, track) {
            Hit::FingerDown(FingerDownEvent { abs, .. }) | Hit::FingerMove(FingerMoveEvent { abs, .. }) => {
                let rect = track.rect(cx);
                self.chat.video_volume = Some(seek_fraction(abs.x - rect.pos.x, rect.size.x));
                self.chat.video_muted = false;
                self.show_sound(cx);
                return true;
            }
            Hit::FingerUp(_) => return true,
            _ => {}
        }
        if !self.ui.view(cx, ids!(lightbox_seek)).visible() {
            return false;
        }
        let area = self.ui.view(cx, ids!(video_track)).area();
        let x = match event.hits(cx, area) {
            Hit::FingerDown(e) => e.abs.x,
            Hit::FingerMove(e) => e.abs.x,
            Hit::FingerUp(_) => return true,
            _ => return false,
        };
        let rect = area.rect(cx);
        let player = self.lightbox_player(cx, kind);
        let duration = player.total_duration_ms();
        let position =
            (seek_fraction(x - rect.pos.x, rect.size.x) * duration as f64).round() as u64;
        player.seek_to(cx, position);
        self.lightbox_status(cx, "");
        self.video_progress(cx, position.into(), duration);
        true
    }

    /// Opens the Lightbox on a video row: the preview first, the player once
    /// the file is downloaded.
    pub(super) fn open_video(
        &mut self,
        cx: &mut Cx,
        row: &ChatMessage,
        kind: VideoKind,
        texture: Option<Texture>,
        revealed: Option<i64>,
    ) {
        let filename = row
            .message
            .attachments
            .iter()
            .map(|file| file.filename.as_str())
            .find(|name| *name != "document")
            .unwrap_or("video.mp4");
        self.dismiss_message_menu(cx);
        self.close_lightbox(cx);
        self.chat.lightbox_revision += 1;
        let revision = self.chat.lightbox_revision;
        self.chat.lightbox = Some(Lightbox {
            #[cfg(not(target_os = "android"))]
            channel: row.message.channel.clone(),
            #[cfg(not(target_os = "android"))]
            message: row.message.id.clone(),
            #[cfg(not(target_os = "android"))]
            revealed,
            filename: filename.into(),
            video: Some(kind),
            album: Vec::new(),
            at: 0,
            profile: false,
            stories: Vec::new(),
        });
        self.ui.button(cx, ids!(lightbox_prev)).set_visible(cx, false);
        self.ui.button(cx, ids!(lightbox_next)).set_visible(cx, false);
        self.ui
            .image(cx, ids!(lightbox_image))
            .set_texture(cx, texture);
        let origin = self.video_origin(row);
        self.show_video_panel(cx, &origin);
        self.ui.view(cx, ids!(lightbox)).set_visible(cx, true);
        let request = Request::Video(
            revision,
            row.message.channel.clone(),
            row.message.id.clone(),
            revealed,
        );
        let status = if self.chat.send(request) {
            "Загружаю видео…"
        } else {
            "Видео недоступно"
        };
        self.lightbox_status(cx, status);
        self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
    }

    fn lightbox_player(&self, cx: &Cx, kind: VideoKind) -> VideoRef {
        match kind {
            VideoKind::Plain => self.ui.video(cx, ids!(lightbox_video)),
            VideoKind::Round => self.ui.video(cx, ids!(lightbox_round_video)),
        }
    }

    /// A new player in the place of the old one. Makepad (15cf31c) frees the texture of a closed
    /// video and never makes it again, so on Windows a second video in the same widget is black.
    fn fresh_player(&self, cx: &mut Cx, kind: VideoKind) -> VideoRef {
        let place = match kind {
            VideoKind::Plain => self.ui.view(cx, ids!(lightbox_video_frame)),
            VideoKind::Round => self.ui.view(cx, ids!(lightbox_round)),
        };
        let old = self.lightbox_player(cx, kind).widget_uid();
        if let Some(mut place) = place.borrow_mut()
            && let Some((_, player)) = place.children.iter_mut().find(|(_, child)| child.widget_uid() == old)
        {
            let source = player.script_source();
            *player = cx.with_vm(|vm| WidgetRef::script_from_value(vm, source.into()));
        }
        cx.widget_tree_mark_dirty(place.widget_uid());
        self.lightbox_player(cx, kind)
    }

    pub(super) fn video_loaded(
        &mut self,
        cx: &mut Cx,
        revision: u64,
        result: Result<Vec<u8>, String>,
    ) {
        let Some(kind) = self
            .chat
            .lightbox
            .as_ref()
            .and_then(|lightbox| lightbox.video)
            .filter(|_| revision == self.chat.lightbox_revision)
        else {
            return;
        };
        let bytes = match result {
            Ok(bytes) => bytes,
            Err(error) => {
                self.lightbox_status(cx, &format!("Видео недоступно: {error}"));
                return;
            }
        };
        let player = self.fresh_player(cx, kind);
        player.set_source_in_memory(Rc::new(bytes));
        player.should_dispatch_texture_updates(true);
        player.begin_playback(cx);
        self.show_sound(cx);
        self.show_turn(cx, kind);
        let (plain, round) = (kind == VideoKind::Plain, kind == VideoKind::Round);
        self.ui
            .view(cx, ids!(lightbox_video_frame))
            .set_visible(cx, plain);
        self.ui
            .view(cx, ids!(lightbox_round))
            .set_visible(cx, round);
        self.ui
            .button(cx, ids!(lightbox_toggle))
            .set_visible(cx, true);
        self.lightbox_status(cx, "Открываю видео…");
        self.ui.widget(cx, ids!(message_overlay)).redraw(cx);
    }

    /// Player events and the click that pauses or resumes it.
    pub(super) fn video_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        let Some(kind) = self
            .chat
            .lightbox
            .as_ref()
            .and_then(|lightbox| lightbox.video)
        else {
            return;
        };
        self.panel_actions(cx, actions);
        let player = self.lightbox_player(cx, kind);
        for action in actions.filter_widget_actions_cast::<VideoAction>(player.widget_uid()) {
            match action {
                VideoAction::PlaybackPrepared | VideoAction::TextureUpdated => {
                    self.video_progress(
                        cx,
                        player.current_position_ms(),
                        player.total_duration_ms(),
                    );
                }
                VideoAction::PlaybackBegan => {
                    self.show_playing(cx, true);
                    self.show_sound(cx);
                    // The first frame replaces the preview under the player.
                    self.ui
                        .image(cx, ids!(lightbox_image))
                        .set_texture(cx, None);
                    self.lightbox_status(cx, "");
                }
                VideoAction::PlaybackCompleted => {
                    self.video_progress(cx, player.total_duration_ms(), player.total_duration_ms());
                    self.show_playing(cx, false);
                }
                VideoAction::PlayerReset => {
                    self.ui.view(cx, ids!(lightbox_seek)).set_visible(cx, false);
                    if let Some(error) = player.last_error() {
                        self.lightbox_status(cx, &format!("Не удалось воспроизвести: {error}"));
                    }
                }
                _ => {}
            }
        }
        if self.ui.button(cx, ids!(lightbox_toggle)).clicked(actions) {
            self.toggle_video(cx);
        }
    }

    /// Stops the players and frees the decoder when the Lightbox closes.
    pub(super) fn stop_lightbox_video(&mut self, cx: &mut Cx) {
        self.set_video_fullscreen(cx, false);
        self.ui.view(cx, ids!(video_panel)).set_visible(cx, false);
        self.ui.view(cx, ids!(lightbox_toolbar)).set_visible(cx, true);
        self.ui.view(cx, ids!(lightbox_seek)).set_visible(cx, false);
        for kind in [VideoKind::Plain, VideoKind::Round] {
            let player = self.lightbox_player(cx, kind);
            if !player.is_unprepared() {
                player.stop_and_cleanup_resources(cx);
            }
        }
        self.ui
            .view(cx, ids!(lightbox_video_frame))
            .set_visible(cx, false);
        self.ui
            .view(cx, ids!(lightbox_round))
            .set_visible(cx, false);
        self.ui
            .button(cx, ids!(lightbox_toggle))
            .set_visible(cx, false);
    }
}

#[cfg(test)]
#[test]
fn video_kind_tells_videos_and_rounds_from_files_and_gifs() {
    use napas_core::model::{ServiceId, UnifiedAttachment};

    let message = |remote: &str, mime: &str| UnifiedMessage {
        id: EntityId {
            service: ServiceId("telegram".into()),
            remote: "message:1".into(),
        },
        channel: EntityId {
            service: ServiceId("telegram".into()),
            remote: "user:2".into(),
        },
        author: EntityId {
            service: ServiceId("telegram".into()),
            remote: "user:3".into(),
        },
        sent_at_unix_ms: 0,
        body: String::new(),
        attachments: vec![UnifiedAttachment {
            id: EntityId {
                service: ServiceId("telegram".into()),
                remote: remote.into(),
            },
            filename: "clip.mp4".into(),
            url: String::new(),
            content_type: Some(mime.into()),
            size_bytes: 1,
        }],
    };
    assert_eq!(
        video_kind(&message("message:1:document", "video/mp4")),
        Some(VideoKind::Plain)
    );
    assert_eq!(
        video_kind(&message("message:1:round", "video/mp4")),
        Some(VideoKind::Round)
    );
    assert_eq!(
        video_kind(&message("message:1:document", "application/pdf")),
        None
    );
    assert_eq!(video_kind(&message("gif:77", "video/mp4")), None);
}

#[cfg(all(test, windows, feature = "fixture-preview"))]
#[test]
fn lightbox_ignores_stale_videos_and_reports_failures() {
    let mut cx = Cx::new(Box::new(|_, _| {}));
    let mut app = crate::test_app(&mut cx);
    let id = |remote: &str| EntityId {
        service: napas_core::model::ServiceId("telegram".into()),
        remote: remote.into(),
    };
    app.chat.lightbox_revision = 3;
    app.chat.lightbox = Some(Lightbox {
        #[cfg(not(target_os = "android"))]
        channel: id("user:1"),
        #[cfg(not(target_os = "android"))]
        message: id("message:5"),
        #[cfg(not(target_os = "android"))]
        revealed: None,
        filename: "round.mp4".into(),
        video: Some(VideoKind::Round),
        album: Vec::new(),
        at: 0,
        profile: false,
        stories: Vec::new(),
    });
    // An answer for an earlier Lightbox must not start a player.
    app.video_loaded(&mut cx, 2, Ok(vec![0; 16]));
    assert!(!app.ui.view(&cx, ids!(lightbox_round)).visible());
    app.video_loaded(&mut cx, 3, Err("нет сети".into()));
    assert_eq!(
        app.ui.label(&cx, ids!(lightbox_status)).text(),
        "Видео недоступно: нет сети"
    );
    assert!(!app.ui.view(&cx, ids!(lightbox_round)).visible());
    app.close_lightbox(&mut cx);
    assert!(app.chat.lightbox.is_none());
    assert!(!app.ui.button(&cx, ids!(lightbox_toggle)).visible());
}

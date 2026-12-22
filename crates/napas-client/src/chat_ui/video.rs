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

impl App {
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
        let time = self.ui.label(cx, ids!(video_time));
        let text = format!("{} / {}", clock(position), clock(duration));
        if time.text() != text {
            time.set_text(cx, &text);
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
        });
        self.ui.button(cx, ids!(lightbox_prev)).set_visible(cx, false);
        self.ui.button(cx, ids!(lightbox_next)).set_visible(cx, false);
        self.ui
            .image(cx, ids!(lightbox_image))
            .set_texture(cx, texture);
        self.ui
            .button(cx, ids!(lightbox_save))
            .set_visible(cx, cfg!(not(target_os = "android")));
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
        let player = self.lightbox_player(cx, kind);
        player.set_source_in_memory(Rc::new(bytes));
        player.should_dispatch_texture_updates(true);
        player.begin_playback(cx);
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
                    // The first frame replaces the preview under the player.
                    self.ui
                        .image(cx, ids!(lightbox_image))
                        .set_texture(cx, None);
                    self.lightbox_status(cx, "");
                }
                VideoAction::PlaybackCompleted => {
                    self.video_progress(cx, player.total_duration_ms(), player.total_duration_ms());
                    self.lightbox_status(cx, "Нажмите на видео, чтобы посмотреть снова");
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
            if player.is_playing() {
                player.pause_playback(cx);
            } else if player.is_paused() || player.has_completed() {
                if player.has_completed() {
                    player.seek_to(cx, 0);
                }
                player.resume_playback(cx);
                self.lightbox_status(cx, "");
            }
        }
    }

    /// Stops the players and frees the decoder when the Lightbox closes.
    pub(super) fn stop_lightbox_video(&mut self, cx: &mut Cx) {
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

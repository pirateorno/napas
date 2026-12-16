//! Videos and round video messages in the Lightbox. Makepad's `Video` widget
//! decodes through the platform (Media Foundation on Windows, MediaCodec on
//! Android); the file comes from the worker as bytes.

use std::rc::Rc;

use super::*;

impl App {
    /// Opens the Lightbox on a video row: the preview first, the player once
    /// the file is downloaded.
    pub(super) fn open_video(
        &mut self,
        cx: &mut Cx,
        row: &ChatMessage,
        kind: VideoKind,
        texture: Texture,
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
            .set_texture(cx, Some(texture));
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
                VideoAction::PlaybackBegan => {
                    // The first frame replaces the preview under the player.
                    self.ui
                        .image(cx, ids!(lightbox_image))
                        .set_texture(cx, None);
                    self.lightbox_status(cx, "");
                }
                VideoAction::PlaybackCompleted => {
                    self.lightbox_status(cx, "Нажмите на видео, чтобы посмотреть снова");
                }
                VideoAction::PlayerReset => {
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
    use prism_core::model::{ServiceId, UnifiedAttachment};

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
        service: prism_core::model::ServiceId("telegram".into()),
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

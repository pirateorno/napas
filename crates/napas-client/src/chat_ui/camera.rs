//! Recording round video messages ("кружки") from the camera. The camera
//! callback crops each frame to a square, hands it to the encoder thread of
//! `crate::round` and leaves a mirrored preview; the microphone half is the
//! voice recorder's. The worker finishes the file and uploads it.

use std::{
    sync::{Arc, Mutex},
    time::Instant,
};

use makepad_widgets::makepad_platform::{
    permission::{Permission, PermissionStatus},
    video::{CameraBgraFrame, CameraFrameLayout},
};

use super::*;
use crate::round::{self, RoundEncoder};

/// Preview refresh: the camera's own rate.
const PREVIEW_TICK: f64 = 1.0 / 30.0;
/// A camera that sends nothing for this long is blocked or busy.
const FIRST_FRAME_SECONDS: f64 = 5.0;
/// Shortest round worth sending.
const MIN_SECONDS: f64 = 1.0;

/// What the camera callback shares with the UI.
struct Capture {
    encoder: Option<RoundEncoder>,
    started: Instant,
    bgra: CameraBgraFrame,
    preview: Vec<u32>,
    fresh: bool,
    frames: usize,
}

impl Default for Capture {
    fn default() -> Self {
        Self {
            encoder: None,
            started: Instant::now(),
            bgra: CameraBgraFrame::default(),
            preview: Vec::new(),
            fresh: false,
            frames: 0,
        }
    }
}

impl Capture {
    /// One camera frame: the square to the encoder, a preview for the UI.
    fn frame(&mut self, frame: makepad_widgets::makepad_platform::video::CameraFrameRef) {
        if self.encoder.is_none() {
            return;
        }
        let mut nv12 = Vec::new();
        let ok = if frame.layout == CameraFrameLayout::Mjpeg {
            self.bgra.convert(frame).is_ok()
                && round::bgra_square_nv12(&self.bgra, round::SIDE, &mut nv12)
        } else {
            round::square_nv12(&frame, round::SIDE, &mut nv12)
        };
        if !ok {
            return;
        }
        round::preview_bgra(&nv12, round::SIDE, round::PREVIEW_SIDE, &mut self.preview);
        self.fresh = true;
        self.frames += 1;
        // Some cameras leave the capture time out.
        let timestamp = if frame.timestamp_ns > 0 {
            frame.timestamp_ns
        } else {
            self.started.elapsed().as_nanos() as u64
        };
        let matrix = round::frame_matrix(&frame);
        if let Some(encoder) = &mut self.encoder {
            encoder.push(nv12, timestamp, matrix);
        }
    }
}

#[derive(Default)]
pub(super) struct CameraUi {
    capture: Arc<Mutex<Capture>>,
    installed: bool,
    /// A round waits for the camera list.
    waiting: bool,
    active: bool,
    /// Camera permission request in flight.
    permission: Option<i32>,
    texture: Option<Texture>,
    timer: Timer,
}

impl CameraUi {
    pub(super) fn active(&self) -> bool {
        self.active
    }
}

/// Encoding needs the platform encoder: Media Foundation, VideoToolbox or GStreamer.
pub(super) const ROUNDS_SUPPORTED: bool = cfg!(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "linux"
));

impl App {
    pub(super) fn camera_event(&mut self, cx: &mut Cx, event: &Event) -> bool {
        match event {
            Event::VideoInputs(inputs) => {
                for desc in &inputs.descs {
                    log!("camera: {} ({} formats)", desc.name, desc.formats.len());
                }
                if std::mem::take(&mut self.chat.camera.waiting) {
                    self.start_round(cx);
                }
                false
            }
            Event::PermissionResult(result)
                if self.chat.camera.permission == Some(result.request_id) =>
            {
                self.chat.camera.permission = None;
                if result.status == PermissionStatus::Granted {
                    self.start_round(cx);
                } else {
                    self.status(cx, "Нет доступа к камере");
                }
                true
            }
            _ if self.chat.camera.timer.is_event(event).is_some() => {
                self.camera_tick(cx);
                true
            }
            _ => false,
        }
    }

    /// The held record button in round mode: asks for the camera and starts.
    pub(super) fn begin_round(&mut self, cx: &mut Cx) {
        if self.chat.camera.permission.is_none() {
            if cfg!(target_os = "macos") {
                let request = cx.request_permission(Permission::Camera);
                if request != 0 {
                    self.chat.camera.permission = Some(request);
                    return;
                }
            }
            self.start_round(cx);
        }
        self.refresh_chat(cx);
    }

    /// Turns the camera off and keeps the recorded round for «Отправить».
    pub(super) fn pause_camera(&mut self, cx: &mut Cx) {
        if self.chat.camera.active {
            cx.use_video_input(&[]);
            cx.stop_timer(self.chat.camera.timer);
            self.chat.camera.timer = Timer::default();
        }
    }

    /// Lists the cameras once: Makepad lists them for the first camera consumer.
    fn camera_ready(&mut self, cx: &mut Cx) -> bool {
        let camera = &mut self.chat.camera;
        if !camera.installed {
            let capture = camera.capture.clone();
            cx.camera_frame_input(0, move |frame| {
                if let Ok(mut capture) = capture.lock() {
                    capture.frame(frame);
                }
            });
            camera.installed = true;
        }
        if cx.video_inputs().is_some() {
            return true;
        }
        camera.waiting = true;
        false
    }

    pub(super) fn start_round(&mut self, cx: &mut Cx) {
        if self.chat.voice.recording() || !self.chat.voice.pressed || !self.can_compose_telegram() {
            return;
        }
        if !self.devices_ready(cx, voice::Waiting::Round) {
            self.status(cx, "Подключаю микрофон…");
            return;
        }
        if !self.camera_ready(cx) {
            self.status(cx, "Подключаю камеру…");
            return;
        }
        let descs = cx.video_inputs().unwrap_or_default();
        let Some((input, format)) = round::pick_format(&descs) else {
            self.status(cx, "Камера не найдена");
            return;
        };
        let encoder = match RoundEncoder::start() {
            Ok(encoder) => encoder,
            Err(error) => {
                self.status(cx, &format!("Не удалось начать кружок: {error}"));
                return;
            }
        };
        if let Ok(mut capture) = self.chat.camera.capture.lock() {
            *capture = Capture {
                encoder: Some(encoder),
                ..Capture::default()
            };
        }
        if !self.start_microphone(cx) {
            self.chat
                .camera
                .capture
                .lock()
                .ok()
                .map(|mut capture| capture.encoder.take());
            return;
        }
        cx.use_video_input(&[(input, format)]);
        let camera = &mut self.chat.camera;
        camera.active = true;
        let side = round::PREVIEW_SIDE;
        let texture = camera.texture.get_or_insert_with(|| {
            Texture::new_with_format(
                cx,
                TextureFormat::VecBGRAu8_32 {
                    width: side,
                    height: side,
                    data: Some(vec![0xff0a_1019; side * side]),
                    updated: TextureUpdated::Full,
                },
            )
        });
        let texture = texture.clone();
        self.ui
            .image(cx, ids!(round_preview_image))
            .set_texture(cx, Some(texture));
        self.ui.view(cx, ids!(round_preview)).set_visible(cx, true);
        if self.chat.camera.timer.is_empty() {
            self.chat.camera.timer = cx.start_interval(PREVIEW_TICK);
        }
        self.show_recording(cx);
    }

    fn camera_tick(&mut self, cx: &mut Cx) {
        let camera = &mut self.chat.camera;
        let (seconds, frames, waited) = {
            let Ok(mut capture) = camera.capture.lock() else {
                return;
            };
            if capture.fresh
                && let Some(texture) = &camera.texture
            {
                capture.fresh = false;
                texture.swap_vec_u32(cx, &mut capture.preview);
            }
            let seconds = capture.encoder.as_ref().map_or(0.0, RoundEncoder::seconds);
            (
                seconds,
                capture.frames,
                capture.started.elapsed().as_secs_f64(),
            )
        };
        self.ui.view(cx, ids!(round_preview)).redraw(cx);
        if frames == 0 && waited > FIRST_FRAME_SECONDS {
            self.cancel_recording(cx);
            self.status(
                cx,
                "Камера не присылает кадры: проверьте, что она не занята и доступ к ней разрешён",
            );
        } else if seconds >= round::MAX_SECONDS as f64 {
            self.hold_recording(cx);
        }
    }

    /// Seconds recorded by the running round.
    pub(super) fn round_seconds(&self) -> usize {
        self.chat
            .camera
            .capture
            .lock()
            .ok()
            .and_then(|capture| {
                capture
                    .encoder
                    .as_ref()
                    .map(|encoder| encoder.seconds() as usize)
            })
            .unwrap_or(0)
    }

    /// Closes the camera and hands over the encoder of a running round.
    pub(super) fn stop_round(&mut self, cx: &mut Cx) -> Option<RoundEncoder> {
        let camera = &mut self.chat.camera;
        if !std::mem::take(&mut camera.active) {
            return None;
        }
        cx.use_video_input(&[]);
        cx.stop_timer(camera.timer);
        camera.timer = Timer::default();
        self.ui.view(cx, ids!(round_preview)).set_visible(cx, false);
        self.chat
            .camera
            .capture
            .lock()
            .ok()
            .and_then(|mut capture| capture.encoder.take())
    }

    /// Sends a stopped round: the worker finishes the file off the UI thread.
    pub(super) fn send_round(
        &mut self,
        cx: &mut Cx,
        channel: EntityId,
        encoder: RoundEncoder,
        samples: Vec<f32>,
        rate: f64,
    ) {
        if encoder.seconds() < MIN_SECONDS {
            self.status(cx, "Слишком короткий кружок");
            return;
        }
        if self.legend_asleep(cx, &channel) {
            return;
        }
        let Some(row) = self.outgoing_row(channel, unsent::ROUND_BODY) else {
            return;
        };
        if !self.chat.send_recording(Request::SendRound(
            row.clone(),
            Box::new(encoder),
            samples,
            rate,
        )) {
            self.status(cx, "Очередь занята. Кружок вернётся во вложения");
            return;
        }
        self.push_outgoing(cx, row);
    }
}

#[cfg(test)]
mod tests {
    use makepad_widgets::makepad_platform::video::{
        CameraFramePlaneRef, CameraFrameRef, VideoInputsEvent,
    };

    use super::*;

    #[test]
    fn camera_waits_for_its_list_and_idle_rounds_stop_quietly() {
        let mut cx = Cx::new(Box::new(|_, _| {}));
        let mut app = crate::test_app(&mut cx);
        // Makepad lists cameras for the first consumer: the list is not there yet.
        assert!(!app.camera_ready(&mut cx));
        assert!(app.chat.camera.installed && app.chat.camera.waiting);
        app.camera_event(
            &mut cx,
            &Event::VideoInputs(VideoInputsEvent { descs: Vec::new() }),
        );
        // The waiting round re-ran and, with no chat open, started nothing.
        assert!(!app.chat.camera.waiting);
        assert!(!app.chat.camera.active());
        assert!(app.stop_round(&mut cx).is_none());
        assert_eq!(app.round_seconds(), 0);
    }

    #[test]
    fn camera_frames_feed_the_encoder_and_the_preview() {
        let mut capture = Capture::default();
        let (width, height) = (640, 480);
        let luma = vec![120u8; width * height];
        let chroma = vec![128u8; width * height / 2];
        let frame = |timestamp_ns| CameraFrameRef {
            timestamp_ns,
            width,
            height,
            layout: CameraFrameLayout::NV12,
            matrix: Default::default(),
            plane_count: 2,
            planes: [
                CameraFramePlaneRef {
                    bytes: &luma,
                    row_stride: width,
                    pixel_stride: 1,
                },
                CameraFramePlaneRef {
                    bytes: &chroma,
                    row_stride: width,
                    pixel_stride: 2,
                },
                CameraFramePlaneRef::empty(),
            ],
            exposure: Default::default(),
        };
        // No recording: frames are ignored.
        capture.frame(frame(1));
        assert_eq!(capture.frames, 0);
        capture.encoder = Some(RoundEncoder::start().unwrap());
        capture.frame(frame(1));
        capture.frame(frame(33_000_000));
        assert_eq!(capture.frames, 2);
        assert!(capture.fresh);
        assert_eq!(
            capture.preview.len(),
            round::PREVIEW_SIDE * round::PREVIEW_SIDE
        );
        assert!((capture.encoder.as_ref().unwrap().seconds() - 0.033).abs() < 0.001);
    }
}

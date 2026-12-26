//! Round video messages ("кружки") from the camera: square NV12 crops of the
//! camera frames, a preview for the UI and an encoder thread that writes an
//! H.264 + AAC MP4 through the platform encoder (Media Foundation on Windows).
//!
//! The camera callback runs on the UI thread, so it only crops and copies; the
//! encoder owns its thread and never blocks the callback (frames are dropped
//! when it falls behind).

use std::{
    sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel},
    time::Duration,
};

use makepad_video::{
    PcmAudioTrackOptions, VideoColor, VideoFileCodec, VideoFileEncoder, VideoFileEncoderOptions,
    VideoMatrix,
};
use makepad_widgets::makepad_platform::video::{
    CameraBgraFrame, CameraColorMatrix, CameraFrameLayout, CameraFrameRef, VideoFormatId,
    VideoInputDesc, VideoInputId, VideoPixelFormat,
};

/// Side of the encoded square. Telegram's own clients record 384–400 px.
pub(crate) const SIDE: usize = 384;
/// Side of the on-screen preview.
pub(crate) const PREVIEW_SIDE: usize = 160;
/// Telegram accepts round messages up to a minute.
pub(crate) const MAX_SECONDS: u64 = 60;
const AUDIO_RATE: u32 = 48_000;
const FPS: u32 = 30;
const QUEUED_FRAMES: usize = 6;

/// Reads one sample of a camera frame: luma, and chroma of the 2×2 block.
struct Sampler<'a> {
    frame: &'a CameraFrameRef<'a>,
}

impl Sampler<'_> {
    fn supported(layout: CameraFrameLayout) -> bool {
        matches!(
            layout,
            CameraFrameLayout::NV12 | CameraFrameLayout::I420 | CameraFrameLayout::YUY2
        )
    }

    fn luma(&self, x: usize, y: usize) -> u8 {
        let plane = &self.frame.planes[0];
        let index = match self.frame.layout {
            CameraFrameLayout::YUY2 => y * plane.row_stride + x * 2,
            _ => y * plane.row_stride + x * plane.pixel_stride.max(1),
        };
        plane.bytes.get(index).copied().unwrap_or(16)
    }

    /// (U, V) at a luma position.
    fn chroma(&self, x: usize, y: usize) -> (u8, u8) {
        let planes = &self.frame.planes;
        let at =
            |plane: usize, index: usize| planes[plane].bytes.get(index).copied().unwrap_or(128);
        match self.frame.layout {
            CameraFrameLayout::NV12 => {
                let index = (y / 2) * planes[1].row_stride + (x / 2) * 2;
                (at(1, index), at(1, index + 1))
            }
            CameraFrameLayout::I420 => (
                at(1, (y / 2) * planes[1].row_stride + x / 2),
                at(2, (y / 2) * planes[2].row_stride + x / 2),
            ),
            // Y0 U Y1 V per pixel pair.
            _ => {
                let base = y * planes[0].row_stride + (x / 2) * 4;
                (at(0, base + 1), at(0, base + 3))
            }
        }
    }
}

/// The centered square of a frame, scaled to `side` (even) in NV12.
/// Returns false for layouts the encoder cannot take (MJPEG).
pub(crate) fn square_nv12(frame: &CameraFrameRef, side: usize, out: &mut Vec<u8>) -> bool {
    if !Sampler::supported(frame.layout) || frame.width < 2 || frame.height < 2 {
        return false;
    }
    let sampler = Sampler { frame };
    let crop = frame.width.min(frame.height);
    let (left, top) = ((frame.width - crop) / 2, (frame.height - crop) / 2);
    let source = |i: usize| i * crop / side;
    out.clear();
    out.reserve(side * side * 3 / 2);
    for y in 0..side {
        let sy = top + source(y);
        out.extend((0..side).map(|x| sampler.luma(left + source(x), sy)));
    }
    for y in (0..side).step_by(2) {
        let sy = top + source(y);
        for x in (0..side).step_by(2) {
            let (u, v) = sampler.chroma(left + source(x), sy);
            out.extend([u, v]);
        }
    }
    true
}

/// The centered square of a decoded (MJPEG) frame, scaled to `side`, in
/// BT.601 limited-range NV12.
pub(crate) fn bgra_square_nv12(frame: &CameraBgraFrame, side: usize, out: &mut Vec<u8>) -> bool {
    let (width, height) = (frame.width, frame.height);
    if width < 2 || height < 2 || frame.pixels.len() < width * height {
        return false;
    }
    let crop = width.min(height);
    let (left, top) = ((width - crop) / 2, (height - crop) / 2);
    let pixel = |x: usize, y: usize| {
        let p = frame.pixels[(top + y * crop / side) * width + left + x * crop / side];
        (
            ((p >> 16) & 0xff) as f32,
            ((p >> 8) & 0xff) as f32,
            (p & 0xff) as f32,
        )
    };
    let byte = |value: f32| (value + 0.5).clamp(0.0, 255.0) as u8;
    out.clear();
    out.reserve(side * side * 3 / 2);
    for y in 0..side {
        out.extend((0..side).map(|x| {
            let (r, g, b) = pixel(x, y);
            byte(16.0 + 0.257 * r + 0.504 * g + 0.098 * b)
        }));
    }
    for y in (0..side).step_by(2) {
        for x in (0..side).step_by(2) {
            let (r, g, b) = pixel(x, y);
            out.push(byte(128.0 - 0.148 * r - 0.291 * g + 0.439 * b));
            out.push(byte(128.0 + 0.439 * r - 0.368 * g - 0.071 * b));
        }
    }
    true
}

/// The YUV matrix a frame's NV12 square is in: webcams that do not say are BT.601.
pub(crate) fn frame_matrix(frame: &CameraFrameRef) -> VideoMatrix {
    match (frame.layout, frame.matrix) {
        (CameraFrameLayout::Mjpeg, _) => VideoMatrix::Bt601,
        (_, CameraColorMatrix::BT709) => VideoMatrix::Bt709,
        (_, CameraColorMatrix::BT2020) => VideoMatrix::Bt2020,
        _ => VideoMatrix::Bt601,
    }
}

/// The camera and format to record from: the first camera, a YUV format whose
/// short side covers the square, the smallest such at a real frame rate.
/// MJPEG is the fallback (decoding costs more).
pub(crate) fn pick_format(descs: &[VideoInputDesc]) -> Option<(VideoInputId, VideoFormatId)> {
    let desc = descs.iter().find(|desc| !desc.formats.is_empty())?;
    let format = desc
        .formats
        .iter()
        .filter(|format| {
            matches!(
                format.pixel_format,
                VideoPixelFormat::NV12
                    | VideoPixelFormat::YUY2
                    | VideoPixelFormat::YUV420
                    | VideoPixelFormat::MJPEG
            ) && format.width >= 2
                && format.height >= 2
        })
        .min_by_key(|format| {
            let short = format.width.min(format.height);
            let fps = format.frame_rate.unwrap_or(30.0);
            (
                short < SIDE,
                fps < 23.0,
                format.pixel_format == VideoPixelFormat::MJPEG,
                // Smallest that covers the square; else the largest that does not.
                if short >= SIDE {
                    short
                } else {
                    usize::MAX - short
                },
                (fps > 31.0) as u8,
            )
        })?;
    Some((desc.input_id, format.format_id))
}

/// A mirrored BGRA preview of a square NV12 picture, as Makepad textures take it.
pub(crate) fn preview_bgra(nv12: &[u8], side: usize, preview: usize, out: &mut Vec<u32>) {
    out.clear();
    if nv12.len() < side * side * 3 / 2 {
        out.resize(preview * preview, 0xff00_0000);
        return;
    }
    let (luma, chroma) = nv12.split_at(side * side);
    for y in 0..preview {
        let sy = y * side / preview;
        for x in 0..preview {
            // Mirrored like a mirror: what the person sees of themselves.
            let sx = (preview - 1 - x) * side / preview;
            let l = f32::from(luma[sy * side + sx]) - 16.0;
            let c = (sy / 2) * side + (sx / 2) * 2;
            let u = f32::from(chroma[c]) - 128.0;
            let v = f32::from(chroma[c + 1]) - 128.0;
            let channel = |value: f32| (value + 0.5).clamp(0.0, 255.0) as u32;
            let r = channel(1.164 * l + 1.793 * v);
            let g = channel(1.164 * l - 0.213 * u - 0.533 * v);
            let b = channel(1.164 * l + 2.112 * u);
            out.push(0xff00_0000 | (r << 16) | (g << 8) | b);
        }
    }
}

/// A finished round video.
pub(crate) struct RoundFile {
    pub(crate) mp4: Vec<u8>,
    pub(crate) duration: Duration,
}

enum Message {
    Frame(Vec<u8>, i64, VideoMatrix),
    Finish(Vec<f32>, f64, SyncSender<Result<RoundFile, String>>),
}

/// The encoder thread of one recording. Dropping it cancels the recording.
pub(crate) struct RoundEncoder {
    messages: SyncSender<Message>,
    first_ns: Option<u64>,
    last_pts: i64,
}

impl RoundEncoder {
    pub(crate) fn start() -> Result<Self, String> {
        let (messages, inbox) = sync_channel(QUEUED_FRAMES);
        std::thread::Builder::new()
            .name("napas-round-encoder".into())
            .spawn(move || encode(inbox))
            .map_err(|error| error.to_string())?;
        Ok(Self {
            messages,
            first_ns: None,
            last_pts: -1,
        })
    }

    /// Queues one square frame; a full queue drops it rather than stall the UI.
    pub(crate) fn push(&mut self, nv12: Vec<u8>, timestamp_ns: u64, matrix: VideoMatrix) {
        let first = *self.first_ns.get_or_insert(timestamp_ns);
        let pts = (timestamp_ns.saturating_sub(first) / 100) as i64;
        if pts <= self.last_pts {
            return;
        }
        match self.messages.try_send(Message::Frame(nv12, pts, matrix)) {
            Ok(()) => self.last_pts = pts,
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {}
        }
    }

    pub(crate) fn seconds(&self) -> f64 {
        self.last_pts.max(0) as f64 / 10_000_000.0
    }

    /// Ends the recording with the microphone audio; the MP4 arrives on the
    /// returned channel.
    pub(crate) fn finish(self, audio: Vec<f32>, rate: f64) -> Receiver<Result<RoundFile, String>> {
        let (reply, result) = sync_channel(1);
        if let Err(error) = self
            .messages
            .send(Message::Finish(audio, rate, reply.clone()))
        {
            let _ = reply.send(Err(format!("кодировщик остановлен: {error}")));
        }
        result
    }
}

/// Removes MP4s a crash or `process::exit` left in the temp folder (Drop never ran for them).
/// Files younger than ten minutes are spared: they may be another Napas instance recording.
pub(crate) fn sweep_leftovers() {
    sweep_videos(&std::env::temp_dir(), |pid, meta| {
        #[cfg(windows)]
        {
            let _ = meta;
            !crate::guard::process_running(pid)
        }
        #[cfg(not(windows))]
        {
            let _ = pid;
            meta.modified().is_ok_and(|time| time.elapsed().is_ok_and(|age| age.as_secs() > 24 * 60 * 60))
        }
    });
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let stale = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .is_ok_and(|time| time.elapsed().is_ok_and(|age| age.as_secs() > 600));
        if name.starts_with("napas-round-") && name.ends_with(".mp4") && stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The process that wrote `makepad_video_<pid>_<hex id>.<ext>`: Makepad's player stages an
/// in-memory video there in plain text and deletes it only when the player closes.
fn video_owner(name: &str) -> Option<u32> {
    let (pid, rest) = name.strip_prefix("makepad_video_")?.split_once('_')?;
    let (id, extension) = rest.split_once('.')?;
    let made_by_makepad = pid.bytes().all(|byte| byte.is_ascii_digit())
        && !id.is_empty()
        && id.bytes().all(|byte| byte.is_ascii_hexdigit())
        && !extension.is_empty()
        && extension.bytes().all(|byte| byte.is_ascii_alphanumeric());
    pid.parse().ok().filter(|_| made_by_makepad)
}

/// Deletes the staged videos in `dir` that `stale` picks. Links are left alone.
fn sweep_videos(dir: &std::path::Path, stale: impl Fn(u32, &std::fs::Metadata) -> bool) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Some(pid) = video_owner(&entry.file_name().to_string_lossy()) else { continue };
        // The entry's own metadata: a link is not followed.
        if entry.metadata().is_ok_and(|meta| meta.is_file() && stale(pid, &meta)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The MP4 being written now, for [`remove_current`].
static RECORDING: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

/// Deletes the MP4 in progress and the videos open in the player; called right before
/// `process::exit`, which skips their Drop. A video Windows still locks goes at the next start.
pub(crate) fn remove_current() {
    if let Some(path) = RECORDING.lock().ok().and_then(|mut path| path.take()) {
        let _ = std::fs::remove_file(path);
    }
    sweep_videos(&std::env::temp_dir(), |pid, _| pid == std::process::id());
}

/// Fits the audio to `length` samples of video. The microphone opens before the camera's first
/// frame and both stop together, so the excess is at the front.
fn fit_audio(samples: &mut Vec<f32>, length: usize) {
    samples.drain(..samples.len().saturating_sub(length));
    samples.resize(length, 0.0);
}

fn encode(inbox: Receiver<Message>) {
    // Random name, created exclusively: no other process can pre-create or guess it.
    // Removed when `path` drops, so every exit path below cleans it up.
    let path = match tempfile::Builder::new().prefix("napas-round-").suffix(".mp4").tempfile() {
        Ok(file) => file.into_temp_path(),
        Err(error) => {
            while let Ok(message) = inbox.recv() {
                if let Message::Finish(_, _, reply) = message {
                    let _ = reply.send(Err(format!("временный файл: {error}")));
                    return;
                }
            }
            return;
        }
    };
    if let Ok(mut recording) = RECORDING.lock() {
        *recording = Some(path.to_path_buf());
    }
    let options = |matrix| VideoFileEncoderOptions {
        codec: VideoFileCodec::H264,
        width: SIDE as u32,
        height: SIDE as u32,
        fps_num: FPS,
        fps_den: 1,
        video_bitrate_bps: 1_000_000,
        audio: Some(PcmAudioTrackOptions {
            sample_rate: AUDIO_RATE,
            channels: 1,
            aac_bitrate_bps: 96_000,
        }),
        color: VideoColor {
            matrix,
            ..VideoColor::BT709
        },
        ..Default::default()
    };
    // Opened at the first frame, which tells the colour matrix.
    let mut encoder: Option<Result<VideoFileEncoder, String>> = None;
    let mut frames = 0usize;
    let mut last_pts = 0i64;
    let mut failure = None;
    while let Ok(message) = inbox.recv() {
        match message {
            Message::Frame(nv12, pts, matrix) => {
                let encoder = encoder.get_or_insert_with(|| {
                    VideoFileEncoder::new(&path.to_string_lossy(), options(matrix))
                        .map_err(|error| format!("видеокодер недоступен: {error:?}"))
                });
                if let Ok(encoder) = encoder
                    && failure.is_none()
                {
                    match encoder.push_frame_nv12(&nv12, Some(pts)) {
                        Ok(()) => {
                            frames += 1;
                            last_pts = pts;
                        }
                        Err(error) => failure = Some(format!("кадр не закодирован: {error:?}")),
                    }
                }
            }
            Message::Finish(audio, rate, reply) => {
                let encoder = encoder.unwrap_or_else(|| Err("Камера не прислала кадров".into()));
                let result = finish(encoder, failure, frames, last_pts, &audio, rate, &path);
                drop(path);
                let _ = reply.send(result);
                return;
            }
        }
    }
    // Cancelled: the sender was dropped.
    drop(encoder);
    drop(path);
}

fn finish(
    encoder: Result<VideoFileEncoder, String>,
    failure: Option<String>,
    frames: usize,
    last_pts: i64,
    audio: &[f32],
    rate: f64,
    path: &std::path::Path,
) -> Result<RoundFile, String> {
    let mut encoder = encoder?;
    if let Some(failure) = failure {
        return Err(failure);
    }
    if frames < FPS as usize / 2 {
        return Err("Камера не прислала кадров".into());
    }
    let seconds = (last_pts as f64 / 10_000_000.0 + 1.0 / f64::from(FPS)).max(1.0);
    // The audio track covers the video exactly: silence when the microphone was quiet.
    let mut samples = if rate > 0.0 {
        crate::voice::resample(audio, rate, f64::from(AUDIO_RATE))
    } else {
        Vec::new()
    };
    fit_audio(&mut samples, (seconds * f64::from(AUDIO_RATE)) as usize);
    let pcm: Vec<i16> = samples
        .iter()
        .map(|sample| (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16)
        .collect();
    for chunk in pcm.chunks(AUDIO_RATE as usize / 10) {
        encoder
            .push_audio_i16(chunk)
            .map_err(|error| format!("звук не закодирован: {error:?}"))?;
    }
    encoder
        .finish()
        .map_err(|error| format!("видео не записано: {error:?}"))?;
    let mp4 = std::fs::read(path).map_err(|error| error.to_string())?;
    Ok(RoundFile {
        mp4,
        duration: Duration::from_secs_f64(seconds),
    })
}

#[cfg(test)]
mod tests {
    use makepad_widgets::makepad_platform::video::{CameraFramePlaneRef, CameraFrameRef};

    use super::*;

    fn frame<'a>(
        layout: CameraFrameLayout,
        width: usize,
        height: usize,
        planes: [CameraFramePlaneRef<'a>; 3],
    ) -> CameraFrameRef<'a> {
        CameraFrameRef {
            timestamp_ns: 0,
            width,
            height,
            layout,
            matrix: Default::default(),
            plane_count: 3,
            planes,
            exposure: Default::default(),
        }
    }

    fn plane(bytes: &[u8], row_stride: usize, pixel_stride: usize) -> CameraFramePlaneRef<'_> {
        CameraFramePlaneRef {
            bytes,
            row_stride,
            pixel_stride,
        }
    }

    #[test]
    fn crops_the_center_square_of_wide_nv12_frames() {
        // 8×4 frame: luma is the column index, chroma pairs are (10+col, 20+col).
        let luma: Vec<u8> = (0..4).flat_map(|_| 0..8u8).collect();
        let chroma: Vec<u8> = (0..2)
            .flat_map(|_| (0..4u8).flat_map(|c| [10 + c, 20 + c]))
            .collect();
        let frame = frame(
            CameraFrameLayout::NV12,
            8,
            4,
            [
                plane(&luma, 8, 1),
                plane(&chroma, 8, 2),
                CameraFramePlaneRef::empty(),
            ],
        );
        let mut out = Vec::new();
        assert!(square_nv12(&frame, 4, &mut out));
        assert_eq!(out.len(), 4 * 4 * 3 / 2);
        // Columns 2..6 of the frame.
        assert_eq!(&out[..4], &[2, 3, 4, 5]);
        assert_eq!(&out[16..20], &[11, 21, 12, 22]);
    }

    #[test]
    fn reads_i420_and_yuy2_and_refuses_mjpeg() {
        let luma = [50u8; 16];
        let (u, v) = ([90u8; 4], [160u8; 4]);
        let i420 = frame(
            CameraFrameLayout::I420,
            4,
            4,
            [plane(&luma, 4, 1), plane(&u, 2, 1), plane(&v, 2, 1)],
        );
        let mut out = Vec::new();
        assert!(square_nv12(&i420, 2, &mut out));
        assert_eq!(out, [50, 50, 50, 50, 90, 160]);
        // Y0 U Y1 V
        let packed = [70u8, 100, 71, 200].repeat(4);
        let yuy2 = frame(
            CameraFrameLayout::YUY2,
            4,
            2,
            [
                plane(&packed, 8, 2),
                CameraFramePlaneRef::empty(),
                CameraFramePlaneRef::empty(),
            ],
        );
        assert!(square_nv12(&yuy2, 2, &mut out));
        assert_eq!(&out[4..], &[100, 200]);
        let mjpeg = frame(
            CameraFrameLayout::Mjpeg,
            4,
            4,
            [
                plane(&luma, 4, 1),
                CameraFramePlaneRef::empty(),
                CameraFramePlaneRef::empty(),
            ],
        );
        assert!(!square_nv12(&mjpeg, 2, &mut out));
    }

    #[test]
    fn audio_before_the_first_frame_is_dropped_and_short_audio_is_padded() {
        let mut long = vec![1.0, 2.0, 3.0, 4.0];
        fit_audio(&mut long, 3);
        assert_eq!(long, [2.0, 3.0, 4.0]);
        let mut short = vec![1.0];
        fit_audio(&mut short, 3);
        assert_eq!(short, [1.0, 0.0, 0.0]);
    }

    #[test]
    fn only_staged_videos_of_ended_processes_are_swept() {
        let dir = tempfile::tempdir().unwrap();
        let names = [
            "makepad_video_7_1f.mp4",
            "makepad_video_8_1f.mp4",
            "makepad_video_7_notes.mp4",
            "makepad_video_7.mp4",
            "my_makepad_video_7_1.mp4",
        ];
        for name in names {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        std::fs::create_dir(dir.path().join("makepad_video_7_2.mp4")).unwrap();
        sweep_videos(dir.path(), |pid, _| pid == 7);
        assert!(!dir.path().join(names[0]).exists());
        assert!(names[1..].iter().all(|name| dir.path().join(name).exists()));
        assert!(dir.path().join("makepad_video_7_2.mp4").exists());
        #[cfg(windows)]
        assert!(crate::guard::process_running(std::process::id()));
    }

    /// Encodes through the real platform encoder (Media Foundation on Windows).
    #[cfg(windows)]
    #[test]
    fn encodes_a_round_mp4_with_audio() {
        let mut encoder = RoundEncoder::start().unwrap();
        for i in 0..45u64 {
            let mut nv12 = vec![128u8; SIDE * SIDE * 3 / 2];
            nv12[..SIDE * SIDE].fill(40 + i as u8 * 4);
            // The queue drops frames when full (right for a camera, flaky for a test on a busy
            // PC): offer each frame again until the encoder takes it.
            let before = encoder.last_pts;
            while encoder.last_pts == before {
                encoder.push(nv12.clone(), 1_000 + i * 33_333_333, VideoMatrix::Bt601);
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let audio: Vec<f32> = (0..44_100).map(|i| (i as f32 * 0.06).sin() * 0.3).collect();
        let file = encoder
            .finish(audio, 44_100.0)
            .recv_timeout(Duration::from_secs(60))
            .unwrap()
            .unwrap();
        assert_eq!(&file.mp4[4..8], b"ftyp");
        assert!(file.mp4.len() > 1_000);
        assert!(file.duration >= Duration::from_secs(1));
    }

    #[test]
    fn mjpeg_frames_become_nv12_squares() {
        // 4×2: left half red, right half white.
        let frame = CameraBgraFrame {
            timestamp_ns: 0,
            width: 4,
            height: 2,
            pixels: [0xffff_0000, 0xffff_0000, 0xffff_ffff, 0xffff_ffff].repeat(2),
        };
        let mut out = Vec::new();
        assert!(bgra_square_nv12(&frame, 2, &mut out));
        // Columns 1..3: red, then white.
        assert_eq!(out[0], 82);
        assert_eq!(out[1], 235);
        assert_eq!(&out[4..], &[90, 240]);
    }

    #[test]
    fn picks_a_small_yuv_format_that_covers_the_square() {
        use makepad_widgets::makepad_platform::{live_id::LiveId, video::VideoFormat};
        let format = |id: u64, width, height, fps, pixel_format| VideoFormat {
            format_id: VideoFormatId(LiveId(id)),
            width,
            height,
            frame_rate: Some(fps),
            pixel_format,
        };
        let camera = |formats| VideoInputDesc {
            input_id: VideoInputId(LiveId(7)),
            name: "cam".into(),
            formats,
            sensor_orientation: 0,
        };
        let descs = [camera(vec![
            format(1, 1920, 1080, 30.0, VideoPixelFormat::MJPEG),
            format(2, 1280, 720, 30.0, VideoPixelFormat::YUY2),
            format(3, 640, 480, 30.0, VideoPixelFormat::YUY2),
            format(4, 320, 240, 30.0, VideoPixelFormat::NV12),
            format(5, 640, 480, 5.0, VideoPixelFormat::NV12),
        ])];
        assert_eq!(pick_format(&descs).map(|(_, f)| f.0.0), Some(3));
        let mjpeg_only = [camera(vec![
            format(1, 1920, 1080, 30.0, VideoPixelFormat::MJPEG),
            format(2, 640, 480, 30.0, VideoPixelFormat::MJPEG),
        ])];
        assert_eq!(pick_format(&mjpeg_only).map(|(_, f)| f.0.0), Some(2));
        assert_eq!(pick_format(&[camera(Vec::new())]), None);
    }

    #[test]
    fn preview_is_mirrored_and_grey_stays_grey() {
        let side = 4;
        let mut nv12 = vec![0u8; side * side * 3 / 2];
        for y in 0..side {
            for x in 0..side {
                nv12[y * side + x] = if x == 0 { 235 } else { 16 };
            }
        }
        nv12[side * side..].fill(128);
        let mut out = Vec::new();
        preview_bgra(&nv12, side, side, &mut out);
        // The bright left column shows on the right.
        assert_eq!(out[side - 1], 0xffff_ffff);
        assert_eq!(out[0], 0xff00_0000);
    }
}

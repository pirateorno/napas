//! Telegram keeps GIFs as short silent MP4 files; the platform decoder reads them.
use super::{ImageBuffer, TILE_SIDE, atlas};
use image::{DynamicImage, RgbImage, imageops};
use makepad_video::VideoFileDecoder;

const FPS: f64 = 12.0;
/// Pixels of one looping atlas: about 8 MB of texture in chat, 2 MB for a picker tile.
/// The chat keeps up to 48 previews, so this bounds a chat full of GIFs.
const CHAT_PIXELS: f64 = 2_000_000.0;
const TILE_PIXELS: f64 = 500_000.0;
pub(super) const MAX_SIDE: usize = 320;
const MAX_FRAMES: usize = 72;

/// Frame count and size that keep a clip inside the pixel budget: long clips get fewer frames
/// a second before they get blurrier.
fn plan(seconds: f64, (w, h): (usize, usize), side: usize, budget: f64) -> (usize, usize, usize) {
    let count = ((seconds * FPS).round() as usize).clamp(1, MAX_FRAMES);
    let area = (w * h) as f64;
    let scale = (side as f64 / w.max(h) as f64).min((budget / count as f64 / area).sqrt()).min(1.0);
    let fit = |edge: usize| ((edge as f64 * scale) as usize).max(1);
    (count, fit(w), fit(h))
}

// shortcut: a clip over a minute shows only its still preview, stream it if people ask.
pub(super) fn render(bytes: &[u8], thumbnail: bool) -> Option<ImageBuffer> {
    let mut decoder = VideoFileDecoder::open_bytes(bytes).ok()?;
    let seconds = decoder.info().duration_100ns as f64 / 1e7;
    if !(0.0..=60.0).contains(&seconds) || seconds == 0.0 {
        return None;
    }
    let mut next = decoder.next_frame().ok()??;
    let start = next.pts_100ns;
    let size = (next.width as usize, next.height as usize);
    if size.0 == 0 || size.1 == 0 {
        return None;
    }
    let (side, budget) = if thumbnail { (2 * TILE_SIDE, TILE_PIXELS) } else { (MAX_SIDE, CHAT_PIXELS) };
    let (count, width, height) = plan(seconds, size, side, budget);
    let step = seconds * 1e7 / count as f64;
    atlas(width, height, count, seconds, |i| {
        while ((next.pts_100ns - start) as f64) < i as f64 * step - 1.0 {
            next = decoder.next_frame().ok()??;
        }
        let picture = RgbImage::from_raw(next.width, next.height, next.to_rgb8())?;
        let small = imageops::thumbnail(&picture, width as u32, height as u32);
        ImageBuffer::new(DynamicImage::from(small).to_rgba8().as_raw(), width, height).ok()
    })
}

/// The first frame of a video as a JPEG: the preview of a video Telegram has no picture for.
pub(super) fn still(bytes: &[u8]) -> Option<Vec<u8>> {
    let frame = VideoFileDecoder::open_bytes(bytes).ok()?.next_frame().ok()??;
    let picture = DynamicImage::from(RgbImage::from_raw(frame.width, frame.height, frame.to_rgb8())?);
    let mut jpeg = std::io::Cursor::new(Vec::new());
    picture.thumbnail(640, 640).write_to(&mut jpeg, image::ImageFormat::Jpeg).ok()?;
    Some(jpeg.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_and_large_clips_stay_inside_the_budget() {
        for (seconds, size) in [(0.2, (32, 32)), (3.0, (480, 270)), (30.0, (1280, 720)), (6.0, (100, 1000))] {
            let (count, w, h) = plan(seconds, size, MAX_SIDE, CHAT_PIXELS);
            assert!((1..=MAX_FRAMES).contains(&count) && w.max(h) <= MAX_SIDE && w.min(h) >= 1);
            assert!((count * w * h) as f64 <= CHAT_PIXELS);
        }
        assert!(render(b"not a video", false).is_none());
    }

    #[test]
    fn an_mp4_becomes_a_moving_atlas() {
        use makepad_video::{VideoFileCodec, VideoFileEncoder, VideoFileEncoderOptions};
        let path = tempfile::tempdir().unwrap();
        let file = path.path().join("clip.mp4");
        let options = VideoFileEncoderOptions {
            codec: VideoFileCodec::H264,
            width: 320,
            height: 240,
            fps_num: 30,
            fps_den: 1,
            ..Default::default()
        };
        let mut encoder = VideoFileEncoder::new(&file.to_string_lossy(), options).unwrap();
        for i in 0..60i64 {
            let mut nv12 = vec![128u8; 320 * 240 * 3 / 2];
            nv12[..320 * 240].fill(40 + i as u8 * 3);
            encoder.push_frame_nv12(&nv12, Some(i * 333_333)).unwrap();
        }
        encoder.finish().unwrap();
        let bytes = std::fs::read(file).unwrap();
        let image = render(&bytes, false).unwrap();
        let clip = image.animation.unwrap();
        let first_frame = image::load_from_memory(&still(&bytes).unwrap()).unwrap();
        assert!(first_frame.width() > 0 && still(b"not a video").is_none());
        assert!(clip.num_frames > 20, "{}", clip.num_frames);
        let first = image.data[0] & 0xff;
        let last = image.data[image.data.len() - image.width] & 0xff;
        assert!(first < 60 && image.data.iter().any(|p| p & 0xff > 150), "{first} {last}");
    }
}

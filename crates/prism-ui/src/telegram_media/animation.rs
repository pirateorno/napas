mod webm;

pub(super) fn webm(bytes: &[u8], thumbnail: bool) -> Option<ImageBuffer> {
    webm::render(bytes, thumbnail)
}

use flate2::read::GzDecoder;
use makepad_widgets::{TextureAnimation, image_cache::ImageBuffer};
use rasterlottie::{Animation, RenderConfig, Renderer};
use std::io::Read;

// Playback cadence for animated stickers in chat.
const FPS: usize = 30;
const TILE_SIDE: usize = 80;
const SIDE: usize = 144;
const JSON_LIMIT: usize = 2 * 1024 * 1024;

fn atlas(
    width: usize,
    height: usize,
    count: usize,
    seconds: f64,
    mut render: impl FnMut(usize) -> Option<ImageBuffer>,
) -> Option<ImageBuffer> {
    if !(1..=SIDE).contains(&width)
        || !(1..=SIDE).contains(&height)
        || !(1..=3 * FPS).contains(&count)
    {
        return None;
    }
    let columns = count.min(10);
    let stride = width * columns;
    let rows = count.div_ceil(columns);
    let mut output = ImageBuffer::default();
    output.width = stride;
    output.height = height * rows;
    output.data = vec![0; stride * height * rows];
    output.animation = Some(TextureAnimation {
        width,
        height,
        num_frames: count,
        frame_delays: vec![seconds / count as f64; count],
    });
    for i in 0..count {
        let frame = render(i)?;
        if (frame.width, frame.height) != (width, height) {
            return None;
        }
        let origin = i / columns * height * stride + i % columns * width;
        for (row, pixels) in frame.data.chunks_exact(width).enumerate() {
            let offset = origin + row * stride;
            output
                .data
                .get_mut(offset..offset + width)?
                .copy_from_slice(pixels);
        }
    }
    Some(output)
}

pub(super) fn tgs(bytes: &[u8], thumbnail: bool) -> Option<ImageBuffer> {
    if bytes.len() > prism_telegram::MAX_TGS_BYTES {
        return None;
    }
    let mut json = String::new();
    GzDecoder::new(bytes)
        .take(JSON_LIMIT as u64 + 1)
        .read_to_string(&mut json)
        .ok()?;
    if json.len() > JSON_LIMIT {
        return None;
    }
    let animation = Animation::from_json_str(&json).ok()?;
    let seconds = animation.duration_seconds();
    if animation.width != 512
        || animation.height != 512
        || !(1.0..=60.0).contains(&animation.frame_rate)
        || !seconds.is_finite()
        || seconds <= 0.0
        || seconds > 3.0
        || animation.layers.is_empty()
    {
        return None;
    }
    let count = (seconds * animation.frame_rate.min(FPS as f32))
        .round()
        .max(1.0) as usize;
    let prepared = Renderer::default().prepare(&animation).ok()?;
    let mut config = RenderConfig::default();
    let side = if thumbnail { TILE_SIDE } else { SIDE };
    config.scale = side as f32 / animation.width as f32;
    let started = std::time::Instant::now();
    atlas(side, side, count, seconds as f64, |i| {
        if started.elapsed().as_secs() >= 3 {
            return None;
        }
        let time = animation.in_point + animation.duration_frames() * i as f32 / count as f32;
        let frame = prepared.render_frame(time, config).ok()?;
        ImageBuffer::new(&frame.pixels, frame.width as usize, frame.height as usize).ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn gzip(text: &str) -> Vec<u8> {
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gzip.write_all(text.as_bytes()).unwrap();
        gzip.finish().unwrap()
    }

    const MOTION: &str = r##"{"v":"5.7.6","fr":30,"ip":0,"op":30,"w":512,"h":512,
        "layers":[{"ty":4,"ind":1,"ip":0,"op":15,"st":0,
        "shapes":[{"ty":"el","p":{"k":[256,256]},"s":{"k":[256,256]}},{"ty":"fl","o":{"k":100},"c":{"k":[1,0,0,1]}}],
        "ks":{"a":{"k":[0,0,0]},"p":{"k":[0,0,0]},"s":{"k":[100,100,100]},"r":{"k":0},"o":{"k":100}}}]}"##;

    #[test]
    fn tgs_renders_distinct_frames_and_preserves_transparency() {
        let tile = tgs(&gzip(MOTION), true).unwrap();
        let timing = tile.animation.unwrap();
        assert_eq!(timing.num_frames, 30);
        assert_eq!(timing.width, TILE_SIDE);
        assert_eq!(timing.frame_delays[0], 1.0 / 30.0);
        assert_eq!(
            tile.data[tile.width * TILE_SIDE / 2 + TILE_SIDE / 2],
            0xffff0000
        );
        assert_eq!(
            tile.data[tile.width * (2 * TILE_SIDE + TILE_SIDE / 2) + TILE_SIDE / 2],
            0
        );
        let image = tgs(&gzip(MOTION), false).unwrap();
        let frames = image.animation.unwrap();
        assert_eq!(
            (frames.width, frames.height, frames.num_frames),
            (SIDE, SIDE, FPS)
        );
        assert_eq!(image.data[image.width * SIDE / 2 + SIDE / 2], 0xffff0000);
        assert_eq!(
            image.data[image.width * (2 * SIDE + SIDE / 2) + SIDE / 2],
            0
        );
    }

    #[test]
    fn tgs_rejects_corrupt_or_excessive_input() {
        assert!(tgs(&[31, 139, 0], false).is_none());
        assert!(tgs(&gzip(&MOTION.replace("\"op\":30", "\"op\":300")), false).is_none());
        assert!(tgs(&gzip(&MOTION.replace("\"w\":512", "\"w\":99999")), false).is_none());
        assert!(tgs(&gzip(&(MOTION.to_owned() + &" ".repeat(JSON_LIMIT))), false).is_none());
    }
}

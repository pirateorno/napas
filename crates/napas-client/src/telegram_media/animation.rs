mod gif;
mod webm;

pub(super) fn still(bytes: &[u8]) -> Option<Vec<u8>> {
    gif::still(bytes)
}

pub(super) fn gif(bytes: &[u8], thumbnail: bool) -> Option<ImageBuffer> {
    gif::render(bytes, thumbnail)
}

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
    if !(1..=gif::MAX_SIDE).contains(&width)
        || !(1..=gif::MAX_SIDE).contains(&height)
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
    let mut last = render(0)?;
    for i in 0..count {
        // A frame that failed or ran out of time holds the previous one: a sticker
        // that stops moving beats no sticker.
        if i > 0
            && let Some(frame) = render(i)
        {
            last = frame;
        }
        let frame = &last;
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
    if bytes.len() > napas_telegram::MAX_TGS_BYTES {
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
    let prepared = match Renderer::default().prepare(&animation) {
        Ok(prepared) => prepared,
        // Draw what can be drawn instead of a cross.
        Err(rasterlottie::RasterlottieError::UnsupportedFeatures { .. }) => {
            let mut value: serde_json::Value = serde_json::from_str(&json).ok()?;
            simplify(&mut value);
            let animation = serde_json::from_value(value).ok()?;
            let prepared = Renderer::default().prepare(&animation).ok()?;
            return render_tgs(&animation, &prepared, thumbnail);
        }
        Err(_) => return None,
    };
    render_tgs(&animation, &prepared, thumbnail)
}

/// Removes what rasterlottie refuses: merge paths, layer effects and
/// expressions. Shapes then overlap instead of merging and expressions keep
/// their keyframed value, close enough for a sticker.
fn simplify(value: &mut serde_json::Value) {
    use serde_json::Value;
    match value {
        Value::Array(items) => {
            items.retain(|item| item.get("ty").and_then(Value::as_str) != Some("mm"));
            items.iter_mut().for_each(simplify);
        }
        Value::Object(map) => {
            map.remove("ef");
            if map.get("x").is_some_and(Value::is_string) {
                map.remove("x");
            }
            map.values_mut().for_each(simplify);
        }
        _ => {}
    }
}

/// Time one sticker may take to render. Frames are dropped to fit it, so a
/// complex animation plays at a lower rate instead of failing.
const RENDER_BUDGET: std::time::Duration = std::time::Duration::from_millis(2500);

fn render_tgs(
    animation: &Animation,
    prepared: &rasterlottie::PreparedAnimation,
    thumbnail: bool,
) -> Option<ImageBuffer> {
    let seconds = animation.duration_seconds();
    if animation.width == 0
        || animation.width != animation.height
        || !(1.0..=60.0).contains(&animation.frame_rate)
        || !seconds.is_finite()
        || seconds <= 0.0
        || seconds > 10.0
        || animation.layers.is_empty()
    {
        return None;
    }
    let mut count = (seconds * animation.frame_rate.min(FPS as f32))
        .round()
        .clamp(1.0, (3 * FPS) as f32) as usize;
    let mut config = RenderConfig::default();
    let side = if thumbnail { TILE_SIDE } else { SIDE };
    config.scale = side as f32 / animation.width as f32;
    let frame_at = |time: f32| {
        let frame = prepared.render_frame(time, config).ok()?;
        ImageBuffer::new(&frame.pixels, frame.width as usize, frame.height as usize).ok()
    };
    // The first frame tells how many frames fit the budget.
    let started = std::time::Instant::now();
    let first = frame_at(animation.in_point)?;
    let per_frame = started.elapsed().max(std::time::Duration::from_micros(100));
    let fits = (RENDER_BUDGET.as_secs_f64() / per_frame.as_secs_f64()) as usize;
    count = count.min(fits.max(1));
    let mut first = Some(first);
    atlas(side, side, count, seconds as f64, |i| {
        if i == 0 {
            return first.take();
        }
        // Past twice the budget the rest is not worth waiting for.
        if started.elapsed() > 2 * RENDER_BUDGET {
            return None;
        }
        frame_at(animation.in_point + animation.duration_frames() * i as f32 / count as f32)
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
    fn tgs_draws_around_merge_paths_effects_and_expressions() {
        let merged = MOTION
            .replace(r#"{"ty":"fl""#, r#"{"ty":"mm","mm":1},{"ty":"fl""#)
            .replace(r#""ip":0,"op":15"#, r#""ef":[{"ty":5}],"ip":0,"op":15"#)
            .replace(r#""r":{"k":0}"#, r#""r":{"k":0,"x":"time*10"}"#);
        let parsed = Animation::from_json_str(&merged).unwrap();
        assert!(Renderer::default().prepare(&parsed).is_err());
        let image = tgs(&gzip(&merged), false).unwrap();
        assert_eq!(image.data[image.width * SIDE / 2 + SIDE / 2], 0xffff0000);
    }

    #[test]
    fn a_failed_later_frame_holds_the_previous_one() {
        let frame = |i: usize| {
            (i < 2).then(|| {
                let mut image = ImageBuffer::default();
                (image.width, image.height, image.data) = (1, 1, vec![i as u32 + 7]);
                image
            })
        };
        assert_eq!(super::atlas(1, 1, 4, 1.0, frame).unwrap().data, [7, 8, 8, 8]);
        assert!(super::atlas(1, 1, 4, 1.0, |_| None).is_none());
    }

    #[test]
    #[ignore = "reads sources/, which is not in the repository"]
    fn telegram_desktop_animations_decode() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../sources/tdesktop-dev/Telegram/Resources/animations");
        for file in std::fs::read_dir(dir).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "tgs")) {
            let bytes = std::fs::read(file.path()).unwrap();
            let started = std::time::Instant::now();
            let ok = tgs(&bytes, false).is_some();
            println!("{} {:?} {} {}", if ok { "ok" } else { "FAIL" }, started.elapsed(), bytes.len(), file.file_name().display());
        }
    }

    #[test]
    fn tgs_rejects_corrupt_or_excessive_input() {
        assert!(tgs(&[31, 139, 0], false).is_none());
        assert!(tgs(&gzip(&MOTION.replace("\"op\":30", "\"op\":330")), false).is_none());
        assert!(tgs(&gzip(&MOTION.replace("\"w\":512", "\"w\":99999")), false).is_none());
        assert!(tgs(&gzip(&(MOTION.to_owned() + &" ".repeat(JSON_LIMIT))), false).is_none());
    }
}

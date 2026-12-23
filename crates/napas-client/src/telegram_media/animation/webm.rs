use super::{FPS, ImageBuffer, SIDE, TILE_SIDE, atlas};
use rusty_vp9::{BitReader, DecodedFrame, Vp9Decoder, parse_uncompressed_header};
use webm_iterable::{
    WebmIterator,
    matroska_spec::{Block, Master, MatroskaSpec as Tag},
};

struct Packet {
    ms: u64,
    color: Vec<u8>,
    alpha: Option<Vec<u8>>,
}

// Telegram asks for 3 s at 30 fps, but older packs hold 60 fps and slightly longer files.
const MAX_PACKETS: usize = 600;
const MAX_MS: u64 = 10_000;

// Telegram video stickers have a single VP9 track. Alpha, when present,
// is a second VP9 bitstream carried as BlockAdditional with ID 1.
fn packets(bytes: &[u8]) -> Option<(Vec<Packet>, usize, usize, usize)> {
    let mut tags = WebmIterator::new(bytes, &[]);
    tags.set_max_allowable_tag_size(Some(bytes.len()));
    let mut dimensions = (0, 0);
    let mut scale = 1_000_000u64;
    let mut cluster = 0u64;
    let mut track = None;
    let mut vp9 = false;
    let mut packets = Vec::new();
    let mut additional = 1;
    let mut default_ns = 0u64;
    let mut alpha = false;
    for tag in tags {
        // A file cut short or with a broken tail still shows the frames before it.
        let Ok(tag) = tag else { break };
        match tag {
            Tag::TrackNumber(n) => {
                if track.replace(n).is_some() {
                    return None;
                }
            }
            Tag::CodecID(codec) => vp9 = codec == "V_VP9",
            Tag::PixelWidth(w) => dimensions.0 = usize::try_from(w).ok()?,
            Tag::PixelHeight(h) => dimensions.1 = usize::try_from(h).ok()?,
            Tag::AlphaMode(mode) => alpha = mode == 1,
            Tag::TimestampScale(n) => scale = n,
            Tag::DefaultDuration(ns) => default_ns = ns,
            Tag::Timestamp(n) => cluster = n,
            Tag::SimpleBlock(data) | Tag::Block(data) => {
                let track_bytes = data.first()?.leading_zeros() as usize + 1;
                if track_bytes > 8 || data.len() <= track_bytes + 3 || packets.len() >= MAX_PACKETS {
                    return None;
                }
                let block = Block::try_from(&data).ok()?;
                if Some(block.track) != track || block.lacing.is_some() {
                    return None;
                }
                let ms = cluster
                    .checked_add_signed(i64::from(block.timestamp))?
                    .checked_mul(scale)?
                    / 1_000_000;
                if ms >= MAX_MS || packets.last().is_some_and(|prev: &Packet| prev.ms > ms) {
                    return None;
                }
                packets.push(Packet {
                    ms,
                    color: block.raw_frame_data().to_vec(),
                    alpha: None,
                });
            }
            Tag::BlockMore(Master::Start) => additional = 1,
            Tag::BlockAddID(n) => additional = n,
            Tag::BlockAdditional(data) if additional == 1 => packets.last_mut()?.alpha = Some(data),
            _ => {}
        }
    }
    let (w, h) = dimensions;
    if !vp9
        || w.min(h) == 0
        || w.max(h) > 512
        || (alpha && packets.first().is_some_and(|p| p.alpha.is_none()))
    {
        return None;
    }
    let end = packets.last()?.ms;
    let interval = if default_ns > 0 {
        default_ns / 1_000_000
    } else {
        end / (packets.len().saturating_sub(1).max(1) as u64)
    };
    let duration = end.checked_add(interval)?.clamp(1, MAX_MS);
    Some((packets, w, h, duration as usize))
}

// Check dimensions before the decoder allocates reference planes, including
// hidden reference frames inside a VP9 superframe.
fn check_packet(data: &[u8], size: (u32, u32)) -> Option<usize> {
    let check = |frame: &[u8]| {
        let h = parse_uncompressed_header(&mut BitReader::new(frame), &[size; 8]).ok()?;
        (h.profile == 0 && (h.show_existing_frame || (h.width, h.height) == size)).then_some(())
    };
    let marker = *data.last()?;
    let count = usize::from(marker & 7) + 1;
    let width = usize::from((marker >> 3) & 3) + 1;
    let index_size = 2 + count * width;
    if marker & 0xe0 != 0xc0 || data.len() < index_size || data[data.len() - index_size] != marker {
        check(data)?;
        return Some(1);
    }
    let (mut payload, index) = data.split_at(data.len() - index_size);
    for entry in index[1..index_size - 1].chunks_exact(width) {
        let mut size = [0u8; 4];
        size[..width].copy_from_slice(entry);
        let (frame, rest) = payload.split_at_checked(u32::from_le_bytes(size) as usize)?;
        check(frame)?;
        payload = rest;
    }
    payload.is_empty().then_some(count)
}

fn decode(decoder: &mut Vp9Decoder, data: &[u8], size: (u32, u32)) -> Option<DecodedFrame> {
    let count = check_packet(data, size)?;
    decoder.push(data, None).ok()?;
    let mut result = None;
    for _ in 0..count {
        match decoder.next_frame() {
            Ok(frame) if frame.bit_depth == 8 && (frame.width, frame.height) == size => {
                result = Some(frame)
            }
            Err(rusty_vp9::Error::Again) => {}
            _ => return None,
        }
    }
    result
}

fn rgba(
    color: &DecodedFrame,
    alpha: Option<&DecodedFrame>,
    width: usize,
    height: usize,
) -> Option<ImageBuffer> {
    let mut data = Vec::with_capacity(width * height);
    for y in 0..height {
        let row = y * color.height as usize / height;
        for x in 0..width {
            let col = x * color.width as usize / width;
            let sample = |p: usize| {
                let i = if p == 0 {
                    row * color.strides[0] + col
                } else {
                    (row >> color.subsampling_y) * color.strides[p] + (col >> color.subsampling_x)
                };
                i32::from(color.planes[p][i])
            };
            let y = 298 * (sample(0) - 16);
            let u = sample(1) - 128;
            let v = sample(2) - 128;
            let channel = |value: i32| ((value + 128) >> 8).clamp(0, 255) as u32;
            let a = alpha.map_or(255, |frame| frame.planes[0][row * frame.strides[0] + col]);
            data.push(
                (u32::from(a) << 24)
                    | (channel(y + 409 * v) << 16)
                    | (channel(y - 100 * u - 208 * v) << 8)
                    | channel(y + 516 * u),
            );
        }
    }
    let mut image = ImageBuffer::default();
    image.width = width;
    image.height = height;
    image.data = data;
    Some(image)
}

pub(super) fn render(bytes: &[u8], thumbnail: bool) -> Option<ImageBuffer> {
    if bytes.len() > napas_telegram::MAX_WEBM_STICKER_BYTES {
        return None;
    }
    let (packets, w, h, duration) = packets(bytes)?;
    let count = ((duration * FPS + 500) / 1000).clamp(1, packets.len().min(3 * FPS));
    let size = (w as u32, h as u32);
    let scale = (if thumbnail { TILE_SIDE } else { SIDE }).min(w.max(h));
    let width = (w * scale / w.max(h)).max(1);
    let height = (h * scale / w.max(h)).max(1);
    let mut color = Vp9Decoder::new();
    let mut alpha = Vp9Decoder::new();
    let mut current = None;
    let mut next = 0;
    let started = std::time::Instant::now();
    atlas(width, height, count, duration as f64 / 1000.0, |i| {
        let timestamp = ((2 * i + 1) * duration / (2 * count)) as u64;
        while next < packets.len() && (next == 0 || packets[next].ms <= timestamp) {
            if started.elapsed().as_secs() >= 12 {
                return None;
            }
            let packet = &packets[next];
            let rgb = decode(&mut color, &packet.color, size)?;
            let mask = match &packet.alpha {
                Some(bytes) => Some(decode(&mut alpha, bytes, size)?),
                None => None,
            };
            current = Some((rgb, mask));
            next += 1;
        }
        let (rgb, mask) = current.as_ref()?;
        rgba(rgb, mask.as_ref(), width, height)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusty_vp9::Vp9Encoder;
    use webm_iterable::WebmWriter;

    fn packet(luma: u8) -> Vec<u8> {
        let mut encoder = Vp9Encoder::default();
        encoder.configure(&Default::default()).unwrap();
        encoder
            .push_frame(
                [&[luma; 512], &[128; 128], &[128; 128]],
                [32, 16, 16],
                32,
                16,
            )
            .unwrap();
        encoder.flush();
        encoder.next_packet().unwrap().data
    }

    #[test]
    fn transparent_webm_has_a_separate_alpha_stream_and_timed_frames() {
        let mut writer = WebmWriter::new(Vec::new());
        let mut tags = vec![
            Tag::Ebml(Master::Full(vec![Tag::DocType("webm".into())])),
            Tag::Segment(Master::Start),
            Tag::Tracks(Master::Full(vec![Tag::TrackEntry(Master::Full(vec![
                Tag::TrackNumber(1),
                Tag::TrackType(1),
                Tag::CodecID("V_VP9".into()),
                Tag::Video(Master::Full(vec![
                    Tag::PixelWidth(32),
                    Tag::PixelHeight(16),
                    Tag::AlphaMode(1),
                ])),
            ]))])),
            Tag::Cluster(Master::Start),
            Tag::Timestamp(0),
        ];
        for (time, opacity) in [(0, 0), (100, 255)] {
            let mut block = vec![0x81, 0, time, 0];
            block.extend(packet(235));
            tags.push(Tag::BlockGroup(Master::Full(vec![
                Tag::Block(block),
                Tag::BlockAdditions(Master::Full(vec![Tag::BlockMore(Master::Full(vec![
                    Tag::BlockAddID(1),
                    Tag::BlockAdditional(packet(opacity)),
                ]))])),
            ])));
        }
        tags.extend([Tag::Cluster(Master::End), Tag::Segment(Master::End)]);
        for tag in tags {
            writer.write(&tag).unwrap();
        }
        let bytes = writer.into_inner().unwrap();
        let tile = super::super::super::sticker_thumbnail(&bytes).unwrap();
        assert_eq!(tile.animation.unwrap().frame_delays, vec![0.1, 0.1]);
        assert_eq!(tile.data.len(), 2 * 32 * 16);
        assert!(tile.data.iter().any(|pixel| pixel >> 24 != 0));
        let image = super::super::super::sticker_buffer(&bytes).unwrap();
        assert_eq!((image.width, image.height), (64, 16));
        assert_eq!(image.animation.unwrap().num_frames, 2);
        assert!(image.data[0] >> 24 < 5);
        assert!(image.data[32] >> 24 > 250);
    }

    #[test]
    fn rejects_unexpected_dimensions_and_truncated_webm() {
        assert!(check_packet(&packet(128), (512, 512)).is_none());
        assert!(render(&[0x1a, 0x45, 0xdf, 0xa3, 0x88], false).is_none());
    }
}

//! Minimal ISO BMFF (MP4/MOV) probe for sending videos with `DocumentAttributeVideo`.
//!
//! Reads box headers only: `moov/mvhd` for the duration and the first video
//! `moov/trak/tkhd` for the frame size. Media data is skipped with seeks, so a
//! multi-gigabyte file costs a few small reads.

use std::{
    io::{self, Read, Seek, SeekFrom},
    time::Duration,
};

/// Container depth and box count limits against malformed files.
const MAX_BOXES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoInfo {
    pub duration: Duration,
    pub width: i32,
    pub height: i32,
    /// `moov` precedes `mdat`, so playback can start before the download ends.
    pub streaming: bool,
}

/// Filenames Telegram clients send as videos.
pub(crate) fn video_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [".mp4", ".m4v", ".mov"]
        .iter()
        .any(|extension| name.ends_with(extension))
}

pub fn probe(reader: &mut (impl Read + Seek)) -> Option<VideoInfo> {
    let end = reader.seek(SeekFrom::End(0)).ok()?;
    let mut moov = None;
    let mut mdat = None;
    let mut position = 0;
    for _ in 0..MAX_BOXES {
        if position >= end {
            break;
        }
        let (kind, body, next) = header(reader, position, end).ok()??;
        match &kind {
            b"moov" if moov.is_none() => moov = Some((body, next)),
            b"mdat" if mdat.is_none() => mdat = Some(position),
            _ => {}
        }
        position = next;
    }
    let (start, stop) = moov?;
    let mut info = parse_moov(reader, start, stop)?;
    info.streaming = mdat.is_none_or(|mdat| start < mdat);
    Some(info)
}

/// Reads one box header at `position`: its type, body start and end.
fn header(
    reader: &mut (impl Read + Seek),
    position: u64,
    limit: u64,
) -> io::Result<Option<([u8; 4], u64, u64)>> {
    if limit.saturating_sub(position) < 8 {
        return Ok(None);
    }
    reader.seek(SeekFrom::Start(position))?;
    let mut head = [0; 8];
    reader.read_exact(&mut head)?;
    let size = u64::from(u32::from_be_bytes(head[..4].try_into().unwrap()));
    let kind: [u8; 4] = head[4..].try_into().unwrap();
    let (size, body) = match size {
        0 => (limit - position, position + 8),
        1 => {
            let mut large = [0; 8];
            reader.read_exact(&mut large)?;
            (u64::from_be_bytes(large), position + 16)
        }
        size => (size, position + 8),
    };
    let next = position
        .checked_add(size)
        .filter(|next| *next <= limit && *next >= body);
    Ok(next.map(|next| (kind, body, next)))
}

fn parse_moov(reader: &mut (impl Read + Seek), start: u64, stop: u64) -> Option<VideoInfo> {
    let mut duration = None;
    let mut size = None;
    let mut position = start;
    for _ in 0..MAX_BOXES {
        let Ok(Some((kind, body, next))) = header(reader, position, stop) else {
            break;
        };
        match &kind {
            b"mvhd" => duration = mvhd(reader, body, next).ok(),
            b"trak" if size.is_none() => size = track_size(reader, body, next),
            _ => {}
        }
        position = next;
    }
    let (width, height) = size?;
    Some(VideoInfo {
        duration: duration?,
        width,
        height,
        streaming: false,
    })
}

fn mvhd(reader: &mut (impl Read + Seek), body: u64, end: u64) -> io::Result<Duration> {
    reader.seek(SeekFrom::Start(body))?;
    let version = read_u8(reader)?;
    // Version 1: 4 + 16 + 4 + 8 bytes up to the duration; version 0: 4 + 8 + 4 + 4.
    let needed = match version {
        0 => 20,
        1 => 32,
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    if end.saturating_sub(body) < needed {
        return Err(io::ErrorKind::InvalidData.into());
    }
    reader.seek(SeekFrom::Current(3))?;
    let (timescale, duration) = if version == 1 {
        reader.seek(SeekFrom::Current(16))?;
        (read_u32(reader)?, read_u64(reader)?)
    } else {
        reader.seek(SeekFrom::Current(8))?;
        (read_u32(reader)?, u64::from(read_u32(reader)?))
    };
    if timescale == 0 || duration == u64::MAX || duration == u64::from(u32::MAX) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Duration::try_from_secs_f64(duration as f64 / f64::from(timescale))
        .map_err(|_| io::ErrorKind::InvalidData.into())
}

/// Display size of a video track, from its `tkhd`. Audio tracks have no size.
fn track_size(reader: &mut (impl Read + Seek), start: u64, stop: u64) -> Option<(i32, i32)> {
    let Ok(Some((kind, body, end))) = header(reader, start, stop) else {
        return None;
    };
    if &kind != b"tkhd" {
        return None;
    }
    reader.seek(SeekFrom::Start(body)).ok()?;
    let version = read_u8(reader).ok()?;
    // flags, times, track id, reserved, duration, reserved, layer, group, volume, reserved
    let skip = match version {
        0 => 3 + 20 + 16,
        1 => 3 + 32 + 16,
        _ => return None,
    };
    // Matrix (36) and size (8) must lie inside this box, not in its neighbour.
    if end.saturating_sub(body) < 1 + skip as u64 + 44 {
        return None;
    }
    reader.seek(SeekFrom::Current(skip)).ok()?;
    let mut matrix = [0; 9];
    for value in &mut matrix {
        *value = read_u32(reader).ok()? as i32;
    }
    let width = (read_u32(reader).ok()? >> 16) as i32;
    let height = (read_u32(reader).ok()? >> 16) as i32;
    if width <= 0 || height <= 0 {
        return None;
    }
    // A quarter turn (a == 0, b == ±1.0) shows the frame rotated.
    Some(if matrix[0] == 0 && matrix[1] != 0 {
        (height, width)
    } else {
        (width, height)
    })
}

fn read_u8(reader: &mut impl Read) -> io::Result<u8> {
    let mut value = [0];
    reader.read_exact(&mut value)?;
    Ok(value[0])
}

fn read_u32(reader: &mut impl Read) -> io::Result<u32> {
    let mut value = [0; 4];
    reader.read_exact(&mut value)?;
    Ok(u32::from_be_bytes(value))
}

fn read_u64(reader: &mut impl Read) -> io::Result<u64> {
    let mut value = [0; 8];
    reader.read_exact(&mut value)?;
    Ok(u64::from_be_bytes(value))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    fn mvhd(timescale: u32, duration: u32) -> Vec<u8> {
        let mut body = vec![0; 4 + 8];
        body.extend(timescale.to_be_bytes());
        body.extend(duration.to_be_bytes());
        body.resize(100, 0);
        boxed(b"mvhd", &body)
    }

    fn tkhd(width: u32, height: u32, rotated: bool) -> Vec<u8> {
        let mut body = vec![0; 4 + 20 + 16];
        let one = 0x0001_0000_u32;
        let matrix: [u32; 9] = if rotated {
            [0, one, 0, one.wrapping_neg(), 0, 0, 0, 0, 0x4000_0000]
        } else {
            [one, 0, 0, 0, one, 0, 0, 0, 0x4000_0000]
        };
        for value in matrix {
            body.extend(value.to_be_bytes());
        }
        body.extend((width << 16).to_be_bytes());
        body.extend((height << 16).to_be_bytes());
        boxed(b"tkhd", &body)
    }

    fn file(moov_first: bool, rotated: bool) -> Vec<u8> {
        let audio = boxed(b"trak", &tkhd(0, 0, false));
        let video = boxed(b"trak", &tkhd(1920, 1080, rotated));
        let moov = boxed(b"moov", &[mvhd(1000, 12_500), audio, video].concat());
        let mdat = boxed(b"mdat", &[7; 64]);
        let ftyp = boxed(b"ftyp", b"isom\0\0\0\0");
        if moov_first {
            [ftyp, moov, mdat].concat()
        } else {
            [ftyp, mdat, moov].concat()
        }
    }

    #[test]
    fn reads_duration_size_and_fast_start() {
        let info = probe(&mut Cursor::new(file(true, false))).unwrap();
        assert_eq!(info.duration, Duration::from_millis(12_500));
        assert_eq!((info.width, info.height), (1920, 1080));
        assert!(info.streaming);
        let info = probe(&mut Cursor::new(file(false, true))).unwrap();
        assert_eq!((info.width, info.height), (1080, 1920));
        assert!(!info.streaming);
    }

    #[test]
    fn rejects_truncated_and_foreign_files() {
        let mut bytes = file(true, false);
        bytes.truncate(60);
        assert!(probe(&mut Cursor::new(bytes)).is_none());
        assert!(probe(&mut Cursor::new(b"%PDF-1.7 not a video".to_vec())).is_none());
        // A box claiming more bytes than the file must not loop or panic.
        let mut bogus = boxed(b"moov", &[]);
        bogus[..4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(probe(&mut Cursor::new(bogus)).is_none());
        assert!(video_name("Clip.MP4") && !video_name("clip.mp4.txt"));
    }
}

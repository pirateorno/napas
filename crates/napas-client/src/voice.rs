//! Telegram voice notes: Ogg Opus decoding and encoding, waveforms, and the
//! realtime player and recorder state shared with Makepad's audio threads.
//!
//! Everything here is pure Rust (`makepad-opus`, the Ogg reader from
//! `makepad-audio-decode`), so voice notes add no C or TLS dependencies.

use std::sync::{Arc, Mutex};

use makepad_audio_decode::ogg::PacketReader;
use makepad_opus::{Bandwidth, Channels, Decoder, Encoder, EncoderConfig, FrameSize};

/// Opus always decodes and encodes at 48 kHz.
pub(crate) const RATE: u32 = makepad_opus::RATE;
/// Telegram rejects longer voice notes from regular clients long before this.
const MAX_SECONDS: usize = 30 * 60;
const MAX_FRAMES: usize = MAX_SECONDS * RATE as usize;
/// Frames in the longest Opus packet (120 ms).
const MAX_PACKET_FRAMES: usize = 5760;
/// Samples in Telegram's voice waveform.
const WAVEFORM_POINTS: usize = 100;

/// Decodes an Ogg Opus voice note to mono samples at [`RATE`].
pub(crate) fn decode_ogg_opus(bytes: &[u8]) -> Result<Vec<f32>, String> {
    let mut reader = PacketReader::new(bytes);
    let (channels, pre_skip) = {
        let head = reader
            .next_packet()
            .map_err(|error| format!("{error:?}"))?
            .ok_or("Пустой файл")?
            .data;
        if head.len() < 19 || !head.starts_with(b"OpusHead") {
            return Err("Голосовое не в формате Opus".into());
        }
        let channels = match head[9] {
            1 => Channels::Mono,
            2 => Channels::Stereo,
            _ => return Err("Неподдерживаемое число каналов".into()),
        };
        (
            channels,
            usize::from(u16::from_le_bytes([head[10], head[11]])),
        )
    };
    // The second packet carries comments (OpusTags).
    reader.next_packet().map_err(|error| format!("{error:?}"))?;
    let stride = channels as usize;
    let mut decoder = Decoder::new(channels);
    let mut buffer = vec![0.0f32; MAX_PACKET_FRAMES * stride];
    let mut samples = Vec::new();
    let mut last_granule = None;
    while let Some(packet) = reader.next_packet().map_err(|error| format!("{error:?}"))? {
        if packet.granule.is_some() {
            last_granule = packet.granule;
        }
        // A damaged packet is concealed rather than ending playback.
        let frames = match decoder.decode(packet.data, &mut buffer) {
            Ok(frames) => frames,
            Err(_) => {
                decoder.conceal(960, &mut buffer[..960 * stride]);
                960
            }
        };
        samples.extend(
            buffer[..frames * stride]
                .chunks_exact(stride)
                .map(|frame| frame.iter().sum::<f32>() / stride as f32),
        );
        if samples.len() > MAX_FRAMES + pre_skip {
            return Err("Голосовое слишком длинное".into());
        }
    }
    // The final granule position trims the padding of the last packet.
    if let Some(end) = last_granule.and_then(|granule| usize::try_from(granule).ok())
        && end < samples.len()
    {
        samples.truncate(end);
    }
    samples.drain(..pre_skip.min(samples.len()));
    if samples.is_empty() {
        return Err("Голосовое не содержит звука".into());
    }
    Ok(samples)
}

/// Encodes mono samples at [`RATE`] as an Ogg Opus file for a voice note.
pub(crate) fn encode_ogg_opus(samples: &[f32]) -> Vec<u8> {
    const FRAME: usize = FrameSize::Ms20 as usize;
    let mut encoder = Encoder::new(EncoderConfig {
        channels: Channels::Mono,
        bandwidth: Bandwidth::Full,
        frame: FrameSize::Ms20,
        bitrate: 32_000,
    });
    let pre_skip = makepad_opus::LOOKAHEAD as u16;
    let serial = 0x5052_534d; // "PRSM"
    let mut ogg = OggWriter::new(serial);
    let mut head = Vec::with_capacity(19);
    head.extend_from_slice(b"OpusHead");
    head.push(1); // version
    head.push(1); // channels
    head.extend_from_slice(&pre_skip.to_le_bytes());
    head.extend_from_slice(&RATE.to_le_bytes());
    head.extend_from_slice(&0i16.to_le_bytes()); // output gain
    head.push(0); // mapping family
    ogg.page(&[&head], 0, 0x02);
    let mut tags = Vec::new();
    tags.extend_from_slice(b"OpusTags");
    let vendor = b"Napas";
    tags.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    tags.extend_from_slice(vendor);
    tags.extend_from_slice(&0u32.to_le_bytes());
    ogg.page(&[&tags], 0, 0);

    // Flush the encoder's lookahead with silence so the tail is not cut off.
    let total = samples.len() + usize::from(pre_skip);
    let frames = total.div_ceil(FRAME).max(1);
    let mut frame = [0.0f32; FRAME];
    let mut packet = vec![0u8; encoder.packet_bytes().max(1275)];
    let mut packets: Vec<Vec<u8>> = Vec::new();
    for index in 0..frames {
        let start = index * FRAME;
        for (offset, sample) in frame.iter_mut().enumerate() {
            *sample = samples.get(start + offset).copied().unwrap_or(0.0);
        }
        let length = encoder.encode(&frame, &mut packet);
        packets.push(packet[..length].to_vec());
        // About one second of audio per page keeps pages small and seekable.
        let last = index + 1 == frames;
        if packets.len() == 50 || last {
            let granule = if last {
                total as u64
            } else {
                ((index + 1) * FRAME) as u64
            };
            let refs: Vec<&[u8]> = packets.iter().map(Vec::as_slice).collect();
            ogg.page(&refs, granule, if last { 0x04 } else { 0 });
            packets.clear();
        }
    }
    ogg.finish()
}

/// Minimal Ogg page writer for one logical stream.
struct OggWriter {
    bytes: Vec<u8>,
    serial: u32,
    sequence: u32,
}

impl OggWriter {
    fn new(serial: u32) -> Self {
        Self {
            bytes: Vec::new(),
            serial,
            sequence: 0,
        }
    }

    /// Writes complete packets on one page. Callers keep pages under 255 segments.
    fn page(&mut self, packets: &[&[u8]], granule: u64, flags: u8) {
        let mut segments = Vec::new();
        for packet in packets {
            segments.extend(std::iter::repeat_n(255u8, packet.len() / 255));
            segments.push((packet.len() % 255) as u8);
        }
        assert!(segments.len() <= 255, "Ogg page holds at most 255 segments");
        let start = self.bytes.len();
        self.bytes.extend_from_slice(b"OggS");
        self.bytes.push(0);
        self.bytes.push(flags);
        self.bytes.extend_from_slice(&granule.to_le_bytes());
        self.bytes.extend_from_slice(&self.serial.to_le_bytes());
        self.bytes.extend_from_slice(&self.sequence.to_le_bytes());
        self.bytes.extend_from_slice(&[0; 4]);
        self.bytes.push(segments.len() as u8);
        self.bytes.extend_from_slice(&segments);
        for packet in packets {
            self.bytes.extend_from_slice(packet);
        }
        let crc = ogg_crc(&self.bytes[start..]);
        self.bytes[start + 22..start + 26].copy_from_slice(&crc.to_le_bytes());
        self.sequence += 1;
    }

    fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

fn ogg_crc(bytes: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = [0u32; 256];
        for (index, entry) in table.iter_mut().enumerate() {
            let mut value = (index as u32) << 24;
            for _ in 0..8 {
                value = if value & 0x8000_0000 != 0 {
                    (value << 1) ^ 0x04c1_1db7
                } else {
                    value << 1
                };
            }
            *entry = value;
        }
        table
    });
    bytes.iter().fold(0, |crc, &byte| {
        (crc << 8) ^ table[((crc >> 24) as u8 ^ byte) as usize]
    })
}

/// Telegram's voice waveform: 100 peaks scaled to 0..=31.
pub(crate) fn waveform(samples: &[f32]) -> Vec<u8> {
    if samples.is_empty() {
        return vec![0; WAVEFORM_POINTS];
    }
    let peaks: Vec<f32> = (0..WAVEFORM_POINTS)
        .map(|index| {
            let start = index * samples.len() / WAVEFORM_POINTS;
            let end = ((index + 1) * samples.len() / WAVEFORM_POINTS).max(start + 1);
            samples[start..end.min(samples.len())]
                .iter()
                .fold(0.0f32, |peak, sample| peak.max(sample.abs()))
        })
        .collect();
    let loudest = peaks.iter().copied().fold(0.0f32, f32::max);
    peaks
        .into_iter()
        .map(|peak| {
            if loudest <= f32::EPSILON {
                0
            } else {
                (peak / loudest * 31.0).round().clamp(0.0, 31.0) as u8
            }
        })
        .collect()
}

/// Packs 5-bit waveform values the way Telegram stores them.
pub(crate) fn pack_waveform(values: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0u8; (values.len() * 5).div_ceil(8)];
    for (index, value) in values.iter().enumerate() {
        let bit = index * 5;
        let value = u16::from(value & 31) << (bit % 8);
        bytes[bit / 8] |= value as u8;
        if let Some(next) = bytes.get_mut(bit / 8 + 1) {
            *next |= (value >> 8) as u8;
        }
    }
    bytes
}

/// Linear resampling, good enough for speech between device and Opus rates.
pub(crate) fn resample(samples: &[f32], from: f64, to: f64) -> Vec<f32> {
    if samples.is_empty() || from <= 0.0 || to <= 0.0 || (from - to).abs() < f64::EPSILON {
        return samples.to_vec();
    }
    let step = from / to;
    let length = ((samples.len() as f64) / step).floor() as usize;
    (0..length)
        .map(|index| {
            let position = index as f64 * step;
            let base = position.floor() as usize;
            let fraction = (position - base as f64) as f32;
            let current = samples[base.min(samples.len() - 1)];
            let next = samples[(base + 1).min(samples.len() - 1)];
            current + (next - current) * fraction
        })
        .collect()
}

/// `m:ss` for a sample count at [`RATE`].
/// Shortest recording worth sending.
pub(crate) const MIN_FRAMES: usize = RATE as usize / 2;

/// Resamples a microphone recording to 48 kHz and encodes it for Telegram.
pub(crate) fn prepare_note(
    samples: &[f32],
    rate: f64,
) -> Result<napas_telegram::VoiceNote, String> {
    let samples = resample(samples, rate, f64::from(RATE));
    if samples.len() < MIN_FRAMES {
        return Err("Слишком короткое голосовое".into());
    }
    let duration = std::time::Duration::from_secs_f64(samples.len() as f64 / f64::from(RATE));
    Ok(napas_telegram::VoiceNote {
        ogg: encode_ogg_opus(&samples),
        duration: duration.max(std::time::Duration::from_secs(1)),
        waveform: pack_waveform(&waveform(&samples)),
    })
}

/// `m:ss` for a whole number of seconds.
pub(crate) fn clock(seconds: usize) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Playback state read by the audio output callback.
pub(crate) struct Playback {
    pub(crate) samples: Arc<[f32]>,
    /// Position in [`RATE`] frames.
    pub(crate) position: f64,
    pub(crate) playing: bool,
    /// Playback rate: 1, 1.5 or 2.
    pub(crate) speed: f64,
}

impl Default for Playback {
    fn default() -> Self {
        Self { samples: Arc::default(), position: 0.0, playing: false, speed: 1.0 }
    }
}

/// The speed after a press on the speed button: 1x → 1.5x → 2x → 1x.
pub(crate) fn next_speed(speed: f64) -> f64 {
    if speed < 1.25 {
        1.5
    } else if speed < 1.75 {
        2.0
    } else {
        1.0
    }
}

pub(crate) type SharedPlayback = Arc<Mutex<Playback>>;

/// Fills one planar output buffer (`frames` per channel). Never blocks: a
/// contended lock plays silence.
pub(crate) fn render(playback: &SharedPlayback, device_rate: f64, data: &mut [f32], frames: usize) {
    data.fill(0.0);
    if frames == 0 {
        return;
    }
    let Ok(mut state) = playback.try_lock() else {
        return;
    };
    if !state.playing || state.samples.is_empty() || device_rate <= 0.0 {
        return;
    }
    let step = f64::from(RATE) / device_rate * state.speed;
    for frame in 0..frames {
        let position = state.position;
        let base = position.floor() as usize;
        if base >= state.samples.len() {
            state.playing = false;
            state.position = state.samples.len() as f64;
            break;
        }
        let next = state.samples.get(base + 1).copied().unwrap_or(0.0);
        let current = state.samples[base];
        let value = current + (next - current) * (position - base as f64) as f32;
        for channel in data.chunks_exact_mut(frames) {
            channel[frame] = value;
        }
        state.position += step;
    }
}

/// Recorder state written by the audio input callback.
#[derive(Default)]
pub(crate) struct Recording {
    pub(crate) active: bool,
    pub(crate) rate: f64,
    pub(crate) samples: Vec<f32>,
}

pub(crate) type SharedRecording = Arc<Mutex<Recording>>;

/// Appends one planar input buffer (`frames` per channel) as mono. Drops audio
/// past the length limit.
pub(crate) fn capture(recording: &SharedRecording, device_rate: f64, data: &[f32], frames: usize) {
    let Ok(mut state) = recording.try_lock() else {
        return;
    };
    if !state.active || frames == 0 || data.len() < frames {
        return;
    }
    state.rate = device_rate;
    let limit = (MAX_SECONDS as f64 * device_rate) as usize;
    let channels = data.len() / frames;
    for frame in 0..frames {
        if state.samples.len() >= limit {
            // The UI notices the stop on its next tick and sends the note.
            state.active = false;
            break;
        }
        let sum: f32 = (0..channels)
            .map(|channel| data[channel * frames + frame])
            .sum();
        state.samples.push(sum / channels as f32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(seconds: f32) -> Vec<f32> {
        (0..(seconds * RATE as f32) as usize)
            .map(|index| (index as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin() * 0.5)
            .collect()
    }

    #[test]
    fn ogg_opus_round_trip_keeps_length_and_signal() {
        let samples = tone(1.3);
        let file = encode_ogg_opus(&samples);
        assert!(file.starts_with(b"OggS"));
        let decoded = decode_ogg_opus(&file).unwrap();
        assert_eq!(decoded.len(), samples.len());
        let energy =
            decoded.iter().map(|sample| sample * sample).sum::<f32>() / decoded.len() as f32;
        assert!(energy > 0.05, "decoded audio is too quiet: {energy}");
    }

    #[test]
    fn prepared_note_is_resampled_encoded_and_rejects_clicks() {
        let tone: Vec<f32> = (0..44_100 * 2)
            .map(|i| (i as f32 * 0.05).sin() * 0.5)
            .collect();
        let note = prepare_note(&tone, 44_100.0).unwrap();
        assert_eq!(note.duration.as_secs(), 2);
        assert_eq!(note.waveform.len(), (WAVEFORM_POINTS * 5).div_ceil(8));
        let decoded = decode_ogg_opus(&note.ogg).unwrap();
        assert!(decoded.len().abs_diff(2 * RATE as usize) < 100);
        assert!(prepare_note(&tone[..1000], 44_100.0).is_err());
    }

    #[test]
    fn rejects_non_opus_and_truncated_files() {
        assert!(decode_ogg_opus(b"").is_err());
        assert!(decode_ogg_opus(b"OggS garbage").is_err());
        let mut file = encode_ogg_opus(&tone(0.2));
        file.truncate(40);
        assert!(decode_ogg_opus(&file).is_err());
    }

    #[test]
    fn waveform_is_scaled_to_five_bits_and_packs_like_telegram() {
        let mut samples = vec![0.0; 1000];
        samples[995] = -1.0;
        samples[5] = 0.5;
        let values = waveform(&samples);
        assert_eq!(values.len(), WAVEFORM_POINTS);
        assert_eq!(values[99], 31);
        assert_eq!(values[0], 16);
        assert_eq!(pack_waveform(&[1, 2, 31]), [0x41, 0x7c]);
        assert_eq!(pack_waveform(&[31; 8]), [255; 5]);
    }

    #[test]
    fn player_stops_at_the_end_and_resamples() {
        let playback: SharedPlayback = Arc::new(Mutex::new(Playback {
            samples: vec![1.0; 10].into(),
            position: 0.0,
            playing: true,
            speed: 1.0,
        }));
        let mut data = [9.0f32; 16];
        render(&playback, f64::from(RATE) / 2.0, &mut data, 8);
        let (left, right) = data.split_at(8);
        assert_eq!(left[..5], [1.0; 5]);
        assert_eq!(left[5..], [0.0; 3]);
        assert_eq!(left, right);
        assert!(!playback.lock().unwrap().playing);
        assert_eq!(resample(&[0.0, 1.0, 2.0, 3.0], 2.0, 1.0), [0.0, 2.0]);
        assert_eq!(clock(75), "1:15");
    }

    #[test]
    fn speed_cycles_and_steps_faster_through_the_note() {
        assert_eq!(next_speed(1.0), 1.5);
        assert_eq!(next_speed(1.5), 2.0);
        assert_eq!(next_speed(2.0), 1.0);
        let playback: SharedPlayback = Arc::new(Mutex::new(Playback {
            samples: (0..10).map(|i| i as f32).collect::<Vec<_>>().into(),
            playing: true,
            speed: 2.0,
            ..Playback::default()
        }));
        let mut data = [0.0f32; 3];
        render(&playback, f64::from(RATE), &mut data, 3);
        assert_eq!(data, [0.0, 2.0, 4.0]);
        assert_eq!(playback.lock().unwrap().position, 6.0);
    }

    #[test]
    fn recorder_mixes_channels_only_while_active() {
        let recording: SharedRecording = Arc::default();
        capture(&recording, 48_000.0, &[1.0, 0.0, 0.0, 0.0], 2);
        assert!(recording.lock().unwrap().samples.is_empty());
        recording.lock().unwrap().active = true;
        capture(&recording, 44_100.0, &[1.0, 0.0, 0.0, 1.0], 2);
        let state = recording.lock().unwrap();
        assert_eq!(state.samples, [0.5, 0.5]);
        assert_eq!(state.rate, 44_100.0);
    }
}

//! Internal audio format helpers.
//!
//! Capture always converts to [`SAMPLE_RATE`] Hz, [`CHANNELS`] channels,
//! interleaved `f32`. Conversion helpers are allocation-free when the caller
//! supplies destination buffers.

/// Internal sample rate used by the rolling buffer and WAV export path.
pub const SAMPLE_RATE: u32 = 48_000;
/// Internal channel count. Capture is mixed to stereo before buffering.
pub const CHANNELS: u16 = 2;
/// Bytes per internal frame (`CHANNELS * size_of::<f32>()`).
pub const BYTES_PER_FRAME: usize = 8;

/// PCM layout of a WASAPI packet before conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceFormat {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub sample_kind: SampleKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleKind {
    PcmI16,
    PcmI24,
    PcmI32,
    Float32,
}

impl SourceFormat {
    pub fn bytes_per_frame(self) -> usize {
        (self.channels as usize) * (self.bits_per_sample as usize / 8)
    }
}

/// Convert interleaved source samples into interleaved `f32`.
///
/// `dst` must be at least `frames * src.channels` long. Returns the number of
/// `f32` samples written.
pub fn decode_to_f32(src: SourceFormat, bytes: &[u8], dst: &mut [f32]) -> usize {
    let bpf = src.bytes_per_frame();
    if bpf == 0 {
        return 0;
    }
    let frames = bytes.len() / bpf;
    let samples = frames * src.channels as usize;
    let count = samples.min(dst.len());
    match src.sample_kind {
        SampleKind::Float32 => {
            for (index, sample) in dst.iter_mut().enumerate().take(count) {
                let offset = index * 4;
                if offset + 4 <= bytes.len() {
                    *sample = f32::from_le_bytes([
                        bytes[offset],
                        bytes[offset + 1],
                        bytes[offset + 2],
                        bytes[offset + 3],
                    ]);
                }
            }
        }
        SampleKind::PcmI16 => {
            for (index, sample) in dst.iter_mut().enumerate().take(count) {
                let offset = index * 2;
                if offset + 2 <= bytes.len() {
                    let value = i16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
                    *sample = f32::from(value) / 32768.0;
                }
            }
        }
        SampleKind::PcmI24 => {
            for (index, sample) in dst.iter_mut().enumerate().take(count) {
                let offset = index * 3;
                if offset + 3 <= bytes.len() {
                    let raw = i32::from_le_bytes([
                        bytes[offset],
                        bytes[offset + 1],
                        bytes[offset + 2],
                        if bytes[offset + 2] & 0x80 != 0 {
                            0xFF
                        } else {
                            0
                        },
                    ]);
                    *sample = raw as f32 / 8_388_608.0;
                }
            }
        }
        SampleKind::PcmI32 => {
            for (index, sample) in dst.iter_mut().enumerate().take(count) {
                let offset = index * 4;
                if offset + 4 <= bytes.len() {
                    let value = i32::from_le_bytes([
                        bytes[offset],
                        bytes[offset + 1],
                        bytes[offset + 2],
                        bytes[offset + 3],
                    ]);
                    *sample = value as f32 / 2_147_483_648.0;
                }
            }
        }
    }
    count
}

/// Mix interleaved `f32` audio with `src_channels` down/up to stereo.
///
/// Returns the number of stereo frames written.
pub fn mix_to_stereo(src: &[f32], src_channels: u16, dst: &mut [f32]) -> usize {
    let channels = src_channels.max(1) as usize;
    let frames = src.len() / channels;
    let writable = frames.min(dst.len() / 2);
    match channels {
        1 => {
            for frame in 0..writable {
                let sample = src[frame];
                dst[frame * 2] = sample;
                dst[frame * 2 + 1] = sample;
            }
        }
        2 => {
            let samples = writable * 2;
            dst[..samples].copy_from_slice(&src[..samples]);
        }
        _ => {
            for frame in 0..writable {
                let base = frame * channels;
                let fl = src[base];
                let fr = src[base + 1];
                let fc = if channels > 2 { src[base + 2] } else { 0.0 };
                let bl = if channels > 4 { src[base + 4] } else { 0.0 };
                let br = if channels > 5 { src[base + 5] } else { 0.0 };
                dst[frame * 2] = (fl + 0.707 * fc + 0.707 * bl).clamp(-1.0, 1.0);
                dst[frame * 2 + 1] = (fr + 0.707 * fc + 0.707 * br).clamp(-1.0, 1.0);
            }
        }
    }
    writable
}

/// Linear sample-rate converter state. Holds the previous stereo frame so
/// conversion can run across packet boundaries without allocating.
#[derive(Debug, Clone)]
pub struct LinearResampler {
    src_rate: u32,
    dst_rate: u32,
    position: f64,
    prev_l: f32,
    prev_r: f32,
    primed: bool,
}

impl LinearResampler {
    pub fn new(src_rate: u32, dst_rate: u32) -> Self {
        Self {
            src_rate: src_rate.max(1),
            dst_rate: dst_rate.max(1),
            position: 0.0,
            prev_l: 0.0,
            prev_r: 0.0,
            primed: false,
        }
    }

    pub fn reset(&mut self) {
        self.position = 0.0;
        self.prev_l = 0.0;
        self.prev_r = 0.0;
        self.primed = false;
    }

    pub fn set_rates(&mut self, src_rate: u32, dst_rate: u32) {
        if self.src_rate != src_rate.max(1) || self.dst_rate != dst_rate.max(1) {
            self.src_rate = src_rate.max(1);
            self.dst_rate = dst_rate.max(1);
            self.reset();
        }
    }

    /// Convert interleaved stereo `src` into interleaved stereo `dst`.
    /// Returns the number of `f32` samples written to `dst`.
    pub fn process_stereo(&mut self, src: &[f32], dst: &mut [f32]) -> usize {
        if src.len() < 2 || dst.len() < 2 {
            return 0;
        }
        if self.src_rate == self.dst_rate {
            let count = src.len().min(dst.len()) & !1;
            dst[..count].copy_from_slice(&src[..count]);
            return count;
        }

        let src_frames = src.len() / 2;
        let step = f64::from(self.src_rate) / f64::from(self.dst_rate);
        let mut written = 0usize;
        let mut index = 0usize;

        if !self.primed {
            self.prev_l = src[0];
            self.prev_r = src[1];
            self.primed = true;
        }

        while written + 1 < dst.len() {
            let src_index = self.position.floor() as isize;
            if src_index >= src_frames as isize {
                break;
            }
            let frac = (self.position - self.position.floor()) as f32;
            let (l0, r0, l1, r1) = if src_index < 0 {
                (self.prev_l, self.prev_r, src[0], src[1])
            } else {
                let i = src_index as usize;
                let l0 = src[i * 2];
                let r0 = src[i * 2 + 1];
                let (l1, r1) = if i + 1 < src_frames {
                    (src[(i + 1) * 2], src[(i + 1) * 2 + 1])
                } else {
                    (l0, r0)
                };
                (l0, r0, l1, r1)
            };
            dst[written] = l0 + (l1 - l0) * frac;
            dst[written + 1] = r0 + (r1 - r0) * frac;
            written += 2;
            self.position += step;
            index = index.max(src_index.max(0) as usize);
        }

        if src_frames > 0 {
            self.prev_l = src[(src_frames - 1) * 2];
            self.prev_r = src[(src_frames - 1) * 2 + 1];
        }
        self.position -= src_frames as f64;
        if self.position < 0.0 {
            self.position = 0.0;
        }
        let _ = index;
        written
    }
}

/// Convert a captured packet into 48 kHz stereo `f32` using caller-owned scratch.
///
/// Returns the number of interleaved stereo samples written to `dst_stereo_48k`.
pub fn convert_packet(
    format: SourceFormat,
    bytes: &[u8],
    decode_scratch: &mut [f32],
    stereo_scratch: &mut [f32],
    resampler: &mut LinearResampler,
    dst_stereo_48k: &mut [f32],
) -> usize {
    let decoded = decode_to_f32(format, bytes, decode_scratch);
    let frames = mix_to_stereo(&decode_scratch[..decoded], format.channels, stereo_scratch);
    resampler.set_rates(format.sample_rate, SAMPLE_RATE);
    resampler.process_stereo(&stereo_scratch[..frames * 2], dst_stereo_48k)
}

/// Maximum 48 kHz stereo samples produced from `src_frames` at `src_rate`.
pub fn max_output_samples(src_frames: usize, src_rate: u32) -> usize {
    if src_rate == 0 {
        return 0;
    }
    let out_frames = (src_frames as u64 * u64::from(SAMPLE_RATE)).div_ceil(u64::from(src_rate)) + 2;
    (out_frames as usize) * 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm16_round_trip_scale() {
        let format = SourceFormat {
            sample_rate: 48_000,
            channels: 2,
            bits_per_sample: 16,
            sample_kind: SampleKind::PcmI16,
        };
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&i16::MAX.to_le_bytes());
        bytes.extend_from_slice(&i16::MIN.to_le_bytes());
        let mut dst = [0.0f32; 2];
        assert_eq!(decode_to_f32(format, &bytes, &mut dst), 2);
        assert!((dst[0] - (i16::MAX as f32 / 32768.0)).abs() < 1e-6);
        assert!((dst[1] + 1.0).abs() < 1e-6);
    }

    #[test]
    fn mono_upmix_duplicates_channels() {
        let src = [0.25f32, -0.5];
        let mut dst = [0.0f32; 4];
        assert_eq!(mix_to_stereo(&src, 1, &mut dst), 2);
        assert_eq!(dst, [0.25, 0.25, -0.5, -0.5]);
    }

    #[test]
    fn stereo_passthrough() {
        let src = [0.1f32, 0.2, 0.3, 0.4];
        let mut dst = [0.0f32; 4];
        assert_eq!(mix_to_stereo(&src, 2, &mut dst), 2);
        assert_eq!(dst, src);
    }

    #[test]
    fn surround_downmix_uses_front_and_center() {
        // FL, FR, FC, LFE, BL, BR
        let src = [0.2f32, 0.4, 0.1, 0.0, 0.0, 0.0];
        let mut dst = [0.0f32; 2];
        assert_eq!(mix_to_stereo(&src, 6, &mut dst), 1);
        assert!((dst[0] - (0.2 + 0.707 * 0.1)).abs() < 1e-5);
        assert!((dst[1] - (0.4 + 0.707 * 0.1)).abs() < 1e-5);
    }

    #[test]
    fn matching_rate_copies_stereo() {
        let mut resampler = LinearResampler::new(48_000, 48_000);
        let src = [0.1f32, 0.2, 0.3, 0.4];
        let mut dst = [0.0f32; 4];
        assert_eq!(resampler.process_stereo(&src, &mut dst), 4);
        assert_eq!(dst, src);
    }

    #[test]
    fn upsample_44100_to_48000_increases_frame_count() {
        let mut resampler = LinearResampler::new(44_100, 48_000);
        let src_frames = 441;
        let mut src = vec![0.0f32; src_frames * 2];
        for frame in 0..src_frames {
            src[frame * 2] = frame as f32 / src_frames as f32;
            src[frame * 2 + 1] = -(frame as f32) / src_frames as f32;
        }
        let mut dst = vec![0.0f32; max_output_samples(src_frames, 44_100)];
        let written = resampler.process_stereo(&src, &mut dst);
        let out_frames = written / 2;
        assert!(
            out_frames > src_frames,
            "expected more frames after upsampling, got {out_frames}"
        );
        assert!(out_frames <= src_frames * 48_000 / 44_100 + 4);
    }

    #[test]
    fn convert_packet_produces_stereo_48k() {
        let format = SourceFormat {
            sample_rate: 48_000,
            channels: 1,
            bits_per_sample: 32,
            sample_kind: SampleKind::Float32,
        };
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0.5f32.to_le_bytes());
        bytes.extend_from_slice(&(-0.25f32).to_le_bytes());
        let mut decode = [0.0f32; 8];
        let mut stereo = [0.0f32; 8];
        let mut dst = [0.0f32; 8];
        let mut resampler = LinearResampler::new(48_000, 48_000);
        let written = convert_packet(
            format,
            &bytes,
            &mut decode,
            &mut stereo,
            &mut resampler,
            &mut dst,
        );
        assert_eq!(written, 4);
        assert_eq!(&dst[..4], &[0.5, 0.5, -0.25, -0.25]);
    }
}

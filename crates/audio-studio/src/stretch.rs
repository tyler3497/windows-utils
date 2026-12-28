//! Offline time-stretch, varispeed, and pitch-shift for clip rendering.
//!
//! Preserve-pitch speed changes use WSOLA (waveform-similarity overlap-add).
//! Varispeed and the pitch-shift resample stage use cubic Hermite interpolation.
//! This is in-house MIT-licensed DSP; no GPL stretcher is linked.

use audio_engine::{CHANNELS, SAMPLE_RATE};

const WSOLA_WINDOW: usize = 1024;
const WSOLA_HOP: usize = 256;
const WSOLA_SEARCH: usize = 128;

/// Returned when a cancellable render is aborted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderCancelled;

pub type StretchResult<T> = Result<T, RenderCancelled>;

/// Change duration by `speed` while keeping pitch with WSOLA.
/// `speed` of 2.0 halves duration; 0.5 doubles it.
pub fn time_stretch_preserve_pitch(
    samples: &[f32],
    speed: f32,
    cancelled: &dyn Fn() -> bool,
) -> StretchResult<Vec<f32>> {
    let speed = speed.clamp(0.5, 2.0);
    if (speed - 1.0).abs() < 1.0e-4 {
        return Ok(samples.to_vec());
    }
    wsola(samples, 1.0 / speed, cancelled)
}

/// Tape-style resample: duration and pitch both follow `speed`.
pub fn varispeed(
    samples: &[f32],
    speed: f32,
    cancelled: &dyn Fn() -> bool,
) -> StretchResult<Vec<f32>> {
    let speed = speed.clamp(0.5, 2.0);
    resample_ratio(samples, 1.0 / speed, cancelled)
}

/// Shift pitch by `ratio` (1.0 = unchanged) without changing duration.
pub fn pitch_shift(
    samples: &[f32],
    ratio: f32,
    cancelled: &dyn Fn() -> bool,
) -> StretchResult<Vec<f32>> {
    let ratio = ratio.clamp(0.5, 2.0);
    if (ratio - 1.0).abs() < 1.0e-4 || samples.len() < CHANNELS as usize {
        return Ok(samples.to_vec());
    }
    // Stretch by `ratio`, then resample so duration returns and pitch moves.
    let stretched = wsola(samples, ratio, cancelled)?;
    resample_ratio(&stretched, 1.0 / ratio, cancelled)
}

pub fn semitones_to_ratio(semitones: f32, cents: f32) -> f32 {
    let total = semitones + cents / 100.0;
    2.0f32.powf(total / 12.0)
}

fn wsola(samples: &[f32], stretch: f32, cancelled: &dyn Fn() -> bool) -> StretchResult<Vec<f32>> {
    let channels = CHANNELS as usize;
    if samples.len() < channels {
        return Ok(Vec::new());
    }
    let stretch = stretch.clamp(0.25, 4.0);
    if (stretch - 1.0).abs() < 1.0e-4 {
        return Ok(samples.to_vec());
    }
    let frames = samples.len() / channels;
    if frames < WSOLA_WINDOW * 2 {
        return resample_ratio(samples, stretch, cancelled);
    }

    let out_frames = ((frames as f32) * stretch).round().max(1.0) as usize;
    let mut output = vec![0.0f32; out_frames * channels];
    let mut norm = vec![0.0f32; out_frames];
    let window = hann(WSOLA_WINDOW);
    let analysis_hop = ((WSOLA_HOP as f32) / stretch).round().max(1.0) as usize;
    let mut input_pos = 0usize;
    let mut output_pos = 0usize;
    let mut previous = vec![0.0f32; WSOLA_WINDOW];

    while output_pos + WSOLA_WINDOW <= out_frames && input_pos + WSOLA_WINDOW <= frames {
        if cancelled() {
            return Err(RenderCancelled);
        }
        let search_center = input_pos;
        let start = search_center.saturating_sub(WSOLA_SEARCH);
        let end = (search_center + WSOLA_SEARCH).min(frames.saturating_sub(WSOLA_WINDOW));
        let best = if output_pos == 0 {
            search_center.min(end)
        } else {
            best_offset(samples, start, end, &previous, channels)
        };
        overlap_add(
            samples,
            best,
            &window,
            &mut output,
            &mut norm,
            output_pos,
            channels,
        );
        previous = mono_window(samples, best, WSOLA_WINDOW, channels);
        input_pos = input_pos.saturating_add(analysis_hop);
        output_pos = output_pos.saturating_add(WSOLA_HOP);
    }

    // Flush any remaining tail with a short resample so the clip does not end early.
    if output_pos < out_frames && input_pos < frames {
        let tail = resample_ratio(
            &samples[input_pos * channels..],
            (out_frames - output_pos) as f32 / (frames - input_pos).max(1) as f32,
            cancelled,
        )?;
        let copy_frames = (tail.len() / channels).min(out_frames - output_pos);
        for frame in 0..copy_frames {
            if norm[output_pos + frame] <= 1.0e-6 {
                for channel in 0..channels {
                    output[(output_pos + frame) * channels + channel] =
                        tail[frame * channels + channel];
                }
                norm[output_pos + frame] = 1.0;
            }
        }
    }

    for frame in 0..out_frames {
        let gain = if norm[frame] > 1.0e-6 {
            1.0 / norm[frame]
        } else {
            0.0
        };
        for channel in 0..channels {
            output[frame * channels + channel] *= gain;
        }
    }
    Ok(output)
}

fn resample_ratio(
    samples: &[f32],
    duration_ratio: f32,
    cancelled: &dyn Fn() -> bool,
) -> StretchResult<Vec<f32>> {
    let channels = CHANNELS as usize;
    if samples.len() < channels {
        return Ok(Vec::new());
    }
    let frames = samples.len() / channels;
    let out_frames = ((frames as f32) * duration_ratio).round().max(1.0) as usize;
    if out_frames == frames {
        return Ok(samples.to_vec());
    }
    let mut output = vec![0.0f32; out_frames * channels];
    let scale = if out_frames <= 1 {
        0.0
    } else {
        (frames.saturating_sub(1)) as f32 / (out_frames.saturating_sub(1)) as f32
    };
    for frame in 0..out_frames {
        if frame % 2048 == 0 && cancelled() {
            return Err(RenderCancelled);
        }
        let src = frame as f32 * scale;
        let index = src.floor() as usize;
        let t = src - index as f32;
        for channel in 0..channels {
            output[frame * channels + channel] = cubic_sample(samples, frames, index, t, channel);
        }
    }
    Ok(output)
}

fn cubic_sample(samples: &[f32], frames: usize, index: usize, t: f32, channel: usize) -> f32 {
    let channels = CHANNELS as usize;
    let i0 = index.saturating_sub(1);
    let i1 = index.min(frames.saturating_sub(1));
    let i2 = (index + 1).min(frames.saturating_sub(1));
    let i3 = (index + 2).min(frames.saturating_sub(1));
    let y0 = samples[i0 * channels + channel];
    let y1 = samples[i1 * channels + channel];
    let y2 = samples[i2 * channels + channel];
    let y3 = samples[i3 * channels + channel];
    let a = -0.5 * y0 + 1.5 * y1 - 1.5 * y2 + 0.5 * y3;
    let b = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c = -0.5 * y0 + 0.5 * y2;
    ((a * t + b) * t + c) * t + y1
}

fn hann(size: usize) -> Vec<f32> {
    (0..size)
        .map(|index| {
            let phase = std::f32::consts::TAU * index as f32 / size as f32;
            0.5 - 0.5 * phase.cos()
        })
        .collect()
}

fn mono_window(samples: &[f32], start: usize, len: usize, channels: usize) -> Vec<f32> {
    let mut mono = vec![0.0f32; len];
    for (offset, slot) in mono.iter_mut().enumerate() {
        let frame = start + offset;
        let base = frame * channels;
        if base + 1 < samples.len() {
            *slot = 0.5 * (samples[base] + samples[base + 1]);
        }
    }
    mono
}

fn best_offset(
    samples: &[f32],
    start: usize,
    end: usize,
    previous: &[f32],
    channels: usize,
) -> usize {
    let mut best = start;
    let mut best_score = f32::NEG_INFINITY;
    let overlap = WSOLA_WINDOW.saturating_sub(WSOLA_HOP).min(previous.len());
    let previous_tail = previous.len().saturating_sub(overlap);
    for candidate in start..=end {
        let mut score = 0.0f32;
        let mut energy = 1.0e-9f32;
        for offset in 0..overlap {
            let frame = candidate + offset;
            let base = frame * channels;
            if base + 1 >= samples.len() {
                break;
            }
            let mono = 0.5 * (samples[base] + samples[base + 1]);
            let reference = previous[previous_tail + offset];
            score += mono * reference;
            energy += mono * mono;
        }
        let normalized = score / energy.sqrt();
        if normalized > best_score {
            best_score = normalized;
            best = candidate;
        }
    }
    best
}

fn overlap_add(
    samples: &[f32],
    start: usize,
    window: &[f32],
    output: &mut [f32],
    norm: &mut [f32],
    output_pos: usize,
    channels: usize,
) {
    for (offset, weight) in window.iter().enumerate() {
        let out_frame = output_pos + offset;
        if out_frame >= norm.len() {
            break;
        }
        let in_base = (start + offset) * channels;
        if in_base + 1 >= samples.len() {
            break;
        }
        for channel in 0..channels {
            output[out_frame * channels + channel] += samples[in_base + channel] * weight;
        }
        norm[out_frame] += weight;
    }
}

/// Estimate the dominant frequency of a rendered buffer with a coarse Goertzel scan.
pub fn estimate_frequency_hz(samples: &[f32]) -> f32 {
    let channels = CHANNELS as usize;
    let frames = samples.len() / channels;
    if frames < 64 {
        return 0.0;
    }
    let start = frames / 8;
    let len = (frames / 2).max(64).min(frames - start);
    let mut mono = Vec::with_capacity(len);
    for frame in 0..len {
        let base = (start + frame) * channels;
        mono.push(0.5 * (samples[base] + samples[base + 1]));
    }
    let mut best_freq = 0.0f32;
    let mut best = f32::NEG_INFINITY;
    let mut freq = 80.0f32;
    while freq <= 2000.0 {
        let mag = goertzel(&mono, freq);
        if mag > best {
            best = mag;
            best_freq = freq;
        }
        freq += 5.0;
    }
    best_freq
}

fn goertzel(samples: &[f32], freq: f32) -> f32 {
    let omega = std::f32::consts::TAU * freq / SAMPLE_RATE as f32;
    let coeff = 2.0 * omega.cos();
    let mut s1 = 0.0f32;
    let mut s2 = 0.0f32;
    for sample in samples {
        let s0 = sample + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    s1 * s1 + s2 * s2 - coeff * s1 * s2
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, seconds: f32) -> Vec<f32> {
        let frames = (SAMPLE_RATE as f32 * seconds) as usize;
        let mut samples = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let value =
                (std::f32::consts::TAU * freq * frame as f32 / SAMPLE_RATE as f32).sin() * 0.5;
            samples.push(value);
            samples.push(value);
        }
        samples
    }

    fn never_cancel() -> impl Fn() -> bool {
        || false
    }

    #[test]
    fn preserve_pitch_changes_duration_and_keeps_frequency() {
        let input = sine(440.0, 1.0);
        let stretched = time_stretch_preserve_pitch(&input, 0.5, &never_cancel()).unwrap();
        let frames = stretched.len() / 2;
        let duration = frames as f32 / SAMPLE_RATE as f32;
        assert!((duration - 2.0).abs() < 0.08, "duration {duration}");
        let freq = estimate_frequency_hz(&stretched);
        assert!((freq - 440.0).abs() < 25.0, "frequency {freq}");
    }

    #[test]
    fn varispeed_changes_duration_and_pitch() {
        let input = sine(440.0, 1.0);
        let faster = varispeed(&input, 2.0, &never_cancel()).unwrap();
        let duration = (faster.len() / 2) as f32 / SAMPLE_RATE as f32;
        assert!((duration - 0.5).abs() < 0.03, "duration {duration}");
        let freq = estimate_frequency_hz(&faster);
        assert!((freq - 880.0).abs() < 40.0, "frequency {freq}");
    }

    #[test]
    fn pitch_shift_moves_frequency_without_changing_duration() {
        let input = sine(440.0, 1.0);
        let shifted = pitch_shift(&input, 2.0, &never_cancel()).unwrap();
        let duration = (shifted.len() / 2) as f32 / SAMPLE_RATE as f32;
        assert!((duration - 1.0).abs() < 0.08, "duration {duration}");
        let freq = estimate_frequency_hz(&shifted);
        assert!((freq - 880.0).abs() < 40.0, "frequency {freq}");
    }

    #[test]
    fn stretch_is_deterministic() {
        let input = sine(330.0, 0.4);
        let a = time_stretch_preserve_pitch(&input, 1.5, &never_cancel()).unwrap();
        let b = time_stretch_preserve_pitch(&input, 1.5, &never_cancel()).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn cancelled_render_returns_error() {
        let input = sine(440.0, 1.0);
        let err = time_stretch_preserve_pitch(&input, 0.5, &|| true).unwrap_err();
        assert_eq!(err, RenderCancelled);
    }
}

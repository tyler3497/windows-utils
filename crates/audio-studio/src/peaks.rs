//! Multi-resolution waveform peaks for the clip editor canvas.

use audio_engine::CHANNELS;
use serde::{Deserialize, Serialize};

/// Min/max peak pair for one bucket.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Peak {
    pub min: f32,
    pub max: f32,
}

/// Cached peak pyramid. Level 0 is the finest resolution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaveformPeaks {
    pub sample_rate: u32,
    pub channels: u16,
    pub frames: usize,
    pub levels: Vec<PeakLevel>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeakLevel {
    pub samples_per_peak: usize,
    pub peaks: Vec<Peak>,
}

const LEVEL_SIZES: &[usize] = &[64, 256, 1024, 4096, 16384];

/// Compute min/max peaks off the audio thread.
pub fn compute_peaks(samples: &[f32]) -> WaveformPeaks {
    let channels = CHANNELS as usize;
    let frames = samples.len() / channels;
    let mut levels = Vec::new();
    for &samples_per_peak in LEVEL_SIZES {
        if frames == 0 {
            levels.push(PeakLevel {
                samples_per_peak,
                peaks: Vec::new(),
            });
            continue;
        }
        if samples_per_peak > frames && !levels.is_empty() {
            break;
        }
        levels.push(PeakLevel {
            samples_per_peak,
            peaks: peaks_for_level(samples, frames, samples_per_peak),
        });
    }
    WaveformPeaks {
        sample_rate: audio_engine::SAMPLE_RATE,
        channels: CHANNELS,
        frames,
        levels,
    }
}

/// Choose a level that yields roughly `target_buckets` peaks for the visible span.
pub fn peaks_for_view(
    peaks: &WaveformPeaks,
    start_frame: usize,
    end_frame: usize,
    target_buckets: usize,
) -> Vec<Peak> {
    if peaks.levels.is_empty() || end_frame <= start_frame {
        return Vec::new();
    }
    let span = end_frame.saturating_sub(start_frame).max(1);
    let desired = (span / target_buckets.max(1)).max(1);
    let level = peaks
        .levels
        .iter()
        .rev()
        .find(|level| level.samples_per_peak <= desired)
        .unwrap_or(&peaks.levels[0]);
    let start_bucket = start_frame / level.samples_per_peak;
    let end_bucket = end_frame
        .div_ceil(level.samples_per_peak)
        .min(level.peaks.len());
    level.peaks[start_bucket.min(end_bucket)..end_bucket].to_vec()
}

fn peaks_for_level(samples: &[f32], frames: usize, samples_per_peak: usize) -> Vec<Peak> {
    let channels = CHANNELS as usize;
    let buckets = frames.div_ceil(samples_per_peak);
    let mut peaks = Vec::with_capacity(buckets);
    for bucket in 0..buckets {
        let start = bucket * samples_per_peak;
        let end = (start + samples_per_peak).min(frames);
        let mut min = 0.0f32;
        let mut max = 0.0f32;
        let mut seen = false;
        for frame in start..end {
            for channel in 0..channels {
                let sample = samples[frame * channels + channel];
                if !seen {
                    min = sample;
                    max = sample;
                    seen = true;
                } else {
                    min = min.min(sample);
                    max = max.max(sample);
                }
            }
        }
        peaks.push(Peak { min, max });
    }
    peaks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_resolution_peaks_capture_min_and_max() {
        let mut samples = vec![0.0f32; 1024 * 2];
        samples[10] = 0.8;
        samples[11] = -0.6;
        samples[2000] = -0.9;
        samples[2001] = 0.4;
        let peaks = compute_peaks(&samples);
        assert!(!peaks.levels.is_empty());
        assert_eq!(peaks.levels[0].samples_per_peak, 64);
        assert!(peaks.levels.len() >= 2);
        let finest = &peaks.levels[0].peaks;
        assert!(finest[0].max >= 0.8);
        assert!(finest[0].min <= -0.6);
        let view = peaks_for_view(&peaks, 0, peaks.frames, 32);
        assert!(!view.is_empty());
        assert!(view.len() <= 64);
    }
}

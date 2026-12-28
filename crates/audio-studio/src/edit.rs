//! Non-destructive clip edit recipes and PCM rendering.

use serde::{Deserialize, Serialize};

use audio_engine::{CHANNELS, SAMPLE_RATE};

/// Inclusive-exclusive deleted range on the original timeline, in seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CutRange {
    pub start_seconds: f32,
    pub end_seconds: f32,
}

/// Non-destructive edits applied at preview, save, and export time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditRecipe {
    pub trim_start_seconds: f32,
    pub trim_end_seconds: Option<f32>,
    pub cuts: Vec<CutRange>,
    pub gain: f32,
    pub fade_in_seconds: f32,
    pub fade_out_seconds: f32,
}

impl Default for EditRecipe {
    fn default() -> Self {
        Self {
            trim_start_seconds: 0.0,
            trim_end_seconds: None,
            cuts: Vec::new(),
            gain: 1.0,
            fade_in_seconds: 0.0,
            fade_out_seconds: 0.0,
        }
    }
}

impl EditRecipe {
    pub fn sanitized(mut self, duration_seconds: f32) -> Self {
        let duration = duration_seconds.max(0.0);
        self.trim_start_seconds = self.trim_start_seconds.clamp(0.0, duration);
        if let Some(end) = self.trim_end_seconds {
            self.trim_end_seconds = Some(end.clamp(self.trim_start_seconds, duration));
        }
        self.cuts.retain(|cut| cut.end_seconds > cut.start_seconds);
        for cut in &mut self.cuts {
            cut.start_seconds = cut.start_seconds.clamp(0.0, duration);
            cut.end_seconds = cut.end_seconds.clamp(cut.start_seconds, duration);
        }
        self.cuts
            .sort_by(|a, b| a.start_seconds.total_cmp(&b.start_seconds));
        self.gain = if self.gain.is_finite() {
            self.gain.clamp(0.0, 4.0)
        } else {
            1.0
        };
        self.fade_in_seconds = self.fade_in_seconds.max(0.0);
        self.fade_out_seconds = self.fade_out_seconds.max(0.0);
        self
    }

    pub fn trim_to_selection(&mut self, start: f32, end: f32, duration_seconds: f32) {
        self.trim_start_seconds = start;
        self.trim_end_seconds = Some(end);
        *self = self.clone().sanitized(duration_seconds);
    }

    pub fn cut_selection(&mut self, start: f32, end: f32, duration_seconds: f32) {
        if end > start {
            self.cuts.push(CutRange {
                start_seconds: start,
                end_seconds: end,
            });
        }
        *self = self.clone().sanitized(duration_seconds);
    }
}

/// Render `samples` (interleaved stereo 48 kHz) through `recipe`.
pub fn render_recipe(samples: &[f32], recipe: &EditRecipe) -> Vec<f32> {
    let channels = CHANNELS as usize;
    if samples.len() < channels {
        return Vec::new();
    }
    let frames = samples.len() / channels;
    let duration = frames as f32 / SAMPLE_RATE as f32;
    let recipe = recipe.clone().sanitized(duration);
    let start_frame = seconds_to_frame(recipe.trim_start_seconds, frames);
    let end_frame = recipe
        .trim_end_seconds
        .map(|end| seconds_to_frame(end, frames))
        .unwrap_or(frames)
        .max(start_frame);

    let mut kept = Vec::new();
    let mut frame = start_frame;
    while frame < end_frame {
        if cut_contains(&recipe.cuts, frame) {
            frame += 1;
            continue;
        }
        let index = frame * channels;
        kept.extend_from_slice(&samples[index..index + channels]);
        frame += 1;
    }

    apply_gain_and_fades(&mut kept, &recipe);
    kept
}

/// Build recipes for a split at `at_seconds` on the original timeline.
pub fn split_recipes(
    recipe: &EditRecipe,
    at_seconds: f32,
    duration_seconds: f32,
) -> (EditRecipe, EditRecipe) {
    let recipe = recipe.clone().sanitized(duration_seconds);
    let start = recipe.trim_start_seconds;
    let end = recipe.trim_end_seconds.unwrap_or(duration_seconds);
    let at = at_seconds.clamp(start, end);
    let mut left = recipe.clone();
    left.trim_start_seconds = start;
    left.trim_end_seconds = Some(at);
    let mut right = recipe;
    right.trim_start_seconds = at;
    right.trim_end_seconds = Some(end);
    (
        left.sanitized(duration_seconds),
        right.sanitized(duration_seconds),
    )
}

pub fn rendered_duration_seconds(samples: &[f32]) -> f32 {
    (samples.len() / CHANNELS as usize) as f32 / SAMPLE_RATE as f32
}

fn seconds_to_frame(seconds: f32, frames: usize) -> usize {
    ((seconds.max(0.0) * SAMPLE_RATE as f32).round() as usize).min(frames)
}

fn cut_contains(cuts: &[CutRange], frame: usize) -> bool {
    let seconds = frame as f32 / SAMPLE_RATE as f32;
    cuts.iter()
        .any(|cut| seconds >= cut.start_seconds && seconds < cut.end_seconds)
}

fn apply_gain_and_fades(samples: &mut [f32], recipe: &EditRecipe) {
    let channels = CHANNELS as usize;
    let frames = samples.len() / channels;
    if frames == 0 {
        return;
    }
    let fade_in = seconds_to_frame(recipe.fade_in_seconds, frames);
    let fade_out = seconds_to_frame(recipe.fade_out_seconds, frames);
    for frame in 0..frames {
        let mut gain = recipe.gain;
        if fade_in > 0 && frame < fade_in {
            gain *= frame as f32 / fade_in as f32;
        }
        if fade_out > 0 && frame + fade_out >= frames {
            let remaining = frames - frame;
            gain *= remaining as f32 / fade_out as f32;
        }
        for channel in 0..channels {
            samples[frame * channels + channel] *= gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::{read_wav_f32, write_wav_f32};

    fn frames(count: usize, value: f32) -> Vec<f32> {
        let mut samples = Vec::with_capacity(count * 2);
        for _ in 0..count {
            samples.push(value);
            samples.push(value);
        }
        samples
    }

    #[test]
    fn trim_cut_gain_and_fades_render_without_touching_original() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("original.wav");
        let samples = frames(SAMPLE_RATE as usize, 0.5); // 1 second
        write_wav_f32(&original, &samples).unwrap();
        let before = std::fs::read(&original).unwrap();

        let recipe = EditRecipe {
            trim_start_seconds: 0.1,
            trim_end_seconds: Some(0.8),
            cuts: vec![CutRange {
                start_seconds: 0.3,
                end_seconds: 0.4,
            }],
            gain: 0.5,
            fade_in_seconds: 0.05,
            fade_out_seconds: 0.05,
        };
        let rendered = render_recipe(&samples, &recipe);
        let rendered_frames = rendered.len() / 2;
        // 0.7s kept minus 0.1s cut = 0.6s
        assert!((rendered_frames as i32 - (SAMPLE_RATE as i32 * 6 / 10)).abs() <= 2);

        assert!(rendered[0].abs() < 0.02, "fade-in starts near silence");
        let mid = rendered_frames / 2 * 2;
        assert!(
            (rendered[mid] - 0.25).abs() < 0.02,
            "gain applied in the body"
        );
        let last = rendered.len() - 2;
        assert!(rendered[last].abs() < 0.05, "fade-out ends near silence");

        let after = std::fs::read(&original).unwrap();
        assert_eq!(before, after, "original WAV bytes must stay untouched");
        let (_, _, read) = read_wav_f32(&original).unwrap();
        assert_eq!(read, samples);
    }

    #[test]
    fn split_recipes_cover_both_sides() {
        let recipe = EditRecipe::default();
        let (left, right) = split_recipes(&recipe, 0.4, 1.0);
        assert_eq!(left.trim_start_seconds, 0.0);
        assert_eq!(left.trim_end_seconds, Some(0.4));
        assert_eq!(right.trim_start_seconds, 0.4);
        assert_eq!(right.trim_end_seconds, Some(1.0));
    }
}

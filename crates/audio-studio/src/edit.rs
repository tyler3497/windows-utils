//! Non-destructive clip edit recipes and PCM rendering.

use serde::{Deserialize, Serialize};

use audio_engine::{CHANNELS, SAMPLE_RATE};

use crate::stretch::{
    pitch_shift, semitones_to_ratio, time_stretch_preserve_pitch, varispeed, RenderCancelled,
};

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
    pub gain: f64,
    pub fade_in_seconds: f32,
    pub fade_out_seconds: f32,
    #[serde(default = "default_speed")]
    pub speed: f32,
    #[serde(default = "default_true")]
    pub preserve_pitch: bool,
    #[serde(default)]
    pub pitch_semitones: f32,
    #[serde(default)]
    pub pitch_cents: f32,
}

fn default_speed() -> f32 {
    1.0
}

fn default_true() -> bool {
    true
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
            speed: 1.0,
            preserve_pitch: true,
            pitch_semitones: 0.0,
            pitch_cents: 0.0,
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
        self.gain = sanitize_gain(self.gain);
        self.fade_in_seconds = self.fade_in_seconds.max(0.0);
        self.fade_out_seconds = self.fade_out_seconds.max(0.0);
        self.speed = if self.speed.is_finite() {
            self.speed.clamp(0.5, 2.0)
        } else {
            1.0
        };
        self.pitch_semitones = if self.pitch_semitones.is_finite() {
            self.pitch_semitones.clamp(-12.0, 12.0)
        } else {
            0.0
        };
        self.pitch_cents = if self.pitch_cents.is_finite() {
            self.pitch_cents.clamp(-100.0, 100.0)
        } else {
            0.0
        };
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

    pub fn pitch_ratio(&self) -> f32 {
        semitones_to_ratio(self.pitch_semitones, self.pitch_cents)
    }
}

/// Render `samples` (interleaved stereo 48 kHz) through `recipe`.
pub fn render_recipe(samples: &[f32], recipe: &EditRecipe) -> Vec<f32> {
    render_recipe_cancellable(samples, recipe, &|| false).unwrap_or_default()
}

/// Render with cooperative cancellation for preview and export workers.
pub fn render_recipe_cancellable(
    samples: &[f32],
    recipe: &EditRecipe,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<f32>, RenderCancelled> {
    let channels = CHANNELS as usize;
    if samples.len() < channels {
        return Ok(Vec::new());
    }
    if cancelled() {
        return Err(RenderCancelled);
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

    if cancelled() {
        return Err(RenderCancelled);
    }

    let mut rendered = if (recipe.speed - 1.0).abs() < 1.0e-4 {
        kept
    } else if recipe.preserve_pitch {
        time_stretch_preserve_pitch(&kept, recipe.speed, cancelled)?
    } else {
        varispeed(&kept, recipe.speed, cancelled)?
    };

    let ratio = recipe.pitch_ratio();
    if (ratio - 1.0).abs() >= 1.0e-4 {
        rendered = pitch_shift(&rendered, ratio, cancelled)?;
    }

    apply_gain_and_fades(&mut rendered, &recipe);
    Ok(rendered)
}

/// Duration of the kept original timeline after trim and cuts, before speed.
pub fn kept_duration_seconds(recipe: &EditRecipe, duration_seconds: f32) -> f32 {
    let recipe = recipe.clone().sanitized(duration_seconds);
    let start = recipe.trim_start_seconds;
    let end = recipe.trim_end_seconds.unwrap_or(duration_seconds);
    let mut kept = (end - start).max(0.0);
    for cut in &recipe.cuts {
        let cut_start = cut.start_seconds.max(start);
        let cut_end = cut.end_seconds.min(end);
        if cut_end > cut_start {
            kept -= cut_end - cut_start;
        }
    }
    kept.max(0.0)
}

/// Rendered duration after speed. Pitch does not change duration.
pub fn rendered_duration_for_recipe(recipe: &EditRecipe, duration_seconds: f32) -> f32 {
    let recipe = recipe.clone().sanitized(duration_seconds);
    let kept = kept_duration_seconds(&recipe, duration_seconds);
    if recipe.speed <= 0.0 {
        kept
    } else {
        kept / recipe.speed
    }
}

/// Lowest editable gain in dB. Values at or below this are treated as silence.
pub const MIN_GAIN_DB: f64 = -60.0;
/// Highest editable gain in dB. Linear factors are computed in `f64`.
pub const MAX_GAIN_DB: f64 = 1000.0;
/// Gains above this warn about clipping and loud output.
pub const WARN_GAIN_DB: f64 = 12.0;

/// Gain that brings the current render peak to 0 dBFS, using existing gain.
pub fn peak_normalize_gain(samples: &[f32], recipe: &EditRecipe) -> f64 {
    let mut probe = recipe.clone();
    probe.gain = 1.0;
    let rendered = render_recipe(samples, &probe);
    let peak = rendered.iter().fold(0.0f32, |max, sample| {
        if sample.is_finite() {
            max.max(sample.abs())
        } else {
            max
        }
    });
    if peak <= 1.0e-6 {
        1.0
    } else {
        sanitize_gain(f64::from(1.0 / peak))
    }
}

pub fn gain_to_db(gain: f64) -> f64 {
    if !gain.is_finite() || gain <= 1.0e-12 {
        MIN_GAIN_DB
    } else {
        (20.0 * gain.log10()).clamp(MIN_GAIN_DB, MAX_GAIN_DB)
    }
}

pub fn db_to_gain(db: f64) -> f64 {
    if !db.is_finite() || db <= MIN_GAIN_DB {
        0.0
    } else {
        10.0f64.powf(db.min(MAX_GAIN_DB) / 20.0)
    }
}

pub fn sanitize_gain(gain: f64) -> f64 {
    if !gain.is_finite() {
        return 1.0;
    }
    if gain <= 0.0 {
        return 0.0;
    }
    db_to_gain(gain_to_db(gain))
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
            gain *= f64::from(frame as f32 / fade_in as f32);
        }
        if fade_out > 0 && frame + fade_out >= frames {
            let remaining = frames - frame;
            gain *= f64::from(remaining as f32 / fade_out as f32);
        }
        for channel in 0..channels {
            let index = frame * channels + channel;
            let sample = samples[index];
            let scaled = if sample.is_finite() {
                f64::from(sample) * gain
            } else {
                0.0
            };
            samples[index] = if scaled.is_finite() {
                scaled.clamp(-1.0, 1.0) as f32
            } else {
                0.0
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stretch::estimate_frequency_hz;
    use crate::wav::{read_wav_f32, write_wav_f32};

    fn frames(count: usize, value: f32) -> Vec<f32> {
        let mut samples = Vec::with_capacity(count * 2);
        for _ in 0..count {
            samples.push(value);
            samples.push(value);
        }
        samples
    }

    fn sine(freq: f32, seconds: f32) -> Vec<f32> {
        let count = (SAMPLE_RATE as f32 * seconds) as usize;
        let mut samples = Vec::with_capacity(count * 2);
        for frame in 0..count {
            let value =
                (std::f32::consts::TAU * freq * frame as f32 / SAMPLE_RATE as f32).sin() * 0.4;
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
            ..EditRecipe::default()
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

    #[test]
    fn speed_duration_math_matches_recipe() {
        let recipe = EditRecipe {
            speed: 2.0,
            ..EditRecipe::default()
        };
        assert!((rendered_duration_for_recipe(&recipe, 1.0) - 0.5).abs() < 1.0e-5);
        let samples = frames(SAMPLE_RATE as usize, 0.2);
        let rendered = render_recipe(&samples, &recipe);
        let duration = rendered_duration_seconds(&rendered);
        assert!(
            (duration - 0.5).abs() < 0.05,
            "rendered duration {duration}"
        );
    }

    #[test]
    fn pitch_shift_is_verified_by_rendered_sine() {
        let samples = sine(440.0, 1.0);
        let recipe = EditRecipe {
            pitch_semitones: 12.0,
            ..EditRecipe::default()
        };
        let rendered = render_recipe(&samples, &recipe);
        let duration = rendered_duration_seconds(&rendered);
        assert!((duration - 1.0).abs() < 0.08, "duration {duration}");
        let freq = estimate_frequency_hz(&rendered);
        assert!((freq - 880.0).abs() < 45.0, "frequency {freq}");
    }

    #[test]
    fn gain_accuracy_matches_linear_scale() {
        let samples = frames(4800, 0.25);
        let recipe = EditRecipe {
            gain: 0.5,
            ..EditRecipe::default()
        };
        let rendered = render_recipe(&samples, &recipe);
        assert!((rendered[100] - 0.125).abs() < 1.0e-5);
        let normalized = peak_normalize_gain(&samples, &EditRecipe::default());
        assert!((normalized - (1.0 / 0.25)).abs() < 0.01);
    }

    #[test]
    fn render_is_deterministic_for_speed_and_pitch() {
        let samples = sine(392.0, 0.5);
        let recipe = EditRecipe {
            speed: 1.25,
            preserve_pitch: true,
            pitch_semitones: -3.0,
            pitch_cents: 20.0,
            gain: 0.8,
            ..EditRecipe::default()
        };
        let a = render_recipe(&samples, &recipe);
        let b = render_recipe(&samples, &recipe);
        assert_eq!(a, b);
    }

    #[test]
    fn old_recipes_deserialize_with_speed_defaults() {
        let json = r#"{
            "trimStartSeconds": 0.0,
            "trimEndSeconds": null,
            "cuts": [],
            "gain": 1.0,
            "fadeInSeconds": 0.0,
            "fadeOutSeconds": 0.0
        }"#;
        let recipe: EditRecipe = serde_json::from_str(json).unwrap();
        assert!((recipe.speed - 1.0).abs() < f32::EPSILON);
        assert!(recipe.preserve_pitch);
        assert_eq!(recipe.pitch_semitones, 0.0);
        assert_eq!(recipe.pitch_cents, 0.0);
    }

    #[test]
    fn extreme_gain_stays_finite_and_hard_clips() {
        let samples = frames(480, 0.25);
        let recipe = EditRecipe {
            gain: db_to_gain(1000.0),
            ..EditRecipe::default()
        };
        assert!(recipe.gain.is_finite());
        let sanitized = recipe.clone().sanitized(0.01);
        assert!(sanitized.gain.is_finite());
        assert!(sanitized.gain > 1.0e12);
        let rendered = render_recipe(&samples, &recipe);
        assert!(!rendered.is_empty());
        assert!(rendered.iter().all(|sample| sample.is_finite()));
        assert!(rendered.iter().all(|sample| sample.abs() <= 1.0));
        assert!(rendered.iter().any(|sample| sample.abs() > 0.99));
    }

    #[test]
    fn nan_and_infinite_gain_are_sanitized() {
        let nan = EditRecipe {
            gain: f64::NAN,
            ..EditRecipe::default()
        }
        .sanitized(1.0);
        assert!((nan.gain - 1.0).abs() < f64::EPSILON);
        let inf = EditRecipe {
            gain: f64::INFINITY,
            ..EditRecipe::default()
        }
        .sanitized(1.0);
        assert!((inf.gain - 1.0).abs() < f64::EPSILON);
        let too_high = EditRecipe {
            gain: db_to_gain(5000.0),
            ..EditRecipe::default()
        }
        .sanitized(1.0);
        assert!((gain_to_db(too_high.gain) - MAX_GAIN_DB).abs() < 0.01);
    }

    #[test]
    fn persisted_gain_above_legacy_plus_twelve_db_is_kept() {
        let recipe = EditRecipe {
            gain: db_to_gain(24.0),
            ..EditRecipe::default()
        }
        .sanitized(1.0);
        assert!((gain_to_db(recipe.gain) - 24.0).abs() < 0.01);
        assert!(recipe.gain > 4.0);
    }
}

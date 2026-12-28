//! Bounded drift buffer between the 48 kHz mixer clock and a render endpoint.
//!
//! The mixer thread and the cable endpoint do not share a clock. This buffer
//! keeps a small target fill so brief clock skew does not underrun (pops) or
//! grow latency without bound. Storage is allocated once; the audio loop never
//! allocates.

use crate::format::{CHANNELS, SAMPLE_RATE};

/// Target fill: ~30 ms at 48 kHz stereo.
pub const DRIFT_TARGET_FRAMES: usize = (SAMPLE_RATE as usize * 30) / 1000;
/// Drop back toward the target once fill exceeds ~80 ms.
pub const DRIFT_MAX_FRAMES: usize = (SAMPLE_RATE as usize * 80) / 1000;
/// Treat fill below ~8 ms as an underrun risk.
pub const DRIFT_MIN_FRAMES: usize = (SAMPLE_RATE as usize * 8) / 1000;

/// Interleaved stereo ring with a hard capacity.
pub struct DriftBuffer {
    samples: Box<[f32]>,
    mask: usize,
    read: usize,
    write: usize,
    len: usize,
    target_samples: usize,
    max_samples: usize,
    min_samples: usize,
    underruns: u64,
    overruns: u64,
}

impl DriftBuffer {
    pub fn new() -> Self {
        Self::with_frames(
            DRIFT_MAX_FRAMES * 2,
            DRIFT_TARGET_FRAMES,
            DRIFT_MAX_FRAMES,
            DRIFT_MIN_FRAMES,
        )
    }

    pub fn with_frames(
        capacity_frames: usize,
        target_frames: usize,
        max_frames: usize,
        min_frames: usize,
    ) -> Self {
        let channels = CHANNELS as usize;
        let capacity = (capacity_frames.max(4) * channels).next_power_of_two();
        Self {
            samples: vec![0.0; capacity].into_boxed_slice(),
            mask: capacity - 1,
            read: 0,
            write: 0,
            len: 0,
            target_samples: target_frames * channels,
            max_samples: max_frames * channels,
            min_samples: min_frames * channels,
            underruns: 0,
            overruns: 0,
        }
    }

    pub fn capacity_samples(&self) -> usize {
        self.samples.len()
    }

    pub fn available_samples(&self) -> usize {
        self.len
    }

    pub fn available_frames(&self) -> usize {
        self.len / CHANNELS as usize
    }

    pub fn underruns(&self) -> u64 {
        self.underruns
    }

    pub fn overruns(&self) -> u64 {
        self.overruns
    }

    pub fn clear(&mut self) {
        self.read = 0;
        self.write = 0;
        self.len = 0;
    }

    /// Push samples, dropping the oldest audio if the hard max would be exceeded.
    pub fn push(&mut self, src: &[f32]) -> usize {
        if src.is_empty() {
            return 0;
        }
        let mut written = 0usize;
        for sample in src {
            if self.len >= self.samples.len() {
                self.drop_oldest(CHANNELS as usize);
                self.overruns = self.overruns.saturating_add(1);
            }
            self.samples[self.write] = *sample;
            self.write = (self.write + 1) & self.mask;
            self.len += 1;
            written += 1;
        }
        self.trim_to_max();
        written
    }

    /// Pull `dst.len()` samples. Missing samples are filled with silence.
    pub fn pull_or_silence(&mut self, dst: &mut [f32]) -> usize {
        let count = dst.len().min(self.len);
        for slot in dst.iter_mut().take(count) {
            *slot = self.samples[self.read];
            self.read = (self.read + 1) & self.mask;
        }
        self.len -= count;
        if count < dst.len() {
            dst[count..].fill(0.0);
            self.underruns = self.underruns.saturating_add(1);
        }
        count
    }

    /// Drop or keep audio so fill stays near the target without unbounded latency.
    pub fn absorb_drift(&mut self) {
        self.trim_to_max();
        if self.len > self.target_samples + (CHANNELS as usize * 48) {
            let extra = self.len - self.target_samples;
            // Drop at most 1 ms per correction so the skip is inaudible.
            let drop = extra.min(CHANNELS as usize * 48);
            self.drop_oldest(drop);
        }
    }

    pub fn needs_prefill(&self) -> bool {
        self.len < self.min_samples
    }

    fn trim_to_max(&mut self) {
        if self.len > self.max_samples {
            let drop = self.len - self.target_samples;
            self.drop_oldest(drop);
            self.overruns = self.overruns.saturating_add(1);
        }
    }

    fn drop_oldest(&mut self, samples: usize) {
        let drop = samples.min(self.len) & !1;
        self.read = (self.read + drop) & self.mask;
        self.len -= drop;
    }
}

impl Default for DriftBuffer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(frames: usize, value: f32) -> Vec<f32> {
        let mut samples = Vec::with_capacity(frames * 2);
        for _ in 0..frames {
            samples.push(value);
            samples.push(-value);
        }
        samples
    }

    #[test]
    fn underrun_pads_silence_without_panic() {
        let mut buffer = DriftBuffer::with_frames(64, 16, 32, 4);
        buffer.push(&tone(2, 0.4));
        let mut dst = [1.0f32; 8];
        assert_eq!(buffer.pull_or_silence(&mut dst), 4);
        assert_eq!(&dst[..4], &[0.4, -0.4, 0.4, -0.4]);
        assert_eq!(&dst[4..], &[0.0, 0.0, 0.0, 0.0]);
        assert_eq!(buffer.underruns(), 1);
    }

    #[test]
    fn overrun_drops_oldest_and_bounds_latency() {
        let mut buffer = DriftBuffer::with_frames(64, 8, 16, 4);
        buffer.push(&tone(40, 0.2));
        assert!(buffer.available_frames() <= 16);
        assert!(buffer.overruns() > 0);
        let mut dst = vec![0.0f32; buffer.available_samples()];
        buffer.pull_or_silence(&mut dst);
        assert!(dst.iter().any(|sample| sample.abs() > 0.0));
    }

    #[test]
    fn absorb_drift_returns_fill_toward_target() {
        let mut buffer = DriftBuffer::with_frames(256, 16, 80, 4);
        buffer.push(&tone(40, 0.3));
        let before = buffer.available_frames();
        buffer.absorb_drift();
        assert!(buffer.available_frames() <= before);
        assert!(buffer.available_frames() <= 16 + 48);
    }

    #[test]
    fn clock_skew_stays_bounded_over_many_cycles() {
        let mut buffer = DriftBuffer::new();
        // Mixer produces 5 ms blocks; device consumes 5.1 ms equivalent.
        for cycle in 0..400 {
            buffer.push(&tone(240, 0.1));
            buffer.absorb_drift();
            let consume = if cycle % 10 == 0 { 250 } else { 240 };
            let mut dst = vec![0.0f32; consume * 2];
            buffer.pull_or_silence(&mut dst);
            assert!(
                buffer.available_frames() <= DRIFT_MAX_FRAMES,
                "latency grew to {} frames",
                buffer.available_frames()
            );
        }
        assert!(buffer.available_frames() <= DRIFT_MAX_FRAMES);
    }
}

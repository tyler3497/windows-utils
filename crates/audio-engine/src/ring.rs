//! Lock-free rolling capture buffer.
//!
//! The physical allocation matches the configured duration, from
//! [`MIN_DURATION_SECS`] to [`MAX_DURATION_SECS`] of 48 kHz stereo `f32`.
//! Writers never block readers: a snapshot copies the current window and
//! retries if the writer wrapped over the copied region. Growing or shrinking
//! the window happens by constructing a new buffer off the audio thread.

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use crate::error::{EngineError, EngineResult};
use crate::format::{CHANNELS, SAMPLE_RATE};

pub const MIN_DURATION_SECS: u32 = 5;
pub const MAX_DURATION_SECS: u32 = 300;
pub const DEFAULT_DURATION_SECS: u32 = 10;
/// Bytes per second for 48 kHz stereo `f32` PCM.
pub const BYTES_PER_SECOND: usize =
    SAMPLE_RATE as usize * CHANNELS as usize * std::mem::size_of::<f32>();

const FRAME_SAMPLES: usize = CHANNELS as usize;

/// Bounded rolling buffer of the most recent `duration` seconds.
pub struct RollingBuffer {
    samples: Box<[AtomicU32]>,
    capacity_samples: usize,
    write_pos: AtomicU64,
    filled: AtomicUsize,
    duration_secs: AtomicU32,
}

impl RollingBuffer {
    pub fn new(duration_secs: u32) -> EngineResult<Self> {
        let duration_secs = clamp_duration(duration_secs)?;
        let capacity_samples = samples_for_duration(duration_secs);
        let mut samples = Vec::with_capacity(capacity_samples);
        samples.resize_with(capacity_samples, || AtomicU32::new(0));
        Ok(Self {
            samples: samples.into_boxed_slice(),
            capacity_samples,
            write_pos: AtomicU64::new(0),
            filled: AtomicUsize::new(0),
            duration_secs: AtomicU32::new(duration_secs),
        })
    }

    pub fn duration_secs(&self) -> u32 {
        self.duration_secs.load(Ordering::Acquire)
    }

    pub fn set_duration_secs(&self, duration_secs: u32) -> EngineResult<()> {
        let duration_secs = clamp_duration(duration_secs)?;
        if samples_for_duration(duration_secs) > self.capacity_samples {
            return Err(EngineError::Message(
                "rolling buffer must be reallocated to grow the capture window".into(),
            ));
        }
        self.duration_secs.store(duration_secs, Ordering::Release);
        let logical = self.logical_capacity();
        let filled = self.filled.load(Ordering::Acquire);
        if filled > logical {
            self.filled.store(logical, Ordering::Release);
        }
        Ok(())
    }

    pub fn logical_capacity(&self) -> usize {
        samples_for_duration(self.duration_secs()).min(self.capacity_samples)
    }

    pub fn filled_samples(&self) -> usize {
        self.filled
            .load(Ordering::Acquire)
            .min(self.logical_capacity())
    }

    pub fn filled_frames(&self) -> usize {
        self.filled_samples() / FRAME_SAMPLES
    }

    pub fn duration_filled_secs(&self) -> f32 {
        self.filled_frames() as f32 / SAMPLE_RATE as f32
    }

    pub fn fill_ratio(&self) -> f32 {
        let capacity = self.logical_capacity();
        if capacity == 0 {
            0.0
        } else {
            self.filled_samples() as f32 / capacity as f32
        }
    }

    pub fn allocated_bytes(&self) -> usize {
        self.capacity_samples * std::mem::size_of::<f32>()
    }

    /// Append interleaved stereo samples. Extra samples beyond the logical
    /// window overwrite the oldest audio. Does not allocate.
    pub fn push_samples(&self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        let logical = self.logical_capacity().max(FRAME_SAMPLES);
        let physical = self.capacity_samples;
        let mut write = self.write_pos.load(Ordering::Relaxed);
        for sample in samples {
            let index = (write as usize) % physical;
            self.samples[index].store(sample.to_bits(), Ordering::Relaxed);
            write = write.wrapping_add(1);
        }
        self.write_pos.store(write, Ordering::Release);
        let filled = self.filled.load(Ordering::Relaxed);
        let next = filled.saturating_add(samples.len()).min(logical);
        self.filled.store(next, Ordering::Release);
    }

    pub fn clear(&self) {
        self.filled.store(0, Ordering::Release);
    }

    /// Copy the current window without interrupting capture.
    pub fn snapshot(&self) -> Vec<f32> {
        loop {
            let write = self.write_pos.load(Ordering::Acquire);
            let filled = self.filled_samples();
            if filled == 0 {
                return Vec::new();
            }
            let physical = self.capacity_samples;
            let start = write.wrapping_sub(filled as u64);
            let mut out = vec![0.0f32; filled];
            for (offset, slot) in out.iter_mut().enumerate() {
                let index = (start.wrapping_add(offset as u64) as usize) % physical;
                *slot = f32::from_bits(self.samples[index].load(Ordering::Relaxed));
            }
            let write_after = self.write_pos.load(Ordering::Acquire);
            let overwritten = write_after.wrapping_sub(write) as usize;
            if overwritten == 0 || filled < physical || overwritten + filled <= physical {
                return out;
            }
            // Writer wrapped over the region we copied; retry.
        }
    }
}

pub fn clamp_duration(duration_secs: u32) -> EngineResult<u32> {
    if (MIN_DURATION_SECS..=MAX_DURATION_SECS).contains(&duration_secs) {
        Ok(duration_secs)
    } else {
        Err(EngineError::InvalidDuration {
            min: MIN_DURATION_SECS,
            max: MAX_DURATION_SECS,
        })
    }
}

pub fn samples_for_duration(duration_secs: u32) -> usize {
    duration_secs as usize * SAMPLE_RATE as usize * FRAME_SAMPLES
}

pub fn bytes_for_duration(duration_secs: u32) -> usize {
    samples_for_duration(duration_secs) * std::mem::size_of::<f32>()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stereo_ramp(frames: usize, start: f32) -> Vec<f32> {
        let mut out = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let value = start + frame as f32;
            out.push(value);
            out.push(value + 0.5);
        }
        out
    }

    #[test]
    fn allocation_matches_requested_window() {
        let buffer = RollingBuffer::new(DEFAULT_DURATION_SECS).unwrap();
        assert_eq!(buffer.duration_secs(), 10);
        assert_eq!(
            buffer.allocated_bytes(),
            bytes_for_duration(DEFAULT_DURATION_SECS)
        );
        assert!((bytes_for_duration(5) as f32 / 1_000_000.0 - 1.92).abs() < 0.05);
        assert!((bytes_for_duration(10) as f32 / 1_000_000.0 - 3.84).abs() < 0.05);
        assert!((bytes_for_duration(300) as f32 / 1_000_000.0 - 115.2).abs() < 0.2);
        assert_eq!(BYTES_PER_SECOND, 384_000);
    }

    #[test]
    fn wraparound_keeps_most_recent_window() {
        let buffer = RollingBuffer::new(5).unwrap();
        let capacity_frames = buffer.logical_capacity() / 2;
        let first = stereo_ramp(capacity_frames, 0.0);
        buffer.push_samples(&first);
        assert_eq!(buffer.filled_frames(), capacity_frames);

        let extra_frames = 100;
        let extra = stereo_ramp(extra_frames, capacity_frames as f32);
        buffer.push_samples(&extra);

        let snapshot = buffer.snapshot();
        assert_eq!(snapshot.len(), buffer.logical_capacity());
        let expected = stereo_ramp(capacity_frames, extra_frames as f32);
        assert_eq!(snapshot, expected);
    }

    #[test]
    fn duration_accuracy_matches_sample_count() {
        let buffer = RollingBuffer::new(5).unwrap();
        let frames = SAMPLE_RATE as usize * 2; // 2 seconds
        buffer.push_samples(&stereo_ramp(frames, 0.0));
        assert!((buffer.duration_filled_secs() - 2.0).abs() < 0.0001);
        assert!((buffer.fill_ratio() - 0.4).abs() < 0.0001);
    }

    #[test]
    fn clear_resets_fill_without_reallocating() {
        let buffer = RollingBuffer::new(5).unwrap();
        buffer.push_samples(&stereo_ramp(64, 1.0));
        assert!(buffer.filled_samples() > 0);
        buffer.clear();
        assert_eq!(buffer.filled_samples(), 0);
        assert!(buffer.snapshot().is_empty());
        assert_eq!(buffer.allocated_bytes(), bytes_for_duration(5));
    }

    #[test]
    fn snapshot_does_not_interrupt_or_mutate_capture() {
        let buffer = RollingBuffer::new(5).unwrap();
        let samples = stereo_ramp(32, 3.0);
        buffer.push_samples(&samples);
        let first = buffer.snapshot();
        buffer.push_samples(&stereo_ramp(8, 100.0));
        let second = buffer.snapshot();
        assert_eq!(first, samples);
        assert_eq!(second.len(), samples.len() + 16);
        assert_eq!(&second[..samples.len()], samples.as_slice());
        assert_eq!(buffer.filled_samples(), second.len());
    }

    #[test]
    fn rejects_out_of_range_duration() {
        assert!(RollingBuffer::new(4).is_err());
        assert!(RollingBuffer::new(301).is_err());
        let buffer = RollingBuffer::new(10).unwrap();
        assert!(buffer.set_duration_secs(3).is_err());
        buffer.set_duration_secs(5).unwrap();
        assert_eq!(buffer.duration_secs(), 5);
        assert!(buffer.set_duration_secs(30).is_err());
    }

    #[test]
    fn shrinking_duration_drops_oldest_audio() {
        let buffer = RollingBuffer::new(10).unwrap();
        let frames = SAMPLE_RATE as usize * 8;
        buffer.push_samples(&stereo_ramp(frames, 0.0));
        buffer.set_duration_secs(5).unwrap();
        assert_eq!(buffer.filled_frames(), SAMPLE_RATE as usize * 5);
        let snapshot = buffer.snapshot();
        let expected_start = (frames - SAMPLE_RATE as usize * 5) as f32;
        assert_eq!(snapshot[0], expected_start);
    }

    #[test]
    fn five_minute_window_accepts_max_duration() {
        let buffer = RollingBuffer::new(MAX_DURATION_SECS).unwrap();
        assert_eq!(buffer.duration_secs(), 300);
        assert_eq!(buffer.allocated_bytes(), bytes_for_duration(300));
    }
}

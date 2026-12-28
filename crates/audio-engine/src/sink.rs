//! Downstream mixer sinks and the live mixed-output tap.
//!
//! Milestone 5 can attach a Virtual Audio Cable render endpoint to
//! [`MixedOutputTap`] without rewriting the mixer.

use std::sync::Arc;

use parking_lot::Mutex;

use crate::error::EngineResult;
use crate::format::CHANNELS;
use crate::spsc::SpscSampleRing;

/// Format requested by a mixer sink. Internal mix frames stay 48 kHz stereo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MixerSinkFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

impl Default for MixerSinkFormat {
    fn default() -> Self {
        Self {
            sample_rate: crate::format::SAMPLE_RATE,
            channels: CHANNELS,
        }
    }
}

/// Destination for live mixed 48 kHz stereo `f32` frames.
///
/// Implementations used on the audio thread must not allocate, block, or touch disk.
pub trait MixerSink: Send {
    fn format(&self) -> MixerSinkFormat;
    fn write_stereo_48k(&mut self, frames: &[f32]) -> EngineResult<()>;
}

/// Sink that discards mixed frames. Used when no physical monitor is attached.
#[derive(Debug, Default)]
pub struct NullSink;

impl MixerSink for NullSink {
    fn format(&self) -> MixerSinkFormat {
        MixerSinkFormat::default()
    }

    fn write_stereo_48k(&mut self, _frames: &[f32]) -> EngineResult<()> {
        Ok(())
    }
}

/// Records mixed frames for deterministic tests.
#[derive(Debug, Default)]
pub struct MockRenderSink {
    written: Mutex<Vec<f32>>,
}

impl MockRenderSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn written(&self) -> Vec<f32> {
        self.written.lock().clone()
    }

    pub fn clear(&self) {
        self.written.lock().clear();
    }
}

impl MixerSink for MockRenderSink {
    fn format(&self) -> MixerSinkFormat {
        MixerSinkFormat::default()
    }

    fn write_stereo_48k(&mut self, frames: &[f32]) -> EngineResult<()> {
        self.written.lock().extend_from_slice(frames);
        Ok(())
    }
}

/// Shared mock sink so tests can inspect output after the mixer thread writes.
#[derive(Clone, Default)]
pub struct SharedMockRenderSink {
    inner: Arc<MockRenderSink>,
}

impl SharedMockRenderSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn written(&self) -> Vec<f32> {
        self.inner.written()
    }

    pub fn clear(&self) {
        self.inner.clear();
    }

    pub fn push(&self, frames: &[f32]) {
        self.inner.written.lock().extend_from_slice(frames);
    }
}

/// Lock-free tap of the live mixed output. Milestone 5 pulls from this ring.
pub struct MixedOutputTap {
    ring: SpscSampleRing,
}

impl MixedOutputTap {
    pub fn new(capacity_samples: usize) -> Self {
        Self {
            ring: SpscSampleRing::new(capacity_samples),
        }
    }

    pub fn push(&self, frames: &[f32]) -> usize {
        self.ring.push(frames)
    }

    pub fn pull(&self, dst: &mut [f32]) -> usize {
        self.ring.pop(dst)
    }

    pub fn pull_or_silence(&self, dst: &mut [f32]) -> usize {
        self.ring.pop_or_silence(dst)
    }

    pub fn available(&self) -> usize {
        self.ring.available()
    }

    pub fn clear(&self) {
        self.ring.clear();
    }
}

impl Default for MixedOutputTap {
    fn default() -> Self {
        Self::new(48_000 * CHANNELS as usize / 4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_sink_records_frames() {
        let mut sink = MockRenderSink::new();
        sink.write_stereo_48k(&[0.2, -0.2]).unwrap();
        assert_eq!(sink.written(), vec![0.2, -0.2]);
    }

    #[test]
    fn output_tap_round_trip() {
        let tap = MixedOutputTap::new(16);
        assert_eq!(tap.push(&[0.1, 0.2, 0.3, 0.4]), 4);
        let mut dst = [0.0f32; 4];
        assert_eq!(tap.pull(&mut dst), 4);
        assert_eq!(dst, [0.1, 0.2, 0.3, 0.4]);
    }
}

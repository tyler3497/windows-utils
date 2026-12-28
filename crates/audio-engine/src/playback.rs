//! Preview playback for edited clips.
//!
//! The audio thread only reads PCM and advances an atomic playhead. Position
//! callbacks run on a separate watcher thread so UI work cannot stall WASAPI.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::error::{EngineError, EngineResult};
use crate::format::{CHANNELS, SAMPLE_RATE};

/// Playback transport state reported to the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackStatus {
    Stopped,
    Playing,
    Paused,
}

impl PlaybackStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Playing => "playing",
            Self::Paused => "paused",
        }
    }
}

/// Snapshot of preview playback for IPC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackSnapshot {
    pub status: String,
    pub position_seconds: f32,
    pub duration_seconds: f32,
    pub selection_start: Option<f32>,
    pub selection_end: Option<f32>,
    pub preview_selection: bool,
    pub looping: bool,
}

/// Shared playhead state read by the audio thread and the UI watcher.
#[derive(Debug)]
pub struct SharedPlayhead {
    samples: Mutex<Arc<Vec<f32>>>,
    position_frames: AtomicU64,
    end_frames: AtomicU64,
    status: Mutex<PlaybackStatus>,
    selection_start: AtomicU64,
    selection_end: AtomicU64,
    has_selection: AtomicBool,
    preview_selection: AtomicBool,
    looping: AtomicBool,
    stop: AtomicBool,
}

impl SharedPlayhead {
    fn new() -> Self {
        Self {
            samples: Mutex::new(Arc::new(Vec::new())),
            position_frames: AtomicU64::new(0),
            end_frames: AtomicU64::new(0),
            status: Mutex::new(PlaybackStatus::Stopped),
            selection_start: AtomicU64::new(0),
            selection_end: AtomicU64::new(0),
            has_selection: AtomicBool::new(false),
            preview_selection: AtomicBool::new(false),
            looping: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        }
    }

    pub fn samples(&self) -> Arc<Vec<f32>> {
        self.samples.lock().clone()
    }

    pub fn position_frames(&self) -> u64 {
        self.position_frames.load(Ordering::Acquire)
    }

    pub fn set_position_frames(&self, frames: u64) {
        let end = self.end_frames.load(Ordering::Acquire);
        self.position_frames
            .store(frames.min(end), Ordering::Release);
    }

    pub fn advance_frames(&self, frames: u64) -> bool {
        let end = self.playback_end_frames();
        let current = self.position_frames.load(Ordering::Acquire);
        if self.looping.load(Ordering::Acquire) {
            let start = self.playback_start_frames();
            let span = end.saturating_sub(start).max(1);
            let offset = current.saturating_sub(start).saturating_add(frames) % span;
            self.position_frames
                .store(start.saturating_add(offset), Ordering::Release);
            return false;
        }
        let next = current.saturating_add(frames).min(end);
        self.position_frames.store(next, Ordering::Release);
        next >= end
    }

    pub fn playback_end_frames(&self) -> u64 {
        if self.preview_selection.load(Ordering::Acquire)
            && self.has_selection.load(Ordering::Acquire)
        {
            self.selection_end.load(Ordering::Acquire)
        } else {
            self.end_frames.load(Ordering::Acquire)
        }
    }

    pub fn playback_start_frames(&self) -> u64 {
        if self.preview_selection.load(Ordering::Acquire)
            && self.has_selection.load(Ordering::Acquire)
        {
            self.selection_start.load(Ordering::Acquire)
        } else {
            0
        }
    }

    pub fn fill_buffer(&self, dst: &mut [f32]) -> usize {
        let samples = self.samples();
        let channels = CHANNELS as usize;
        let frames_wanted = dst.len() / channels;
        if samples.is_empty() || frames_wanted == 0 {
            dst.fill(0.0);
            return 0;
        }
        let looping = self.looping.load(Ordering::Acquire);
        let loop_start = self.playback_start_frames() as usize;
        let end = self.playback_end_frames() as usize;
        let mut cursor = self.position_frames.load(Ordering::Acquire) as usize;
        let mut written = 0usize;
        while written < frames_wanted {
            if cursor >= end {
                if looping && end > loop_start {
                    cursor = loop_start;
                } else {
                    break;
                }
            }
            let available = end.saturating_sub(cursor);
            if available == 0 {
                break;
            }
            let frames = (frames_wanted - written).min(available);
            let src_start = cursor * channels;
            let src_end = src_start + frames * channels;
            let dst_start = written * channels;
            if src_end <= samples.len() {
                dst[dst_start..dst_start + frames * channels]
                    .copy_from_slice(&samples[src_start..src_end]);
            } else {
                break;
            }
            written += frames;
            cursor += frames;
        }
        if written * channels < dst.len() {
            dst[written * channels..].fill(0.0);
        }
        written
    }

    pub fn status(&self) -> PlaybackStatus {
        *self.status.lock()
    }

    pub fn set_status(&self, status: PlaybackStatus) {
        *self.status.lock() = status;
    }

    pub fn snapshot(&self) -> PlaybackSnapshot {
        let frames = self.end_frames.load(Ordering::Acquire);
        let position = self.position_frames.load(Ordering::Acquire);
        let has_selection = self.has_selection.load(Ordering::Acquire);
        PlaybackSnapshot {
            status: self.status.lock().as_str().to_string(),
            position_seconds: frames_to_seconds(position),
            duration_seconds: frames_to_seconds(frames),
            selection_start: has_selection
                .then(|| frames_to_seconds(self.selection_start.load(Ordering::Acquire))),
            selection_end: has_selection
                .then(|| frames_to_seconds(self.selection_end.load(Ordering::Acquire))),
            preview_selection: self.preview_selection.load(Ordering::Acquire),
            looping: self.looping.load(Ordering::Acquire),
        }
    }
}

/// Records samples consumed by the mock sink so tests can inspect output.
#[derive(Debug, Default)]
pub struct MockPlaybackSink {
    written: Mutex<Vec<f32>>,
}

impl MockPlaybackSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn written(&self) -> Vec<f32> {
        self.written.lock().clone()
    }

    pub fn clear(&self) {
        self.written.lock().clear();
    }

    pub(crate) fn push(&self, samples: &[f32]) {
        self.written.lock().extend_from_slice(samples);
    }
}

enum PlaybackBackend {
    #[cfg(windows)]
    Windows,
    Mock {
        sink: Arc<MockPlaybackSink>,
    },
}

struct ActivePlayback {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

type PlayheadCallback = Box<dyn Fn(PlaybackSnapshot) + Send + Sync>;

/// Dedicated preview playback engine with a mock sink for tests.
pub struct PlaybackEngine {
    playhead: Arc<SharedPlayhead>,
    backend: PlaybackBackend,
    active: Mutex<Option<ActivePlayback>>,
    watcher: Mutex<Option<JoinHandle<()>>>,
    watcher_stop: Arc<AtomicBool>,
    callback: Arc<Mutex<Option<PlayheadCallback>>>,
    last_error: Mutex<Option<String>>,
}

impl PlaybackEngine {
    pub fn new() -> EngineResult<Self> {
        #[cfg(windows)]
        let backend = PlaybackBackend::Windows;
        #[cfg(not(windows))]
        let backend = PlaybackBackend::Mock {
            sink: Arc::new(MockPlaybackSink::new()),
        };
        Ok(Self::with_backend(backend))
    }

    pub fn mock() -> Self {
        Self::with_backend(PlaybackBackend::Mock {
            sink: Arc::new(MockPlaybackSink::new()),
        })
    }

    fn with_backend(backend: PlaybackBackend) -> Self {
        Self {
            playhead: Arc::new(SharedPlayhead::new()),
            backend,
            active: Mutex::new(None),
            watcher: Mutex::new(None),
            watcher_stop: Arc::new(AtomicBool::new(false)),
            callback: Arc::new(Mutex::new(None)),
            last_error: Mutex::new(None),
        }
    }

    pub fn mock_sink(&self) -> Option<Arc<MockPlaybackSink>> {
        match &self.backend {
            PlaybackBackend::Mock { sink } => Some(sink.clone()),
            #[cfg(windows)]
            PlaybackBackend::Windows => None,
        }
    }

    pub fn set_playhead_callback(
        &self,
        callback: impl Fn(PlaybackSnapshot) + Send + Sync + 'static,
    ) {
        *self.callback.lock() = Some(Box::new(callback));
        self.ensure_watcher();
    }

    pub fn load(&self, samples: Vec<f32>) -> EngineResult<PlaybackSnapshot> {
        self.stop_stream();
        let frames = (samples.len() / CHANNELS as usize) as u64;
        *self.playhead.samples.lock() = Arc::new(samples);
        self.playhead.end_frames.store(frames, Ordering::Release);
        self.playhead.position_frames.store(0, Ordering::Release);
        self.playhead
            .preview_selection
            .store(false, Ordering::Release);
        self.playhead.looping.store(false, Ordering::Release);
        *self.playhead.status.lock() = PlaybackStatus::Stopped;
        Ok(self.playhead.snapshot())
    }

    pub fn play(&self) -> EngineResult<PlaybackSnapshot> {
        self.ensure_loaded()?;
        self.playhead
            .preview_selection
            .store(false, Ordering::Release);
        let end = self.playhead.end_frames.load(Ordering::Acquire);
        if self.playhead.position_frames.load(Ordering::Acquire) >= end {
            self.playhead.position_frames.store(0, Ordering::Release);
        }
        *self.playhead.status.lock() = PlaybackStatus::Playing;
        self.start_stream()?;
        Ok(self.playhead.snapshot())
    }

    pub fn pause(&self) -> EngineResult<PlaybackSnapshot> {
        if *self.playhead.status.lock() == PlaybackStatus::Playing {
            *self.playhead.status.lock() = PlaybackStatus::Paused;
            self.stop_stream();
        }
        Ok(self.playhead.snapshot())
    }

    pub fn stop(&self) -> EngineResult<PlaybackSnapshot> {
        self.stop_stream();
        *self.playhead.status.lock() = PlaybackStatus::Stopped;
        self.playhead.position_frames.store(0, Ordering::Release);
        self.playhead
            .preview_selection
            .store(false, Ordering::Release);
        Ok(self.playhead.snapshot())
    }

    pub fn seek(&self, seconds: f32) -> EngineResult<PlaybackSnapshot> {
        self.ensure_loaded()?;
        let frames = seconds_to_frames(seconds.max(0.0));
        self.playhead.set_position_frames(frames);
        Ok(self.playhead.snapshot())
    }

    pub fn set_selection(&self, start: Option<f32>, end: Option<f32>) -> PlaybackSnapshot {
        match (start, end) {
            (Some(start), Some(end)) if end > start => {
                let start_frames = seconds_to_frames(start.max(0.0));
                let end_frames = seconds_to_frames(end.max(0.0))
                    .min(self.playhead.end_frames.load(Ordering::Acquire));
                self.playhead
                    .selection_start
                    .store(start_frames, Ordering::Release);
                self.playhead
                    .selection_end
                    .store(end_frames.max(start_frames), Ordering::Release);
                self.playhead.has_selection.store(true, Ordering::Release);
            }
            _ => {
                self.playhead.has_selection.store(false, Ordering::Release);
                self.playhead
                    .preview_selection
                    .store(false, Ordering::Release);
            }
        }
        self.playhead.snapshot()
    }

    pub fn set_looping(&self, looping: bool) -> PlaybackSnapshot {
        self.playhead.looping.store(looping, Ordering::Release);
        self.playhead.snapshot()
    }

    pub fn preview_selection(&self) -> EngineResult<PlaybackSnapshot> {
        self.ensure_loaded()?;
        if !self.playhead.has_selection.load(Ordering::Acquire) {
            return Err(EngineError::Message(
                "Select a range on the waveform before previewing the selection.".into(),
            ));
        }
        let start = self.playhead.selection_start.load(Ordering::Acquire);
        self.playhead
            .position_frames
            .store(start, Ordering::Release);
        self.playhead
            .preview_selection
            .store(true, Ordering::Release);
        *self.playhead.status.lock() = PlaybackStatus::Playing;
        self.start_stream()?;
        Ok(self.playhead.snapshot())
    }

    /// Advance the mock sink by `frames` without waiting on a real device.
    pub fn pump_mock(&self, frames: u64) -> EngineResult<PlaybackSnapshot> {
        let sink = self.mock_sink().ok_or_else(|| {
            EngineError::Message("pump_mock is only available on the mock playback backend".into())
        })?;
        if *self.playhead.status.lock() != PlaybackStatus::Playing {
            return Ok(self.playhead.snapshot());
        }
        let mut buffer = vec![0.0f32; frames as usize * CHANNELS as usize];
        let written = self.playhead.fill_buffer(&mut buffer);
        if written > 0 {
            sink.push(&buffer[..written * CHANNELS as usize]);
        }
        let finished = self.playhead.advance_frames(frames);
        if finished {
            *self.playhead.status.lock() = PlaybackStatus::Stopped;
            self.playhead
                .preview_selection
                .store(false, Ordering::Release);
        }
        Ok(self.playhead.snapshot())
    }

    pub fn snapshot(&self) -> PlaybackSnapshot {
        self.playhead.snapshot()
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().clone()
    }

    pub fn playhead(&self) -> Arc<SharedPlayhead> {
        self.playhead.clone()
    }

    pub fn recover_output(&self) -> EngineResult<()> {
        if *self.playhead.status.lock() != PlaybackStatus::Playing {
            return Ok(());
        }
        if self.active.lock().is_some() {
            return Ok(());
        }
        self.start_stream()
    }

    pub fn shutdown(&self) {
        self.stop_stream();
        self.watcher_stop.store(true, Ordering::Release);
        if let Some(join) = self.watcher.lock().take() {
            let _ = join.join();
        }
        *self.playhead.status.lock() = PlaybackStatus::Stopped;
        info!("preview playback shut down");
    }

    fn ensure_loaded(&self) -> EngineResult<()> {
        if self.playhead.end_frames.load(Ordering::Acquire) == 0 {
            return Err(EngineError::NothingLoaded);
        }
        Ok(())
    }

    fn start_stream(&self) -> EngineResult<()> {
        self.stop_stream();
        self.playhead.stop.store(false, Ordering::Release);
        let stop = Arc::new(AtomicBool::new(false));
        let playhead = self.playhead.clone();
        let join = match &self.backend {
            #[cfg(windows)]
            PlaybackBackend::Windows => {
                crate::windows_backend::spawn_playback(playhead, stop.clone())?
            }
            PlaybackBackend::Mock { .. } => spawn_mock_idle(stop.clone()),
        };
        *self.active.lock() = Some(ActivePlayback {
            stop,
            join: Some(join),
        });
        self.ensure_watcher();
        Ok(())
    }

    fn stop_stream(&self) {
        if let Some(mut active) = self.active.lock().take() {
            active.stop.store(true, Ordering::Release);
            self.playhead.stop.store(true, Ordering::Release);
            if let Some(join) = active.join.take() {
                let _ = join.join();
            }
        }
    }

    fn ensure_watcher(&self) {
        let mut watcher = self.watcher.lock();
        if watcher.is_some() {
            return;
        }
        self.watcher_stop.store(false, Ordering::Release);
        let stop = self.watcher_stop.clone();
        let playhead = self.playhead.clone();
        let callback = self.callback.clone();
        match thread::Builder::new()
            .name("playback-playhead".into())
            .spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    if let Some(callback) = callback.lock().as_ref() {
                        callback(playhead.snapshot());
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            }) {
            Ok(handle) => *watcher = Some(handle),
            Err(err) => {
                warn!(error = %err, "failed to start playhead watcher");
                *self.last_error.lock() = Some(err.to_string());
            }
        }
    }
}

impl Drop for PlaybackEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn spawn_mock_idle(stop: Arc<AtomicBool>) -> JoinHandle<()> {
    thread::Builder::new()
        .name("mock-playback".into())
        .spawn(move || {
            while !stop.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(10));
            }
        })
        .unwrap_or_else(|_| thread::spawn(|| {}))
}

pub fn frames_to_seconds(frames: u64) -> f32 {
    frames as f32 / SAMPLE_RATE as f32
}

pub fn seconds_to_frames(seconds: f32) -> u64 {
    (seconds.max(0.0) * SAMPLE_RATE as f32).round() as u64
}

/// Mix a rendered buffer into a device buffer, converting channel counts.
pub fn write_frames_as_device(
    src_stereo: &[f32],
    dst: &mut [u8],
    channels: u16,
    bits_per_sample: u16,
    float: bool,
) {
    let src_frames = src_stereo.len() / CHANNELS as usize;
    let dst_channels = channels.max(1) as usize;
    for frame in 0..src_frames {
        let left = src_stereo.get(frame * 2).copied().unwrap_or(0.0);
        let right = src_stereo.get(frame * 2 + 1).copied().unwrap_or(left);
        for channel in 0..dst_channels {
            let sample = if channel == 0 {
                left
            } else if channel == 1 {
                right
            } else {
                0.0
            };
            let index = frame * dst_channels + channel;
            write_sample(dst, index, sample, bits_per_sample, float);
        }
    }
}

fn write_sample(dst: &mut [u8], index: usize, sample: f32, bits_per_sample: u16, float: bool) {
    let clipped = sample.clamp(-1.0, 1.0);
    if float {
        let offset = index * 4;
        if offset + 4 <= dst.len() {
            dst[offset..offset + 4].copy_from_slice(&clipped.to_le_bytes());
        }
        return;
    }
    match bits_per_sample {
        16 => {
            let offset = index * 2;
            if offset + 2 <= dst.len() {
                let value = (clipped * 32767.0).round() as i16;
                dst[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
            }
        }
        32 => {
            let offset = index * 4;
            if offset + 4 <= dst.len() {
                let value = (clipped * 2_147_483_647.0).round() as i32;
                dst[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
        _ => {}
    }
}

/// Device mix format used by the WASAPI renderer.
#[derive(Debug, Clone, Copy)]
pub struct PlaybackDeviceFormat {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub float: bool,
}

/// Atomic volume reserved for later milestones; preview currently uses recipe gain.
#[allow(dead_code)]
static PREVIEW_VOLUME: AtomicU32 = AtomicU32::new(0x3f80_0000);

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(frames: usize) -> Vec<f32> {
        let mut samples = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let value = (frame as f32 / frames as f32) * 0.5;
            samples.push(value);
            samples.push(-value);
        }
        samples
    }

    #[test]
    fn mock_play_pause_seek_and_stop() {
        let engine = PlaybackEngine::mock();
        engine.load(tone(4_800)).unwrap();
        assert_eq!(engine.snapshot().status, "stopped");
        assert!((engine.snapshot().duration_seconds - 0.1).abs() < 0.001);

        engine.play().unwrap();
        engine.pump_mock(480).unwrap();
        let playing = engine.snapshot();
        assert_eq!(playing.status, "playing");
        assert!((playing.position_seconds - 0.01).abs() < 0.001);

        engine.pause().unwrap();
        let paused = engine.snapshot();
        assert_eq!(paused.status, "paused");
        let paused_at = paused.position_seconds;
        engine.pump_mock(480).unwrap();
        assert!((engine.snapshot().position_seconds - paused_at).abs() < f32::EPSILON);

        engine.seek(0.05).unwrap();
        assert!((engine.snapshot().position_seconds - 0.05).abs() < 0.001);

        engine.play().unwrap();
        engine.stop().unwrap();
        let stopped = engine.snapshot();
        assert_eq!(stopped.status, "stopped");
        assert_eq!(stopped.position_seconds, 0.0);
        engine.shutdown();
    }

    #[test]
    fn selection_preview_stops_at_selection_end() {
        let engine = PlaybackEngine::mock();
        engine.load(tone(4_800)).unwrap();
        engine.set_selection(Some(0.02), Some(0.04));
        engine.preview_selection().unwrap();
        engine.pump_mock(480).unwrap();
        engine.pump_mock(480).unwrap();
        let snapshot = engine.pump_mock(480).unwrap();
        assert_eq!(snapshot.status, "stopped");
        assert!((snapshot.position_seconds - 0.04).abs() < 0.002);
        engine.shutdown();
    }

    #[test]
    fn mock_sink_records_played_samples() {
        let engine = PlaybackEngine::mock();
        let samples = tone(960);
        engine.load(samples.clone()).unwrap();
        engine.play().unwrap();
        engine.pump_mock(960).unwrap();
        let written = engine.mock_sink().unwrap().written();
        assert_eq!(written.len(), samples.len());
        assert_eq!(written, samples);
        engine.shutdown();
    }

    #[test]
    fn looping_preview_wraps_instead_of_stopping() {
        let engine = PlaybackEngine::mock();
        engine.load(tone(960)).unwrap();
        engine.set_looping(true);
        engine.play().unwrap();
        engine.pump_mock(960).unwrap();
        engine.pump_mock(480).unwrap();
        let snapshot = engine.snapshot();
        assert_eq!(snapshot.status, "playing");
        assert!(snapshot.looping);
        assert!(snapshot.position_seconds < 0.02);
        engine.shutdown();
    }
}

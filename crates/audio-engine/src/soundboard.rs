//! Polyphonic soundboard mixer and playback engine.
//!
//! Voices read pre-decoded 48 kHz stereo `f32` buffers. The render path never
//! allocates, takes blocking locks, or touches disk. Milestone 4 can pull the
//! mixed frames can be copied to a second monitor output without advancing voices twice.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::error::{EngineError, EngineResult};
use crate::format::{CHANNELS, SAMPLE_RATE};
use crate::playback::MockPlaybackSink;
use crate::spsc::SpscSampleRing;

/// Maximum simultaneous soundboard voices.
pub const MAX_VOICES: usize = 32;
/// Gain ramp length in frames (~5 ms at 48 kHz).
pub const GAIN_RAMP_FRAMES: u32 = 240;
/// Soft-clip knee. Sums below this pass through unchanged.
const SOFT_CLIP_KNEE: f32 = 0.95;
/// Per-button and master volume ceiling (500%).
pub const MAX_SOUNDBOARD_VOLUME: f32 = 5.0;
const COMMAND_CAPACITY: usize = 128;
const ID_BYTES: usize = 64;
const FANOUT_BLOCK_FRAMES: usize = 480;
const FANOUT_RING_SAMPLES: usize = 48_000;

/// Status of the optional second soundboard output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum SoundboardMonitorStatus {
    #[default]
    Off,
    Playing,
    SameDevice,
    Missing,
    Error,
}

impl SoundboardMonitorStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Playing => "playing",
            Self::SameDevice => "sameDevice",
            Self::Missing => "missing",
            Self::Error => "error",
        }
    }
}

/// Copy a mixed block to the primary buffer and optionally to a monitor buffer.
pub fn fanout_soundboard_block(
    mixed: &[f32],
    primary: &mut [f32],
    monitor: Option<&mut [f32]>,
    monitor_volume: f32,
) {
    let count = mixed.len().min(primary.len());
    primary[..count].copy_from_slice(&mixed[..count]);
    if count < primary.len() {
        primary[count..].fill(0.0);
    }
    if let Some(monitor) = monitor {
        let volume = clamp_soundboard_volume(monitor_volume);
        let monitor_count = mixed.len().min(monitor.len());
        for index in 0..monitor_count {
            let sample = mixed[index] * volume;
            monitor[index] = if sample.is_finite() { sample } else { 0.0 };
        }
        if monitor_count < monitor.len() {
            monitor[monitor_count..].fill(0.0);
        }
    }
}

/// Pull 48 kHz stereo frames for a WASAPI render thread.
pub trait SoundboardFrameSource: Send + Sync {
    fn fill_frames(&self, dst: &mut [f32]);
}

impl SoundboardFrameSource for SharedMixer {
    fn fill_frames(&self, dst: &mut [f32]) {
        self.try_render_block(dst);
    }
}

/// Reads already-mixed frames from a ring, padding underruns with silence.
pub struct RingFrameSource {
    ring: Arc<SpscSampleRing>,
}

impl RingFrameSource {
    pub fn new(ring: Arc<SpscSampleRing>) -> Self {
        Self { ring }
    }
}

impl SoundboardFrameSource for RingFrameSource {
    fn fill_frames(&self, dst: &mut [f32]) {
        self.ring.pop_or_silence(dst);
    }
}

/// How a newly triggered clip interacts with voices that are already playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum OverlapMode {
    #[default]
    AllowOverlap,
    StopPrevious,
    PreventDuplicate,
}

impl OverlapMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AllowOverlap => "allowOverlap",
            Self::StopPrevious => "stopPrevious",
            Self::PreventDuplicate => "preventDuplicate",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "stopPrevious" | "StopPrevious" | "stop_previous" => Self::StopPrevious,
            "preventDuplicate" | "PreventDuplicate" | "prevent_duplicate" => Self::PreventDuplicate,
            _ => Self::AllowOverlap,
        }
    }
}

/// One active soundboard voice reported to the UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundboardVoiceSnapshot {
    pub voice_id: u32,
    pub button_id: String,
    pub clip_id: String,
    pub status: String,
    pub looping: bool,
    pub volume: f32,
    pub position_seconds: f32,
    pub duration_seconds: f32,
    pub progress: f32,
}

/// Lightweight playback snapshot for IPC and tests.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SoundboardPlaybackSnapshot {
    pub voices: Vec<SoundboardVoiceSnapshot>,
    pub master_volume: f32,
    pub overlap_mode: String,
    pub active_voice_count: usize,
}

/// Pre-decoded clip PCM shared by every voice that plays it.
#[derive(Clone)]
pub struct CachedClipPcm {
    pub clip_id: Arc<str>,
    pub samples: Arc<Vec<f32>>,
}

impl CachedClipPcm {
    pub fn new(clip_id: impl Into<Arc<str>>, samples: Vec<f32>) -> Self {
        Self {
            clip_id: clip_id.into(),
            samples: Arc::new(samples),
        }
    }

    pub fn frames(&self) -> usize {
        self.samples.len() / CHANNELS as usize
    }
}

/// Request to start a voice. PCM must already be decoded on a worker thread.
#[derive(Clone)]
pub struct PlayVoiceRequest {
    pub button_id: Arc<str>,
    pub clip_id: Arc<str>,
    pub samples: Arc<Vec<f32>>,
    pub volume: f32,
    pub looping: bool,
    pub overlap: OverlapMode,
}

#[derive(Clone, Copy)]
struct FixedId {
    len: u8,
    bytes: [u8; ID_BYTES],
}

impl FixedId {
    fn empty() -> Self {
        Self {
            len: 0,
            bytes: [0; ID_BYTES],
        }
    }

    fn from_str(value: &str) -> Self {
        let mut id = Self::empty();
        let bytes = value.as_bytes();
        let len = bytes.len().min(ID_BYTES);
        id.bytes[..len].copy_from_slice(&bytes[..len]);
        id.len = len as u8;
        id
    }

    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len as usize]).unwrap_or("")
    }

    fn eq_str(&self, value: &str) -> bool {
        self.as_str() == value
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VoiceStatus {
    Idle,
    Playing,
    Paused,
    Stopping,
}

struct Voice {
    id: u32,
    status: VoiceStatus,
    button_id: FixedId,
    clip_id: FixedId,
    samples: Option<Arc<Vec<f32>>>,
    position: usize,
    frames: usize,
    volume: f32,
    target_volume: f32,
    gain: f32,
    target_gain: f32,
    looping: bool,
}

impl Voice {
    fn idle() -> Self {
        Self {
            id: 0,
            status: VoiceStatus::Idle,
            button_id: FixedId::empty(),
            clip_id: FixedId::empty(),
            samples: None,
            position: 0,
            frames: 0,
            volume: 1.0,
            target_volume: 1.0,
            gain: 0.0,
            target_gain: 0.0,
            looping: false,
        }
    }

    fn active(&self) -> bool {
        self.status != VoiceStatus::Idle
    }
}

enum MixerCommand {
    Play(PlayVoiceRequest),
    StopButton(FixedId),
    PauseButton(FixedId),
    ResumeButton(FixedId),
    RestartButton(FixedId),
    SetLoop { button_id: FixedId, looping: bool },
    SetButtonVolume { button_id: FixedId, volume: f32 },
    SetMasterVolume(f32),
    SetOverlap(OverlapMode),
    StopAll,
}

/// Pull-based voice mixer. The audio thread (or a future Milestone 4 mixer)
/// calls [`Self::render`] to fill 48 kHz stereo `f32` frames.
pub struct VoiceMixer {
    voices: [Voice; MAX_VOICES],
    next_voice_id: u32,
    master_volume: f32,
    master_current: f32,
    overlap: OverlapMode,
    ramp_step: f32,
}

impl VoiceMixer {
    pub fn new() -> Self {
        Self {
            voices: std::array::from_fn(|_| Voice::idle()),
            next_voice_id: 1,
            master_volume: 1.0,
            master_current: 1.0,
            overlap: OverlapMode::AllowOverlap,
            ramp_step: 1.0 / GAIN_RAMP_FRAMES as f32,
        }
    }

    pub fn overlap_mode(&self) -> OverlapMode {
        self.overlap
    }

    pub fn set_overlap_mode(&mut self, mode: OverlapMode) {
        self.overlap = mode;
    }

    pub fn master_volume(&self) -> f32 {
        self.master_volume
    }

    pub fn set_master_volume(&mut self, volume: f32) {
        self.master_volume = clamp_soundboard_volume(volume);
    }

    pub fn play(&mut self, request: PlayVoiceRequest) -> EngineResult<u32> {
        if request.samples.len() < CHANNELS as usize {
            return Err(EngineError::Message("soundboard clip PCM is empty".into()));
        }
        let overlap = request.overlap;
        match overlap {
            OverlapMode::StopPrevious => self.begin_stop_all(),
            OverlapMode::PreventDuplicate => {
                if self
                    .voices
                    .iter()
                    .any(|voice| voice.active() && voice.button_id.eq_str(&request.button_id))
                {
                    return Ok(0);
                }
            }
            OverlapMode::AllowOverlap => {}
        }
        let slot = self
            .voices
            .iter()
            .position(|voice| !voice.active())
            .ok_or_else(|| EngineError::Message("soundboard voice pool is full".into()))?;
        let frames = request.samples.len() / CHANNELS as usize;
        let id = self.next_voice_id;
        self.next_voice_id = self.next_voice_id.wrapping_add(1).max(1);
        let volume = clamp_soundboard_volume(request.volume);
        self.voices[slot] = Voice {
            id,
            status: VoiceStatus::Playing,
            button_id: FixedId::from_str(&request.button_id),
            clip_id: FixedId::from_str(&request.clip_id),
            samples: Some(request.samples),
            position: 0,
            frames,
            volume: 0.0,
            target_volume: volume,
            gain: 0.0,
            target_gain: 1.0,
            looping: request.looping,
        };
        Ok(id)
    }

    pub fn stop_button(&mut self, button_id: &str) {
        for voice in &mut self.voices {
            if voice.active() && voice.button_id.eq_str(button_id) {
                voice.status = VoiceStatus::Stopping;
                voice.target_gain = 0.0;
            }
        }
    }

    pub fn pause_button(&mut self, button_id: &str) {
        for voice in &mut self.voices {
            if voice.status == VoiceStatus::Playing && voice.button_id.eq_str(button_id) {
                voice.status = VoiceStatus::Paused;
            }
        }
    }

    pub fn resume_button(&mut self, button_id: &str) {
        for voice in &mut self.voices {
            if voice.status == VoiceStatus::Paused && voice.button_id.eq_str(button_id) {
                voice.status = VoiceStatus::Playing;
            }
        }
    }

    pub fn restart_button(&mut self, button_id: &str) {
        for voice in &mut self.voices {
            if voice.active() && voice.button_id.eq_str(button_id) {
                voice.position = 0;
                voice.status = VoiceStatus::Playing;
                voice.target_gain = 1.0;
            }
        }
    }

    pub fn set_loop(&mut self, button_id: &str, looping: bool) {
        for voice in &mut self.voices {
            if voice.active() && voice.button_id.eq_str(button_id) {
                voice.looping = looping;
            }
        }
    }

    pub fn set_button_volume(&mut self, button_id: &str, volume: f32) {
        let volume = clamp_soundboard_volume(volume);
        for voice in &mut self.voices {
            if voice.active() && voice.button_id.eq_str(button_id) {
                voice.target_volume = volume;
            }
        }
    }

    pub fn stop_all(&mut self) {
        self.begin_stop_all();
    }

    fn begin_stop_all(&mut self) {
        for voice in &mut self.voices {
            if voice.active() {
                voice.status = VoiceStatus::Stopping;
                voice.target_gain = 0.0;
            }
        }
    }

    /// Mix active voices into `dst` (interleaved stereo). `dst.len()` must be even.
    pub fn render(&mut self, dst: &mut [f32]) {
        dst.fill(0.0);
        let frames = dst.len() / CHANNELS as usize;
        for frame in 0..frames {
            self.master_current =
                ramp_towards(self.master_current, self.master_volume, self.ramp_step);
            let mut left = 0.0f32;
            let mut right = 0.0f32;
            for voice in &mut self.voices {
                if !voice.active() || voice.status == VoiceStatus::Paused {
                    continue;
                }
                voice.gain = ramp_towards(voice.gain, voice.target_gain, self.ramp_step);
                voice.volume = ramp_towards(voice.volume, voice.target_volume, self.ramp_step);
                if voice.status == VoiceStatus::Stopping && voice.gain <= f32::EPSILON {
                    *voice = Voice::idle();
                    continue;
                }
                let Some(samples) = voice.samples.as_ref() else {
                    *voice = Voice::idle();
                    continue;
                };
                if voice.position >= voice.frames {
                    if voice.looping && voice.status == VoiceStatus::Playing {
                        voice.position = 0;
                    } else {
                        voice.status = VoiceStatus::Stopping;
                        voice.target_gain = 0.0;
                        if voice.gain <= f32::EPSILON {
                            *voice = Voice::idle();
                        }
                        continue;
                    }
                }
                let index = voice.position * CHANNELS as usize;
                let gain = voice.gain * voice.volume;
                left += finite_sample(samples.get(index).copied().unwrap_or(0.0)) * gain;
                right += finite_sample(samples.get(index + 1).copied().unwrap_or(0.0)) * gain;
                voice.position += 1;
                if voice.position >= voice.frames && !voice.looping {
                    voice.status = VoiceStatus::Stopping;
                    voice.target_gain = 0.0;
                }
            }
            let out = frame * CHANNELS as usize;
            dst[out] = soft_clip(left * self.master_current);
            dst[out + 1] = soft_clip(right * self.master_current);
        }
    }

    pub fn snapshot(&self) -> SoundboardPlaybackSnapshot {
        let mut voices = Vec::new();
        for voice in &self.voices {
            if !voice.active() {
                continue;
            }
            let duration = frames_to_seconds(voice.frames as u64);
            let position = frames_to_seconds(voice.position as u64);
            let progress = if voice.frames == 0 {
                0.0
            } else {
                (voice.position as f32 / voice.frames as f32).clamp(0.0, 1.0)
            };
            voices.push(SoundboardVoiceSnapshot {
                voice_id: voice.id,
                button_id: voice.button_id.as_str().to_string(),
                clip_id: voice.clip_id.as_str().to_string(),
                status: match voice.status {
                    VoiceStatus::Playing => "playing",
                    VoiceStatus::Paused => "paused",
                    VoiceStatus::Stopping => "stopping",
                    VoiceStatus::Idle => "idle",
                }
                .into(),
                looping: voice.looping,
                volume: voice.target_volume,
                position_seconds: position,
                duration_seconds: duration,
                progress,
            });
        }
        SoundboardPlaybackSnapshot {
            active_voice_count: voices.len(),
            voices,
            master_volume: self.master_volume,
            overlap_mode: self.overlap.as_str().to_string(),
        }
    }

    fn apply(&mut self, command: MixerCommand) {
        match command {
            MixerCommand::Play(request) => {
                let _ = self.play(request);
            }
            MixerCommand::StopButton(id) => self.stop_button(id.as_str()),
            MixerCommand::PauseButton(id) => self.pause_button(id.as_str()),
            MixerCommand::ResumeButton(id) => self.resume_button(id.as_str()),
            MixerCommand::RestartButton(id) => self.restart_button(id.as_str()),
            MixerCommand::SetLoop { button_id, looping } => {
                self.set_loop(button_id.as_str(), looping)
            }
            MixerCommand::SetButtonVolume { button_id, volume } => {
                self.set_button_volume(button_id.as_str(), volume)
            }
            MixerCommand::SetMasterVolume(volume) => self.set_master_volume(volume),
            MixerCommand::SetOverlap(mode) => self.set_overlap_mode(mode),
            MixerCommand::StopAll => self.stop_all(),
        }
    }
}

impl Default for VoiceMixer {
    fn default() -> Self {
        Self::new()
    }
}

/// Shared mixer handle used by the audio thread and the control path.
pub struct SharedMixer {
    mixer: Mutex<VoiceMixer>,
    commands: Mutex<VecDeque<MixerCommand>>,
    snapshot: Mutex<SoundboardPlaybackSnapshot>,
    generation: AtomicU64,
}

impl SharedMixer {
    fn new() -> Self {
        let mixer = VoiceMixer::new();
        let snapshot = mixer.snapshot();
        Self {
            mixer: Mutex::new(mixer),
            commands: Mutex::new(VecDeque::with_capacity(COMMAND_CAPACITY)),
            snapshot: Mutex::new(snapshot),
            generation: AtomicU64::new(0),
        }
    }

    fn push(&self, command: MixerCommand) -> EngineResult<()> {
        let mut commands = self.commands.lock();
        if commands.len() >= COMMAND_CAPACITY {
            return Err(EngineError::Message(
                "soundboard command queue is full".into(),
            ));
        }
        commands.push_back(command);
        Ok(())
    }

    /// Drain queued commands and mix the next block.
    ///
    /// The WASAPI thread uses [`Self::try_render_block`] so a busy control
    /// thread cannot stall the device callback. Tests and the mock sink use
    /// this blocking path.
    pub fn render_block(&self, dst: &mut [f32]) {
        self.drain_commands();
        let mut mixer = self.mixer.lock();
        mixer.render(dst);
        let snapshot = mixer.snapshot();
        drop(mixer);
        *self.snapshot.lock() = snapshot;
        self.generation.fetch_add(1, Ordering::Release);
    }

    /// Non-blocking mix used by the real-time WASAPI thread. If a lock is
    /// contended, the block is filled with silence rather than waiting.
    pub fn try_render_block(&self, dst: &mut [f32]) {
        if self.try_render_frames(dst) {
            if let Some(mixer) = self.mixer.try_lock() {
                if let Some(mut snapshot) = self.snapshot.try_lock() {
                    *snapshot = mixer.snapshot();
                }
            }
        }
    }

    /// Real-time pull used by the Milestone 4 mixer. Does not allocate a snapshot.
    pub fn try_render_frames(&self, dst: &mut [f32]) -> bool {
        if let Some(mut commands) = self.commands.try_lock() {
            if let Some(mut mixer) = self.mixer.try_lock() {
                while let Some(command) = commands.pop_front() {
                    mixer.apply(command);
                }
                mixer.render(dst);
                self.generation.fetch_add(1, Ordering::Release);
                return true;
            }
        }
        dst.fill(0.0);
        false
    }

    fn drain_commands(&self) {
        let mut pending = VecDeque::new();
        {
            let mut commands = self.commands.lock();
            std::mem::swap(&mut pending, &mut commands);
        }
        if pending.is_empty() {
            return;
        }
        let mut mixer = self.mixer.lock();
        while let Some(command) = pending.pop_front() {
            mixer.apply(command);
        }
        *self.snapshot.lock() = mixer.snapshot();
    }

    pub fn snapshot(&self) -> SoundboardPlaybackSnapshot {
        self.drain_commands();
        let mixer = self.mixer.lock();
        let snapshot = mixer.snapshot();
        drop(mixer);
        *self.snapshot.lock() = snapshot.clone();
        snapshot
    }
}

enum SoundboardBackend {
    #[cfg(windows)]
    Windows,
    Mock {
        sink: Arc<MockPlaybackSink>,
        monitor_sink: Arc<MockPlaybackSink>,
    },
}

struct ActiveStream {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

type PlaybackCallback = Box<dyn Fn(SoundboardPlaybackSnapshot) + Send + Sync>;

/// Dedicated soundboard playback engine with a physical WASAPI sink and a mock sink.
pub struct SoundboardEngine {
    shared: Arc<SharedMixer>,
    backend: SoundboardBackend,
    output_device_id: Mutex<Option<String>>,
    monitor_enabled: AtomicBool,
    monitor_device_id: Mutex<Option<String>>,
    monitor_volume_bits: Arc<AtomicU32>,
    monitor_status: Mutex<SoundboardMonitorStatus>,
    monitor_message: Mutex<Option<String>>,
    active: Mutex<Option<ActiveStream>>,
    monitor_stream: Mutex<Option<ActiveStream>>,
    producer: Mutex<Option<ActiveStream>>,
    primary_ring: Arc<SpscSampleRing>,
    monitor_ring: Arc<SpscSampleRing>,
    watcher: Mutex<Option<JoinHandle<()>>>,
    watcher_stop: Arc<AtomicBool>,
    callback: Arc<Mutex<Option<PlaybackCallback>>>,
    last_error: Mutex<Option<String>>,
    started: AtomicBool,
    device_generation: AtomicU32,
}

impl SoundboardEngine {
    pub fn new() -> EngineResult<Self> {
        #[cfg(windows)]
        let backend = SoundboardBackend::Windows;
        #[cfg(not(windows))]
        let backend = SoundboardBackend::Mock {
            sink: Arc::new(MockPlaybackSink::new()),
            monitor_sink: Arc::new(MockPlaybackSink::new()),
        };
        Ok(Self::with_backend(backend))
    }

    pub fn mock() -> Self {
        Self::with_backend(SoundboardBackend::Mock {
            sink: Arc::new(MockPlaybackSink::new()),
            monitor_sink: Arc::new(MockPlaybackSink::new()),
        })
    }

    fn with_backend(backend: SoundboardBackend) -> Self {
        Self {
            shared: Arc::new(SharedMixer::new()),
            backend,
            output_device_id: Mutex::new(None),
            monitor_enabled: AtomicBool::new(false),
            monitor_device_id: Mutex::new(None),
            monitor_volume_bits: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            monitor_status: Mutex::new(SoundboardMonitorStatus::Off),
            monitor_message: Mutex::new(None),
            active: Mutex::new(None),
            monitor_stream: Mutex::new(None),
            producer: Mutex::new(None),
            primary_ring: Arc::new(SpscSampleRing::new(FANOUT_RING_SAMPLES)),
            monitor_ring: Arc::new(SpscSampleRing::new(FANOUT_RING_SAMPLES)),
            watcher: Mutex::new(None),
            watcher_stop: Arc::new(AtomicBool::new(false)),
            callback: Arc::new(Mutex::new(None)),
            last_error: Mutex::new(None),
            started: AtomicBool::new(false),
            device_generation: AtomicU32::new(0),
        }
    }

    pub fn mock_sink(&self) -> Option<Arc<MockPlaybackSink>> {
        match &self.backend {
            SoundboardBackend::Mock { sink, .. } => Some(sink.clone()),
            #[cfg(windows)]
            SoundboardBackend::Windows => None,
        }
    }

    pub fn mock_monitor_sink(&self) -> Option<Arc<MockPlaybackSink>> {
        match &self.backend {
            SoundboardBackend::Mock { monitor_sink, .. } => Some(monitor_sink.clone()),
            #[cfg(windows)]
            SoundboardBackend::Windows => None,
        }
    }

    pub fn shared(&self) -> Arc<SharedMixer> {
        self.shared.clone()
    }

    pub fn set_callback(
        &self,
        callback: impl Fn(SoundboardPlaybackSnapshot) + Send + Sync + 'static,
    ) {
        *self.callback.lock() = Some(Box::new(callback));
        self.ensure_watcher();
    }

    pub fn set_output_device(&self, device_id: Option<String>) -> EngineResult<()> {
        let changed = {
            let mut current = self.output_device_id.lock();
            if *current == device_id {
                false
            } else {
                *current = device_id;
                true
            }
        };
        if changed && self.started.load(Ordering::Acquire) {
            self.restart_stream()?;
        }
        Ok(())
    }

    pub fn output_device_id(&self) -> Option<String> {
        self.output_device_id.lock().clone()
    }

    pub fn set_monitor(
        &self,
        enabled: bool,
        device_id: Option<String>,
        volume: f32,
    ) -> EngineResult<()> {
        self.monitor_enabled.store(enabled, Ordering::Release);
        *self.monitor_device_id.lock() = device_id;
        self.monitor_volume_bits
            .store(clamp_soundboard_volume(volume).to_bits(), Ordering::Release);
        self.refresh_monitor_status();
        if self.started.load(Ordering::Acquire) {
            self.restart_stream()?;
        }
        Ok(())
    }

    pub fn monitor_status(&self) -> SoundboardMonitorStatus {
        *self.monitor_status.lock()
    }

    pub fn monitor_status_message(&self) -> Option<String> {
        self.monitor_message.lock().clone()
    }

    fn monitor_volume(&self) -> f32 {
        f32::from_bits(self.monitor_volume_bits.load(Ordering::Acquire))
    }

    fn using_mock_backend(&self) -> bool {
        matches!(self.backend, SoundboardBackend::Mock { .. })
    }

    fn refresh_monitor_status(&self) {
        if !self.monitor_enabled.load(Ordering::Acquire) {
            *self.monitor_status.lock() = SoundboardMonitorStatus::Off;
            *self.monitor_message.lock() = None;
            return;
        }
        if self.monitor_targets_same_device() {
            *self.monitor_status.lock() = SoundboardMonitorStatus::SameDevice;
            *self.monitor_message.lock() = Some(
                "Monitor output matches the primary soundboard device, so the second stream stays off to avoid double playback.".into(),
            );
            return;
        }
        if !self.monitor_device_available() {
            *self.monitor_status.lock() = SoundboardMonitorStatus::Missing;
            *self.monitor_message.lock() = Some(
                "The selected monitor device is unavailable. Primary soundboard playback continues.".into(),
            );
            return;
        }
        *self.monitor_status.lock() = SoundboardMonitorStatus::Playing;
        *self.monitor_message.lock() = None;
    }

    fn monitor_targets_same_device(&self) -> bool {
        resolved_render_id(
            self.output_device_id.lock().clone(),
            self.using_mock_backend(),
        ) == resolved_render_id(
            self.monitor_device_id.lock().clone(),
            self.using_mock_backend(),
        )
    }

    fn monitor_device_available(&self) -> bool {
        let Some(device_id) = self.monitor_device_id.lock().clone() else {
            return true;
        };
        render_devices(self.using_mock_backend())
            .iter()
            .any(|device| device.id == device_id)
    }

    fn monitor_should_play(&self) -> bool {
        self.monitor_enabled.load(Ordering::Acquire)
            && !self.monitor_targets_same_device()
            && self.monitor_device_available()
    }

    pub fn play(&self, request: PlayVoiceRequest) -> EngineResult<SoundboardPlaybackSnapshot> {
        self.ensure_stream()?;
        self.shared.push(MixerCommand::Play(request))?;
        self.shared.drain_commands();
        Ok(self.snapshot())
    }

    pub fn stop_button(&self, button_id: &str) -> EngineResult<SoundboardPlaybackSnapshot> {
        self.shared
            .push(MixerCommand::StopButton(FixedId::from_str(button_id)))?;
        self.shared.drain_commands();
        Ok(self.snapshot())
    }

    pub fn pause_button(&self, button_id: &str) -> EngineResult<SoundboardPlaybackSnapshot> {
        self.shared
            .push(MixerCommand::PauseButton(FixedId::from_str(button_id)))?;
        self.shared.drain_commands();
        Ok(self.snapshot())
    }

    pub fn resume_button(&self, button_id: &str) -> EngineResult<SoundboardPlaybackSnapshot> {
        self.shared
            .push(MixerCommand::ResumeButton(FixedId::from_str(button_id)))?;
        self.shared.drain_commands();
        Ok(self.snapshot())
    }

    pub fn restart_button(&self, button_id: &str) -> EngineResult<SoundboardPlaybackSnapshot> {
        self.shared
            .push(MixerCommand::RestartButton(FixedId::from_str(button_id)))?;
        self.shared.drain_commands();
        Ok(self.snapshot())
    }

    pub fn set_loop(
        &self,
        button_id: &str,
        looping: bool,
    ) -> EngineResult<SoundboardPlaybackSnapshot> {
        self.shared.push(MixerCommand::SetLoop {
            button_id: FixedId::from_str(button_id),
            looping,
        })?;
        self.shared.drain_commands();
        Ok(self.snapshot())
    }

    pub fn set_button_volume(
        &self,
        button_id: &str,
        volume: f32,
    ) -> EngineResult<SoundboardPlaybackSnapshot> {
        self.shared.push(MixerCommand::SetButtonVolume {
            button_id: FixedId::from_str(button_id),
            volume,
        })?;
        self.shared.drain_commands();
        Ok(self.snapshot())
    }

    pub fn set_master_volume(&self, volume: f32) -> EngineResult<SoundboardPlaybackSnapshot> {
        self.shared.push(MixerCommand::SetMasterVolume(volume))?;
        self.shared.drain_commands();
        Ok(self.snapshot())
    }

    pub fn set_overlap_mode(&self, mode: OverlapMode) -> EngineResult<SoundboardPlaybackSnapshot> {
        self.shared.push(MixerCommand::SetOverlap(mode))?;
        self.shared.drain_commands();
        Ok(self.snapshot())
    }

    pub fn stop_all(&self) -> EngineResult<SoundboardPlaybackSnapshot> {
        self.shared.push(MixerCommand::StopAll)?;
        self.shared.drain_commands();
        Ok(self.snapshot())
    }

    /// Advance the mock sink by `frames` without waiting on a real device.
    pub fn pump_mock(&self, frames: u64) -> EngineResult<SoundboardPlaybackSnapshot> {
        self.pump_mock_outputs(frames)?;
        Ok(self.snapshot())
    }

    /// Mix once and copy the block to the primary and optional monitor mock sinks.
    pub fn pump_mock_outputs(&self, frames: u64) -> EngineResult<(Vec<f32>, Vec<f32>)> {
        let sink = self.mock_sink().ok_or_else(|| {
            EngineError::Message(
                "pump_mock is only available on the mock soundboard backend".into(),
            )
        })?;
        let mut mixed = vec![0.0f32; frames as usize * CHANNELS as usize];
        self.shared.render_block(&mut mixed);
        let mut primary = vec![0.0f32; mixed.len()];
        let mut monitor = vec![0.0f32; mixed.len()];
        self.refresh_monitor_status();
        if self.monitor_should_play() {
            fanout_soundboard_block(
                &mixed,
                &mut primary,
                Some(&mut monitor),
                self.monitor_volume(),
            );
            if let Some(monitor_sink) = self.mock_monitor_sink() {
                monitor_sink.push(&monitor);
            }
        } else {
            fanout_soundboard_block(&mixed, &mut primary, None, self.monitor_volume());
        }
        sink.push(&primary);
        Ok((primary, monitor))
    }

    pub fn snapshot(&self) -> SoundboardPlaybackSnapshot {
        self.shared.snapshot()
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().clone()
    }

    pub fn recover_output(&self) -> EngineResult<()> {
        if !self.started.load(Ordering::Acquire) {
            return Ok(());
        }
        self.refresh_monitor_status();
        if self.active.lock().is_some()
            && (!self.monitor_should_play() || self.monitor_stream.lock().is_some())
        {
            return Ok(());
        }
        self.start_stream()
    }

    pub fn shutdown(&self) {
        let _ = self.stop_all();
        self.stop_stream();
        self.watcher_stop.store(true, Ordering::Release);
        if let Some(join) = self.watcher.lock().take() {
            let _ = join.join();
        }
        self.started.store(false, Ordering::Release);
        info!("soundboard playback shut down");
    }

    fn ensure_stream(&self) -> EngineResult<()> {
        if self.active.lock().is_some() {
            return Ok(());
        }
        self.start_stream()
    }

    fn restart_stream(&self) -> EngineResult<()> {
        self.stop_stream();
        self.start_stream()
    }

    fn start_stream(&self) -> EngineResult<()> {
        self.stop_stream();
        self.primary_ring.clear();
        self.monitor_ring.clear();
        self.refresh_monitor_status();
        let stop = Arc::new(AtomicBool::new(false));
        match &self.backend {
            #[cfg(windows)]
            SoundboardBackend::Windows => {
                *self.producer.lock() = Some(spawn_fanout_producer(
                    self.shared.clone(),
                    self.primary_ring.clone(),
                    self.monitor_ring.clone(),
                    self.monitor_volume_bits.clone(),
                    stop.clone(),
                    Arc::new(AtomicBool::new(self.monitor_should_play())),
                )?);
                let primary = Arc::new(RingFrameSource::new(self.primary_ring.clone()));
                let device_id = self.output_device_id.lock().clone();
                let join = crate::windows_backend::spawn_soundboard_playback(
                    primary,
                    device_id,
                    stop.clone(),
                )?;
                *self.active.lock() = Some(ActiveStream {
                    stop: stop.clone(),
                    join: Some(join),
                });
                if self.monitor_should_play() {
                    let monitor_stop = Arc::new(AtomicBool::new(false));
                    let monitor = Arc::new(RingFrameSource::new(self.monitor_ring.clone()));
                    let monitor_device = self.monitor_device_id.lock().clone();
                    match crate::windows_backend::spawn_soundboard_playback(
                        monitor,
                        monitor_device,
                        monitor_stop.clone(),
                    ) {
                        Ok(join) => {
                            *self.monitor_stream.lock() = Some(ActiveStream {
                                stop: monitor_stop,
                                join: Some(join),
                            });
                        }
                        Err(err) => {
                            warn!(error = %err, "soundboard monitor output failed to start");
                            *self.monitor_status.lock() = SoundboardMonitorStatus::Error;
                            *self.monitor_message.lock() = Some(err.to_string());
                        }
                    }
                }
            }
            SoundboardBackend::Mock { .. } => {
                *self.active.lock() = Some(ActiveStream {
                    stop: stop.clone(),
                    join: Some(spawn_mock_idle(stop)),
                });
            }
        }
        self.started.store(true, Ordering::Release);
        self.device_generation.fetch_add(1, Ordering::Release);
        self.ensure_watcher();
        *self.last_error.lock() = None;
        Ok(())
    }

    fn stop_stream(&self) {
        if let Some(mut producer) = self.producer.lock().take() {
            producer.stop.store(true, Ordering::Release);
            if let Some(join) = producer.join.take() {
                let _ = join.join();
            }
        }
        if let Some(mut monitor) = self.monitor_stream.lock().take() {
            monitor.stop.store(true, Ordering::Release);
            if let Some(join) = monitor.join.take() {
                let _ = join.join();
            }
        }
        if let Some(mut active) = self.active.lock().take() {
            active.stop.store(true, Ordering::Release);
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
        let shared = self.shared.clone();
        let callback = self.callback.clone();
        match thread::Builder::new()
            .name("soundboard-state".into())
            .spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    if let Some(callback) = callback.lock().as_ref() {
                        callback(shared.snapshot());
                    }
                    let idle = shared.snapshot().active_voice_count == 0;
                    thread::sleep(Duration::from_millis(if idle { 150 } else { 30 }));
                }
            }) {
            Ok(handle) => *watcher = Some(handle),
            Err(err) => {
                warn!(error = %err, "failed to start soundboard state watcher");
                *self.last_error.lock() = Some(err.to_string());
            }
        }
    }
}

impl Drop for SoundboardEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn render_devices(mock: bool) -> Vec<crate::types::CaptureDevice> {
    if mock {
        crate::mock::MockAudioEngine::new().list_devices(crate::types::DeviceFlow::Render)
    } else {
        crate::list_devices(crate::types::DeviceFlow::Render).unwrap_or_default()
    }
}

fn resolved_render_id(device_id: Option<String>, mock: bool) -> Option<String> {
    if let Some(id) = device_id.filter(|value| !value.is_empty()) {
        return Some(id);
    }
    render_devices(mock)
        .into_iter()
        .find(|device| device.is_default)
        .map(|device| device.id)
}

fn spawn_fanout_producer(
    mixer: Arc<SharedMixer>,
    primary: Arc<SpscSampleRing>,
    monitor: Arc<SpscSampleRing>,
    monitor_volume_bits: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    monitor_active: Arc<AtomicBool>,
) -> EngineResult<ActiveStream> {
    let thread_stop = stop.clone();
    let join = thread::Builder::new()
        .name("soundboard-fanout".into())
        .spawn(move || {
            let mut mixed = vec![0.0f32; FANOUT_BLOCK_FRAMES * CHANNELS as usize];
            let mut primary_block = vec![0.0f32; mixed.len()];
            let mut monitor_block = vec![0.0f32; mixed.len()];
            while !thread_stop.load(Ordering::Acquire) {
                if primary.free() < mixed.len() {
                    thread::sleep(Duration::from_millis(2));
                    continue;
                }
                mixer.try_render_block(&mut mixed);
                let play_monitor = monitor_active.load(Ordering::Acquire);
                if play_monitor {
                    let volume = f32::from_bits(monitor_volume_bits.load(Ordering::Acquire));
                    fanout_soundboard_block(
                        &mixed,
                        &mut primary_block,
                        Some(&mut monitor_block),
                        volume,
                    );
                    let _ = primary.push(&primary_block);
                    if monitor.free() >= monitor_block.len() {
                        let _ = monitor.push(&monitor_block);
                    }
                } else {
                    fanout_soundboard_block(&mixed, &mut primary_block, None, 1.0);
                    let _ = primary.push(&primary_block);
                }
            }
        })
        .map_err(|err| {
            EngineError::backend(format!("failed to start soundboard fan-out: {err}"))
        })?;
    Ok(ActiveStream {
        stop,
        join: Some(join),
    })
}

fn spawn_mock_idle(stop: Arc<AtomicBool>) -> JoinHandle<()> {
    thread::Builder::new()
        .name("mock-soundboard".into())
        .spawn(move || {
            while !stop.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(10));
            }
        })
        .unwrap_or_else(|_| thread::spawn(|| {}))
}

fn ramp_towards(current: f32, target: f32, step: f32) -> f32 {
    if (current - target).abs() <= step {
        target
    } else if current < target {
        current + step
    } else {
        current - step
    }
}

/// Soft-clip summed output so stacked voices cannot hard-clip harshly.
pub fn clamp_soundboard_volume(volume: f32) -> f32 {
    if volume.is_finite() {
        volume.clamp(0.0, MAX_SOUNDBOARD_VOLUME)
    } else {
        1.0
    }
}

fn finite_sample(sample: f32) -> f32 {
    if sample.is_finite() {
        sample
    } else {
        0.0
    }
}

pub fn soft_clip(sample: f32) -> f32 {
    if !sample.is_finite() {
        return 0.0;
    }
    let magnitude = sample.abs();
    if magnitude <= SOFT_CLIP_KNEE {
        sample
    } else {
        let sign = sample.signum();
        let over = magnitude - SOFT_CLIP_KNEE;
        let headroom = 1.0 - SOFT_CLIP_KNEE;
        sign * (SOFT_CLIP_KNEE + headroom * (over / (over + headroom)))
    }
}

fn frames_to_seconds(frames: u64) -> f32 {
    frames as f32 / SAMPLE_RATE as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(frames: usize, amplitude: f32) -> Vec<f32> {
        let mut samples = Vec::with_capacity(frames * 2);
        for _ in 0..frames {
            samples.push(amplitude);
            samples.push(-amplitude);
        }
        samples
    }

    fn request(
        button: &str,
        clip: &str,
        samples: Vec<f32>,
        overlap: OverlapMode,
    ) -> PlayVoiceRequest {
        PlayVoiceRequest {
            button_id: Arc::from(button),
            clip_id: Arc::from(clip),
            samples: Arc::new(samples),
            volume: 1.0,
            looping: false,
            overlap,
        }
    }

    fn render_after_ramp(mixer: &mut VoiceMixer, frames: usize) -> Vec<f32> {
        let mut skip = vec![0.0f32; GAIN_RAMP_FRAMES as usize * 2];
        mixer.render(&mut skip);
        let mut dst = vec![0.0f32; frames * 2];
        mixer.render(&mut dst);
        dst
    }

    #[test]
    fn mixes_and_sums_overlapping_voices() {
        let mut mixer = VoiceMixer::new();
        mixer
            .play(request(
                "a",
                "clip-a",
                tone(2_000, 0.25),
                OverlapMode::AllowOverlap,
            ))
            .unwrap();
        mixer
            .play(request(
                "b",
                "clip-b",
                tone(2_000, 0.25),
                OverlapMode::AllowOverlap,
            ))
            .unwrap();
        let mixed = render_after_ramp(&mut mixer, 16);
        assert!((mixed[0] - 0.5).abs() < 0.02, "left sum was {}", mixed[0]);
        assert!((mixed[1] + 0.5).abs() < 0.02, "right sum was {}", mixed[1]);
    }

    #[test]
    fn allow_overlap_stacks_the_same_button() {
        let mut mixer = VoiceMixer::new();
        mixer
            .play(request(
                "a",
                "clip-a",
                tone(2_000, 0.2),
                OverlapMode::AllowOverlap,
            ))
            .unwrap();
        mixer
            .play(request(
                "a",
                "clip-a",
                tone(2_000, 0.2),
                OverlapMode::AllowOverlap,
            ))
            .unwrap();
        assert_eq!(mixer.snapshot().active_voice_count, 2);
    }

    #[test]
    fn stop_previous_clears_existing_voices() {
        let mut mixer = VoiceMixer::new();
        mixer
            .play(request(
                "a",
                "clip-a",
                tone(4_000, 0.3),
                OverlapMode::AllowOverlap,
            ))
            .unwrap();
        mixer
            .play(request(
                "b",
                "clip-b",
                tone(4_000, 0.3),
                OverlapMode::StopPrevious,
            ))
            .unwrap();
        let mut dst = vec![0.0f32; GAIN_RAMP_FRAMES as usize * 2];
        mixer.render(&mut dst);
        let snapshot = mixer.snapshot();
        assert_eq!(snapshot.active_voice_count, 1);
        assert_eq!(snapshot.voices[0].button_id, "b");
    }

    #[test]
    fn prevent_duplicate_does_not_stack_the_same_button() {
        let mut mixer = VoiceMixer::new();
        mixer
            .play(request(
                "a",
                "clip-a",
                tone(4_000, 0.3),
                OverlapMode::PreventDuplicate,
            ))
            .unwrap();
        let second = mixer
            .play(request(
                "a",
                "clip-a",
                tone(4_000, 0.3),
                OverlapMode::PreventDuplicate,
            ))
            .unwrap();
        assert_eq!(second, 0);
        assert_eq!(mixer.snapshot().active_voice_count, 1);
        mixer
            .play(request(
                "b",
                "clip-b",
                tone(4_000, 0.3),
                OverlapMode::PreventDuplicate,
            ))
            .unwrap();
        assert_eq!(mixer.snapshot().active_voice_count, 2);
    }

    #[test]
    fn pause_resume_restart_loop_and_stop_all() {
        let mut mixer = VoiceMixer::new();
        mixer
            .play(request(
                "a",
                "clip-a",
                tone(480, 0.4),
                OverlapMode::AllowOverlap,
            ))
            .unwrap();
        let mut dst = vec![0.0f32; 48 * 2];
        mixer.render(&mut dst);
        mixer.pause_button("a");
        let paused_at = mixer.snapshot().voices[0].position_seconds;
        mixer.render(&mut dst);
        assert!((mixer.snapshot().voices[0].position_seconds - paused_at).abs() < f32::EPSILON);
        mixer.resume_button("a");
        mixer.render(&mut dst);
        assert!(mixer.snapshot().voices[0].position_seconds > paused_at);

        mixer.restart_button("a");
        assert!(mixer.snapshot().voices[0].position_seconds < 0.001);

        mixer.set_loop("a", true);
        let mut long = vec![0.0f32; 600 * 2];
        mixer.render(&mut long);
        assert_eq!(mixer.snapshot().voices[0].status, "playing");
        assert!(mixer.snapshot().voices[0].looping);

        mixer.stop_all();
        mixer.render(&mut dst);
        let mut fade = vec![0.0f32; GAIN_RAMP_FRAMES as usize * 2];
        mixer.render(&mut fade);
        assert_eq!(mixer.snapshot().active_voice_count, 0);
    }

    #[test]
    fn gain_ramp_and_soft_clip_protect_the_summed_output() {
        let mut mixer = VoiceMixer::new();
        mixer
            .play(request(
                "a",
                "clip-a",
                tone(2_000, 0.8),
                OverlapMode::AllowOverlap,
            ))
            .unwrap();
        let mut first = vec![0.0f32; 2];
        mixer.render(&mut first);
        assert!(
            first[0].abs() < 0.8,
            "first sample should ramp in, got {}",
            first[0]
        );

        mixer
            .play(request(
                "b",
                "clip-b",
                tone(2_000, 0.8),
                OverlapMode::AllowOverlap,
            ))
            .unwrap();
        let mixed = render_after_ramp(&mut mixer, 8);
        assert!(mixed.iter().all(|sample| sample.abs() <= 1.0));
        assert!(mixed[0].abs() > 0.95);
        assert!(soft_clip(1.8) < 1.0);
        assert!((soft_clip(0.5) - 0.5).abs() < f32::EPSILON);
    }

    #[test]
    fn master_and_button_volume_scale_output() {
        let mut mixer = VoiceMixer::new();
        let mut req = request("a", "clip-a", tone(2_000, 0.5), OverlapMode::AllowOverlap);
        req.volume = 0.5;
        mixer.play(req).unwrap();
        mixer.set_master_volume(0.5);
        let mixed = render_after_ramp(&mut mixer, 8);
        assert!(
            (mixed[0] - 0.125).abs() < 0.02,
            "scaled sample was {}",
            mixed[0]
        );
    }

    #[test]
    fn mock_engine_records_mixed_frames() {
        let engine = SoundboardEngine::mock();
        engine
            .play(PlayVoiceRequest {
                button_id: Arc::from("btn"),
                clip_id: Arc::from("clip"),
                samples: Arc::new(tone(960, 0.2)),
                volume: 1.0,
                looping: false,
                overlap: OverlapMode::AllowOverlap,
            })
            .unwrap();
        engine.pump_mock(GAIN_RAMP_FRAMES as u64 + 16).unwrap();
        let written = engine.mock_sink().unwrap().written();
        assert!(!written.is_empty());
        let snapshot = engine.snapshot();
        assert_eq!(snapshot.active_voice_count, 1);
        engine.stop_all().unwrap();
        engine.pump_mock(GAIN_RAMP_FRAMES as u64 + 8).unwrap();
        assert_eq!(engine.snapshot().active_voice_count, 0);
        engine.shutdown();
    }

    #[test]
    fn five_hundred_percent_volume_stays_finite_and_limited() {
        let mut mixer = VoiceMixer::new();
        let mut req = request("a", "clip-a", tone(2_000, 0.8), OverlapMode::AllowOverlap);
        req.volume = 5.0;
        mixer.play(req).unwrap();
        mixer.set_master_volume(5.0);
        let mixed = render_after_ramp(&mut mixer, 16);
        assert!(mixed.iter().all(|sample| sample.is_finite()));
        assert!(mixed.iter().all(|sample| sample.abs() <= 1.0));
        assert!(soft_clip(f32::NAN) == 0.0);
        assert!(soft_clip(f32::INFINITY).is_finite());
    }

    #[test]
    fn fanout_copies_primary_and_scales_monitor() {
        let mixed = [0.4f32, -0.4, 0.2, -0.2];
        let mut primary = [0.0f32; 4];
        let mut monitor = [0.0f32; 4];
        fanout_soundboard_block(&mixed, &mut primary, Some(&mut monitor), 0.5);
        assert_eq!(primary, mixed);
        assert!((monitor[0] - 0.2).abs() < f32::EPSILON);
        assert!((monitor[1] + 0.2).abs() < f32::EPSILON);
    }

    #[test]
    fn monitor_output_follows_stop_overlap_and_volume() {
        let engine = SoundboardEngine::mock();
        engine
            .set_monitor(true, Some("mock-headset".into()), 2.0)
            .unwrap();
        engine
            .play(request(
                "a",
                "clip-a",
                tone(4_000, 0.2),
                OverlapMode::AllowOverlap,
            ))
            .unwrap();
        let _ = engine.pump_mock_outputs(GAIN_RAMP_FRAMES as u64).unwrap();
        let (primary, monitor) = engine.pump_mock_outputs(16).unwrap();
        assert!(primary.iter().any(|sample| sample.abs() > 0.05));
        assert!(monitor
            .iter()
            .zip(primary.iter())
            .all(|(heard, played)| (heard - played * 2.0).abs() < 0.05));

        engine.stop_button("a").unwrap();
        let _ = engine
            .pump_mock_outputs(GAIN_RAMP_FRAMES as u64 + 8)
            .unwrap();
        let (primary, monitor) = engine.pump_mock_outputs(16).unwrap();
        assert!(primary.iter().all(|sample| sample.abs() < 0.001));
        assert!(monitor.iter().all(|sample| sample.abs() < 0.001));
        engine.shutdown();
    }

    #[test]
    fn matching_monitor_device_does_not_double_play() {
        let engine = SoundboardEngine::mock();
        engine.set_output_device(None).unwrap();
        engine.set_monitor(true, None, 1.0).unwrap();
        assert_eq!(engine.monitor_status(), SoundboardMonitorStatus::SameDevice);
        engine
            .play(request(
                "a",
                "clip-a",
                tone(2_000, 0.3),
                OverlapMode::AllowOverlap,
            ))
            .unwrap();
        let (_primary, monitor) = engine.pump_mock_outputs(32).unwrap();
        assert!(monitor.iter().all(|sample| *sample == 0.0));
        engine.shutdown();
    }

    #[test]
    fn missing_monitor_device_keeps_primary_playing() {
        let engine = SoundboardEngine::mock();
        engine
            .set_monitor(true, Some("missing-device".into()), 1.0)
            .unwrap();
        assert_eq!(engine.monitor_status(), SoundboardMonitorStatus::Missing);
        engine
            .play(request(
                "a",
                "clip-a",
                tone(2_000, 0.3),
                OverlapMode::AllowOverlap,
            ))
            .unwrap();
        let (primary, monitor) = engine
            .pump_mock_outputs(GAIN_RAMP_FRAMES as u64 + 16)
            .unwrap();
        assert!(primary.iter().any(|sample| sample.abs() > 0.05));
        assert!(monitor.iter().all(|sample| *sample == 0.0));
        engine.shutdown();
    }
}

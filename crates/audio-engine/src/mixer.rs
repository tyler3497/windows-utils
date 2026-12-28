//! Real-time microphone + soundboard mixer.
//!
//! The mix loop reads preallocated rings, applies ramped gains, meters, and a
//! limiter, then writes 48 kHz stereo `f32` frames to a downstream tap. Control
//! values live in atomics so the audio thread never takes a blocking lock.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::error::{EngineError, EngineResult};
use crate::format::{
    convert_packet, max_output_samples, LinearResampler, SourceFormat, CHANNELS, SAMPLE_RATE,
};
use crate::sink::{MixedOutputTap, SharedMockRenderSink};
use crate::soundboard::{render_soundboard_frames, SharedMixer};
use crate::spsc::SpscSampleRing;
use crate::types::CaptureDevice;

/// Gain ramp length in frames (~5 ms at 48 kHz).
pub const MIXER_RAMP_FRAMES: u32 = 240;
/// Mixer block size in frames (~5 ms).
pub const MIXER_BLOCK_FRAMES: usize = 240;
/// Pre-limiter peak that lights the clip indicator.
pub const CLIP_THRESHOLD: f32 = 0.99;
/// Soft-limiter ceiling.
pub const LIMITER_CEILING: f32 = 0.99;
/// Clip indicator decay (~1.5 s).
const CLIP_DECAY_FRAMES: u64 = (SAMPLE_RATE as u64) * 3 / 2;
const MIC_RING_SAMPLES: usize = 48_000 * CHANNELS as usize / 4;
const MONITOR_RING_SAMPLES: usize = 48_000 * CHANNELS as usize / 5;
const METER_INTERVAL_MS: u64 = 33;

/// Local monitoring source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum MonitorMode {
    #[default]
    SoundboardOnly,
    FullMix,
}

impl MonitorMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SoundboardOnly => "soundboardOnly",
            Self::FullMix => "fullMix",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "fullMix" | "FullMix" | "full_mix" => Self::FullMix,
            _ => Self::SoundboardOnly,
        }
    }

    fn as_u32(self) -> u32 {
        match self {
            Self::SoundboardOnly => 0,
            Self::FullMix => 1,
        }
    }

    fn from_u32(value: u32) -> Self {
        if value == 1 {
            Self::FullMix
        } else {
            Self::SoundboardOnly
        }
    }
}

/// Mixer transport / device status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixerStatus {
    Stopped,
    Running,
    DeviceDisconnected,
    Error,
}

impl MixerStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Running => "running",
            Self::DeviceDisconnected => "deviceDisconnected",
            Self::Error => "error",
        }
    }

    fn as_u32(self) -> u32 {
        match self {
            Self::Stopped => 0,
            Self::Running => 1,
            Self::DeviceDisconnected => 2,
            Self::Error => 3,
        }
    }

    fn from_u32(value: u32) -> Self {
        match value {
            1 => Self::Running,
            2 => Self::DeviceDisconnected,
            3 => Self::Error,
            _ => Self::Stopped,
        }
    }
}

/// Peak + RMS for one mixer bus.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ChannelMeter {
    pub peak: f32,
    pub rms: f32,
    pub clipped: bool,
}

/// ~30 Hz meter snapshot emitted to the UI.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MixerMeters {
    pub mic: ChannelMeter,
    pub soundboard: ChannelMeter,
    pub master: ChannelMeter,
}

/// Live mixer controls. Volumes are linear 0.0–1.0.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MixerControls {
    pub mic_device_id: Option<String>,
    pub mic_volume: f32,
    pub mic_muted: bool,
    pub soundboard_volume: f32,
    pub soundboard_muted: bool,
    pub master_volume: f32,
    pub master_muted: bool,
    pub limiter_enabled: bool,
    pub monitor_enabled: bool,
    pub monitor_device_id: Option<String>,
    pub monitor_mode: String,
    pub monitor_volume: f32,
}

impl Default for MixerControls {
    fn default() -> Self {
        Self {
            mic_device_id: None,
            mic_volume: 1.0,
            mic_muted: false,
            soundboard_volume: 1.0,
            soundboard_muted: false,
            master_volume: 1.0,
            master_muted: false,
            limiter_enabled: true,
            monitor_enabled: false,
            monitor_device_id: None,
            monitor_mode: MonitorMode::SoundboardOnly.as_str().into(),
            monitor_volume: 1.0,
        }
    }
}

impl MixerControls {
    pub fn sanitized(mut self) -> Self {
        self.mic_volume = self.mic_volume.clamp(0.0, 1.0);
        self.soundboard_volume = self.soundboard_volume.clamp(0.0, 1.0);
        self.master_volume = self.master_volume.clamp(0.0, 1.0);
        self.monitor_volume = self.monitor_volume.clamp(0.0, 1.0);
        self.monitor_mode = MonitorMode::parse(&self.monitor_mode).as_str().into();
        self
    }
}

/// Feedback-loop evaluation for local monitoring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackGuard {
    pub blocked: bool,
    pub warning: Option<String>,
}

/// Snapshot of mixer state for IPC and tests.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MixerSnapshot {
    pub status: String,
    pub controls: MixerControls,
    pub meters: MixerMeters,
    pub feedback: FeedbackGuard,
    pub last_error: Option<String>,
}

struct AtomicF32(AtomicU32);

impl AtomicF32 {
    fn new(value: f32) -> Self {
        Self(AtomicU32::new(value.to_bits()))
    }

    fn load(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }

    fn store(&self, value: f32) {
        self.0.store(value.to_bits(), Ordering::Relaxed);
    }
}

struct ChannelMeterAtomics {
    peak: AtomicF32,
    rms: AtomicF32,
    clipped: AtomicBool,
    clip_age_frames: AtomicU64,
}

impl ChannelMeterAtomics {
    fn new() -> Self {
        Self {
            peak: AtomicF32::new(0.0),
            rms: AtomicF32::new(0.0),
            clipped: AtomicBool::new(false),
            clip_age_frames: AtomicU64::new(CLIP_DECAY_FRAMES),
        }
    }

    fn store(&self, peak: f32, rms: f32, clipped_now: bool, frames: u64) {
        self.peak.store(peak);
        self.rms.store(rms);
        if clipped_now {
            self.clipped.store(true, Ordering::Relaxed);
            self.clip_age_frames.store(0, Ordering::Relaxed);
        } else {
            let age = self
                .clip_age_frames
                .load(Ordering::Relaxed)
                .saturating_add(frames);
            self.clip_age_frames.store(age, Ordering::Relaxed);
            if age >= CLIP_DECAY_FRAMES {
                self.clipped.store(false, Ordering::Relaxed);
            }
        }
    }

    fn snapshot(&self) -> ChannelMeter {
        ChannelMeter {
            peak: self.peak.load(),
            rms: self.rms.load(),
            clipped: self.clipped.load(Ordering::Relaxed),
        }
    }

    fn clear_clip(&self) {
        self.clipped.store(false, Ordering::Relaxed);
        self.clip_age_frames
            .store(CLIP_DECAY_FRAMES, Ordering::Relaxed);
    }
}

/// Shared atomic control surface read by the audio thread.
pub struct MixerShared {
    mic_volume: AtomicF32,
    mic_muted: AtomicBool,
    soundboard_volume: AtomicF32,
    soundboard_muted: AtomicBool,
    master_volume: AtomicF32,
    master_muted: AtomicBool,
    limiter_enabled: AtomicBool,
    monitor_enabled: AtomicBool,
    monitor_mode: AtomicU32,
    monitor_volume: AtomicF32,
    status: AtomicU32,
    frames_mixed: AtomicU64,
    mic_meter: ChannelMeterAtomics,
    soundboard_meter: ChannelMeterAtomics,
    master_meter: ChannelMeterAtomics,
    mic_ring: SpscSampleRing,
    monitor_ring: SpscSampleRing,
    output_tap: MixedOutputTap,
}

impl MixerShared {
    pub fn new() -> Self {
        Self {
            mic_volume: AtomicF32::new(1.0),
            mic_muted: AtomicBool::new(false),
            soundboard_volume: AtomicF32::new(1.0),
            soundboard_muted: AtomicBool::new(false),
            master_volume: AtomicF32::new(1.0),
            master_muted: AtomicBool::new(false),
            limiter_enabled: AtomicBool::new(true),
            monitor_enabled: AtomicBool::new(false),
            monitor_mode: AtomicU32::new(MonitorMode::SoundboardOnly.as_u32()),
            monitor_volume: AtomicF32::new(1.0),
            status: AtomicU32::new(MixerStatus::Stopped.as_u32()),
            frames_mixed: AtomicU64::new(0),
            mic_meter: ChannelMeterAtomics::new(),
            soundboard_meter: ChannelMeterAtomics::new(),
            master_meter: ChannelMeterAtomics::new(),
            mic_ring: SpscSampleRing::new(MIC_RING_SAMPLES),
            monitor_ring: SpscSampleRing::new(MONITOR_RING_SAMPLES),
            output_tap: MixedOutputTap::new(MIC_RING_SAMPLES),
        }
    }

    pub fn apply_controls(&self, controls: &MixerControls) {
        let controls = controls.clone().sanitized();
        self.mic_volume.store(controls.mic_volume);
        self.mic_muted.store(controls.mic_muted, Ordering::Relaxed);
        self.soundboard_volume.store(controls.soundboard_volume);
        self.soundboard_muted
            .store(controls.soundboard_muted, Ordering::Relaxed);
        self.master_volume.store(controls.master_volume);
        self.master_muted
            .store(controls.master_muted, Ordering::Relaxed);
        self.limiter_enabled
            .store(controls.limiter_enabled, Ordering::Relaxed);
        self.monitor_enabled
            .store(controls.monitor_enabled, Ordering::Relaxed);
        self.monitor_mode.store(
            MonitorMode::parse(&controls.monitor_mode).as_u32(),
            Ordering::Relaxed,
        );
        self.monitor_volume.store(controls.monitor_volume);
    }

    pub fn push_mic_frames(&self, samples: &[f32]) -> usize {
        self.mic_ring.push(samples)
    }

    pub fn pop_monitor_frames(&self, dst: &mut [f32]) -> usize {
        self.monitor_ring.pop_or_silence(dst)
    }

    pub fn output_tap(&self) -> &MixedOutputTap {
        &self.output_tap
    }

    pub fn set_status(&self, status: MixerStatus) {
        self.status.store(status.as_u32(), Ordering::Release);
    }

    pub fn status(&self) -> MixerStatus {
        MixerStatus::from_u32(self.status.load(Ordering::Acquire))
    }

    pub fn meters(&self) -> MixerMeters {
        MixerMeters {
            mic: self.mic_meter.snapshot(),
            soundboard: self.soundboard_meter.snapshot(),
            master: self.master_meter.snapshot(),
        }
    }

    pub fn clear_clips(&self) {
        self.mic_meter.clear_clip();
        self.soundboard_meter.clear_clip();
        self.master_meter.clear_clip();
    }

    pub fn frames_mixed(&self) -> u64 {
        self.frames_mixed.load(Ordering::Relaxed)
    }

    fn monitor_enabled(&self) -> bool {
        self.monitor_enabled.load(Ordering::Relaxed)
    }
}

impl Default for MixerShared {
    fn default() -> Self {
        Self::new()
    }
}

/// Per-thread DSP state. Lives on the mixer thread; never shared.
pub struct MixerCore {
    mic_gain: f32,
    soundboard_gain: f32,
    master_gain: f32,
    monitor_gain: f32,
    ramp_step: f32,
}

impl MixerCore {
    pub fn new() -> Self {
        Self {
            mic_gain: 1.0,
            soundboard_gain: 1.0,
            master_gain: 1.0,
            monitor_gain: 1.0,
            ramp_step: 1.0 / MIXER_RAMP_FRAMES as f32,
        }
    }

    /// Mix one block of mic + soundboard into `master_out` and optional monitor.
    ///
    /// All slices are interleaved stereo and the same length. No allocation.
    pub fn mix_block(
        &mut self,
        shared: &MixerShared,
        mic: &[f32],
        soundboard: &[f32],
        master_out: &mut [f32],
        monitor_out: &mut [f32],
    ) {
        let frames = master_out.len() / CHANNELS as usize;
        let mic_target = if shared.mic_muted.load(Ordering::Relaxed) {
            0.0
        } else {
            shared.mic_volume.load()
        };
        let sb_target = if shared.soundboard_muted.load(Ordering::Relaxed) {
            0.0
        } else {
            shared.soundboard_volume.load()
        };
        let master_target = if shared.master_muted.load(Ordering::Relaxed) {
            0.0
        } else {
            shared.master_volume.load()
        };
        let monitor_target = if shared.monitor_enabled() {
            shared.monitor_volume.load()
        } else {
            0.0
        };
        let limiter = shared.limiter_enabled.load(Ordering::Relaxed);
        let monitor_mode = MonitorMode::from_u32(shared.monitor_mode.load(Ordering::Relaxed));

        let mut mic_peak = 0.0f32;
        let mut mic_sq = 0.0f32;
        let mut sb_peak = 0.0f32;
        let mut sb_sq = 0.0f32;
        let mut master_peak = 0.0f32;
        let mut master_sq = 0.0f32;
        let mut mic_clip = false;
        let mut sb_clip = false;
        let mut master_clip = false;

        for frame in 0..frames {
            self.mic_gain = ramp_towards(self.mic_gain, mic_target, self.ramp_step);
            self.soundboard_gain = ramp_towards(self.soundboard_gain, sb_target, self.ramp_step);
            self.master_gain = ramp_towards(self.master_gain, master_target, self.ramp_step);
            self.monitor_gain = ramp_towards(self.monitor_gain, monitor_target, self.ramp_step);

            let i = frame * 2;
            let mic_l = mic.get(i).copied().unwrap_or(0.0) * self.mic_gain;
            let mic_r = mic.get(i + 1).copied().unwrap_or(0.0) * self.mic_gain;
            let sb_l = soundboard.get(i).copied().unwrap_or(0.0) * self.soundboard_gain;
            let sb_r = soundboard.get(i + 1).copied().unwrap_or(0.0) * self.soundboard_gain;

            mic_peak = mic_peak.max(mic_l.abs()).max(mic_r.abs());
            sb_peak = sb_peak.max(sb_l.abs()).max(sb_r.abs());
            mic_sq += mic_l * mic_l + mic_r * mic_r;
            sb_sq += sb_l * sb_l + sb_r * sb_r;
            if mic_peak > CLIP_THRESHOLD {
                mic_clip = true;
            }
            if sb_peak > CLIP_THRESHOLD {
                sb_clip = true;
            }

            let pre_l = (mic_l + sb_l) * self.master_gain;
            let pre_r = (mic_r + sb_r) * self.master_gain;
            let pre_peak = pre_l.abs().max(pre_r.abs());
            if pre_peak > CLIP_THRESHOLD {
                master_clip = true;
            }

            let (out_l, out_r) = if limiter {
                (soft_limit(pre_l), soft_limit(pre_r))
            } else {
                (pre_l.clamp(-1.0, 1.0), pre_r.clamp(-1.0, 1.0))
            };
            master_out[i] = out_l;
            master_out[i + 1] = out_r;
            master_peak = master_peak.max(out_l.abs()).max(out_r.abs());
            master_sq += out_l * out_l + out_r * out_r;

            let (mon_l, mon_r) = match monitor_mode {
                MonitorMode::SoundboardOnly => (sb_l, sb_r),
                MonitorMode::FullMix => (out_l, out_r),
            };
            monitor_out[i] = mon_l * self.monitor_gain;
            monitor_out[i + 1] = mon_r * self.monitor_gain;
        }

        let denom = (frames.max(1) * 2) as f32;
        shared
            .mic_meter
            .store(mic_peak, (mic_sq / denom).sqrt(), mic_clip, frames as u64);
        shared
            .soundboard_meter
            .store(sb_peak, (sb_sq / denom).sqrt(), sb_clip, frames as u64);
        shared.master_meter.store(
            master_peak,
            (master_sq / denom).sqrt(),
            master_clip,
            frames as u64,
        );
        shared
            .frames_mixed
            .fetch_add(frames as u64, Ordering::Relaxed);
    }
}

impl Default for MixerCore {
    fn default() -> Self {
        Self::new()
    }
}

/// Convert a captured packet (any rate / channel layout) into 48 kHz stereo.
pub fn convert_mic_packet(
    format: SourceFormat,
    bytes: &[u8],
    decode_scratch: &mut [f32],
    stereo_scratch: &mut [f32],
    resampler: &mut LinearResampler,
    dst_stereo_48k: &mut [f32],
) -> usize {
    convert_packet(
        format,
        bytes,
        decode_scratch,
        stereo_scratch,
        resampler,
        dst_stereo_48k,
    )
}

/// Scratch + resampler used when injecting non-48 kHz microphone audio in tests.
pub struct MicConverter {
    resampler: LinearResampler,
}

impl MicConverter {
    pub fn new(src_rate: u32) -> Self {
        Self {
            resampler: LinearResampler::new(src_rate, SAMPLE_RATE),
        }
    }

    pub fn convert_f32(
        &mut self,
        src: &[f32],
        src_channels: u16,
        src_rate: u32,
        dst: &mut [f32],
    ) -> usize {
        let mut stereo = vec![0.0f32; (src.len() / src_channels.max(1) as usize) * 2 + 4];
        let frames = crate::format::mix_to_stereo(src, src_channels, &mut stereo);
        self.resampler.set_rates(src_rate, SAMPLE_RATE);
        self.resampler.process_stereo(&stereo[..frames * 2], dst)
    }
}

/// Evaluate monitoring feedback risk from device names and mixer controls.
pub fn evaluate_feedback_guard(
    controls: &MixerControls,
    mic_device: Option<&CaptureDevice>,
    monitor_device: Option<&CaptureDevice>,
) -> FeedbackGuard {
    if !controls.monitor_enabled {
        return FeedbackGuard::default();
    }
    let mode = MonitorMode::parse(&controls.monitor_mode);
    if let (Some(mic), Some(monitor)) = (mic_device, monitor_device) {
        if devices_form_loop(mic, monitor) {
            return FeedbackGuard {
                blocked: true,
                warning: Some(
                    "The selected monitor output loops back into the mixer microphone. Choose a different monitor device or switch monitoring to Soundboard Only."
                        .into(),
                ),
            };
        }
    }
    if mode == MonitorMode::FullMix && !controls.mic_muted {
        return FeedbackGuard {
            blocked: false,
            warning: Some(
                "Monitoring the live microphone to a physical output can cause feedback. Use headphones, mute the mic, or switch monitoring to Soundboard Only."
                    .into(),
            ),
        };
    }
    FeedbackGuard::default()
}

fn devices_form_loop(mic: &CaptureDevice, monitor: &CaptureDevice) -> bool {
    if mic.id == monitor.id {
        return true;
    }
    let mic_name = mic.name.to_ascii_lowercase();
    let monitor_name = monitor.name.to_ascii_lowercase();
    cable_pair(&mic_name, &monitor_name)
}

fn cable_pair(a: &str, b: &str) -> bool {
    const PAIRS: &[(&str, &str)] = &[
        ("cable input", "cable output"),
        ("cable-a input", "cable-a output"),
        ("cable-b input", "cable-b output"),
        ("voicemeeter input", "voicemeeter output"),
        ("voicemeeter aux input", "voicemeeter aux output"),
        ("vb-audio", "vb-audio"),
    ];
    PAIRS.iter().any(|(left, right)| {
        (a.contains(left) && b.contains(right)) || (a.contains(right) && b.contains(left))
    })
}

enum MixerBackend {
    #[cfg(windows)]
    Windows,
    Mock,
}

struct ActiveMixer {
    stop: Arc<AtomicBool>,
    joins: Vec<JoinHandle<()>>,
}

type MeterCallback = Box<dyn Fn(MixerMeters, MixerSnapshot) + Send + Sync>;

/// Dedicated real-time mixer. Runs independently of the UI.
pub struct MixerEngine {
    shared: Arc<MixerShared>,
    soundboard: Arc<SharedMixer>,
    backend: MixerBackend,
    controls: Mutex<MixerControls>,
    active: Mutex<Option<ActiveMixer>>,
    watcher: Mutex<Option<JoinHandle<()>>>,
    watcher_stop: Arc<AtomicBool>,
    callback: Arc<Mutex<Option<MeterCallback>>>,
    last_error: Mutex<Option<String>>,
    mock_mic: Mutex<Vec<f32>>,
    mock_output: SharedMockRenderSink,
    mock_monitor: SharedMockRenderSink,
}

impl MixerEngine {
    pub fn new(soundboard: Arc<SharedMixer>) -> EngineResult<Self> {
        #[cfg(windows)]
        let backend = MixerBackend::Windows;
        #[cfg(not(windows))]
        let backend = MixerBackend::Mock;
        Ok(Self::with_backend(soundboard, backend))
    }

    pub fn mock(soundboard: Arc<SharedMixer>) -> Self {
        Self::with_backend(soundboard, MixerBackend::Mock)
    }

    fn with_backend(soundboard: Arc<SharedMixer>, backend: MixerBackend) -> Self {
        Self {
            shared: Arc::new(MixerShared::new()),
            soundboard,
            backend,
            controls: Mutex::new(MixerControls::default()),
            active: Mutex::new(None),
            watcher: Mutex::new(None),
            watcher_stop: Arc::new(AtomicBool::new(false)),
            callback: Arc::new(Mutex::new(None)),
            last_error: Mutex::new(None),
            mock_mic: Mutex::new(Vec::new()),
            mock_output: SharedMockRenderSink::new(),
            mock_monitor: SharedMockRenderSink::new(),
        }
    }

    pub fn shared(&self) -> Arc<MixerShared> {
        self.shared.clone()
    }

    pub fn output_tap(&self) -> &MixedOutputTap {
        self.shared.output_tap()
    }

    pub fn mock_output(&self) -> SharedMockRenderSink {
        self.mock_output.clone()
    }

    pub fn mock_monitor(&self) -> SharedMockRenderSink {
        self.mock_monitor.clone()
    }

    pub fn set_callback(
        &self,
        callback: impl Fn(MixerMeters, MixerSnapshot) + Send + Sync + 'static,
    ) {
        *self.callback.lock() = Some(Box::new(callback));
        self.ensure_watcher();
    }

    pub fn controls(&self) -> MixerControls {
        self.controls.lock().clone()
    }

    pub fn apply_controls(&self, controls: MixerControls) -> EngineResult<MixerControls> {
        let controls = controls.sanitized();
        let restart_capture = {
            let current = self.controls.lock();
            current.mic_device_id != controls.mic_device_id
                || current.monitor_device_id != controls.monitor_device_id
                || current.monitor_enabled != controls.monitor_enabled
        };
        self.shared.apply_controls(&controls);
        *self.controls.lock() = controls.clone();
        if restart_capture && self.active.lock().is_some() {
            self.restart()?;
        }
        Ok(controls)
    }

    pub fn inject_mic_frames(&self, samples: &[f32]) {
        self.shared.push_mic_frames(samples);
        self.mock_mic.lock().extend_from_slice(samples);
    }

    pub fn start(&self) -> EngineResult<()> {
        if self.active.lock().is_some() {
            return Ok(());
        }
        self.shared.mic_ring.clear();
        self.shared.monitor_ring.clear();
        self.shared.output_tap.clear();
        self.mock_output.clear();
        self.mock_monitor.clear();
        let stop = Arc::new(AtomicBool::new(false));
        let controls = self.controls.lock().clone();
        let mut joins = Vec::new();
        match &self.backend {
            #[cfg(windows)]
            MixerBackend::Windows => {
                joins.push(crate::windows_backend::spawn_mixer_capture(
                    controls.mic_device_id.clone(),
                    self.shared.clone(),
                    stop.clone(),
                )?);
                joins.push(spawn_mixer_thread(
                    self.shared.clone(),
                    self.soundboard.clone(),
                    None,
                    None,
                    stop.clone(),
                )?);
                if controls.monitor_enabled {
                    joins.push(crate::windows_backend::spawn_mixer_monitor(
                        controls.monitor_device_id.clone(),
                        self.shared.clone(),
                        stop.clone(),
                    )?);
                }
            }
            MixerBackend::Mock => {
                joins.push(spawn_mock_idle(stop.clone()));
            }
        }
        *self.active.lock() = Some(ActiveMixer { stop, joins });
        self.shared.set_status(MixerStatus::Running);
        *self.last_error.lock() = None;
        self.ensure_watcher();
        info!("audio mixer started");
        Ok(())
    }

    pub fn stop(&self) -> EngineResult<()> {
        self.stop_threads();
        self.shared.set_status(MixerStatus::Stopped);
        info!("audio mixer stopped");
        Ok(())
    }

    pub fn restart(&self) -> EngineResult<()> {
        let running = self.active.lock().is_some();
        if running {
            self.stop_threads();
            self.start()?;
        }
        Ok(())
    }

    /// Advance the mock mixer by `frames` without waiting on a real device.
    pub fn pump_mock(&self, frames: u64) -> EngineResult<MixerSnapshot> {
        if !matches!(self.backend, MixerBackend::Mock) {
            return Err(EngineError::Message(
                "pump_mock is only available on the mock mixer backend".into(),
            ));
        }
        if self.active.lock().is_none() {
            return Ok(self.snapshot());
        }
        let mut remaining = frames as usize;
        let mut core = MixerCore::new();
        // Preserve ramp state across pumps by mixing in one core stored... tests
        // call pump in sequence; recreate is OK if we ramp from current targets
        // after the first block. For ramping tests we mix inside MixerCore directly.
        while remaining > 0 {
            let block = remaining.min(MIXER_BLOCK_FRAMES);
            mix_one_block(
                &mut core,
                &self.shared,
                &self.soundboard,
                block,
                Some(&self.mock_output),
                Some(&self.mock_monitor),
            );
            remaining -= block;
        }
        Ok(self.snapshot())
    }

    /// Mix using a persistent core so ramping tests can inspect intermediate blocks.
    pub fn pump_mock_with_core(
        &self,
        core: &mut MixerCore,
        frames: u64,
    ) -> EngineResult<MixerSnapshot> {
        if self.active.lock().is_none() {
            self.start()?;
        }
        let mut remaining = frames as usize;
        while remaining > 0 {
            let block = remaining.min(MIXER_BLOCK_FRAMES);
            mix_one_block(
                core,
                &self.shared,
                &self.soundboard,
                block,
                Some(&self.mock_output),
                Some(&self.mock_monitor),
            );
            remaining -= block;
        }
        Ok(self.snapshot())
    }

    pub fn snapshot(&self) -> MixerSnapshot {
        MixerSnapshot {
            status: self.shared.status().as_str().into(),
            controls: self.controls.lock().clone(),
            meters: self.shared.meters(),
            feedback: FeedbackGuard::default(),
            last_error: self.last_error.lock().clone(),
        }
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().clone()
    }

    pub fn report_error(&self, message: impl Into<String>, disconnected: bool) {
        let message = message.into();
        *self.last_error.lock() = Some(message);
        self.shared.set_status(if disconnected {
            MixerStatus::DeviceDisconnected
        } else {
            MixerStatus::Error
        });
    }

    pub fn shutdown(&self) {
        let _ = self.stop();
        self.watcher_stop.store(true, Ordering::Release);
        if let Some(join) = self.watcher.lock().take() {
            let _ = join.join();
        }
        info!("audio mixer shut down");
    }

    fn stop_threads(&self) {
        if let Some(mut active) = self.active.lock().take() {
            active.stop.store(true, Ordering::Release);
            for join in active.joins.drain(..) {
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
        let controls = self.controls.lock().clone();
        let _ = controls;
        match thread::Builder::new()
            .name("mixer-meters".into())
            .spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    if let Some(callback) = callback.lock().as_ref() {
                        let meters = shared.meters();
                        let snapshot = MixerSnapshot {
                            status: shared.status().as_str().into(),
                            controls: MixerControls::default(),
                            meters,
                            feedback: FeedbackGuard::default(),
                            last_error: None,
                        };
                        callback(meters, snapshot);
                    }
                    thread::sleep(Duration::from_millis(METER_INTERVAL_MS));
                }
            }) {
            Ok(handle) => *watcher = Some(handle),
            Err(err) => {
                warn!(error = %err, "failed to start mixer meter watcher");
                *self.last_error.lock() = Some(err.to_string());
            }
        }
    }
}

impl Drop for MixerEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn mix_one_block(
    core: &mut MixerCore,
    shared: &MixerShared,
    soundboard: &SharedMixer,
    frames: usize,
    output: Option<&SharedMockRenderSink>,
    monitor: Option<&SharedMockRenderSink>,
) {
    let samples = frames * CHANNELS as usize;
    let mut mic = [0.0f32; MIXER_BLOCK_FRAMES * 2];
    let mut sb = [0.0f32; MIXER_BLOCK_FRAMES * 2];
    let mut master = [0.0f32; MIXER_BLOCK_FRAMES * 2];
    let mut mon = [0.0f32; MIXER_BLOCK_FRAMES * 2];
    let mic = &mut mic[..samples];
    let sb = &mut sb[..samples];
    let master = &mut master[..samples];
    let mon = &mut mon[..samples];
    shared.mic_ring.pop_or_silence(mic);
    render_soundboard_frames(soundboard, sb);
    core.mix_block(shared, mic, sb, master, mon);
    shared.output_tap.push(master);
    shared.monitor_ring.push(mon);
    if let Some(output) = output {
        output.push(master);
    }
    if let Some(monitor) = monitor {
        if shared.monitor_enabled() {
            monitor.push(mon);
        }
    }
}

fn spawn_mixer_thread(
    shared: Arc<MixerShared>,
    soundboard: Arc<SharedMixer>,
    output: Option<SharedMockRenderSink>,
    monitor: Option<SharedMockRenderSink>,
    stop: Arc<AtomicBool>,
) -> EngineResult<JoinHandle<()>> {
    thread::Builder::new()
        .name("audio-mixer".into())
        .spawn(move || {
            let mut core = MixerCore::new();
            while !stop.load(Ordering::Acquire) {
                mix_one_block(
                    &mut core,
                    &shared,
                    &soundboard,
                    MIXER_BLOCK_FRAMES,
                    output.as_ref(),
                    monitor.as_ref(),
                );
                thread::sleep(Duration::from_millis(5));
            }
        })
        .map_err(|err| EngineError::backend(format!("failed to start mixer thread: {err}")))
}

fn spawn_mock_idle(stop: Arc<AtomicBool>) -> JoinHandle<()> {
    thread::Builder::new()
        .name("mock-mixer".into())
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

/// Soft limiter that keeps the mixed output under [`LIMITER_CEILING`].
pub fn soft_limit(sample: f32) -> f32 {
    let magnitude = sample.abs();
    if magnitude <= LIMITER_CEILING {
        sample
    } else {
        let sign = if sample.is_sign_negative() { -1.0 } else { 1.0 };
        let over = magnitude - LIMITER_CEILING;
        let headroom = 1.0 - LIMITER_CEILING;
        sign * (LIMITER_CEILING + headroom * (over / (over + headroom.max(f32::EPSILON)))).min(1.0)
    }
}

/// Bytes needed to hold `src_frames` after conversion. Re-exported for capture threads.
pub fn mixer_max_output_samples(src_frames: usize, src_rate: u32) -> usize {
    max_output_samples(src_frames, src_rate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::{SampleKind, SourceFormat};
    use crate::soundboard::{OverlapMode, PlayVoiceRequest, SoundboardEngine};
    use crate::types::DeviceFlow;

    fn tone(frames: usize, amplitude: f32) -> Vec<f32> {
        let mut samples = Vec::with_capacity(frames * 2);
        for _ in 0..frames {
            samples.push(amplitude);
            samples.push(-amplitude);
        }
        samples
    }

    fn device(id: &str, name: &str, flow: DeviceFlow) -> CaptureDevice {
        CaptureDevice {
            id: id.into(),
            name: name.into(),
            flow,
            is_default: false,
            is_available: true,
        }
    }

    fn render_after_ramp(
        core: &mut MixerCore,
        shared: &MixerShared,
        mic: &[f32],
        sb: &[f32],
    ) -> Vec<f32> {
        let frames = MIXER_RAMP_FRAMES as usize + 8;
        let mut mic_block = vec![0.0f32; frames * 2];
        let mut sb_block = vec![0.0f32; frames * 2];
        for frame in 0..frames {
            mic_block[frame * 2] = mic.first().copied().unwrap_or(0.0);
            mic_block[frame * 2 + 1] = mic.get(1).copied().unwrap_or(0.0);
            sb_block[frame * 2] = sb.first().copied().unwrap_or(0.0);
            sb_block[frame * 2 + 1] = sb.get(1).copied().unwrap_or(0.0);
        }
        let mut master = vec![0.0f32; frames * 2];
        let mut monitor = vec![0.0f32; frames * 2];
        core.mix_block(shared, &mic_block, &sb_block, &mut master, &mut monitor);
        master.split_off((MIXER_RAMP_FRAMES as usize) * 2)
    }

    #[test]
    fn mixes_mic_and_soundboard_frames() {
        let shared = MixerShared::new();
        shared.apply_controls(&MixerControls::default());
        let mut core = MixerCore::new();
        let mixed = render_after_ramp(&mut core, &shared, &[0.2, -0.2], &[0.3, -0.3]);
        assert!((mixed[0] - 0.5).abs() < 0.02, "left mix was {}", mixed[0]);
        assert!((mixed[1] + 0.5).abs() < 0.02, "right mix was {}", mixed[1]);
    }

    #[test]
    fn independent_volume_and_mute_with_ramping() {
        let shared = MixerShared::new();
        let mut controls = MixerControls {
            mic_volume: 0.5,
            soundboard_muted: true,
            ..MixerControls::default()
        };
        shared.apply_controls(&controls);
        let mut core = MixerCore::new();
        let ramp_frames = MIXER_RAMP_FRAMES as usize;
        let mut mic = vec![0.0f32; ramp_frames * 2];
        let mut sb = vec![0.0f32; ramp_frames * 2];
        for frame in 0..ramp_frames {
            mic[frame * 2] = 0.8;
            mic[frame * 2 + 1] = -0.8;
            sb[frame * 2] = 0.8;
            sb[frame * 2 + 1] = -0.8;
        }
        let mut ramped = vec![0.0f32; ramp_frames * 2];
        let mut monitor = vec![0.0f32; ramp_frames * 2];
        core.mix_block(&shared, &mic, &sb, &mut ramped, &mut monitor);
        assert!(
            ramped[0].abs() > ramped[ramped.len() - 2].abs(),
            "gain should ramp down toward 0.5, first {} last {}",
            ramped[0],
            ramped[ramped.len() - 2]
        );

        let mixed = render_after_ramp(&mut core, &shared, &[0.8, -0.8], &[0.8, -0.8]);
        assert!(
            (mixed[0] - 0.4).abs() < 0.03,
            "muted soundboard + half mic should be ~0.4, got {}",
            mixed[0]
        );

        controls.mic_muted = true;
        controls.master_volume = 0.5;
        shared.apply_controls(&controls);
        let muted = render_after_ramp(&mut core, &shared, &[0.8, -0.8], &[0.8, -0.8]);
        assert!(
            muted[0].abs() < 0.02,
            "muted mic and soundboard, got {}",
            muted[0]
        );
    }

    #[test]
    fn limiter_ceilings_and_clip_indicator() {
        let shared = MixerShared::new();
        shared.apply_controls(&MixerControls::default());
        let mut core = MixerCore::new();
        let mixed = render_after_ramp(&mut core, &shared, &[0.8, -0.8], &[0.8, -0.8]);
        assert!(mixed.iter().all(|sample| sample.abs() <= 1.0));
        assert!(mixed[0].abs() <= LIMITER_CEILING + 0.02);
        let meters = shared.meters();
        assert!(
            meters.master.clipped,
            "pre-limiter peak should flag clipping"
        );
        assert!(meters.master.peak > 0.9);
        shared.clear_clips();
        assert!(!shared.meters().master.clipped);
        assert!(soft_limit(1.8) <= 1.0);
        assert!((soft_limit(0.4) - 0.4).abs() < f32::EPSILON);
    }

    #[test]
    fn limiter_toggle_still_hard_clamps() {
        let shared = MixerShared::new();
        let controls = MixerControls {
            limiter_enabled: false,
            ..MixerControls::default()
        };
        shared.apply_controls(&controls);
        let mut core = MixerCore::new();
        let mixed = render_after_ramp(&mut core, &shared, &[0.9, -0.9], &[0.9, -0.9]);
        assert!(mixed.iter().all(|sample| sample.abs() <= 1.0));
    }

    #[test]
    fn meter_snapshots_include_peak_and_rms() {
        let shared = MixerShared::new();
        shared.apply_controls(&MixerControls::default());
        let mut core = MixerCore::new();
        let _ = render_after_ramp(&mut core, &shared, &[0.5, -0.5], &[0.0, 0.0]);
        let meters = shared.meters();
        assert!(meters.mic.peak > 0.4);
        assert!(meters.mic.rms > 0.3);
        assert!(meters.soundboard.peak < 0.05);
    }

    #[test]
    fn mono_44100_converts_to_stereo_48k() {
        let format = SourceFormat {
            sample_rate: 44_100,
            channels: 1,
            bits_per_sample: 32,
            sample_kind: SampleKind::Float32,
        };
        let src_frames = 441;
        let mut bytes = Vec::new();
        for _ in 0..src_frames {
            bytes.extend_from_slice(&0.25f32.to_le_bytes());
        }
        let mut decode = vec![0.0f32; src_frames];
        let mut stereo = vec![0.0f32; src_frames * 2];
        let mut dst = vec![0.0f32; mixer_max_output_samples(src_frames, 44_100)];
        let mut resampler = LinearResampler::new(44_100, SAMPLE_RATE);
        let written = convert_mic_packet(
            format,
            &bytes,
            &mut decode,
            &mut stereo,
            &mut resampler,
            &mut dst,
        );
        assert!(
            written > src_frames,
            "44.1 kHz should upsample, wrote {written}"
        );
        assert_eq!(written % 2, 0);
        assert!((dst[0] - 0.25).abs() < 0.02);
        assert!(
            (dst[1] - 0.25).abs() < 0.02,
            "mono should duplicate to stereo"
        );
    }

    #[test]
    fn converter_handles_96k_stereo() {
        let mut converter = MicConverter::new(96_000);
        let src_frames = 96;
        let mut src = vec![0.0f32; src_frames * 2];
        for frame in 0..src_frames {
            src[frame * 2] = 0.1;
            src[frame * 2 + 1] = -0.1;
        }
        let mut dst = vec![0.0f32; mixer_max_output_samples(src_frames, 96_000)];
        let written = converter.convert_f32(&src, 2, 96_000, &mut dst);
        let out_frames = written / 2;
        assert!(
            out_frames < src_frames,
            "96 kHz should downsample, got {out_frames}"
        );
        assert!(out_frames > 0);
    }

    #[test]
    fn feedback_guard_blocks_cable_loop_and_warns_on_full_mix() {
        let mut controls = MixerControls {
            monitor_enabled: true,
            monitor_mode: MonitorMode::FullMix.as_str().into(),
            ..MixerControls::default()
        };
        let mic = device(
            "mic",
            "CABLE Output (VB-Audio Virtual Cable)",
            DeviceFlow::Capture,
        );
        let monitor = device(
            "cable",
            "CABLE Input (VB-Audio Virtual Cable)",
            DeviceFlow::Render,
        );
        let blocked = evaluate_feedback_guard(&controls, Some(&mic), Some(&monitor));
        assert!(blocked.blocked);
        assert!(blocked.warning.unwrap().contains("loops back"));

        let speakers = device("spk", "Speakers", DeviceFlow::Render);
        let warn = evaluate_feedback_guard(&controls, Some(&mic), Some(&speakers));
        assert!(!warn.blocked);
        assert!(warn.warning.unwrap().contains("feedback"));

        controls.monitor_mode = MonitorMode::SoundboardOnly.as_str().into();
        let safe = evaluate_feedback_guard(&controls, Some(&mic), Some(&speakers));
        assert!(!safe.blocked);
        assert!(safe.warning.is_none());
    }

    #[test]
    fn mock_engine_mixes_injected_mic_and_soundboard() {
        let soundboard = SoundboardEngine::mock();
        soundboard
            .play(PlayVoiceRequest {
                button_id: Arc::from("btn"),
                clip_id: Arc::from("clip"),
                samples: Arc::new(tone(4_800, 0.2)),
                volume: 1.0,
                looping: true,
                overlap: OverlapMode::AllowOverlap,
            })
            .unwrap();
        let engine = MixerEngine::mock(soundboard.shared());
        engine.start().unwrap();
        engine.inject_mic_frames(&tone(MIXER_RAMP_FRAMES as usize + 64, 0.15));
        let mut core = MixerCore::new();
        engine
            .pump_mock_with_core(&mut core, MIXER_RAMP_FRAMES as u64 + 32)
            .unwrap();
        let written = engine.mock_output().written();
        assert!(!written.is_empty());
        let tail = &written[written.len().saturating_sub(16)..];
        assert!(
            tail.iter().any(|sample| sample.abs() > 0.2),
            "mixed output should contain mic + soundboard energy"
        );
        let meters = engine.snapshot().meters;
        assert!(meters.mic.peak > 0.05);
        engine.stop().unwrap();
        assert_eq!(engine.snapshot().status, "stopped");
        engine.shutdown();
        soundboard.shutdown();
    }

    #[test]
    fn start_stop_lifecycle_joins_threads() {
        let soundboard = SoundboardEngine::mock();
        let engine = MixerEngine::mock(soundboard.shared());
        engine.start().unwrap();
        assert_eq!(engine.snapshot().status, "running");
        engine.start().unwrap();
        engine.stop().unwrap();
        engine.stop().unwrap();
        assert_eq!(engine.snapshot().status, "stopped");
        engine.shutdown();
        soundboard.shutdown();
    }

    #[test]
    fn monitor_soundboard_only_excludes_mic() {
        let shared = MixerShared::new();
        let controls = MixerControls {
            monitor_enabled: true,
            monitor_mode: MonitorMode::SoundboardOnly.as_str().into(),
            ..MixerControls::default()
        };
        shared.apply_controls(&controls);
        let mut core = MixerCore::new();
        let frames = MIXER_RAMP_FRAMES as usize + 8;
        let mut mic = vec![0.0f32; frames * 2];
        let mut sb = vec![0.0f32; frames * 2];
        for frame in 0..frames {
            mic[frame * 2] = 0.4;
            mic[frame * 2 + 1] = 0.4;
            sb[frame * 2] = 0.1;
            sb[frame * 2 + 1] = 0.1;
        }
        let mut master = vec![0.0f32; frames * 2];
        let mut monitor = vec![0.0f32; frames * 2];
        core.mix_block(&shared, &mic, &sb, &mut master, &mut monitor);
        let last = frames * 2 - 2;
        assert!((monitor[last] - 0.1).abs() < 0.03);
        assert!(master[last] > 0.4);
    }
}

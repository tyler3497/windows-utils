//! Audio capture engine for Windows Utils.
//!
//! The crate has no Tauri or UI dependency. Capture converts every source to
//! 48 kHz stereo `f32` and stores the most recent window in a lock-free rolling
//! buffer. Disk I/O, SQLite, and UI work stay outside this crate.

mod cable;
mod capture;
mod devices;
mod drift;
mod error;
mod format;
mod mixer;
mod mock;
mod playback;
mod ring;
mod sessions;
mod sink;
mod soundboard;
mod spsc;
mod types;
mod virtual_mic;

#[cfg(windows)]
mod windows_backend;

pub use cable::{
    capture_side_name, classify_cable_render, detect_virtual_cables, manual_capture_hint,
    CableKind, EndpointDescriptor, VirtualCableMatch, VAC_DOWNLOAD_URL, VB_CABLE_DOWNLOAD_URL,
    VOICEMEETER_DOWNLOAD_URL,
};
pub use capture::{CaptureEngine, CaptureStatus};
pub use devices::{DeviceCatalog, DeviceMonitor};
pub use drift::{DriftBuffer, DRIFT_MAX_FRAMES, DRIFT_MIN_FRAMES, DRIFT_TARGET_FRAMES};
pub use error::{EngineError, EngineResult};
pub use format::{
    convert_packet, decode_to_f32, max_output_samples, mix_to_stereo, LinearResampler, SampleKind,
    SourceFormat, BYTES_PER_FRAME, CHANNELS, SAMPLE_RATE,
};
pub use mixer::{
    convert_mic_packet, evaluate_feedback_guard, mixer_max_output_samples, soft_limit,
    ChannelMeter, FeedbackGuard, MicConverter, MixerControls, MixerCore, MixerEngine, MixerMeters,
    MixerShared, MixerSnapshot, MixerStatus, MonitorMode, CLIP_THRESHOLD, LIMITER_CEILING,
    MIXER_BLOCK_FRAMES, MIXER_RAMP_FRAMES,
};
pub use mock::{fill_seconds, MockAudioEngine, MockDeviceMonitor};
pub use playback::{
    MockPlaybackSink, PlaybackEngine, PlaybackSnapshot, PlaybackStatus, SharedPlayhead,
};
pub use ring::{
    bytes_for_duration, clamp_duration, samples_for_duration, RollingBuffer, BYTES_PER_SECOND,
    DEFAULT_DURATION_SECS, MAX_DURATION_SECS, MIN_DURATION_SECS,
};
pub use sessions::SessionCatalog;
pub use sink::{
    MixedOutputTap, MixerSink, MixerSinkFormat, MockRenderSink, NullSink, SharedMockRenderSink,
};
pub use soundboard::{
    clamp_soundboard_volume, render_soundboard_frames, soft_clip, CachedClipPcm, OverlapMode,
    PlayVoiceRequest, SharedMixer, SoundboardEngine, SoundboardPlaybackSnapshot,
    SoundboardVoiceSnapshot, VoiceMixer, GAIN_RAMP_FRAMES, MAX_SOUNDBOARD_VOLUME, MAX_VOICES,
};
pub use spsc::SpscSampleRing;
pub use types::{AudioApp, CaptureDevice, CaptureSource, DeviceChange, DeviceFlow};
pub use virtual_mic::{
    convert_mix_to_device, evaluate_virtual_mic_feedback, evaluate_virtual_mic_status,
    sample_rate_mismatch_warning, MixedTapSource, MockVirtualMicSink, SampleRatePreference,
    VirtualMicEngine, VirtualMicSettings, VirtualMicSink, VirtualMicSnapshot, VirtualMicStatus,
    VirtualMicStatusInput,
};

#[cfg(windows)]
pub use windows_backend::{NotificationMonitor, WindowsDeviceCatalog, WindowsSessionCatalog};

/// List active endpoints for `flow`. Uses WASAPI on Windows and mocks elsewhere.
pub fn list_devices(flow: DeviceFlow) -> EngineResult<Vec<CaptureDevice>> {
    #[cfg(windows)]
    {
        WindowsDeviceCatalog::new()?.list_devices(flow)
    }
    #[cfg(not(windows))]
    {
        Ok(MockAudioEngine::new().list_devices(flow))
    }
}

/// List endpoints with optional hardware IDs for virtual-cable detection.
pub fn list_endpoints(flow: DeviceFlow) -> EngineResult<Vec<EndpointDescriptor>> {
    #[cfg(windows)]
    {
        let _com_catalog = WindowsDeviceCatalog::new()?;
        let _ = _com_catalog;
        windows_list_endpoints(flow)
    }
    #[cfg(not(windows))]
    {
        Ok(MockAudioEngine::new()
            .list_devices(flow)
            .into_iter()
            .map(|device| EndpointDescriptor::from_device(&device, None))
            .collect())
    }
}

#[cfg(windows)]
fn windows_list_endpoints(flow: DeviceFlow) -> EngineResult<Vec<EndpointDescriptor>> {
    use windows_backend::com::{create_enumerator, ComGuard};
    let _com = ComGuard::new()?;
    let enumerator = create_enumerator()?;
    windows_backend::devices::enumerate_endpoints(&enumerator, flow)
}

/// List audio-producing applications grouped by root process.
pub fn list_audio_apps() -> EngineResult<Vec<AudioApp>> {
    #[cfg(windows)]
    {
        WindowsSessionCatalog::new()?.list_apps()
    }
    #[cfg(not(windows))]
    {
        Ok(MockAudioEngine::new().list_apps())
    }
}

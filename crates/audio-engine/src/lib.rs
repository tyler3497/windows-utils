//! Audio capture engine for Windows Utils.
//!
//! The crate has no Tauri or UI dependency. Capture converts every source to
//! 48 kHz stereo `f32` and stores the most recent window in a lock-free rolling
//! buffer. Disk I/O, SQLite, and UI work stay outside this crate.

mod capture;
mod devices;
mod error;
mod format;
mod mock;
mod playback;
mod ring;
mod sessions;
mod soundboard;
mod spsc;
mod types;

#[cfg(windows)]
mod windows_backend;

pub use capture::{CaptureEngine, CaptureStatus};
pub use devices::{DeviceCatalog, DeviceMonitor};
pub use error::{EngineError, EngineResult};
pub use format::{
    convert_packet, decode_to_f32, max_output_samples, mix_to_stereo, LinearResampler, SampleKind,
    SourceFormat, BYTES_PER_FRAME, CHANNELS, SAMPLE_RATE,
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
pub use soundboard::{
    clamp_soundboard_volume, fanout_soundboard_block, soft_clip, CachedClipPcm, OverlapMode,
    PlayVoiceRequest, SharedMixer, SoundboardEngine, SoundboardMonitorStatus,
    SoundboardPlaybackSnapshot, SoundboardVoiceSnapshot, VoiceMixer, GAIN_RAMP_FRAMES,
    MAX_SOUNDBOARD_VOLUME, MAX_VOICES,
};
pub use spsc::SpscSampleRing;
pub use types::{AudioApp, CaptureDevice, CaptureSource, DeviceChange, DeviceFlow};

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

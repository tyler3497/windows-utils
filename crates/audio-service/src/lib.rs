//! Shared audio device service contract.
//!
//! The crate exposes [`AudioService`] plus two backends:
//! - [`MockAudioService`] for unit tests and non-Windows hosts
//! - [`WindowsAudioService`] on Windows, using Core Audio and `IPolicyConfig`

mod mock;
mod types;

#[cfg(windows)]
mod windows_backend;

pub use mock::MockAudioService;
pub use types::{AudioDevice, AudioError, AudioEvent, AudioResult, DeviceId};

#[cfg(windows)]
pub use windows_backend::WindowsAudioService;

use std::sync::Arc;

use tokio::sync::broadcast;

/// Enumerate, inspect, and switch playback devices.
pub trait AudioService: Send + Sync {
    fn list_devices(&self) -> AudioResult<Vec<AudioDevice>>;
    fn default_playback_device(&self) -> AudioResult<AudioDevice>;
    fn set_default_playback_device(&self, device_id: &DeviceId) -> AudioResult<()>;
    fn subscribe_changes(&self) -> broadcast::Receiver<AudioEvent>;

    /// Release OS callbacks and background threads. Safe to call more than once.
    fn shutdown(&self) {}
}

/// Construct the platform audio backend.
///
/// Windows uses Core Audio. Other platforms keep the in-memory mock so unit
/// tests and frontend preview wiring still compile.
pub fn create_audio_service() -> AudioResult<(Arc<dyn AudioService>, &'static str)> {
    #[cfg(windows)]
    {
        let service = WindowsAudioService::new()?;
        Ok((Arc::new(service), "windows-core-audio"))
    }
    #[cfg(not(windows))]
    {
        Ok((Arc::new(MockAudioService::default()), "mock"))
    }
}

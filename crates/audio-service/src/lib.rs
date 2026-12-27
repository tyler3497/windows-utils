//! Shared audio device service contract.
//!
//! Phase 1 ships the trait plus an in-memory mock used by unit tests and the
//! host wiring. The Windows Core Audio implementation (`IPolicyConfig` +
//! `IMMNotificationClient`) is scheduled for Phase 2.

mod mock;
mod types;

pub use mock::MockAudioService;
pub use types::{AudioDevice, AudioError, AudioEvent, AudioResult, DeviceId};

use tokio::sync::broadcast;

/// Enumerate, inspect, and switch playback devices.
pub trait AudioService: Send + Sync {
    fn list_devices(&self) -> AudioResult<Vec<AudioDevice>>;
    fn default_playback_device(&self) -> AudioResult<AudioDevice>;
    fn set_default_playback_device(&self, device_id: &DeviceId) -> AudioResult<()>;
    fn subscribe_changes(&self) -> broadcast::Receiver<AudioEvent>;
}

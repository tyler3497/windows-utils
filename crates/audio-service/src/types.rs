use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Stable identifier for an audio endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeviceId(pub String);

impl DeviceId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for DeviceId {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

impl std::fmt::Display for DeviceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Playback (or capture) device advertised by an [`crate::AudioService`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDevice {
    pub id: DeviceId,
    pub name: String,
    pub is_default: bool,
    pub is_available: bool,
}

/// Notifications emitted when the device graph changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AudioEvent {
    DevicesChanged,
    DefaultDeviceChanged { device_id: DeviceId },
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum AudioError {
    #[error("audio device not found: {0}")]
    NotFound(String),

    #[error("audio device is not available: {0}")]
    Unavailable(String),

    #[error("no default playback device is available")]
    NoDefaultDevice,

    #[error("audio backend error: {0}")]
    Backend(String),
}

pub type AudioResult<T> = Result<T, AudioError>;

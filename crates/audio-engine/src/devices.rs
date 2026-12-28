//! Audio endpoint enumeration and change monitoring.

use crate::error::EngineResult;
use crate::types::{CaptureDevice, DeviceChange, DeviceFlow};

/// Lists active render and capture endpoints. Never changes Windows defaults.
pub trait DeviceCatalog: Send + Sync {
    fn list_devices(&self, flow: DeviceFlow) -> EngineResult<Vec<CaptureDevice>>;
    fn default_device(&self, flow: DeviceFlow) -> EngineResult<Option<CaptureDevice>>;
}

/// Polls connect/disconnect and default-device changes.
pub trait DeviceMonitor: Send {
    fn poll_changes(&self) -> Vec<DeviceChange>;
}

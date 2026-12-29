//! Windows WASAPI backend for capture, devices, and sessions.

pub(crate) mod com;
pub(crate) mod devices;
mod notification;
mod playback;
mod process_loopback;
mod sessions;
mod soundboard;
mod wasapi;

pub use devices::WindowsDeviceCatalog;
pub use notification::NotificationMonitor;
pub use playback::spawn_playback;
pub use sessions::WindowsSessionCatalog;
pub use soundboard::spawn_soundboard_playback;
pub use wasapi::spawn_capture;

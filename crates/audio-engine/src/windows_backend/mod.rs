//! Windows WASAPI backend for capture, devices, and sessions.

mod com;
mod devices;
mod notification;
mod playback;
mod process_loopback;
mod sessions;
mod soundboard;
mod wasapi;

pub use devices::WindowsDeviceCatalog;
pub use playback::spawn_playback;
pub use sessions::WindowsSessionCatalog;
pub use soundboard::spawn_soundboard_playback;
pub use wasapi::spawn_capture;

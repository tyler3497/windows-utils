//! Windows WASAPI backend for capture, devices, and sessions.

mod com;
mod devices;
mod notification;
mod process_loopback;
mod sessions;
mod wasapi;

pub use devices::WindowsDeviceCatalog;
pub use sessions::WindowsSessionCatalog;
pub use wasapi::spawn_capture;

//! Windows implementations for Discord detection, UI Automation, RPC probe,
//! safety monitoring, and RegisterHotKey.

pub mod com;
pub mod detection;
pub mod hotkeys;
pub mod rpc;
pub mod uia;
pub mod verification;

pub use detection::{detect_discord, WindowsDiscordDetector};
pub use hotkeys::WindowsHotkeyRuntime;
pub use rpc::{discover_ipc_pipes, probe_rpc};
pub use uia::WindowsUiaBackend;
pub use verification::{capture_foreground, WindowsSafetyMonitor};

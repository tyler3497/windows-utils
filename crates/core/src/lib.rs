//! Shared foundation for the Windows Utility Hub.
//!
//! This crate owns domain types, structured logging, the typed event bus, and
//! SQLite-backed settings persistence. It has no Tauri or UI dependency.

pub mod error;
pub mod event_bus;
pub mod logging;
pub mod persistence;
pub mod settings;
pub mod types;

pub use error::{CoreError, CoreResult};
pub use event_bus::{EventBus, HubEvent};
pub use logging::init_logging;
pub use persistence::Database;
pub use settings::AppSettingsStore;
pub use types::{
    AppSettings, Diagnostics, HealthStatus, ModuleInfo, ThemePreference, UpdateChannel,
    UpdatePreferences, MAX_RECENT_MODULES,
};

/// File name of the settings database inside the app data directory.
pub const SETTINGS_DB_FILE: &str = "settings.db";

/// Folder name used when documenting the Windows app data location.
pub const APP_DATA_FOLDER: &str = "WindowsUtils";

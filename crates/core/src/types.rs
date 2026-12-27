use serde::{Deserialize, Serialize};

/// User-facing theme preference stored in SQLite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ThemePreference {
    Light,
    Dark,
    #[default]
    System,
}

impl ThemePreference {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::System => "system",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            "system" => Some(Self::System),
            _ => None,
        }
    }
}

/// Release channel used by the GitHub Releases updater.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum UpdateChannel {
    #[default]
    Stable,
    Preview,
}

impl UpdateChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Preview => "preview",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "stable" => Some(Self::Stable),
            "preview" => Some(Self::Preview),
            _ => None,
        }
    }
}

/// Update-related preferences persisted in SQLite and honored by the host updater.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePreferences {
    pub check_on_startup: bool,
    pub auto_download: bool,
    pub channel: UpdateChannel,
}

impl Default for UpdatePreferences {
    fn default() -> Self {
        Self {
            check_on_startup: true,
            auto_download: false,
            channel: UpdateChannel::Stable,
        }
    }
}

/// Centralized application settings persisted in SQLite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub theme: ThemePreference,
    pub launch_at_startup: bool,
    pub minimize_to_tray: bool,
    pub start_minimized: bool,
    pub updates: UpdatePreferences,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            launch_at_startup: false,
            minimize_to_tray: true,
            start_minimized: false,
            updates: UpdatePreferences::default(),
        }
    }
}

/// Snapshot of a registered module for the frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub icon: String,
    pub version: String,
    pub capabilities: Vec<String>,
    pub initialized: bool,
    pub error: Option<String>,
}

/// High-level process health returned to the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthStatus {
    pub ok: bool,
    pub app_version: String,
    pub database_ok: bool,
    pub module_count: usize,
    pub failed_modules: usize,
}

/// Diagnostic payload for support and the About view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostics {
    pub app_name: String,
    pub app_version: String,
    pub database_path: String,
    pub database_ok: bool,
    pub schema_version: u32,
    pub modules: Vec<ModuleInfo>,
    pub audio_backend: String,
    pub youtube_router_backend: String,
    pub started_at: String,
}

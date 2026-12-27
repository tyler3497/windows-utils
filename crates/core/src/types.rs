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

/// Maximum number of recently opened modules retained in SQLite.
pub const MAX_RECENT_MODULES: usize = 8;

/// Centralized application settings persisted in SQLite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub theme: ThemePreference,
    pub launch_at_startup: bool,
    pub minimize_to_tray: bool,
    pub start_minimized: bool,
    pub updates: UpdatePreferences,
    #[serde(default)]
    pub favorite_modules: Vec<String>,
    #[serde(default)]
    pub recent_modules: Vec<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            launch_at_startup: false,
            minimize_to_tray: true,
            start_minimized: false,
            updates: UpdatePreferences::default(),
            favorite_modules: Vec::new(),
            recent_modules: Vec::new(),
        }
    }
}

impl AppSettings {
    /// Drop empty or duplicate module ids and cap the recent list.
    pub fn sanitized(mut self) -> Self {
        self.favorite_modules = sanitize_module_ids(self.favorite_modules, None);
        self.recent_modules = sanitize_module_ids(self.recent_modules, Some(MAX_RECENT_MODULES));
        self
    }

    pub fn toggle_favorite(&mut self, module_id: &str) {
        let module_id = module_id.trim();
        if module_id.is_empty() {
            return;
        }
        if let Some(index) = self.favorite_modules.iter().position(|id| id == module_id) {
            self.favorite_modules.remove(index);
        } else {
            self.favorite_modules.push(module_id.to_string());
        }
        *self = self.clone().sanitized();
    }

    pub fn record_recent(&mut self, module_id: &str) {
        let module_id = module_id.trim();
        if module_id.is_empty() {
            return;
        }
        self.recent_modules.retain(|id| id != module_id);
        self.recent_modules.insert(0, module_id.to_string());
        *self = self.clone().sanitized();
    }
}

fn sanitize_module_ids(ids: Vec<String>, limit: Option<usize>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut sanitized = Vec::new();
    for id in ids {
        let trimmed = id.trim();
        if trimmed.is_empty() || !seen.insert(trimmed.to_string()) {
            continue;
        }
        sanitized.push(trimmed.to_string());
        if limit.is_some_and(|max| sanitized.len() >= max) {
            break;
        }
    }
    sanitized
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

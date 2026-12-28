use serde::{Deserialize, Serialize};

/// Discord microphone Input Profile values relevant to this module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InputProfile {
    VoiceIsolation,
    Studio,
}

impl InputProfile {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::VoiceIsolation => "Voice Isolation",
            Self::Studio => "Studio",
        }
    }

    pub fn parse_label(label: &str) -> Option<Self> {
        let normalized = label.trim().to_ascii_lowercase();
        if normalized.contains("voice isolation") {
            Some(Self::VoiceIsolation)
        } else if normalized == "studio" || normalized.contains("studio") {
            Some(Self::Studio)
        } else {
            None
        }
    }
}

/// How a capability is classified for the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SupportLevel {
    Supported,
    Experimental,
    Unsupported,
}

/// One Discord desktop process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscordProcessInfo {
    pub pid: u32,
    pub exe_name: String,
    pub image_path: Option<String>,
}

/// One top-level Discord window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscordWindowInfo {
    pub hwnd: u64,
    pub pid: u32,
    pub title: String,
    pub class_name: String,
    pub visible: bool,
    pub minimized: bool,
    pub foreground: bool,
}

/// Snapshot of Discord desktop detection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscordDetection {
    pub detected: bool,
    pub processes: Vec<DiscordProcessInfo>,
    pub windows: Vec<DiscordWindowInfo>,
    pub ipc_pipes: Vec<String>,
}

impl DiscordDetection {
    pub fn not_running() -> Self {
        Self {
            detected: false,
            processes: Vec::new(),
            windows: Vec::new(),
            ipc_pipes: Vec::new(),
        }
    }
}

/// Foreground and focus snapshot used by the safety monitor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForegroundSnapshot {
    pub hwnd: u64,
    pub pid: u32,
    pub title: Option<String>,
    pub keyboard_focus_hwnd: u64,
    pub discord_window_foreground: bool,
    pub discord_window_activated: bool,
}

/// Before/after safety comparison for one operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SafetyReport {
    pub before: ForegroundSnapshot,
    pub after: ForegroundSnapshot,
    pub foreground_unchanged: bool,
    pub keyboard_focus_unchanged: bool,
    pub discord_activation_unchanged: bool,
    pub aborted: bool,
}

impl SafetyReport {
    pub fn compare(before: ForegroundSnapshot, after: ForegroundSnapshot) -> Self {
        let foreground_unchanged = before.hwnd == after.hwnd && before.pid == after.pid;
        let keyboard_focus_unchanged = before.keyboard_focus_hwnd == after.keyboard_focus_hwnd;
        let discord_activation_unchanged = before.discord_window_foreground
            == after.discord_window_foreground
            && before.discord_window_activated == after.discord_window_activated;
        let aborted =
            !foreground_unchanged || !keyboard_focus_unchanged || !discord_activation_unchanged;
        Self {
            before,
            after,
            foreground_unchanged,
            keyboard_focus_unchanged,
            discord_activation_unchanged,
            aborted,
        }
    }

    pub fn preserved(&self) -> bool {
        !self.aborted
    }
}

/// One UI Automation element discovered during inspection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiaElementInfo {
    pub name: String,
    pub automation_id: String,
    pub class_name: String,
    pub control_type: String,
    pub is_enabled: bool,
    pub is_offscreen: bool,
    pub invoke_pattern: bool,
    pub selection_item_pattern: bool,
    pub toggle_pattern: bool,
    pub selection_pattern: bool,
    pub is_selected: Option<bool>,
    pub depth: u32,
}

/// Result of a non-mutating accessibility tree inspection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccessibilityInspection {
    pub backend: String,
    pub chromium_accessibility_wake_attempted: bool,
    pub windows_inspected: usize,
    pub elements_discovered: usize,
    pub voice_isolation_found: bool,
    pub studio_found: bool,
    pub input_profile_found: bool,
    pub selection_state_readable: bool,
    pub invoke_supported: bool,
    pub selection_item_supported: bool,
    pub toggle_supported: bool,
    pub current_profile: Option<InputProfile>,
    pub notes: Vec<String>,
    pub elements: Vec<UiaElementInfo>,
    pub safety: Option<SafetyReport>,
}

/// Result of a non-mutating background interaction probe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundProbeResult {
    pub attempted: bool,
    pub mutated_settings: bool,
    pub elements_read: usize,
    pub patterns_queried: usize,
    pub notes: Vec<String>,
    pub safety: SafetyReport,
}

/// Documented Discord RPC / IPC probe. Never includes tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcProbeResult {
    pub pipes_found: Vec<String>,
    pub connected_pipe: Option<String>,
    pub handshake_ok: bool,
    pub authenticated: bool,
    pub get_voice_settings_attempted: bool,
    pub documented_fields: Vec<String>,
    pub input_profile_field_present: bool,
    pub error: Option<String>,
    pub notes: Vec<String>,
}

/// Backend availability advertised to the profile manager and UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackendStatus {
    pub id: String,
    pub label: String,
    pub available: bool,
    pub switching_supported: bool,
    pub verification_supported: bool,
    pub support_level: SupportLevel,
    pub notes: String,
}

/// Outcome of a gated switch attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchAttempt {
    pub requested: InputProfile,
    pub command_sent: bool,
    pub verified_profile: Option<InputProfile>,
    pub verification_succeeded: bool,
    pub message: String,
    pub safety: Option<SafetyReport>,
}

/// Parsed RegisterHotKey binding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedHotkey {
    pub original: String,
    pub modifiers: u32,
    pub vk: u32,
}

/// Registration status for one hotkey.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyRegistration {
    pub shortcut: String,
    pub registered: bool,
    pub error: Option<String>,
}

/// Combined hotkey listener status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyStatus {
    pub enabled: bool,
    pub voice_isolation: HotkeyRegistration,
    pub studio: HotkeyRegistration,
}

/// Which profile a hotkey requested.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HotkeySlot {
    VoiceIsolation,
    Studio,
}

impl HotkeySlot {
    pub fn profile(self) -> InputProfile {
        match self {
            Self::VoiceIsolation => InputProfile::VoiceIsolation,
            Self::Studio => InputProfile::Studio,
        }
    }
}

/// Structured diagnostic log entry. Never contains auth tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticLogEntry {
    pub timestamp: String,
    pub operation: String,
    pub triggered_hotkey: Option<String>,
    pub requested_profile: Option<InputProfile>,
    pub backend: Option<String>,
    pub detection: Option<DiscordDetection>,
    pub accessibility: Option<AccessibilityInspection>,
    pub rpc_probe: Option<RpcProbeResult>,
    pub actions: Vec<String>,
    pub safety: Option<SafetyReport>,
    pub verification_succeeded: Option<bool>,
    pub verified_profile: Option<InputProfile>,
    pub error: Option<String>,
}

/// Documented GET_VOICE_SETTINGS / SET_VOICE_SETTINGS field names.
pub const DOCUMENTED_VOICE_SETTINGS_FIELDS: &[&str] = &[
    "input",
    "output",
    "mode",
    "automatic_gain_control",
    "echo_cancellation",
    "noise_suppression",
    "qos",
    "silence_warning",
    "deaf",
    "mute",
];

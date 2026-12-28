//! Discord desktop detection, UI Automation inspection, documented IPC probe,
//! foreground safety monitoring, and RegisterHotKey support.
//!
//! Stage 1 never switches Discord's Input Profile. Backends can inspect and
//! report, but `switch_profile` stays gated until a live client confirms a
//! non-disruptive method.

mod automation;
mod error;
mod hotkey_parse;
mod mock;
mod types;

#[cfg(windows)]
mod windows_backend;

use std::sync::Arc;

pub use automation::{DiscordAutomationBackend, DiscordDetector, SafetyMonitor};
pub use error::{DiscordServiceError, DiscordServiceResult};
pub use hotkey_parse::parse_hotkey;
pub use mock::{MockAutomationBackend, MockDiscordDetector, MockSafetyMonitor};
pub use types::{
    AccessibilityInspection, BackendStatus, BackgroundProbeResult, DiagnosticLogEntry,
    DiscordDetection, DiscordProcessInfo, DiscordWindowInfo, ForegroundSnapshot,
    HotkeyRegistration, HotkeySlot, HotkeyStatus, InputProfile, ParsedHotkey, RpcProbeResult,
    SafetyReport, SupportLevel, SwitchAttempt, UiaElementInfo, DOCUMENTED_VOICE_SETTINGS_FIELDS,
};

#[cfg(windows)]
pub use windows_backend::{
    capture_foreground, detect_discord, discover_ipc_pipes, probe_rpc, WindowsDiscordDetector,
    WindowsHotkeyRuntime, WindowsSafetyMonitor, WindowsUiaBackend,
};

/// Combined runtime services used by the Discord profiles module.
pub struct DiscordProfilesService {
    pub detector: Arc<dyn DiscordDetector>,
    pub backend: Arc<dyn DiscordAutomationBackend>,
    pub safety: Arc<dyn SafetyMonitor>,
    pub backend_name: &'static str,
}

/// Construct the platform Discord profiles service.
pub fn create_discord_profiles_service() -> DiscordProfilesService {
    #[cfg(windows)]
    {
        DiscordProfilesService {
            detector: Arc::new(WindowsDiscordDetector),
            backend: Arc::new(WindowsUiaBackend),
            safety: Arc::new(WindowsSafetyMonitor),
            backend_name: "windows-uia",
        }
    }
    #[cfg(not(windows))]
    {
        DiscordProfilesService {
            detector: Arc::new(MockDiscordDetector::new()),
            backend: Arc::new(MockAutomationBackend::new()),
            safety: Arc::new(MockSafetyMonitor::new()),
            backend_name: "mock",
        }
    }
}

/// Documented RPC probe. On non-Windows hosts this reports that IPC is unavailable.
pub fn probe_discord_rpc() -> RpcProbeResult {
    #[cfg(windows)]
    {
        probe_rpc()
    }
    #[cfg(not(windows))]
    {
        RpcProbeResult {
            pipes_found: Vec::new(),
            connected_pipe: None,
            handshake_ok: false,
            authenticated: false,
            get_voice_settings_attempted: false,
            documented_fields: DOCUMENTED_VOICE_SETTINGS_FIELDS
                .iter()
                .map(|field| (*field).to_string())
                .collect(),
            input_profile_field_present: false,
            error: Some("Discord IPC is only available on Windows.".into()),
            notes: vec!["RPC probe skipped on this platform.".into()],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_without_discord_is_safe() {
        let service = create_discord_profiles_service();
        let detection = service.detector.detect();
        if !detection.detected {
            assert!(detection.processes.is_empty());
        }
    }

    #[test]
    fn safety_monitor_captures_without_discord() {
        let service = create_discord_profiles_service();
        let detection = service.detector.detect();
        let snapshot = service.safety.capture(&detection);
        let report = SafetyReport::compare(snapshot.clone(), snapshot);
        assert!(report.preserved());
    }

    #[test]
    fn inspect_without_discord_returns_not_running() {
        let service = create_discord_profiles_service();
        let detection = DiscordDetection::not_running();
        let err = service
            .backend
            .inspect_accessibility(&detection)
            .unwrap_err();
        assert_eq!(err, DiscordServiceError::DiscordNotRunning);
    }

    #[test]
    fn switch_stays_disabled_on_mock_or_stage1_backend() {
        let backend = MockAutomationBackend::new();
        let detector = MockDiscordDetector::new();
        detector.set_running(true);
        let detection = detector.detect();
        let attempt = backend
            .switch_profile(&detection, InputProfile::Studio)
            .unwrap();
        assert!(!attempt.command_sent);
        assert!(!attempt.verification_succeeded);
        assert!(attempt.verified_profile.is_none());
    }

    #[test]
    fn documented_rpc_fields_exclude_input_profile() {
        assert!(!DOCUMENTED_VOICE_SETTINGS_FIELDS
            .iter()
            .any(|field| field.contains("profile") || field.contains("isolation")));
        assert!(DOCUMENTED_VOICE_SETTINGS_FIELDS.contains(&"noise_suppression"));
    }

    #[cfg(windows)]
    #[test]
    fn uia_inspect_live_discord_or_skip() {
        let service = create_discord_profiles_service();
        let detection = service.detector.detect();
        if !detection.detected {
            return;
        }
        match service.backend.inspect_accessibility(&detection) {
            Ok(inspection) => {
                assert_eq!(inspection.backend, "windows-uia");
            }
            Err(DiscordServiceError::FocusChanged) => {
                panic!("accessibility inspection changed the foreground window or keyboard focus");
            }
            Err(_) => {}
        }
    }
}

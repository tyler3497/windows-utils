use parking_lot::Mutex;

use crate::automation::{DiscordAutomationBackend, DiscordDetector, SafetyMonitor};
use crate::error::{DiscordServiceError, DiscordServiceResult};
use crate::types::{
    AccessibilityInspection, BackendStatus, BackgroundProbeResult, DiscordDetection,
    DiscordProcessInfo, DiscordWindowInfo, ForegroundSnapshot, InputProfile, SafetyReport,
    SupportLevel, SwitchAttempt,
};

/// In-memory detector used by unit tests and non-Windows hosts.
#[derive(Debug)]
pub struct MockDiscordDetector {
    detection: Mutex<DiscordDetection>,
}

impl MockDiscordDetector {
    pub fn new() -> Self {
        Self {
            detection: Mutex::new(DiscordDetection::not_running()),
        }
    }
}

impl Default for MockDiscordDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl MockDiscordDetector {
    pub fn set_running(&self, running: bool) {
        let mut detection = self.detection.lock();
        if running {
            *detection = DiscordDetection {
                detected: true,
                processes: vec![DiscordProcessInfo {
                    pid: 4242,
                    exe_name: "Discord.exe".into(),
                    image_path: Some(r"C:\Mock\Discord.exe".into()),
                }],
                windows: vec![DiscordWindowInfo {
                    hwnd: 0x100,
                    pid: 4242,
                    title: "Discord".into(),
                    class_name: "Chrome_WidgetWin_1".into(),
                    visible: true,
                    minimized: false,
                    foreground: false,
                }],
                ipc_pipes: vec![r"\\.\pipe\discord-ipc-0".into()],
            };
        } else {
            *detection = DiscordDetection::not_running();
        }
    }
}

impl DiscordDetector for MockDiscordDetector {
    fn detect(&self) -> DiscordDetection {
        self.detection.lock().clone()
    }
}

/// Safety monitor that can simulate a focus change.
#[derive(Debug)]
pub struct MockSafetyMonitor {
    snapshot: Mutex<ForegroundSnapshot>,
    change_after_first: Mutex<bool>,
    captures: Mutex<u32>,
}

impl Default for MockSafetyMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl MockSafetyMonitor {
    pub fn new() -> Self {
        Self {
            snapshot: Mutex::new(ForegroundSnapshot {
                hwnd: 0x200,
                pid: 99,
                title: Some("Game".into()),
                keyboard_focus_hwnd: 0x200,
                discord_window_foreground: false,
                discord_window_activated: false,
            }),
            change_after_first: Mutex::new(false),
            captures: Mutex::new(0),
        }
    }

    pub fn simulate_focus_change_on_next_capture(&self) {
        *self.change_after_first.lock() = true;
    }
}

impl SafetyMonitor for MockSafetyMonitor {
    fn capture(&self, _detection: &DiscordDetection) -> ForegroundSnapshot {
        let mut captures = self.captures.lock();
        *captures += 1;
        let mut snapshot = self.snapshot.lock();
        if *self.change_after_first.lock() && *captures > 1 {
            snapshot.hwnd = 0x100;
            snapshot.pid = 4242;
            snapshot.title = Some("Discord".into());
            snapshot.keyboard_focus_hwnd = 0x100;
            snapshot.discord_window_foreground = true;
            snapshot.discord_window_activated = true;
        }
        snapshot.clone()
    }
}

/// Stage 1 mock backend: inspection works, switching stays unsupported.
#[derive(Debug, Default)]
pub struct MockAutomationBackend {
    pub inspect_profile: Mutex<Option<InputProfile>>,
}

impl MockAutomationBackend {
    pub fn new() -> Self {
        Self {
            inspect_profile: Mutex::new(None),
        }
    }
}

impl DiscordAutomationBackend for MockAutomationBackend {
    fn id(&self) -> &'static str {
        "mock"
    }

    fn status(&self) -> BackendStatus {
        BackendStatus {
            id: self.id().into(),
            label: "Mock backend".into(),
            available: true,
            switching_supported: false,
            verification_supported: self.inspect_profile.lock().is_some(),
            support_level: SupportLevel::Experimental,
            notes: "Mock backend never switches Discord Input Profile.".into(),
        }
    }

    fn inspect_accessibility(
        &self,
        detection: &DiscordDetection,
    ) -> DiscordServiceResult<AccessibilityInspection> {
        if !detection.detected {
            return Err(DiscordServiceError::DiscordNotRunning);
        }
        let current = *self.inspect_profile.lock();
        Ok(AccessibilityInspection {
            backend: self.id().into(),
            chromium_accessibility_wake_attempted: false,
            windows_inspected: detection.windows.len(),
            elements_discovered: 0,
            voice_isolation_found: current == Some(InputProfile::VoiceIsolation),
            studio_found: current == Some(InputProfile::Studio),
            input_profile_found: current.is_some(),
            selection_state_readable: current.is_some(),
            invoke_supported: false,
            selection_item_supported: current.is_some(),
            toggle_supported: false,
            current_profile: current,
            notes: vec!["Mock inspection does not talk to Discord.".into()],
            elements: Vec::new(),
            safety: None,
        })
    }

    fn probe_background_interaction(
        &self,
        detection: &DiscordDetection,
    ) -> DiscordServiceResult<BackgroundProbeResult> {
        if !detection.detected {
            return Err(DiscordServiceError::DiscordNotRunning);
        }
        let snapshot = ForegroundSnapshot {
            hwnd: 0x200,
            pid: 99,
            title: Some("Game".into()),
            keyboard_focus_hwnd: 0x200,
            discord_window_foreground: false,
            discord_window_activated: false,
        };
        Ok(BackgroundProbeResult {
            attempted: true,
            mutated_settings: false,
            elements_read: 0,
            patterns_queried: 0,
            notes: vec!["Mock probe performed no Discord interaction.".into()],
            safety: SafetyReport::compare(snapshot.clone(), snapshot),
        })
    }

    fn read_current_profile(
        &self,
        detection: &DiscordDetection,
    ) -> DiscordServiceResult<Option<InputProfile>> {
        if !detection.detected {
            return Err(DiscordServiceError::DiscordNotRunning);
        }
        Ok(*self.inspect_profile.lock())
    }

    fn switch_profile(
        &self,
        detection: &DiscordDetection,
        target: InputProfile,
    ) -> DiscordServiceResult<SwitchAttempt> {
        if !detection.detected {
            return Err(DiscordServiceError::DiscordNotRunning);
        }
        Ok(SwitchAttempt {
            requested: target,
            command_sent: false,
            verified_profile: None,
            verification_succeeded: false,
            message: "Stage 1 mock backend keeps Input Profile switching disabled.".into(),
            safety: None,
        })
    }
}

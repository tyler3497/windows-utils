use crate::error::DiscordServiceResult;
use crate::types::{
    AccessibilityInspection, BackendStatus, BackgroundProbeResult, DiscordDetection, InputProfile,
    SwitchAttempt,
};

/// Isolated automation backend. Profile switching stays behind this trait so a
/// later verified backend can replace UI Automation or RPC without rewriting
/// the profile manager.
pub trait DiscordAutomationBackend: Send + Sync {
    fn id(&self) -> &'static str;
    fn status(&self) -> BackendStatus;
    fn inspect_accessibility(
        &self,
        detection: &DiscordDetection,
    ) -> DiscordServiceResult<AccessibilityInspection>;
    fn probe_background_interaction(
        &self,
        detection: &DiscordDetection,
    ) -> DiscordServiceResult<BackgroundProbeResult>;
    fn read_current_profile(
        &self,
        detection: &DiscordDetection,
    ) -> DiscordServiceResult<Option<InputProfile>>;
    fn switch_profile(
        &self,
        detection: &DiscordDetection,
        target: InputProfile,
    ) -> DiscordServiceResult<SwitchAttempt>;
}

/// Detect Discord desktop processes, windows, and local IPC pipes.
pub trait DiscordDetector: Send + Sync {
    fn detect(&self) -> DiscordDetection;
}

/// Capture the current foreground window and keyboard focus.
pub trait SafetyMonitor: Send + Sync {
    fn capture(&self, detection: &DiscordDetection) -> crate::types::ForegroundSnapshot;
}

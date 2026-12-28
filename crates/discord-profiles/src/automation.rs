use std::sync::Arc;

use discord_profiles_service::{
    AccessibilityInspection, BackendStatus, BackgroundProbeResult, DiscordAutomationBackend,
    DiscordDetection, DiscordServiceResult, InputProfile, SwitchAttempt,
};

/// Isolated backend handle used by the profile manager.
pub struct AutomationFacade {
    backend: Arc<dyn DiscordAutomationBackend>,
}

impl AutomationFacade {
    pub fn new(backend: Arc<dyn DiscordAutomationBackend>) -> Self {
        Self { backend }
    }

    pub fn status(&self) -> BackendStatus {
        self.backend.status()
    }

    pub fn inspect(
        &self,
        detection: &DiscordDetection,
    ) -> DiscordServiceResult<AccessibilityInspection> {
        self.backend.inspect_accessibility(detection)
    }

    pub fn probe_background(
        &self,
        detection: &DiscordDetection,
    ) -> DiscordServiceResult<BackgroundProbeResult> {
        self.backend.probe_background_interaction(detection)
    }

    pub fn read_current_profile(
        &self,
        detection: &DiscordDetection,
    ) -> DiscordServiceResult<Option<InputProfile>> {
        self.backend.read_current_profile(detection)
    }

    pub fn switch_profile(
        &self,
        detection: &DiscordDetection,
        target: InputProfile,
    ) -> DiscordServiceResult<SwitchAttempt> {
        self.backend.switch_profile(detection, target)
    }
}

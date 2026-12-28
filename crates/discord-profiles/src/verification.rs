use std::sync::Arc;

use discord_profiles_service::{DiscordDetection, ForegroundSnapshot, SafetyMonitor, SafetyReport};

/// Foreground and focus-preservation checks around Discord operations.
pub struct VerificationMonitor {
    safety: Arc<dyn SafetyMonitor>,
}

impl VerificationMonitor {
    pub fn new(safety: Arc<dyn SafetyMonitor>) -> Self {
        Self { safety }
    }

    pub fn capture(&self, detection: &DiscordDetection) -> ForegroundSnapshot {
        self.safety.capture(detection)
    }

    pub fn compare(
        &self,
        before: ForegroundSnapshot,
        detection: &DiscordDetection,
    ) -> SafetyReport {
        SafetyReport::compare(before, self.capture(detection))
    }
}

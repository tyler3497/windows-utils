use std::sync::Arc;

use discord_profiles_service::{DiscordDetection, DiscordDetector};

/// Thin wrapper around the isolated Discord detector.
pub struct DiscordDetectionService {
    detector: Arc<dyn DiscordDetector>,
}

impl DiscordDetectionService {
    pub fn new(detector: Arc<dyn DiscordDetector>) -> Self {
        Self { detector }
    }

    pub fn detect(&self) -> DiscordDetection {
        self.detector.detect()
    }
}

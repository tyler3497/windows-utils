//! Experimental Discord Input Profile module.
//!
//! Stage 1 registers the hub module, persists settings, and owns the
//! feasibility pipeline. Runtime work lives in [`DiscordProfilesController`].

mod automation;
mod discord_detection;
mod engine;
mod hotkeys;
mod profile_manager;
mod settings;
mod verification;

pub use engine::{CapabilityLabel, DiscordProfilesController, DiscordProfilesSnapshot};
pub use profile_manager::{ProfileError, ProfileOperationResult, ProfileResult};
pub use settings::DiscordProfilesSettings;

use module_api::{
    Capability, ModuleContext, ModuleResult, ModuleSettingsSchema, SettingField, SettingKind,
    UtilityModule,
};
use serde_json::json;
use tracing::info;

pub const MODULE_ID: &str = "discord-profiles";

const CAPABILITIES: &[Capability] = &[Capability::Settings, Capability::GlobalShortcut];

pub struct DiscordProfilesModule {
    initialized: bool,
}

impl DiscordProfilesModule {
    pub fn new() -> Self {
        Self { initialized: false }
    }
}

impl Default for DiscordProfilesModule {
    fn default() -> Self {
        Self::new()
    }
}

impl UtilityModule for DiscordProfilesModule {
    fn id(&self) -> &'static str {
        MODULE_ID
    }

    fn name(&self) -> &'static str {
        "Discord Voice Profiles (Experimental)"
    }

    fn description(&self) -> &'static str {
        "Investigate whether Discord Input Profile can be switched in the background without interfering with a game."
    }

    fn icon(&self) -> &'static str {
        "mic"
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn capabilities(&self) -> &'static [Capability] {
        CAPABILITIES
    }

    fn settings_schema(&self) -> ModuleSettingsSchema {
        let defaults = DiscordProfilesSettings::default();
        ModuleSettingsSchema {
            fields: vec![
                SettingField {
                    key: "voiceIsolationHotkey".into(),
                    label: "Voice Isolation shortcut".into(),
                    description: "Global hotkey that requests Discord's Voice Isolation Input Profile.".into(),
                    kind: SettingKind::Shortcut,
                    default: json!(defaults.voice_isolation_hotkey),
                },
                SettingField {
                    key: "studioHotkey".into(),
                    label: "Studio shortcut".into(),
                    description: "Global hotkey that requests Discord's Studio Input Profile.".into(),
                    kind: SettingKind::Shortcut,
                    default: json!(defaults.studio_hotkey),
                },
                SettingField {
                    key: "hotkeysEnabled".into(),
                    label: "Enable global hotkeys".into(),
                    description: "Turn Discord profile hotkeys on or off without restarting.".into(),
                    kind: SettingKind::Boolean,
                    default: json!(defaults.hotkeys_enabled),
                },
                SettingField {
                    key: "selectedBackend".into(),
                    label: "Automation backend".into(),
                    description: "Isolated backend used for inspection. Stage 1 defaults to Windows UI Automation.".into(),
                    kind: SettingKind::String,
                    default: json!(defaults.selected_backend),
                },
            ],
        }
    }

    fn init(&mut self, ctx: &ModuleContext) -> ModuleResult<()> {
        let schema = self.settings_schema();
        let existing = ctx
            .settings()
            .get_all(MODULE_ID)
            .map_err(|err| module_api::ModuleError::Message(err.to_string()))?;

        if existing
            .as_object()
            .map(|map| map.is_empty())
            .unwrap_or(true)
        {
            if let Some(defaults) = schema.defaults_object().as_object() {
                for (key, value) in defaults {
                    ctx.settings()
                        .set(MODULE_ID, key, value.clone())
                        .map_err(|err| module_api::ModuleError::Message(err.to_string()))?;
                }
            }
        }

        info!(
            module_id = MODULE_ID,
            "discord voice profiles experimental module initialized"
        );
        self.initialized = true;
        Ok(())
    }

    fn shutdown(&mut self) -> ModuleResult<()> {
        self.initialized = false;
        info!(module_id = MODULE_ID, "discord voice profiles shut down");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::DiscordProfilesController;
    use discord_profiles_service::{
        DiscordProfilesService, InputProfile, MockAutomationBackend, MockDiscordDetector,
        MockSafetyMonitor,
    };
    use module_api::ModuleContext;
    use std::sync::Arc;
    use windows_utils_core::{Database, EventBus};

    fn controller_with(
        detector: Arc<MockDiscordDetector>,
        backend: Arc<MockAutomationBackend>,
        safety: Arc<MockSafetyMonitor>,
    ) -> (DiscordProfilesController, Arc<Database>) {
        let db = Arc::new(Database::open_in_memory().unwrap());
        let ctx = ModuleContext::new(EventBus::new(), db.clone());
        let mut module = DiscordProfilesModule::new();
        module.init(&ctx).unwrap();
        let service = DiscordProfilesService {
            detector,
            backend,
            safety,
            backend_name: "mock",
        };
        let controller = DiscordProfilesController::new(service, db.clone(), EventBus::new());
        (controller, db)
    }

    fn mock_controller() -> (
        DiscordProfilesController,
        Arc<MockDiscordDetector>,
        Arc<Database>,
    ) {
        let detector = Arc::new(MockDiscordDetector::new());
        let backend = Arc::new(MockAutomationBackend::new());
        let safety = Arc::new(MockSafetyMonitor::new());
        let (controller, db) = controller_with(detector.clone(), backend, safety);
        (controller, detector, db)
    }

    #[test]
    fn init_writes_default_settings() {
        let db = Arc::new(Database::open_in_memory().unwrap());
        let ctx = ModuleContext::new(EventBus::new(), db.clone());
        let mut module = DiscordProfilesModule::new();
        module.init(&ctx).unwrap();
        let stored = db.get_module_settings(MODULE_ID).unwrap();
        assert_eq!(stored["voiceIsolationHotkey"], json!("Ctrl+Alt+F9"));
        assert_eq!(stored["studioHotkey"], json!("Ctrl+Alt+F10"));
        assert_eq!(stored["hotkeysEnabled"], json!(true));
        module.shutdown().unwrap();
    }

    #[test]
    fn detection_reports_when_discord_is_absent() {
        let (controller, detector, _) = mock_controller();
        detector.set_running(false);
        let snapshot = controller.test_detection().unwrap();
        assert!(!snapshot.detection.detected);
        assert!(snapshot.verified_profile.is_none());
    }

    #[test]
    fn switch_does_not_mark_profile_active_without_verification() {
        let (controller, detector, _) = mock_controller();
        detector.set_running(true);
        let snapshot = controller.switch_profile(InputProfile::Studio).unwrap();
        assert!(snapshot.verified_profile.is_none());
        assert!(!snapshot.switching_supported);
        assert!(snapshot
            .last_error
            .unwrap_or_default()
            .contains("Could not verify"));
    }

    #[test]
    fn inspect_can_surface_verified_profile_from_backend() {
        let detector = Arc::new(MockDiscordDetector::new());
        detector.set_running(true);
        let backend = Arc::new(MockAutomationBackend::new());
        *backend.inspect_profile.lock() = Some(InputProfile::VoiceIsolation);
        let safety = Arc::new(MockSafetyMonitor::new());
        let (controller, _) = controller_with(detector, backend, safety);
        let snapshot = controller.inspect_accessibility().unwrap();
        assert_eq!(
            snapshot.verified_profile,
            Some(InputProfile::VoiceIsolation)
        );
    }

    #[test]
    fn focus_change_aborts_inspection() {
        let detector = Arc::new(MockDiscordDetector::new());
        detector.set_running(true);
        let backend = Arc::new(MockAutomationBackend::new());
        let safety = Arc::new(MockSafetyMonitor::new());
        let (controller, _) = controller_with(detector, backend, safety.clone());
        safety.simulate_focus_change_on_next_capture();
        // First capture happens before inspection; trigger the change on the after capture
        // by inspecting twice if needed. The mock changes on the next capture, so the
        // before snapshot already differs from later captures.
        let err = controller.inspect_accessibility().unwrap_err();
        assert!(
            err.to_string().contains("focus") || err.to_string().contains("foreground"),
            "{err}"
        );
    }

    #[test]
    fn settings_round_trip_through_sqlite() {
        let (controller, _, db) = mock_controller();
        let mut settings = controller.load_settings().unwrap();
        settings.hotkeys_enabled = false;
        settings.studio_hotkey = "Ctrl+Alt+F11".into();
        controller.save_settings(&settings).unwrap();
        let stored = db.get_module_settings(MODULE_ID).unwrap();
        assert_eq!(stored["hotkeysEnabled"], json!(false));
        assert_eq!(stored["studioHotkey"], json!("Ctrl+Alt+F11"));
    }
}

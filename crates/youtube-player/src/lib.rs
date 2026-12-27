//! Module 2: YouTube Player with independent audio routing.
//!
//! Playback is hosted with YouTube's official IFrame API. Audio is sent to a
//! user-selected Windows endpoint through [`ProcessAudioRouter`] and never
//! changes the system-wide default device.

mod engine;
mod settings;

pub use engine::{PlayerError, PlayerResult, YoutubePlayerController, YoutubePlayerSnapshot};
pub use settings::YoutubePlayerSettings;

use std::sync::Arc;

use module_api::{
    Capability, ModuleContext, ModuleResult, ModuleSettingsSchema, SettingField, SettingKind,
    UtilityModule,
};
use serde_json::json;
use tracing::info;
use youtube_service::ProcessAudioRouter;

pub const MODULE_ID: &str = "youtube-player";

const CAPABILITIES: &[Capability] = &[
    Capability::Settings,
    Capability::ProcessAudioRouting,
    Capability::EmbeddedPlayback,
];

pub struct YoutubePlayerModule {
    router: Arc<dyn ProcessAudioRouter>,
    initialized: bool,
}

impl YoutubePlayerModule {
    pub fn new(router: Arc<dyn ProcessAudioRouter>) -> Self {
        Self {
            router,
            initialized: false,
        }
    }
}

impl UtilityModule for YoutubePlayerModule {
    fn id(&self) -> &'static str {
        MODULE_ID
    }

    fn name(&self) -> &'static str {
        "YouTube Player"
    }

    fn description(&self) -> &'static str {
        "Play YouTube audio through a dedicated output device without changing the system default."
    }

    fn icon(&self) -> &'static str {
        "play"
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn capabilities(&self) -> &'static [Capability] {
        CAPABILITIES
    }

    fn settings_schema(&self) -> ModuleSettingsSchema {
        let defaults = YoutubePlayerSettings::default();
        ModuleSettingsSchema {
            fields: vec![
                SettingField {
                    key: "rememberedOutputDevice".into(),
                    label: "Remembered output device".into(),
                    description: "Playback device restored the next time the player starts.".into(),
                    kind: SettingKind::Device,
                    default: json!(defaults.remembered_output_device),
                },
                SettingField {
                    key: "volume".into(),
                    label: "Volume".into(),
                    description: "Player volume from 0 to 100.".into(),
                    kind: SettingKind::Integer,
                    default: json!(defaults.volume),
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

        let _ = self.router.routed_device(std::process::id());
        info!(
            module_id = MODULE_ID,
            "youtube player initialized with independent process audio routing"
        );
        self.initialized = true;
        Ok(())
    }

    fn shutdown(&mut self) -> ModuleResult<()> {
        self.initialized = false;
        info!(module_id = MODULE_ID, "youtube player shut down");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::YoutubePlayerController;
    use audio_service::{AudioService, DeviceId, MockAudioService};
    use module_api::ModuleContext;
    use std::sync::Arc;
    use windows_utils_core::{Database, EventBus};
    use youtube_service::MockProcessAudioRouter;

    fn controller() -> (
        YoutubePlayerController,
        Arc<MockAudioService>,
        Arc<MockProcessAudioRouter>,
        Arc<Database>,
    ) {
        let db = Arc::new(Database::open_in_memory().unwrap());
        let ctx = ModuleContext::new(EventBus::new(), db.clone());
        let router = Arc::new(MockProcessAudioRouter::new());
        let mut module = YoutubePlayerModule::new(router.clone());
        module.init(&ctx).unwrap();
        let audio = Arc::new(MockAudioService::with_sample_devices());
        let controller = YoutubePlayerController::new(
            audio.clone(),
            router.clone(),
            db.clone(),
            EventBus::new(),
        );
        (controller, audio, router, db)
    }

    #[test]
    fn init_writes_default_settings() {
        let db = Arc::new(Database::open_in_memory().unwrap());
        let ctx = ModuleContext::new(EventBus::new(), db.clone());
        let mut module = YoutubePlayerModule::new(Arc::new(MockProcessAudioRouter::new()));

        module.init(&ctx).unwrap();

        let stored = db.get_module_settings(MODULE_ID).unwrap();
        assert_eq!(stored["volume"], json!(80));
        assert!(stored["rememberedOutputDevice"].is_null());
        module.shutdown().unwrap();
    }

    #[test]
    fn restores_remembered_output_when_connected() {
        let (controller, _audio, router, db) = controller();
        db.set_module_setting(MODULE_ID, "rememberedOutputDevice", &json!("mock-headset"))
            .unwrap();
        db.set_module_setting(MODULE_ID, "volume", &json!(55))
            .unwrap();

        let snapshot = controller.restore_on_startup().unwrap();
        assert_eq!(snapshot.bound_device.unwrap().id.as_str(), "mock-headset");
        assert_eq!(snapshot.volume, 55);
        assert!(snapshot.fallback_notice.is_none());
        if !router.snapshot().is_empty() {
            assert!(router
                .snapshot()
                .values()
                .any(|device| device == "mock-headset"));
        }
    }

    #[test]
    fn falls_back_when_remembered_output_is_disconnected() {
        let (controller, audio, _router, db) = controller();
        db.set_module_setting(MODULE_ID, "rememberedOutputDevice", &json!("mock-headset"))
            .unwrap();
        audio
            .set_device_available(&DeviceId::new("mock-headset"), false)
            .unwrap();

        let snapshot = controller.restore_on_startup().unwrap();
        assert_eq!(snapshot.bound_device.unwrap().id.as_str(), "mock-speakers");
        assert!(snapshot.fallback_notice.unwrap().contains("disconnected"));
        assert_eq!(
            snapshot.remembered_device_id.as_deref(),
            Some("mock-headset")
        );
        assert!(!snapshot.remembered_device_available);
    }

    #[test]
    fn disconnect_falls_back_to_windows_default() {
        let (controller, audio, _router, _) = controller();
        controller.select_output_device("mock-headset").unwrap();
        audio
            .set_device_available(&DeviceId::new("mock-headset"), false)
            .unwrap();

        let snapshot = controller.handle_device_change().unwrap();
        assert_eq!(snapshot.bound_device.unwrap().id.as_str(), "mock-speakers");
        assert!(snapshot.fallback_notice.unwrap().contains("fell back"));
        assert_eq!(
            controller
                .load_settings()
                .unwrap()
                .remembered_output_device
                .as_deref(),
            Some("mock-headset")
        );
    }

    #[test]
    fn reconnect_restores_remembered_output() {
        let (controller, audio, _router, _) = controller();
        controller.select_output_device("mock-headset").unwrap();
        audio
            .set_device_available(&DeviceId::new("mock-headset"), false)
            .unwrap();
        controller.handle_device_change().unwrap();

        audio
            .set_device_available(&DeviceId::new("mock-headset"), true)
            .unwrap();
        let snapshot = controller.handle_device_change().unwrap();
        assert_eq!(snapshot.bound_device.unwrap().id.as_str(), "mock-headset");
        assert!(snapshot.fallback_notice.is_none());
    }

    #[test]
    fn selecting_output_does_not_change_windows_default() {
        let (controller, audio, _router, _) = controller();
        let default_before = audio.default_playback_device().unwrap().id;
        controller.select_output_device("mock-hdmi").unwrap();
        assert_eq!(audio.default_playback_device().unwrap().id, default_before);
        assert_eq!(
            controller
                .snapshot()
                .unwrap()
                .bound_device
                .unwrap()
                .id
                .as_str(),
            "mock-hdmi"
        );
    }

    #[test]
    fn refresh_does_not_reroute_already_bound_pids() {
        let (controller, _audio, router, _) = controller();
        controller.select_output_device("mock-headset").unwrap();
        let after_select = router.set_call_count();

        controller.refresh_process_bindings().unwrap();
        controller.refresh_process_bindings().unwrap();
        controller.handle_device_change().unwrap();

        assert_eq!(
            router.set_call_count(),
            after_select,
            "already-routed PIDs must not be rebound on refresh or device-change ticks"
        );
    }

    #[test]
    fn shutdown_clears_router_state() {
        let (controller, _audio, router, _) = controller();
        controller.select_output_device("mock-headset").unwrap();
        controller.shutdown().unwrap();
        assert!(controller.is_shutdown());
        assert!(router.snapshot().is_empty());
        controller
            .refresh_process_bindings()
            .expect("refresh after shutdown should be a no-op snapshot");
    }
}

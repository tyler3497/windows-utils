//! Module 1: Audio Device Switcher.
//!
//! The module registers settings and capabilities. Runtime switching lives in
//! [`AudioSwitcherController`], which the Tauri host owns so IPC, tray, and the
//! global shortcut share one implementation.

mod engine;
mod settings;
mod toggle;

pub use engine::{
    AudioSwitcherController, AudioSwitcherSnapshot, DeviceSlot, SwitcherError, SwitcherResult,
};
pub use settings::AudioSwitcherSettings;
pub use toggle::{
    plan_toggle, plan_toggle_with_availability, TogglePlan, TogglePlanError, ToggleReason,
};

use std::sync::Arc;

use audio_service::AudioService;
use module_api::{
    Capability, ModuleContext, ModuleResult, ModuleSettingsSchema, SettingField, SettingKind,
    UtilityModule,
};
use serde_json::json;
use tracing::info;

pub const MODULE_ID: &str = "audio-switcher";

const CAPABILITIES: &[Capability] = &[
    Capability::Settings,
    Capability::AudioDevices,
    Capability::GlobalShortcut,
];

pub struct AudioSwitcherModule {
    audio: Arc<dyn AudioService>,
    initialized: bool,
}

impl AudioSwitcherModule {
    pub fn new(audio: Arc<dyn AudioService>) -> Self {
        Self {
            audio,
            initialized: false,
        }
    }
}

impl UtilityModule for AudioSwitcherModule {
    fn id(&self) -> &'static str {
        MODULE_ID
    }

    fn name(&self) -> &'static str {
        "Audio Switcher"
    }

    fn description(&self) -> &'static str {
        "Toggle the default playback device between two outputs with a global shortcut."
    }

    fn icon(&self) -> &'static str {
        "speaker"
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn capabilities(&self) -> &'static [Capability] {
        CAPABILITIES
    }

    fn settings_schema(&self) -> ModuleSettingsSchema {
        let defaults = AudioSwitcherSettings::default();
        ModuleSettingsSchema {
            fields: vec![
                SettingField {
                    key: "deviceA".into(),
                    label: "Device A".into(),
                    description: "Primary playback device used by the toggle.".into(),
                    kind: SettingKind::Device,
                    default: json!(defaults.device_a),
                },
                SettingField {
                    key: "deviceB".into(),
                    label: "Device B".into(),
                    description: "Secondary playback device used by the toggle.".into(),
                    kind: SettingKind::Device,
                    default: json!(defaults.device_b),
                },
                SettingField {
                    key: "fallbackDevice".into(),
                    label: "Fallback device".into(),
                    description: "Device selected when neither A nor B is the current output."
                        .into(),
                    kind: SettingKind::Device,
                    default: json!(defaults.fallback_device),
                },
                SettingField {
                    key: "globalShortcut".into(),
                    label: "Global shortcut".into(),
                    description: "System-wide shortcut that toggles Device A and Device B.".into(),
                    kind: SettingKind::Shortcut,
                    default: json!(defaults.global_shortcut),
                },
                SettingField {
                    key: "shortcutEnabled".into(),
                    label: "Enable global shortcut".into(),
                    description:
                        "Turn the Device A / Device B shortcut on or off without restarting.".into(),
                    kind: SettingKind::Boolean,
                    default: json!(defaults.shortcut_enabled),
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
        } else if existing.get("shortcutEnabled").is_none() {
            ctx.settings()
                .set(MODULE_ID, "shortcutEnabled", json!(true))
                .map_err(|err| module_api::ModuleError::Message(err.to_string()))?;
        }

        let device_count = self
            .audio
            .list_devices()
            .map(|devices| devices.len())
            .unwrap_or(0);
        info!(
            module_id = MODULE_ID,
            device_count, "audio switcher initialized"
        );
        self.initialized = true;
        Ok(())
    }

    fn shutdown(&mut self) -> ModuleResult<()> {
        self.initialized = false;
        info!(module_id = MODULE_ID, "audio switcher shut down");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use audio_service::{AudioEvent, DeviceId, MockAudioService};
    use module_api::ModuleContext;
    use std::sync::Arc;
    use windows_utils_core::{Database, EventBus, HubEvent};

    fn controller() -> (
        AudioSwitcherController,
        Arc<MockAudioService>,
        EventBus,
        Arc<Database>,
    ) {
        let db = Arc::new(Database::open_in_memory().unwrap());
        let event_bus = EventBus::new();
        let ctx = ModuleContext::new(event_bus.clone(), db.clone());
        let audio = Arc::new(MockAudioService::with_sample_devices());
        let mut module = AudioSwitcherModule::new(audio.clone());
        module.init(&ctx).unwrap();
        let controller = AudioSwitcherController::new(audio.clone(), db.clone(), event_bus.clone());
        (controller, audio, event_bus, db)
    }

    fn configure(
        controller: &AudioSwitcherController,
        a: &str,
        b: &str,
        fallback: &str,
    ) -> AudioSwitcherSettings {
        let mut settings = controller.load_settings().unwrap();
        settings.device_a = Some(a.into());
        settings.device_b = Some(b.into());
        settings.fallback_device = Some(fallback.into());
        controller.save_settings(&settings).unwrap()
    }

    #[test]
    fn init_writes_default_settings() {
        let db = Arc::new(Database::open_in_memory().unwrap());
        let ctx = ModuleContext::new(EventBus::new(), db.clone());
        let mut module = AudioSwitcherModule::new(Arc::new(MockAudioService::default()));

        module.init(&ctx).unwrap();

        let stored = db.get_module_settings(MODULE_ID).unwrap();
        assert_eq!(stored["globalShortcut"], json!("Ctrl+Alt+A"));
        assert_eq!(stored["shortcutEnabled"], json!(true));
        assert!(stored["deviceA"].is_null());
        module.shutdown().unwrap();
    }

    #[test]
    fn settings_round_trip_through_sqlite() {
        let (controller, _, _, db) = controller();
        configure(&controller, "mock-speakers", "mock-headset", "mock-hdmi");

        let stored = db.get_module_settings(MODULE_ID).unwrap();
        assert_eq!(stored["deviceA"], json!("mock-speakers"));
        assert_eq!(stored["deviceB"], json!("mock-headset"));
        assert_eq!(stored["fallbackDevice"], json!("mock-hdmi"));

        let loaded = controller.load_settings().unwrap();
        assert_eq!(loaded.device_a.as_deref(), Some("mock-speakers"));
        assert_eq!(loaded.device_b.as_deref(), Some("mock-headset"));
        assert_eq!(loaded.fallback_device.as_deref(), Some("mock-hdmi"));
    }

    #[test]
    fn toggle_switches_a_to_b_and_back() {
        let (controller, audio, _, _) = controller();
        configure(&controller, "mock-speakers", "mock-headset", "mock-hdmi");

        let after_first = controller.toggle().unwrap();
        assert_eq!(
            after_first.current_device.unwrap().id.as_str(),
            "mock-headset"
        );
        assert_eq!(
            audio.default_playback_device().unwrap().id.as_str(),
            "mock-headset"
        );

        let after_second = controller.toggle().unwrap();
        assert_eq!(
            after_second.current_device.unwrap().id.as_str(),
            "mock-speakers"
        );
    }

    #[test]
    fn toggle_uses_device_a_when_neither_preferred_device_is_active() {
        let (controller, _audio, _, _) = controller();
        configure(&controller, "mock-speakers", "mock-headset", "mock-hdmi");
        controller.select_device("mock-hdmi").unwrap();

        let snapshot = controller.toggle().unwrap();
        assert_eq!(
            snapshot.current_device.unwrap().id.as_str(),
            "mock-speakers"
        );
    }

    #[test]
    fn toggle_uses_device_b_when_neither_is_active_and_a_is_unavailable() {
        let (controller, audio, _, _) = controller();
        configure(&controller, "mock-speakers", "mock-headset", "mock-hdmi");
        controller.select_device("mock-hdmi").unwrap();
        audio
            .set_device_available(&DeviceId::new("mock-speakers"), false)
            .unwrap();

        let snapshot = controller.toggle().unwrap();
        assert_eq!(snapshot.current_device.unwrap().id.as_str(), "mock-headset");
    }

    #[test]
    fn toggle_reports_disconnected_target() {
        let (controller, audio, _, _) = controller();
        configure(&controller, "mock-speakers", "mock-headset", "mock-hdmi");
        audio
            .set_device_available(&DeviceId::new("mock-headset"), false)
            .unwrap();

        let err = controller.toggle().unwrap_err();
        assert!(
            err.to_string().contains("not connected") || err.to_string().contains("disconnected")
        );
        let snapshot = controller.snapshot().unwrap();
        assert!(!snapshot.device_b.available);
        assert!(snapshot.last_error.is_some());
        assert_eq!(
            audio.default_playback_device().unwrap().id.as_str(),
            "mock-speakers"
        );
    }

    #[test]
    fn manual_selection_switches_any_active_device() {
        let (controller, audio, _, _) = controller();
        let snapshot = controller.select_device("mock-hdmi").unwrap();
        assert_eq!(snapshot.current_device.unwrap().id.as_str(), "mock-hdmi");
        assert_eq!(
            audio.default_playback_device().unwrap().id.as_str(),
            "mock-hdmi"
        );
    }

    #[test]
    fn missing_device_selection_does_not_crash() {
        let (controller, _, _, _) = controller();
        let err = controller.select_device("unplugged-dac").unwrap_err();
        assert!(err.to_string().contains("not connected"));
    }

    #[tokio::test]
    async fn toggle_publishes_switcher_and_device_events() {
        let (controller, audio, bus, _) = controller();
        configure(&controller, "mock-speakers", "mock-headset", "mock-hdmi");
        let mut hub = bus.subscribe();
        let mut audio_rx = audio.subscribe_changes();

        controller.toggle().unwrap();

        let audio_event = audio_rx.recv().await.unwrap();
        assert_eq!(
            audio_event,
            AudioEvent::DefaultDeviceChanged {
                device_id: DeviceId::new("mock-headset")
            }
        );

        let mut saw_switcher = false;
        for _ in 0..4 {
            if let Ok(event) = hub.try_recv() {
                if event == HubEvent::AudioSwitcherChanged {
                    saw_switcher = true;
                    break;
                }
            }
        }
        assert!(saw_switcher);
    }

    #[test]
    fn preferred_device_removal_falls_back() {
        let (controller, audio, _, _) = controller();
        configure(&controller, "mock-speakers", "mock-headset", "mock-hdmi");
        controller.snapshot().unwrap();

        audio
            .set_device_available(&DeviceId::new("mock-speakers"), false)
            .unwrap();
        let snapshot = controller.handle_device_change().unwrap();
        assert_eq!(snapshot.current_device.unwrap().id.as_str(), "mock-hdmi");
        assert!(!snapshot.device_a.available);
    }
}

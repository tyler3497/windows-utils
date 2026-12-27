//! Module 1: Audio Device Switcher.
//!
//! Phase 1 registers the module, persists its settings schema, and exposes a
//! placeholder UI. Hardware switching via Core Audio is scheduled for Phase 2.

use std::sync::Arc;

use audio_service::AudioService;
use module_api::{
    Capability, ModuleContext, ModuleResult, ModuleSettingsSchema, SettingField, SettingKind,
    UtilityModule,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tracing::info;

pub const MODULE_ID: &str = "audio-switcher";

const CAPABILITIES: &[Capability] = &[
    Capability::Settings,
    Capability::AudioDevices,
    Capability::GlobalShortcut,
];

/// Persisted settings for the audio switcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSwitcherSettings {
    pub device_a: Option<String>,
    pub device_b: Option<String>,
    pub fallback_device: Option<String>,
    pub global_shortcut: String,
}

impl Default for AudioSwitcherSettings {
    fn default() -> Self {
        Self {
            device_a: None,
            device_b: None,
            fallback_device: None,
            global_shortcut: "Ctrl+Alt+A".into(),
        }
    }
}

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
                    description: "Device selected when A or B is unavailable.".into(),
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

        // Touch the injected service so the host wiring is exercised without
        // performing a real device switch in Phase 1.
        let device_count = self
            .audio
            .list_devices()
            .map(|devices| devices.len())
            .unwrap_or(0);
        info!(
            module_id = MODULE_ID,
            device_count, "audio switcher initialized (hardware switching scheduled for Phase 2)"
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
    use audio_service::MockAudioService;
    use module_api::ModuleContext;
    use std::sync::Arc;
    use windows_utils_core::{Database, EventBus};

    #[test]
    fn init_writes_default_settings() {
        let db = Arc::new(Database::open_in_memory().unwrap());
        let ctx = ModuleContext::new(EventBus::new(), db.clone());
        let mut module = AudioSwitcherModule::new(Arc::new(MockAudioService::default()));

        module.init(&ctx).unwrap();

        let stored = db.get_module_settings(MODULE_ID).unwrap();
        assert_eq!(stored["globalShortcut"], json!("Ctrl+Alt+A"));
        assert!(stored["deviceA"].is_null());
        module.shutdown().unwrap();
    }
}

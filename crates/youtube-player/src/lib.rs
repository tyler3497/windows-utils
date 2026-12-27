//! Module 2: YouTube Player with independent audio routing.
//!
//! Phase 1 registers the module and its settings schema. Embedded playback and
//! per-process device routing are scheduled for Phase 3.

use std::sync::Arc;

use module_api::{
    Capability, ModuleContext, ModuleResult, ModuleSettingsSchema, SettingField, SettingKind,
    UtilityModule,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tracing::info;
use youtube_service::ProcessAudioRouter;

pub const MODULE_ID: &str = "youtube-player";

const CAPABILITIES: &[Capability] = &[
    Capability::Settings,
    Capability::ProcessAudioRouting,
    Capability::EmbeddedPlayback,
];

/// Persisted settings for the YouTube player.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YoutubePlayerSettings {
    pub remembered_output_device: Option<String>,
    pub volume: u8,
}

impl Default for YoutubePlayerSettings {
    fn default() -> Self {
        Self {
            remembered_output_device: None,
            volume: 80,
        }
    }
}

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

        // Confirm the router trait is wired. Phase 1 does not start playback or
        // apply a real process route.
        let _ = self.router.routed_device(0);
        info!(
            module_id = MODULE_ID,
            "youtube player initialized (playback and routing scheduled for Phase 3)"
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
    use module_api::ModuleContext;
    use std::sync::Arc;
    use windows_utils_core::{Database, EventBus};
    use youtube_service::MockProcessAudioRouter;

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
}

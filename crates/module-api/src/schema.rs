use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Kind of a module setting field, used by the Settings UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingKind {
    String,
    Boolean,
    Integer,
    Device,
    Shortcut,
}

/// One configurable field belonging to a module.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingField {
    pub key: String,
    pub label: String,
    pub description: String,
    pub kind: SettingKind,
    pub default: Value,
}

/// Declarative settings schema advertised by a module.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ModuleSettingsSchema {
    pub fields: Vec<SettingField>,
}

impl ModuleSettingsSchema {
    pub fn defaults_object(&self) -> Value {
        let mut map = serde_json::Map::new();
        for field in &self.fields {
            map.insert(field.key.clone(), field.default.clone());
        }
        Value::Object(map)
    }
}

/// Capability flags advertised to the hub and UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Capability {
    Settings,
    AudioDevices,
    GlobalShortcut,
    ProcessAudioRouting,
    EmbeddedPlayback,
}

impl Capability {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Settings => "settings",
            Self::AudioDevices => "audioDevices",
            Self::GlobalShortcut => "globalShortcut",
            Self::ProcessAudioRouting => "processAudioRouting",
            Self::EmbeddedPlayback => "embeddedPlayback",
        }
    }
}

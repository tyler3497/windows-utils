use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Persisted settings for the audio switcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSwitcherSettings {
    pub device_a: Option<String>,
    pub device_b: Option<String>,
    pub fallback_device: Option<String>,
    pub global_shortcut: String,
    #[serde(default = "default_shortcut_enabled")]
    pub shortcut_enabled: bool,
}

fn default_shortcut_enabled() -> bool {
    true
}

impl Default for AudioSwitcherSettings {
    fn default() -> Self {
        Self {
            device_a: None,
            device_b: None,
            fallback_device: None,
            global_shortcut: "Ctrl+Alt+A".into(),
            shortcut_enabled: true,
        }
    }
}

impl AudioSwitcherSettings {
    pub fn from_json(value: &Value) -> Self {
        let defaults = Self::default();
        Self {
            device_a: optional_string(value.get("deviceA")).or(defaults.device_a),
            device_b: optional_string(value.get("deviceB")).or(defaults.device_b),
            fallback_device: optional_string(value.get("fallbackDevice"))
                .or(defaults.fallback_device),
            global_shortcut: value
                .get("globalShortcut")
                .and_then(Value::as_str)
                .filter(|text| !text.trim().is_empty())
                .unwrap_or(&defaults.global_shortcut)
                .to_string(),
            shortcut_enabled: value
                .get("shortcutEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.shortcut_enabled),
        }
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| serde_json::json!({}))
    }
}

fn optional_string(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(text)) if !text.trim().is_empty() => Some(text.clone()),
        Some(Value::Null) | None => None,
        Some(other) => other
            .as_str()
            .map(ToOwned::to_owned)
            .filter(|text| !text.is_empty()),
    }
}

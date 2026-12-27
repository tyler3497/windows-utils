use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Persisted settings for the YouTube player.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

impl YoutubePlayerSettings {
    pub fn from_json(value: &Value) -> Self {
        let defaults = Self::default();
        Self {
            remembered_output_device: optional_string(value.get("rememberedOutputDevice"))
                .or(defaults.remembered_output_device),
            volume: value
                .get("volume")
                .and_then(Value::as_u64)
                .map(|volume| volume.min(100) as u8)
                .unwrap_or(defaults.volume),
        }
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| serde_json::json!({}))
    }

    pub fn clamped(mut self) -> Self {
        self.volume = self.volume.min(100);
        self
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

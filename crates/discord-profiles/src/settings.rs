use discord_profiles_service::parse_hotkey;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Persisted settings for Discord Voice Profiles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscordProfilesSettings {
    pub voice_isolation_hotkey: String,
    pub studio_hotkey: String,
    pub hotkeys_enabled: bool,
    pub selected_backend: String,
}

impl Default for DiscordProfilesSettings {
    fn default() -> Self {
        Self {
            voice_isolation_hotkey: "Ctrl+Alt+F9".into(),
            studio_hotkey: "Ctrl+Alt+F10".into(),
            hotkeys_enabled: true,
            selected_backend: "windows-uia".into(),
        }
    }
}

impl DiscordProfilesSettings {
    pub fn from_json(value: &Value) -> Self {
        let defaults = Self::default();
        Self {
            voice_isolation_hotkey: string_or(
                value.get("voiceIsolationHotkey"),
                &defaults.voice_isolation_hotkey,
            ),
            studio_hotkey: string_or(value.get("studioHotkey"), &defaults.studio_hotkey),
            hotkeys_enabled: value
                .get("hotkeysEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.hotkeys_enabled),
            selected_backend: string_or(value.get("selectedBackend"), &defaults.selected_backend),
        }
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| serde_json::json!({}))
    }

    pub fn validate(&self) -> Result<(), String> {
        parse_hotkey(&self.voice_isolation_hotkey).map_err(|err| err.to_string())?;
        parse_hotkey(&self.studio_hotkey).map_err(|err| err.to_string())?;
        if self
            .voice_isolation_hotkey
            .eq_ignore_ascii_case(&self.studio_hotkey)
        {
            return Err(
                "Voice Isolation and Studio hotkeys must be different combinations.".into(),
            );
        }
        Ok(())
    }
}

fn string_or(value: Option<&Value>, fallback: &str) -> String {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_match_stage1_hotkeys() {
        let settings = DiscordProfilesSettings::default();
        assert_eq!(settings.voice_isolation_hotkey, "Ctrl+Alt+F9");
        assert_eq!(settings.studio_hotkey, "Ctrl+Alt+F10");
        assert!(settings.hotkeys_enabled);
        settings.validate().unwrap();
    }

    #[test]
    fn from_json_fills_missing_keys() {
        let parsed = DiscordProfilesSettings::from_json(&json!({}));
        assert_eq!(parsed, DiscordProfilesSettings::default());
    }
}

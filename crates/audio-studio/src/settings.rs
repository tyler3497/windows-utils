use audio_engine::{CaptureSource, DEFAULT_DURATION_SECS, MAX_DURATION_SECS, MIN_DURATION_SECS};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Persisted settings for Audio Studio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioStudioSettings {
    pub buffer_duration_seconds: u32,
    pub capture_mode: String,
    pub capture_device_id: Option<String>,
    pub capture_process_id: Option<u32>,
    pub follow_default_device: bool,
    pub save_replay_hotkey: String,
    pub save_replay_hotkey_enabled: bool,
    pub auto_open_editor_on_save: bool,
    pub default_export_format: String,
}

impl Default for AudioStudioSettings {
    fn default() -> Self {
        Self {
            buffer_duration_seconds: DEFAULT_DURATION_SECS,
            capture_mode: "systemOutput".into(),
            capture_device_id: None,
            capture_process_id: None,
            follow_default_device: true,
            save_replay_hotkey: "Ctrl+Alt+R".into(),
            save_replay_hotkey_enabled: true,
            auto_open_editor_on_save: false,
            default_export_format: "wav".into(),
        }
    }
}

impl AudioStudioSettings {
    pub fn from_json(value: &Value) -> Self {
        let defaults = Self::default();
        let duration = value
            .get("bufferDurationSeconds")
            .and_then(Value::as_u64)
            .map(|value| value as u32)
            .unwrap_or(defaults.buffer_duration_seconds)
            .clamp(MIN_DURATION_SECS, MAX_DURATION_SECS);
        Self {
            buffer_duration_seconds: duration,
            capture_mode: value
                .get("captureMode")
                .and_then(Value::as_str)
                .filter(|mode| matches!(*mode, "systemOutput" | "application" | "microphone"))
                .unwrap_or(&defaults.capture_mode)
                .to_string(),
            capture_device_id: optional_string(value.get("captureDeviceId")),
            capture_process_id: value
                .get("captureProcessId")
                .and_then(Value::as_u64)
                .map(|pid| pid as u32)
                .filter(|pid| *pid != 0),
            follow_default_device: value
                .get("followDefaultDevice")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.follow_default_device),
            save_replay_hotkey: value
                .get("saveReplayHotkey")
                .and_then(Value::as_str)
                .filter(|text| !text.trim().is_empty())
                .unwrap_or(&defaults.save_replay_hotkey)
                .to_string(),
            save_replay_hotkey_enabled: value
                .get("saveReplayHotkeyEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.save_replay_hotkey_enabled),
            auto_open_editor_on_save: value
                .get("autoOpenEditorOnSave")
                .and_then(Value::as_bool)
                .unwrap_or(defaults.auto_open_editor_on_save),
            default_export_format: value
                .get("defaultExportFormat")
                .and_then(Value::as_str)
                .filter(|format| matches!(*format, "wav" | "ogg"))
                .unwrap_or(&defaults.default_export_format)
                .to_string(),
        }
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| serde_json::json!({}))
    }

    pub fn capture_source(&self) -> CaptureSource {
        match self.capture_mode.as_str() {
            "application" => CaptureSource::Application {
                pid: self.capture_process_id.unwrap_or(0),
            },
            "microphone" => CaptureSource::Microphone {
                device_id: self.capture_device_id.clone(),
            },
            _ => CaptureSource::SystemOutput {
                device_id: if self.follow_default_device {
                    None
                } else {
                    self.capture_device_id.clone()
                },
                follow_default: self.follow_default_device,
            },
        }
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

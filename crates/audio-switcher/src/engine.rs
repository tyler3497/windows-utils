use std::collections::HashMap;
use std::sync::Arc;

use audio_service::{AudioDevice, AudioError, AudioService, DeviceId};
use module_api::ModuleSettingsStore;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};
use windows_utils_core::{EventBus, HubEvent};

use crate::settings::AudioSwitcherSettings;
use crate::toggle::{plan_toggle_with_availability, TogglePlanError};
use crate::MODULE_ID;

/// Snapshot of one configured slot (A, B, or fallback).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSlot {
    pub configured_id: Option<String>,
    pub name: Option<String>,
    pub available: bool,
    pub is_default: bool,
}

/// Full UI/tray state for the audio switcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSwitcherSnapshot {
    pub devices: Vec<AudioDevice>,
    pub current_device: Option<AudioDevice>,
    pub device_a: DeviceSlot,
    pub device_b: DeviceSlot,
    pub fallback: DeviceSlot,
    pub settings: AudioSwitcherSettings,
    pub last_error: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum SwitcherError {
    #[error("{0}")]
    Message(String),
    #[error(transparent)]
    Audio(#[from] AudioError),
    #[error(transparent)]
    Plan(#[from] TogglePlanError),
}

pub type SwitcherResult<T> = Result<T, SwitcherError>;

/// Coordinates settings, device switching, and event publication.
pub struct AudioSwitcherController {
    audio: Arc<dyn AudioService>,
    settings_store: Arc<dyn ModuleSettingsStore>,
    event_bus: EventBus,
    last_error: Mutex<Option<String>>,
    name_cache: Mutex<HashMap<String, String>>,
    last_default_id: Mutex<Option<String>>,
}

impl AudioSwitcherController {
    pub fn new(
        audio: Arc<dyn AudioService>,
        settings_store: Arc<dyn ModuleSettingsStore>,
        event_bus: EventBus,
    ) -> Self {
        Self {
            audio,
            settings_store,
            event_bus,
            last_error: Mutex::new(None),
            name_cache: Mutex::new(HashMap::new()),
            last_default_id: Mutex::new(None),
        }
    }

    pub fn audio(&self) -> &Arc<dyn AudioService> {
        &self.audio
    }

    pub fn load_settings(&self) -> SwitcherResult<AudioSwitcherSettings> {
        let stored = self
            .settings_store
            .get_all(MODULE_ID)
            .map_err(|err| SwitcherError::Message(err.to_string()))?;
        Ok(AudioSwitcherSettings::from_json(&stored))
    }

    pub fn save_settings(
        &self,
        settings: &AudioSwitcherSettings,
    ) -> SwitcherResult<AudioSwitcherSettings> {
        let payload = settings.to_json();
        let object = payload.as_object().ok_or_else(|| {
            SwitcherError::Message("audio switcher settings must serialize to an object".into())
        })?;
        for (key, value) in object {
            self.settings_store
                .set(MODULE_ID, key, value.clone())
                .map_err(|err| SwitcherError::Message(err.to_string()))?;
        }
        self.event_bus.publish(HubEvent::ModuleSettingsChanged {
            module_id: MODULE_ID.into(),
            key: "*".into(),
        });
        self.publish_state();
        self.load_settings()
    }

    pub fn snapshot(&self) -> SwitcherResult<AudioSwitcherSnapshot> {
        let settings = self.load_settings()?;
        let devices = self.audio.list_devices().unwrap_or_else(|err| {
            self.set_error(err.to_string());
            Vec::new()
        });
        self.remember_names(&devices);

        let current_device = self.audio.default_playback_device().ok();
        if let Some(current) = &current_device {
            *self.last_default_id.lock() = Some(current.id.as_str().to_string());
        }

        let cache = self.name_cache.lock();
        let device_a = slot_for(settings.device_a.as_deref(), &devices, &cache);
        let device_b = slot_for(settings.device_b.as_deref(), &devices, &cache);
        let fallback = slot_for(settings.fallback_device.as_deref(), &devices, &cache);
        drop(cache);

        Ok(AudioSwitcherSnapshot {
            device_a,
            device_b,
            fallback,
            devices,
            current_device,
            settings,
            last_error: self.last_error.lock().clone(),
        })
    }

    pub fn toggle(&self) -> SwitcherResult<AudioSwitcherSnapshot> {
        let settings = self.load_settings()?;
        let devices = self.audio.list_devices().unwrap_or_default();
        let current = self.audio.default_playback_device().ok();
        let current_id = current.as_ref().map(|device| device.id.as_str());
        let device_a_available = settings.device_a.as_deref().is_some_and(|id| {
            devices
                .iter()
                .any(|device| device.id.as_str() == id && device.is_available)
        });
        let device_b_available = settings.device_b.as_deref().is_some_and(|id| {
            devices
                .iter()
                .any(|device| device.id.as_str() == id && device.is_available)
        });
        let plan = plan_toggle_with_availability(
            current_id,
            &settings,
            device_a_available,
            device_b_available,
        )?;
        self.select_device_id(&plan.target_id)?;
        info!(
            target = %plan.target_id,
            reason = ?plan.reason,
            "audio switcher toggled playback device"
        );
        self.clear_error();
        self.publish_state();
        self.snapshot()
    }

    pub fn select_device(&self, device_id: &str) -> SwitcherResult<AudioSwitcherSnapshot> {
        self.select_device_id(device_id)?;
        self.clear_error();
        self.publish_state();
        self.snapshot()
    }

    /// React to a Core Audio graph change. If Device A or B disappeared while
    /// it was the default, switch to the fallback when that device is available.
    pub fn handle_device_change(&self) -> SwitcherResult<AudioSwitcherSnapshot> {
        let settings = self.load_settings()?;
        let devices = self.audio.list_devices().unwrap_or_default();
        self.remember_names(&devices);

        let previous_default = self.last_default_id.lock().clone();
        let current = self.audio.default_playback_device().ok();
        let preferred_missing = previous_default.as_deref().is_some_and(|id| {
            (settings.device_a.as_deref() == Some(id) || settings.device_b.as_deref() == Some(id))
                && !devices
                    .iter()
                    .any(|device| device.id.as_str() == id && device.is_available)
        });

        if preferred_missing {
            if let Some(fallback) = settings.fallback_device.as_deref() {
                let fallback_available = devices
                    .iter()
                    .any(|device| device.id.as_str() == fallback && device.is_available);
                let already_on_fallback = current
                    .as_ref()
                    .is_some_and(|device| device.id.as_str() == fallback);
                if fallback_available && !already_on_fallback {
                    match self.select_device_id(fallback) {
                        Ok(()) => {
                            info!(
                                fallback,
                                "preferred audio device disappeared; switched to fallback"
                            );
                            self.clear_error();
                        }
                        Err(err) => {
                            warn!(error = %err, "failed to apply fallback after device removal");
                            self.set_error(err.to_string());
                        }
                    }
                } else if !fallback_available {
                    self.set_error(format!(
                        "A preferred audio device was disconnected and the fallback device '{fallback}' is unavailable."
                    ));
                }
            } else {
                self.set_error(
                    "A preferred audio device was disconnected. Configure a fallback device in Settings.".into(),
                );
            }
        }

        if let Ok(current) = self.audio.default_playback_device() {
            *self.last_default_id.lock() = Some(current.id.as_str().to_string());
        }

        self.event_bus.publish(HubEvent::AudioDevicesChanged);
        self.publish_state();
        self.snapshot()
    }

    pub fn record_shortcut_error(&self, message: impl Into<String>) {
        self.set_error(message.into());
        self.publish_state();
    }

    fn select_device_id(&self, device_id: &str) -> SwitcherResult<()> {
        let devices = self.audio.list_devices()?;
        let Some(device) = devices
            .iter()
            .find(|device| device.id.as_str() == device_id)
        else {
            let message = format!(
                "Playback device '{device_id}' is not connected. Reconnect it or choose another output."
            );
            self.set_error(message.clone());
            return Err(SwitcherError::Message(message));
        };
        if !device.is_available {
            let message = format!("{} is disconnected and cannot be selected.", device.name);
            self.set_error(message.clone());
            return Err(SwitcherError::Message(message));
        }

        match self
            .audio
            .set_default_playback_device(&DeviceId::new(device_id))
        {
            Ok(()) => {
                *self.last_default_id.lock() = Some(device_id.to_string());
                Ok(())
            }
            Err(err) => {
                let message = format!("Could not switch to {}: {err}", device.name);
                self.set_error(message.clone());
                Err(SwitcherError::Message(message))
            }
        }
    }

    fn remember_names(&self, devices: &[AudioDevice]) {
        let mut cache = self.name_cache.lock();
        for device in devices {
            cache.insert(device.id.as_str().to_string(), device.name.clone());
        }
    }

    fn set_error(&self, message: String) {
        *self.last_error.lock() = Some(message);
    }

    fn clear_error(&self) {
        *self.last_error.lock() = None;
    }

    fn publish_state(&self) {
        self.event_bus.publish(HubEvent::AudioSwitcherChanged);
    }
}

fn slot_for(
    configured_id: Option<&str>,
    devices: &[AudioDevice],
    cache: &HashMap<String, String>,
) -> DeviceSlot {
    let Some(id) = configured_id.filter(|value| !value.is_empty()) else {
        return DeviceSlot {
            configured_id: None,
            name: None,
            available: false,
            is_default: false,
        };
    };

    if let Some(device) = devices.iter().find(|device| device.id.as_str() == id) {
        return DeviceSlot {
            configured_id: Some(id.to_string()),
            name: Some(device.name.clone()),
            available: device.is_available,
            is_default: device.is_default && device.is_available,
        };
    }

    DeviceSlot {
        configured_id: Some(id.to_string()),
        name: cache.get(id).cloned().or_else(|| Some(id.to_string())),
        available: false,
        is_default: false,
    }
}

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use audio_service::{AudioDevice, AudioError, AudioService};
use module_api::ModuleSettingsStore;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};
use windows_utils_core::{EventBus, HubEvent};
use youtube_service::{clear_processes, player_audio_pids, ProcessAudioRouter, RouterError};

use crate::settings::YoutubePlayerSettings;
use crate::MODULE_ID;

/// Full UI state for the YouTube player.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YoutubePlayerSnapshot {
    pub devices: Vec<AudioDevice>,
    pub default_device: Option<AudioDevice>,
    pub bound_device: Option<AudioDevice>,
    pub remembered_device_id: Option<String>,
    pub remembered_device_available: bool,
    pub volume: u8,
    pub routed_pids: Vec<u32>,
    pub fallback_notice: Option<String>,
    pub last_error: Option<String>,
    pub settings: YoutubePlayerSettings,
}

#[derive(Debug, thiserror::Error)]
pub enum PlayerError {
    #[error("{0}")]
    Message(String),
    #[error(transparent)]
    Audio(#[from] AudioError),
    #[error(transparent)]
    Router(#[from] RouterError),
}

pub type PlayerResult<T> = Result<T, PlayerError>;

struct RuntimeState {
    bound_device_id: Option<String>,
    routed_pids: Vec<u32>,
    fallback_notice: Option<String>,
    last_error: Option<String>,
    fell_back: bool,
}

/// Coordinates remembered output, process routing, and device-change fallback.
pub struct YoutubePlayerController {
    audio: Arc<dyn AudioService>,
    router: Arc<dyn ProcessAudioRouter>,
    settings_store: Arc<dyn ModuleSettingsStore>,
    event_bus: EventBus,
    runtime: Mutex<RuntimeState>,
    shutdown: AtomicBool,
}

impl YoutubePlayerController {
    pub fn new(
        audio: Arc<dyn AudioService>,
        router: Arc<dyn ProcessAudioRouter>,
        settings_store: Arc<dyn ModuleSettingsStore>,
        event_bus: EventBus,
    ) -> Self {
        Self {
            audio,
            router,
            settings_store,
            event_bus,
            runtime: Mutex::new(RuntimeState {
                bound_device_id: None,
                routed_pids: Vec::new(),
                fallback_notice: None,
                last_error: None,
                fell_back: false,
            }),
            shutdown: AtomicBool::new(false),
        }
    }

    pub fn is_shutdown(&self) -> bool {
        self.shutdown.load(Ordering::SeqCst)
    }

    pub fn load_settings(&self) -> PlayerResult<YoutubePlayerSettings> {
        let stored = self
            .settings_store
            .get_all(MODULE_ID)
            .map_err(|err| PlayerError::Message(err.to_string()))?;
        Ok(YoutubePlayerSettings::from_json(&stored).clamped())
    }

    pub fn save_settings(
        &self,
        settings: &YoutubePlayerSettings,
    ) -> PlayerResult<YoutubePlayerSettings> {
        let settings = settings.clone().clamped();
        let object = settings.to_json();
        if let Some(map) = object.as_object() {
            for (key, value) in map {
                self.settings_store
                    .set(MODULE_ID, key, value.clone())
                    .map_err(|err| PlayerError::Message(err.to_string()))?;
            }
        }
        self.event_bus.publish(HubEvent::ModuleSettingsChanged {
            module_id: MODULE_ID.into(),
            key: "*".into(),
        });
        Ok(settings)
    }

    /// Restore the remembered device when it is still connected.
    pub fn restore_on_startup(&self) -> PlayerResult<YoutubePlayerSnapshot> {
        // A previous build may have persisted a route on the hub process.
        // Clear it so GetDefaultAudioEndpoint keeps reporting the Windows default.
        let _ = self.router.clear_process_routing(std::process::id());
        let settings = self.load_settings()?;
        let devices = self.available_devices()?;
        let default = self.default_device();

        if let Some(remembered) = settings.remembered_output_device.clone() {
            if devices
                .iter()
                .any(|device| device.id.as_str() == remembered)
            {
                if let Err(err) = self.bind_device(&remembered, false) {
                    warn!(error = %err, "remembered YouTube output could not be routed yet");
                } else {
                    info!(device_id = %remembered, "restored remembered YouTube output device");
                }
            } else {
                let fallback = default
                    .as_ref()
                    .map(|device| device.id.as_str().to_string())
                    .or_else(|| devices.first().map(|device| device.id.as_str().to_string()));
                let notice = match &fallback {
                    Some(id) => {
                        let name = devices
                            .iter()
                            .find(|device| device.id.as_str() == id)
                            .map(|device| device.name.clone())
                            .unwrap_or_else(|| id.clone());
                        format!(
                            "The remembered YouTube output device is disconnected. Playback fell back to {name}."
                        )
                    }
                    None => "The remembered YouTube output device is disconnected and no fallback playback device is available.".into(),
                };
                if let Some(id) = fallback {
                    if let Err(err) = self.bind_device(&id, true) {
                        warn!(error = %err, "fallback YouTube output could not be routed yet");
                    }
                }
                self.runtime.lock().fallback_notice = Some(notice);
                self.runtime.lock().fell_back = true;
            }
        } else if let Some(default) = default {
            if let Err(err) = self.bind_device(default.id.as_str(), false) {
                warn!(error = %err, "default YouTube output could not be routed yet");
            }
        }

        self.publish_and_snapshot()
    }

    pub fn snapshot(&self) -> PlayerResult<YoutubePlayerSnapshot> {
        let settings = self.load_settings()?;
        let devices = self.audio.list_devices()?;
        let available: Vec<AudioDevice> = devices
            .iter()
            .filter(|device| device.is_available)
            .cloned()
            .collect();
        let default = available.iter().find(|device| device.is_default).cloned();
        let runtime = self.runtime.lock();
        let bound = runtime.bound_device_id.as_ref().and_then(|id| {
            available
                .iter()
                .find(|device| device.id.as_str() == id)
                .cloned()
        });
        let remembered_available = settings
            .remembered_output_device
            .as_ref()
            .map(|id| available.iter().any(|device| device.id.as_str() == id))
            .unwrap_or(false);

        Ok(YoutubePlayerSnapshot {
            devices: available,
            default_device: default,
            bound_device: bound,
            remembered_device_id: settings.remembered_output_device.clone(),
            remembered_device_available: remembered_available,
            volume: settings.volume,
            routed_pids: runtime.routed_pids.clone(),
            fallback_notice: runtime.fallback_notice.clone(),
            last_error: runtime.last_error.clone(),
            settings,
        })
    }

    pub fn select_output_device(&self, device_id: &str) -> PlayerResult<YoutubePlayerSnapshot> {
        let devices = self.available_devices()?;
        if !devices.iter().any(|device| device.id.as_str() == device_id) {
            let message = format!(
                "Playback device '{device_id}' is not connected. Choose another YouTube output."
            );
            self.runtime.lock().last_error = Some(message.clone());
            return Err(PlayerError::Message(message));
        }

        let mut settings = self.load_settings()?;
        settings.remembered_output_device = Some(device_id.to_string());
        self.save_settings(&settings)?;
        if let Err(err) = self.bind_device(device_id, false) {
            warn!(error = %err, "YouTube output selected before an audio process was ready");
        }
        {
            let mut runtime = self.runtime.lock();
            runtime.fallback_notice = None;
            runtime.fell_back = false;
        }
        self.publish_and_snapshot()
    }

    pub fn set_volume(&self, volume: u8) -> PlayerResult<YoutubePlayerSnapshot> {
        let mut settings = self.load_settings()?;
        settings.volume = volume.min(100);
        self.save_settings(&settings)?;
        self.publish_and_snapshot()
    }

    pub fn apply_settings(
        &self,
        settings: &YoutubePlayerSettings,
    ) -> PlayerResult<YoutubePlayerSnapshot> {
        let settings = self.save_settings(settings)?;
        if let Some(device_id) = settings.remembered_output_device.clone() {
            return self.select_output_device(&device_id);
        }
        self.publish_and_snapshot()
    }

    /// Re-discover WebView2 audio PIDs and re-apply the current binding.
    pub fn refresh_process_bindings(&self) -> PlayerResult<YoutubePlayerSnapshot> {
        if self.is_shutdown() {
            return self.snapshot();
        }
        let bound = self.runtime.lock().bound_device_id.clone();
        if let Some(device_id) = bound {
            self.route_new_pids(&device_id)?;
        }
        self.snapshot()
    }

    pub fn handle_device_change(&self) -> PlayerResult<YoutubePlayerSnapshot> {
        let settings = self.load_settings()?;
        let devices = self.available_devices()?;
        let default = self.default_device();
        let runtime_bound = self.runtime.lock().bound_device_id.clone();
        let remembered = settings.remembered_output_device.clone();

        if let Some(remembered_id) = remembered.as_ref() {
            let remembered_available = devices
                .iter()
                .any(|device| device.id.as_str() == remembered_id);
            if remembered_available {
                let needs_restore = self.runtime.lock().fell_back
                    || runtime_bound.as_deref() != Some(remembered_id.as_str());
                if needs_restore {
                    self.bind_device(remembered_id, false)?;
                    let mut runtime = self.runtime.lock();
                    runtime.fallback_notice = None;
                    runtime.fell_back = false;
                    runtime.last_error = None;
                    info!(device_id = %remembered_id, "remembered YouTube output reconnected");
                } else {
                    self.route_new_pids(remembered_id)?;
                }
                return self.publish_and_snapshot();
            }

            let bound_missing = runtime_bound
                .as_ref()
                .map(|id| !devices.iter().any(|device| device.id.as_str() == id))
                .unwrap_or(true);
            if bound_missing || runtime_bound.as_deref() == Some(remembered_id.as_str()) {
                let fallback = default
                    .as_ref()
                    .map(|device| device.id.as_str().to_string())
                    .or_else(|| devices.first().map(|device| device.id.as_str().to_string()));
                if let Some(id) = fallback {
                    let name = devices
                        .iter()
                        .find(|device| device.id.as_str() == id)
                        .map(|device| device.name.clone())
                        .unwrap_or_else(|| id.clone());
                    self.bind_device(&id, true)?;
                    self.runtime.lock().fallback_notice = Some(format!(
                        "The YouTube output device disconnected. Playback fell back to {name}."
                    ));
                    self.runtime.lock().fell_back = true;
                } else {
                    self.runtime.lock().last_error = Some(
                        "The YouTube output device disconnected and no fallback playback device is available."
                            .into(),
                    );
                }
            }
        } else if let Some(bound) = runtime_bound {
            if !devices.iter().any(|device| device.id.as_str() == bound) {
                if let Some(default) = default {
                    self.bind_device(default.id.as_str(), true)?;
                    self.runtime.lock().fallback_notice = Some(format!(
                        "The YouTube output device disconnected. Playback fell back to {}.",
                        default.name
                    ));
                }
            }
        }

        self.publish_and_snapshot()
    }

    pub fn clear_fallback_notice(&self) -> PlayerResult<YoutubePlayerSnapshot> {
        self.runtime.lock().fallback_notice = None;
        self.snapshot()
    }

    pub fn shutdown(&self) -> PlayerResult<()> {
        self.shutdown.store(true, Ordering::SeqCst);
        let pids = {
            let mut runtime = self.runtime.lock();
            let mut pids = runtime.routed_pids.clone();
            pids.extend(player_audio_pids());
            pids.sort_unstable();
            pids.dedup();
            runtime.routed_pids.clear();
            runtime.bound_device_id = None;
            pids
        };
        if let Err(err) = clear_processes(self.router.as_ref(), &pids) {
            warn!(error = %err, "failed to clear YouTube process audio routing");
        }
        info!("youtube player routing cleared");
        Ok(())
    }

    fn bind_device(&self, device_id: &str, fallback: bool) -> PlayerResult<()> {
        {
            let mut runtime = self.runtime.lock();
            runtime.bound_device_id = Some(device_id.to_string());
            if !fallback {
                runtime.fell_back = false;
            }
        }
        self.apply_route(device_id)
    }

    fn apply_route(&self, device_id: &str) -> PlayerResult<()> {
        let pids = player_audio_pids();
        self.route_pids(device_id, &pids, true)
    }

    /// Route only PIDs that are not already bound to `device_id`.
    ///
    /// Re-applying `SetPersistedDefaultAudioEndpoint` to a live audio process
    /// interrupts playback and produces crackling, so refresh ticks and device
    /// notifications must leave already-routed PIDs alone.
    fn route_new_pids(&self, device_id: &str) -> PlayerResult<()> {
        let pids = player_audio_pids();
        self.route_pids(device_id, &pids, false)
    }

    fn route_pids(&self, device_id: &str, pids: &[u32], force: bool) -> PlayerResult<()> {
        let already_routed = if force {
            Vec::new()
        } else {
            let runtime = self.runtime.lock();
            if runtime.bound_device_id.as_deref() == Some(device_id) {
                runtime.routed_pids.clone()
            } else {
                Vec::new()
            }
        };

        let pending: Vec<u32> = pids
            .iter()
            .copied()
            .filter(|pid| !already_routed.contains(pid))
            .collect();
        if pending.is_empty() {
            let mut runtime = self.runtime.lock();
            runtime.routed_pids.retain(|pid| pids.contains(pid));
            if pids.is_empty() {
                runtime.last_error = None;
            }
            return Ok(());
        }

        let mut first_error = None;
        let mut succeeded = Vec::new();
        for pid in &pending {
            match self.router.set_process_output_device(*pid, device_id) {
                Ok(()) => succeeded.push(*pid),
                Err(err) => {
                    if first_error.is_none() {
                        first_error = Some(err);
                    }
                }
            }
        }

        {
            let mut runtime = self.runtime.lock();
            if force {
                runtime.routed_pids = succeeded.clone();
            } else {
                for pid in &succeeded {
                    if !runtime.routed_pids.contains(pid) {
                        runtime.routed_pids.push(*pid);
                    }
                }
            }
            runtime.routed_pids.retain(|pid| pids.contains(pid));
            runtime.routed_pids.sort_unstable();
            if let Some(err) = &first_error {
                runtime.last_error = Some(err.to_string());
            } else {
                runtime.last_error = None;
            }
        }

        if succeeded.is_empty() {
            if let Some(err) = first_error {
                warn!(device_id, error = %err, "failed to route YouTube player audio");
                return Err(err.into());
            }
        }
        Ok(())
    }

    fn available_devices(&self) -> PlayerResult<Vec<AudioDevice>> {
        Ok(self
            .audio
            .list_devices()?
            .into_iter()
            .filter(|device| device.is_available)
            .collect())
    }

    fn default_device(&self) -> Option<AudioDevice> {
        self.audio.default_playback_device().ok()
    }

    fn publish_and_snapshot(&self) -> PlayerResult<YoutubePlayerSnapshot> {
        self.event_bus.publish(HubEvent::YoutubePlayerChanged);
        self.snapshot()
    }
}

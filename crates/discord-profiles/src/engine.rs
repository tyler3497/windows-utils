use std::sync::Arc;

use discord_profiles_service::{
    create_discord_profiles_service, AccessibilityInspection, BackendStatus, DiagnosticLogEntry,
    DiscordDetection, DiscordProfilesService, HotkeySlot, HotkeyStatus, InputProfile,
    RpcProbeResult, SupportLevel,
};
use module_api::ModuleSettingsStore;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tracing::warn;
use windows_utils_core::{EventBus, HubEvent};

use crate::automation::AutomationFacade;
use crate::discord_detection::DiscordDetectionService;
use crate::hotkeys::HotkeyController;
use crate::profile_manager::{ProfileError, ProfileManager, ProfileOperationResult, ProfileResult};
use crate::settings::DiscordProfilesSettings;
use crate::verification::VerificationMonitor;
use crate::MODULE_ID;

/// Capability labels shown in the experimental UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityLabel {
    pub name: String,
    pub level: SupportLevel,
    pub detail: String,
}

/// Full UI snapshot for Discord Voice Profiles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscordProfilesSnapshot {
    pub detection: DiscordDetection,
    pub backend: BackendStatus,
    pub rpc_probe: Option<RpcProbeResult>,
    pub verified_profile: Option<InputProfile>,
    pub profile_verification_available: bool,
    pub switching_supported: bool,
    pub settings: DiscordProfilesSettings,
    pub hotkeys: HotkeyStatus,
    pub last_error: Option<String>,
    pub last_message: Option<String>,
    pub last_inspection: Option<AccessibilityInspection>,
    pub capabilities: Vec<CapabilityLabel>,
}

/// Host-owned controller for IPC, hotkeys, and diagnostics.
pub struct DiscordProfilesController {
    manager: ProfileManager,
    settings_store: Arc<dyn ModuleSettingsStore>,
    event_bus: EventBus,
    hotkeys: Mutex<HotkeyController>,
    last_error: Mutex<Option<String>>,
    last_message: Mutex<Option<String>>,
    last_inspection: Mutex<Option<AccessibilityInspection>>,
    last_rpc: Mutex<Option<RpcProbeResult>>,
    backend_status: BackendStatus,
}

impl DiscordProfilesController {
    pub fn new(
        service: DiscordProfilesService,
        settings_store: Arc<dyn ModuleSettingsStore>,
        event_bus: EventBus,
    ) -> Self {
        let backend_status = service.backend.status();
        let manager = ProfileManager::new(
            DiscordDetectionService::new(service.detector),
            AutomationFacade::new(service.backend),
            VerificationMonitor::new(service.safety),
        );
        Self {
            manager,
            settings_store,
            event_bus,
            hotkeys: Mutex::new(HotkeyController::new()),
            last_error: Mutex::new(None),
            last_message: Mutex::new(None),
            last_inspection: Mutex::new(None),
            last_rpc: Mutex::new(None),
            backend_status,
        }
    }

    pub fn platform_service() -> DiscordProfilesService {
        create_discord_profiles_service()
    }

    pub fn load_settings(&self) -> ProfileResult<DiscordProfilesSettings> {
        let stored = self
            .settings_store
            .get_all(MODULE_ID)
            .map_err(|err| ProfileError::Message(err.to_string()))?;
        Ok(DiscordProfilesSettings::from_json(&stored))
    }

    pub fn save_settings(
        &self,
        settings: &DiscordProfilesSettings,
    ) -> ProfileResult<DiscordProfilesSettings> {
        settings.validate().map_err(ProfileError::Message)?;
        let payload = settings.to_json();
        let object = payload.as_object().ok_or_else(|| {
            ProfileError::Message("discord profile settings must serialize to an object".into())
        })?;
        for (key, value) in object {
            self.settings_store
                .set(MODULE_ID, key, value.clone())
                .map_err(|err| ProfileError::Message(err.to_string()))?;
        }
        self.apply_hotkeys(settings);
        self.event_bus.publish(HubEvent::ModuleSettingsChanged {
            module_id: MODULE_ID.into(),
            key: "*".into(),
        });
        self.publish_state();
        self.load_settings()
    }

    pub fn apply_hotkeys_from_settings(&self) {
        if let Ok(settings) = self.load_settings() {
            self.apply_hotkeys(&settings);
        }
    }

    pub fn snapshot(&self) -> ProfileResult<DiscordProfilesSnapshot> {
        let settings = self.load_settings()?;
        let detection = self.manager.detect();
        let backend = self.backend_status.clone();
        let verified_profile = self.manager.verified_profile();
        Ok(DiscordProfilesSnapshot {
            detection,
            profile_verification_available: verified_profile.is_some()
                || self
                    .last_inspection
                    .lock()
                    .as_ref()
                    .is_some_and(|inspection| inspection.selection_state_readable),
            switching_supported: backend.switching_supported,
            backend,
            rpc_probe: self.last_rpc.lock().clone(),
            verified_profile,
            settings,
            hotkeys: self.hotkeys.lock().status(),
            last_error: self.last_error.lock().clone(),
            last_message: self.last_message.lock().clone(),
            last_inspection: self.last_inspection.lock().clone(),
            capabilities: capability_labels(),
        })
    }

    pub fn test_detection(&self) -> ProfileResult<DiscordProfilesSnapshot> {
        let detection = self.manager.detect();
        let message = if detection.detected {
            format!(
                "Discord detected: {} process(es), {} window(s).",
                detection.processes.len(),
                detection.windows.len()
            )
        } else {
            "Discord is not running.".into()
        };
        self.set_message(message);
        self.clear_error();
        self.publish_state();
        self.snapshot()
    }

    pub fn inspect_accessibility(&self) -> ProfileResult<DiscordProfilesSnapshot> {
        self.store_operation(self.manager.inspect_accessibility())
    }

    pub fn test_background_interaction(&self) -> ProfileResult<DiscordProfilesSnapshot> {
        self.store_operation(self.manager.test_background_interaction())
    }

    pub fn switch_profile(&self, target: InputProfile) -> ProfileResult<DiscordProfilesSnapshot> {
        self.store_operation(self.manager.switch_profile(target, None))
    }

    pub fn handle_hotkey(&self, slot: HotkeySlot) -> ProfileResult<DiscordProfilesSnapshot> {
        let settings = self.load_settings()?;
        let hotkey = match slot {
            HotkeySlot::VoiceIsolation => settings.voice_isolation_hotkey,
            HotkeySlot::Studio => settings.studio_hotkey,
        };
        self.store_operation(self.manager.switch_profile(slot.profile(), Some(hotkey)))
    }

    pub fn poll_hotkeys(&self) -> Option<HotkeySlot> {
        self.hotkeys.lock().try_recv()
    }

    pub fn probe_rpc(&self) -> ProfileResult<DiscordProfilesSnapshot> {
        let probe = self.manager.probe_rpc();
        *self.last_rpc.lock() = Some(probe.clone());
        if let Some(error) = probe.error {
            self.set_message(error);
        } else {
            self.set_message("Discord RPC probe completed.".into());
        }
        self.publish_state();
        self.snapshot()
    }

    pub fn diagnostic_logs(&self) -> Vec<DiagnosticLogEntry> {
        self.manager.logs()
    }

    pub fn shutdown(&self) {
        self.hotkeys.lock().shutdown();
    }

    fn store_operation(
        &self,
        result: ProfileResult<ProfileOperationResult>,
    ) -> ProfileResult<DiscordProfilesSnapshot> {
        match result {
            Ok(operation) => {
                if let Some(inspection) = operation.inspection.clone() {
                    *self.last_inspection.lock() = Some(inspection);
                }
                if operation.verification_succeeded {
                    self.clear_error();
                    self.set_message(operation.message);
                } else {
                    self.set_message(operation.message.clone());
                    if operation.requested.is_some() {
                        self.set_error(operation.message);
                    } else {
                        self.clear_error();
                    }
                }
                self.publish_state();
                self.snapshot()
            }
            Err(err) => {
                self.set_error(err.to_string());
                self.publish_state();
                Err(err)
            }
        }
    }

    fn apply_hotkeys(&self, settings: &DiscordProfilesSettings) {
        let status = self.hotkeys.lock().apply(
            settings.hotkeys_enabled,
            &settings.voice_isolation_hotkey,
            &settings.studio_hotkey,
        );
        if let Some(error) = status
            .voice_isolation
            .error
            .clone()
            .or(status.studio.error.clone())
        {
            self.set_error(error);
        }
    }

    fn set_error(&self, message: String) {
        *self.last_error.lock() = Some(message);
    }

    fn clear_error(&self) {
        *self.last_error.lock() = None;
    }

    fn set_message(&self, message: String) {
        *self.last_message.lock() = Some(message);
    }

    fn publish_state(&self) {
        self.event_bus.publish(HubEvent::DiscordProfilesChanged);
    }
}

fn capability_labels() -> Vec<CapabilityLabel> {
    vec![
        CapabilityLabel {
            name: "Discord process and window detection".into(),
            level: SupportLevel::Supported,
            detail: "Detects Discord.exe, DiscordPTB.exe, and DiscordCanary.exe plus top-level windows.".into(),
        },
        CapabilityLabel {
            name: "Global hotkeys".into(),
            level: SupportLevel::Supported,
            detail: "RegisterHotKey listener with configurable Voice Isolation and Studio shortcuts.".into(),
        },
        CapabilityLabel {
            name: "Accessibility tree inspection".into(),
            level: SupportLevel::Experimental,
            detail: "Walks Discord's UI Automation tree without activating the window.".into(),
        },
        CapabilityLabel {
            name: "Input Profile verification".into(),
            level: SupportLevel::Experimental,
            detail: "Shows a profile as active only when accessibility selection state can be read.".into(),
        },
        CapabilityLabel {
            name: "Voice Isolation / Studio switching".into(),
            level: SupportLevel::Unsupported,
            detail: "Stage 1 keeps switching disabled until a signed-in client confirms a non-disruptive method.".into(),
        },
        CapabilityLabel {
            name: "Discord RPC Input Profile control".into(),
            level: SupportLevel::Unsupported,
            detail: "Documented GET_VOICE_SETTINGS / SET_VOICE_SETTINGS fields do not include Input Profile.".into(),
        },
    ]
}

impl DiscordProfilesController {
    #[allow(dead_code)]
    fn warn_hotkey(&self, message: &str) {
        warn!(error = message, "discord profile hotkey failed");
    }
}

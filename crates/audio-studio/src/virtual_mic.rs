//! Audio Studio virtual microphone control, persistence, and status snapshots.

use audio_engine::{
    list_devices, CaptureDevice, ChannelMeter, DeviceFlow, VirtualMicSettings, VirtualMicSnapshot,
};
use serde::{Deserialize, Serialize};

use crate::engine::{AudioStudioController, StudioResult};

/// Full virtual microphone snapshot returned to the UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioVirtualMicState {
    pub status: String,
    pub status_label: String,
    pub settings: VirtualMicSettings,
    pub meter: ChannelMeter,
    pub cables: Vec<audio_engine::VirtualCableMatch>,
    pub render_devices: Vec<CaptureDevice>,
    pub capture_devices: Vec<CaptureDevice>,
    pub capture_hint: Option<String>,
    pub device_sample_rate: Option<u32>,
    pub mismatch_warning: Option<String>,
    pub feedback_warning: Option<String>,
    pub mixer_running: bool,
    pub mixer_status: String,
    pub download_url: String,
    pub last_error: Option<String>,
    pub last_notice: Option<String>,
}

impl AudioStudioController {
    pub fn set_virtual_mic_callback(
        &self,
        callback: impl Fn(ChannelMeter, VirtualMicSnapshot) + Send + Sync + 'static,
    ) {
        self.virtual_mic.set_callback(callback);
    }

    pub fn virtual_mic_state(&self) -> StudioResult<AudioVirtualMicState> {
        let _ = self.virtual_mic.refresh_devices();
        self.virtual_mic
            .set_mixer_running(self.mixer.snapshot().status == "running");
        Ok(self.build_virtual_mic_state())
    }

    pub fn update_virtual_mic_settings(
        &self,
        settings: VirtualMicSettings,
    ) -> StudioResult<AudioVirtualMicState> {
        let settings = settings.sanitized();
        self.library.save_virtual_mic_settings(&settings)?;
        match self.virtual_mic.apply_settings(settings) {
            Ok(_) => {
                *self.last_error.lock() = None;
                *self.last_notice.lock() = Some("Virtual microphone settings saved.".into());
            }
            Err(err) => {
                let message = err.to_string();
                *self.last_error.lock() = Some(message.clone());
                return Err(crate::engine::StudioError::Message(message));
            }
        }
        Ok(self.build_virtual_mic_state())
    }

    pub fn reconnect_virtual_mic(&self) -> StudioResult<AudioVirtualMicState> {
        match self.virtual_mic.reconnect() {
            Ok(()) => {
                *self.last_error.lock() = None;
                *self.last_notice.lock() = Some("Virtual microphone reconnect attempted.".into());
            }
            Err(err) => {
                let message = err.to_string();
                *self.last_error.lock() = Some(message.clone());
            }
        }
        Ok(self.build_virtual_mic_state())
    }

    pub fn refresh_virtual_mic_devices(&self) -> StudioResult<AudioVirtualMicState> {
        if let Err(err) = self.virtual_mic.refresh_devices() {
            *self.last_error.lock() = Some(err.to_string());
        }
        Ok(self.build_virtual_mic_state())
    }

    pub fn virtual_mic_meter(&self) -> ChannelMeter {
        self.virtual_mic.snapshot().meter
    }

    pub(crate) fn apply_persisted_virtual_mic_settings(&self) -> StudioResult<()> {
        let settings = self.library.virtual_mic_settings()?;
        self.virtual_mic.apply_settings(settings)?;
        Ok(())
    }

    pub(crate) fn handle_virtual_mic_device_change(&self) {
        let _ = self.virtual_mic.refresh_devices();
    }

    fn build_virtual_mic_state(&self) -> AudioVirtualMicState {
        let mixer_controls = self.mixer.controls();
        let (capture_devices, render_devices) = self.virtual_mic_devices();
        let mic = resolve_device(&capture_devices, mixer_controls.mic_device_id.as_deref());
        let monitor = resolve_device(&render_devices, mixer_controls.monitor_device_id.as_deref());
        let snapshot =
            self.virtual_mic
                .snapshot_with_mixer(mic, monitor, mixer_controls.monitor_enabled);
        AudioVirtualMicState {
            status: snapshot.status,
            status_label: snapshot.status_label,
            settings: snapshot.settings,
            meter: snapshot.meter,
            cables: snapshot.cables,
            render_devices: if snapshot.render_devices.is_empty() {
                render_devices
            } else {
                snapshot.render_devices
            },
            capture_devices,
            capture_hint: snapshot.capture_hint,
            device_sample_rate: snapshot.device_sample_rate,
            mismatch_warning: snapshot.mismatch_warning,
            feedback_warning: snapshot.feedback_warning,
            mixer_running: self.mixer.snapshot().status == "running",
            mixer_status: self.mixer.snapshot().status,
            download_url: audio_engine::VB_CABLE_DOWNLOAD_URL.into(),
            last_error: self
                .last_error
                .lock()
                .clone()
                .or(snapshot.last_error)
                .or_else(|| self.virtual_mic.last_error()),
            last_notice: self.last_notice.lock().clone(),
        }
    }

    fn virtual_mic_devices(&self) -> (Vec<CaptureDevice>, Vec<CaptureDevice>) {
        if self.use_mock {
            let mock = audio_engine::MockAudioEngine::new();
            (
                mock.list_devices(DeviceFlow::Capture),
                mock.list_devices(DeviceFlow::Render),
            )
        } else {
            (
                list_devices(DeviceFlow::Capture).unwrap_or_default(),
                list_devices(DeviceFlow::Render).unwrap_or_default(),
            )
        }
    }
}

fn resolve_device<'a>(devices: &'a [CaptureDevice], id: Option<&str>) -> Option<&'a CaptureDevice> {
    match id.filter(|value| !value.is_empty()) {
        Some(id) => devices.iter().find(|device| device.id == id),
        None => devices
            .iter()
            .find(|device| device.is_default)
            .or(devices.first()),
    }
}

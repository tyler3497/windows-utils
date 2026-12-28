//! Audio Studio mixer control, persistence, and status snapshots.

use audio_engine::{
    evaluate_feedback_guard, list_devices, CaptureDevice, DeviceFlow, FeedbackGuard, MixerControls,
    MixerMeters, MixerSnapshot,
};
use serde::{Deserialize, Serialize};

use crate::engine::{AudioStudioController, StudioError, StudioResult};

/// Full mixer snapshot returned to the UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioMixerState {
    pub status: String,
    pub controls: MixerControls,
    pub meters: MixerMeters,
    pub feedback: FeedbackGuard,
    pub capture_devices: Vec<CaptureDevice>,
    pub render_devices: Vec<CaptureDevice>,
    pub last_error: Option<String>,
    pub last_notice: Option<String>,
}

impl AudioStudioController {
    pub fn set_mixer_callback(
        &self,
        callback: impl Fn(MixerMeters, MixerSnapshot) + Send + Sync + 'static,
    ) {
        self.mixer.set_callback(callback);
    }

    pub fn mixer_state(&self) -> StudioResult<AudioMixerState> {
        let controls = self.library.mixer_settings()?;
        self.mixer.apply_controls(controls.clone())?;
        Ok(self.build_mixer_state(controls))
    }

    pub fn start_mixer(&self) -> StudioResult<AudioMixerState> {
        let controls = self.library.mixer_settings()?;
        let (mics, outputs) = self.mixer_devices();
        let mic = resolve_device(&mics, controls.mic_device_id.as_deref());
        let monitor = resolve_device(&outputs, controls.monitor_device_id.as_deref());
        let feedback = evaluate_feedback_guard(&controls, mic, monitor);
        if feedback.blocked {
            return Err(StudioError::Message(feedback.warning.unwrap_or_else(
                || "Monitoring is blocked to prevent a feedback loop.".into(),
            )));
        }
        self.mixer.apply_controls(controls.clone())?;
        self.soundboard.set_direct_output_enabled(false)?;
        match self.mixer.start() {
            Ok(()) => {
                self.virtual_mic.set_mixer_running(true);
                *self.last_error.lock() = None;
                *self.last_notice.lock() = Some("Mixer started.".into());
            }
            Err(err) => {
                let _ = self.soundboard.set_direct_output_enabled(true);
                let message = err.to_string();
                *self.last_error.lock() = Some(message.clone());
                return Err(StudioError::Message(message));
            }
        }
        Ok(self.build_mixer_state(controls))
    }

    pub fn stop_mixer(&self) -> StudioResult<AudioMixerState> {
        self.mixer.stop()?;
        self.virtual_mic.set_mixer_running(false);
        self.soundboard.set_direct_output_enabled(true)?;
        *self.last_notice.lock() = Some("Mixer stopped.".into());
        let controls = self.library.mixer_settings()?;
        Ok(self.build_mixer_state(controls))
    }

    pub fn update_mixer_controls(&self, controls: MixerControls) -> StudioResult<AudioMixerState> {
        let controls = controls.sanitized();
        let (mics, outputs) = self.mixer_devices();
        let mic = resolve_device(&mics, controls.mic_device_id.as_deref());
        let monitor = resolve_device(&outputs, controls.monitor_device_id.as_deref());
        let feedback = evaluate_feedback_guard(&controls, mic, monitor);
        if feedback.blocked {
            return Err(StudioError::Message(feedback.warning.unwrap_or_else(
                || "That monitor device would create a feedback loop.".into(),
            )));
        }
        self.library.save_mixer_settings(&controls)?;
        self.mixer.apply_controls(controls.clone())?;
        *self.last_notice.lock() = Some("Mixer settings saved.".into());
        Ok(self.build_mixer_state(controls))
    }

    pub fn clear_mixer_clips(&self) -> StudioResult<AudioMixerState> {
        self.mixer.shared().clear_clips();
        let controls = self.library.mixer_settings()?;
        Ok(self.build_mixer_state(controls))
    }

    pub fn refresh_mixer_devices(&self) -> StudioResult<AudioMixerState> {
        self.mixer_state()
    }

    pub fn mixer_meters(&self) -> MixerMeters {
        self.mixer.shared().meters()
    }

    pub(crate) fn apply_persisted_mixer_settings(&self) -> StudioResult<()> {
        let settings = self.library.mixer_settings()?;
        self.mixer.apply_controls(settings)?;
        Ok(())
    }

    fn mixer_devices(&self) -> (Vec<CaptureDevice>, Vec<CaptureDevice>) {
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

    fn build_mixer_state(&self, controls: MixerControls) -> AudioMixerState {
        let (capture_devices, render_devices) = self.mixer_devices();
        let mic = resolve_device(&capture_devices, controls.mic_device_id.as_deref());
        let monitor = resolve_device(&render_devices, controls.monitor_device_id.as_deref());
        let snapshot = self.mixer.snapshot();
        AudioMixerState {
            status: snapshot.status,
            controls,
            meters: snapshot.meters,
            feedback: evaluate_feedback_guard(&self.mixer.controls(), mic, monitor),
            capture_devices,
            render_devices,
            last_error: self
                .last_error
                .lock()
                .clone()
                .or_else(|| self.mixer.last_error()),
            last_notice: self.last_notice.lock().clone(),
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

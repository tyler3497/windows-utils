use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use audio_engine::{
    list_audio_apps, list_devices, AudioApp, CaptureDevice, CaptureEngine, CaptureSource,
    CaptureStatus, DeviceFlow,
};
use chrono::Utc;
use module_api::ModuleSettingsStore;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};
use windows_utils_core::{EventBus, HubEvent};

use crate::settings::AudioStudioSettings;
use crate::wav::write_wav_f32;
use crate::MODULE_ID;

#[derive(Debug, thiserror::Error)]
pub enum StudioError {
    #[error("{0}")]
    Message(String),
    #[error(transparent)]
    Engine(#[from] audio_engine::EngineError),
}

pub type StudioResult<T> = Result<T, StudioError>;

/// Saved replay clip metadata shown in the Instant Replay list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedReplay {
    pub filename: String,
    pub path: String,
    pub timestamp: String,
    pub duration_seconds: f32,
    pub source: String,
}

/// Full UI snapshot for Audio Studio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioStudioSnapshot {
    pub settings: AudioStudioSettings,
    pub capture_status: String,
    pub buffer_fill: f32,
    pub buffer_seconds: f32,
    pub render_devices: Vec<CaptureDevice>,
    pub capture_devices: Vec<CaptureDevice>,
    pub apps: Vec<AudioApp>,
    pub recordings: Vec<SavedReplay>,
    pub last_error: Option<String>,
    pub last_notice: Option<String>,
    pub last_saved: Option<SavedReplay>,
    pub shortcut_registered: bool,
    pub shortcut_error: Option<String>,
}

/// Host-owned controller for capture, replay save, and settings.
pub struct AudioStudioController {
    engine: CaptureEngine,
    settings_store: Arc<dyn ModuleSettingsStore>,
    event_bus: EventBus,
    originals_dir: PathBuf,
    last_error: Mutex<Option<String>>,
    last_notice: Mutex<Option<String>>,
    last_saved: Mutex<Option<SavedReplay>>,
    shortcut_registered: Mutex<bool>,
    shortcut_error: Mutex<Option<String>>,
    use_mock: bool,
}

impl AudioStudioController {
    pub fn new(
        settings_store: Arc<dyn ModuleSettingsStore>,
        event_bus: EventBus,
        originals_dir: PathBuf,
    ) -> StudioResult<Self> {
        fs::create_dir_all(&originals_dir).map_err(|err| {
            StudioError::Message(format!(
                "could not create replay folder {}: {err}",
                originals_dir.display()
            ))
        })?;
        let settings = load_settings_from(&settings_store)?;
        let engine = CaptureEngine::new(settings.buffer_duration_seconds)?;
        engine.set_source(settings.capture_source())?;
        Ok(Self {
            engine,
            settings_store,
            event_bus,
            originals_dir,
            last_error: Mutex::new(None),
            last_notice: Mutex::new(None),
            last_saved: Mutex::new(None),
            shortcut_registered: Mutex::new(false),
            shortcut_error: Mutex::new(None),
            use_mock: false,
        })
    }

    pub fn new_mock(
        settings_store: Arc<dyn ModuleSettingsStore>,
        event_bus: EventBus,
        originals_dir: PathBuf,
    ) -> StudioResult<Self> {
        fs::create_dir_all(&originals_dir).ok();
        let settings = load_settings_from(&settings_store)?;
        let engine = CaptureEngine::mock(settings.buffer_duration_seconds)?;
        engine.set_source(settings.capture_source())?;
        Ok(Self {
            engine,
            settings_store,
            event_bus,
            originals_dir,
            last_error: Mutex::new(None),
            last_notice: Mutex::new(None),
            last_saved: Mutex::new(None),
            shortcut_registered: Mutex::new(false),
            shortcut_error: Mutex::new(None),
            use_mock: true,
        })
    }

    pub fn load_settings(&self) -> StudioResult<AudioStudioSettings> {
        load_settings_from(&self.settings_store)
    }

    pub fn apply_settings(
        &self,
        settings: &AudioStudioSettings,
    ) -> StudioResult<AudioStudioSnapshot> {
        let payload = settings.to_json();
        let object = payload.as_object().ok_or_else(|| {
            StudioError::Message("audio studio settings must serialize to an object".into())
        })?;
        for (key, value) in object {
            self.settings_store
                .set(MODULE_ID, key, value.clone())
                .map_err(|err| StudioError::Message(err.to_string()))?;
        }
        self.engine
            .set_duration_secs(settings.buffer_duration_seconds)?;
        if self.engine.source() != settings.capture_source() {
            self.engine.set_source(settings.capture_source())?;
        }
        self.snapshot()
    }

    pub fn set_shortcut_status(&self, registered: bool, error: Option<String>) {
        *self.shortcut_registered.lock() = registered;
        *self.shortcut_error.lock() = error;
    }

    pub fn start(&self) -> StudioResult<AudioStudioSnapshot> {
        let settings = self.load_settings()?;
        if matches!(
            settings.capture_source(),
            CaptureSource::Application { pid: 0 }
        ) {
            return Err(StudioError::Message(
                "Choose a running application before starting capture.".into(),
            ));
        }
        match self.engine.start() {
            Ok(()) => {
                *self.last_error.lock() = None;
                *self.last_notice.lock() = Some("Capture started.".into());
            }
            Err(err) => {
                let message = user_facing_capture_error(&err);
                *self.last_error.lock() = Some(message.clone());
                return Err(StudioError::Message(message));
            }
        }
        self.publish();
        self.snapshot()
    }

    pub fn stop(&self) -> StudioResult<AudioStudioSnapshot> {
        self.engine.stop()?;
        *self.last_notice.lock() = Some("Capture stopped.".into());
        self.publish();
        self.snapshot()
    }

    pub fn pause(&self) -> StudioResult<AudioStudioSnapshot> {
        self.engine.pause()?;
        *self.last_notice.lock() = Some("Capture paused.".into());
        self.publish();
        self.snapshot()
    }

    pub fn resume(&self) -> StudioResult<AudioStudioSnapshot> {
        self.engine.resume()?;
        *self.last_notice.lock() = Some("Capture resumed.".into());
        self.publish();
        self.snapshot()
    }

    pub fn clear_buffer(&self) -> StudioResult<AudioStudioSnapshot> {
        self.engine.clear();
        *self.last_notice.lock() = Some("Replay buffer cleared.".into());
        self.publish();
        self.snapshot()
    }

    pub fn set_buffer_duration(&self, seconds: u32) -> StudioResult<AudioStudioSnapshot> {
        let mut settings = self.load_settings()?;
        settings.buffer_duration_seconds = seconds;
        self.apply_settings(&settings)
    }

    pub fn set_capture_source(
        &self,
        settings: AudioStudioSettings,
    ) -> StudioResult<AudioStudioSnapshot> {
        self.apply_settings(&settings)
    }

    pub fn save_replay(&self) -> StudioResult<AudioStudioSnapshot> {
        let samples = self.engine.snapshot();
        if samples.is_empty() {
            return Err(StudioError::Message(
                "The replay buffer is empty. Start capture and wait for audio before saving."
                    .into(),
            ));
        }
        let settings = self.load_settings()?;
        let timestamp = Utc::now();
        let filename = format!("replay-{}.wav", timestamp.format("%Y%m%d-%H%M%S"));
        let path = self.originals_dir.join(&filename);
        let source = source_label(&settings);
        let duration_seconds = samples.len() as f32
            / (audio_engine::SAMPLE_RATE as f32 * audio_engine::CHANNELS as f32);
        let originals_dir = self.originals_dir.clone();
        let path_clone = path.clone();
        let samples_clone = samples;
        thread::Builder::new()
            .name("audio-studio-wav".into())
            .spawn(move || {
                if let Err(err) = write_wav_f32(&path_clone, &samples_clone) {
                    warn!(error = %err, "failed to write replay WAV");
                    return;
                }
                let meta = SavedReplay {
                    filename: filename.clone(),
                    path: path_clone.display().to_string(),
                    timestamp: timestamp.to_rfc3339(),
                    duration_seconds,
                    source,
                };
                let sidecar = originals_dir.join(format!("{filename}.json"));
                if let Ok(json) = serde_json::to_vec_pretty(&meta) {
                    let _ = fs::write(sidecar, json);
                }
            })
            .map_err(|err| StudioError::Message(format!("could not start WAV writer: {err}")))?
            .join()
            .map_err(|_| StudioError::Message("WAV writer thread panicked".into()))?;

        if !path.exists() {
            return Err(StudioError::Message(
                "The replay file could not be written.".into(),
            ));
        }

        let saved = SavedReplay {
            filename: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            path: path.display().to_string(),
            timestamp: timestamp.to_rfc3339(),
            duration_seconds,
            source: source_label(&settings),
        };
        *self.last_saved.lock() = Some(saved.clone());
        *self.last_notice.lock() = Some(format!("Saved replay {}.", saved.filename));
        *self.last_error.lock() = None;
        info!(file = %saved.filename, "saved instant replay");
        self.publish();
        self.snapshot()
    }

    pub fn snapshot(&self) -> StudioResult<AudioStudioSnapshot> {
        let settings = self.load_settings()?;
        let (render_devices, capture_devices, apps) = if self.use_mock {
            let mock = audio_engine::MockAudioEngine::new();
            (
                mock.list_devices(DeviceFlow::Render),
                mock.list_devices(DeviceFlow::Capture),
                mock.list_apps(),
            )
        } else {
            (
                list_devices(DeviceFlow::Render).unwrap_or_default(),
                list_devices(DeviceFlow::Capture).unwrap_or_default(),
                list_audio_apps().unwrap_or_default(),
            )
        };
        Ok(AudioStudioSnapshot {
            settings,
            capture_status: status_label(self.engine.status()),
            buffer_fill: self.engine.buffer().fill_ratio(),
            buffer_seconds: self.engine.buffer().duration_filled_secs(),
            render_devices,
            capture_devices,
            apps,
            recordings: list_recordings(&self.originals_dir),
            last_error: self
                .last_error
                .lock()
                .clone()
                .or_else(|| self.engine.last_error()),
            last_notice: self.last_notice.lock().clone(),
            last_saved: self.last_saved.lock().clone(),
            shortcut_registered: *self.shortcut_registered.lock(),
            shortcut_error: self.shortcut_error.lock().clone(),
        })
    }

    pub fn originals_dir(&self) -> &Path {
        &self.originals_dir
    }

    pub fn rolling_buffer(&self) -> &audio_engine::RollingBuffer {
        self.engine.buffer()
    }

    pub fn shutdown(&self) {
        self.engine.shutdown();
        info!("audio studio capture shut down");
    }

    fn publish(&self) {
        self.event_bus.publish(HubEvent::AudioStudioChanged);
    }
}

fn load_settings_from(store: &Arc<dyn ModuleSettingsStore>) -> StudioResult<AudioStudioSettings> {
    let value = store
        .get_all(MODULE_ID)
        .map_err(|err| StudioError::Message(err.to_string()))?;
    Ok(AudioStudioSettings::from_json(&value))
}

fn status_label(status: CaptureStatus) -> String {
    match status {
        CaptureStatus::Idle => "idle",
        CaptureStatus::Capturing => "capturing",
        CaptureStatus::Paused => "paused",
        CaptureStatus::Recovering => "recovering",
        CaptureStatus::Error => "error",
    }
    .into()
}

fn source_label(settings: &AudioStudioSettings) -> String {
    match settings.capture_mode.as_str() {
        "application" => format!(
            "Application {}",
            settings
                .capture_process_id
                .map(|pid| pid.to_string())
                .unwrap_or_else(|| "unknown".into())
        ),
        "microphone" => settings
            .capture_device_id
            .clone()
            .unwrap_or_else(|| "Default microphone".into()),
        _ => settings
            .capture_device_id
            .clone()
            .unwrap_or_else(|| "System output".into()),
    }
}

fn user_facing_capture_error(err: &audio_engine::EngineError) -> String {
    match err {
        audio_engine::EngineError::ProcessLoopbackUnsupported => {
            "Individual application capture needs Windows 10 build 20348 or later. Use System Output, or route the app through a virtual audio cable and capture that endpoint.".into()
        }
        audio_engine::EngineError::ProcessExited => {
            "The selected application exited. Refresh the app list and choose it again.".into()
        }
        other => other.to_string(),
    }
}

fn list_recordings(dir: &Path) -> Vec<SavedReplay> {
    let mut recordings = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return recordings;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("wav") {
            continue;
        }
        let filename = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let sidecar = dir.join(format!("{filename}.json"));
        if let Ok(bytes) = fs::read(&sidecar) {
            if let Ok(saved) = serde_json::from_slice::<SavedReplay>(&bytes) {
                recordings.push(saved);
                continue;
            }
        }
        let metadata = entry.metadata().ok();
        let timestamp = metadata
            .and_then(|meta| meta.modified().ok())
            .map(|time| chrono::DateTime::<Utc>::from(time).to_rfc3339())
            .unwrap_or_else(|| Utc::now().to_rfc3339());
        recordings.push(SavedReplay {
            filename,
            path: path.display().to_string(),
            timestamp,
            duration_seconds: 0.0,
            source: "Unknown".into(),
        });
    }
    recordings.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    recordings
}

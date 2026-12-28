use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;

use audio_engine::{
    list_audio_apps, list_devices, AudioApp, CaptureDevice, CaptureEngine, CaptureSource,
    CaptureStatus, DeviceFlow, MixerEngine, PlaybackEngine, PlaybackSnapshot, SoundboardEngine,
    VirtualMicEngine,
};
use chrono::Utc;
use module_api::ModuleSettingsStore;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};
use windows_utils_core::{EventBus, HubEvent};

use crate::decode::decode_file;
use crate::edit::{
    peak_normalize_gain, render_recipe_cancellable, rendered_duration_seconds, split_recipes,
    EditRecipe,
};
use crate::encode::{write_ogg, write_wav};
use crate::library::{
    clip_from_wav, index_existing_originals, new_clip_id, now_rfc3339, ClipLibrary, ClipRecord,
};
use crate::paths::AudioPaths;
use crate::peaks::{compute_peaks, peaks_for_view, Peak, WaveformPeaks};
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
    pub id: Option<String>,
    pub filename: String,
    pub path: String,
    pub timestamp: String,
    pub duration_seconds: f32,
    pub source: String,
    pub missing: bool,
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
    pub last_saved_clip_id: Option<String>,
    pub open_editor_clip_id: Option<String>,
    pub shortcut_registered: bool,
    pub shortcut_error: Option<String>,
}

/// Clip editor state returned to the frontend.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipEditorState {
    pub clips: Vec<ClipRecord>,
    pub categories: Vec<String>,
    pub selected: Option<ClipRecord>,
    pub playback: PlaybackSnapshot,
    pub last_error: Option<String>,
    pub last_notice: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaveformView {
    pub clip_id: String,
    pub duration_seconds: f32,
    pub frames: usize,
    pub peaks: Vec<Peak>,
}

/// Host-owned controller for capture, library, editor, and preview playback.
pub struct AudioStudioController {
    engine: CaptureEngine,
    playback: PlaybackEngine,
    pub(crate) soundboard: SoundboardEngine,
    pub(crate) mixer: MixerEngine,
    pub(crate) virtual_mic: VirtualMicEngine,
    pub(crate) library: ClipLibrary,
    paths: AudioPaths,
    settings_store: Arc<dyn ModuleSettingsStore>,
    event_bus: EventBus,
    pub(crate) last_error: Mutex<Option<String>>,
    pub(crate) last_notice: Mutex<Option<String>>,
    last_saved: Mutex<Option<SavedReplay>>,
    last_saved_clip_id: Mutex<Option<String>>,
    open_editor_clip_id: Mutex<Option<String>>,
    selected_clip_id: Mutex<Option<String>>,
    peak_cache: Mutex<PeakLru>,
    pub(crate) pcm_cache: crate::board::SharedPcmCache,
    render_generation: AtomicU64,
    shortcut_registered: Mutex<bool>,
    shortcut_error: Mutex<Option<String>>,
    pub(crate) stop_all_hotkey_error: Mutex<Option<String>>,
    pub(crate) button_hotkey_errors: Mutex<HashMap<String, String>>,
    pub(crate) use_mock: bool,
    device_monitor_stop: Mutex<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>>,
    device_monitor_join: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl AudioStudioController {
    pub fn new(
        settings_store: Arc<dyn ModuleSettingsStore>,
        event_bus: EventBus,
        audio_root: PathBuf,
    ) -> StudioResult<Self> {
        Self::build(settings_store, event_bus, audio_root, false)
    }

    pub fn new_mock(
        settings_store: Arc<dyn ModuleSettingsStore>,
        event_bus: EventBus,
        audio_root: PathBuf,
    ) -> StudioResult<Self> {
        Self::build(settings_store, event_bus, audio_root, true)
    }

    fn build(
        settings_store: Arc<dyn ModuleSettingsStore>,
        event_bus: EventBus,
        audio_root: PathBuf,
        use_mock: bool,
    ) -> StudioResult<Self> {
        let paths = AudioPaths::new(audio_root)?;
        let library = ClipLibrary::open(&paths.library_db)?;
        index_existing_originals(&library, &paths)?;
        let settings = load_settings_from(&settings_store)?;
        let engine = if use_mock {
            CaptureEngine::mock(settings.buffer_duration_seconds)?
        } else {
            CaptureEngine::new(settings.buffer_duration_seconds)?
        };
        engine.set_source(settings.capture_source())?;
        let playback = if use_mock {
            PlaybackEngine::mock()
        } else {
            PlaybackEngine::new()?
        };
        let soundboard = if use_mock {
            SoundboardEngine::mock()
        } else {
            SoundboardEngine::new()?
        };
        let mixer = if use_mock {
            MixerEngine::mock(soundboard.shared())
        } else {
            MixerEngine::new(soundboard.shared())?
        };
        let virtual_mic = if use_mock {
            VirtualMicEngine::mock(mixer.shared())
        } else {
            VirtualMicEngine::new(mixer.shared())?
        };
        if use_mock {
            let mock = audio_engine::MockAudioEngine::new();
            virtual_mic.set_mock_devices(
                mock.list_devices(DeviceFlow::Render)
                    .into_iter()
                    .map(|device| audio_engine::EndpointDescriptor::from_device(&device, None))
                    .collect(),
                mock.list_devices(DeviceFlow::Capture)
                    .into_iter()
                    .map(|device| audio_engine::EndpointDescriptor::from_device(&device, None))
                    .collect(),
            );
        }
        let controller = Self {
            engine,
            playback,
            soundboard,
            mixer,
            virtual_mic,
            library,
            paths,
            settings_store,
            event_bus,
            last_error: Mutex::new(None),
            last_notice: Mutex::new(None),
            last_saved: Mutex::new(None),
            last_saved_clip_id: Mutex::new(None),
            open_editor_clip_id: Mutex::new(None),
            selected_clip_id: Mutex::new(None),
            peak_cache: Mutex::new(PeakLru::default()),
            pcm_cache: Mutex::new(crate::board::PcmCache::default()),
            render_generation: AtomicU64::new(0),
            shortcut_registered: Mutex::new(false),
            shortcut_error: Mutex::new(None),
            stop_all_hotkey_error: Mutex::new(None),
            button_hotkey_errors: Mutex::new(HashMap::new()),
            use_mock,
            device_monitor_stop: Mutex::new(None),
            device_monitor_join: Mutex::new(None),
        };
        controller.apply_persisted_soundboard_settings()?;
        controller.apply_persisted_mixer_settings()?;
        controller.apply_persisted_virtual_mic_settings()?;
        Ok(controller)
    }

    pub fn start_virtual_mic_device_monitor(self: &std::sync::Arc<Self>) {
        self.start_virtual_mic_device_monitor_inner();
    }

    pub fn load_settings(&self) -> StudioResult<AudioStudioSettings> {
        load_settings_from(&self.settings_store)
    }

    pub fn apply_settings(
        &self,
        settings: &AudioStudioSettings,
    ) -> StudioResult<AudioStudioSnapshot> {
        let settings = AudioStudioSettings::from_json(&settings.to_json());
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

    pub fn set_playhead_callback(
        &self,
        callback: impl Fn(PlaybackSnapshot) + Send + Sync + 'static,
    ) {
        self.playback.set_playhead_callback(callback);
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
        let path = self.paths.originals.join(&filename);
        let source = source_label(&settings);
        let duration_seconds = samples.len() as f32
            / (audio_engine::SAMPLE_RATE as f32 * audio_engine::CHANNELS as f32);
        let originals_dir = self.paths.originals.clone();
        let path_clone = path.clone();
        let filename_clone = filename.clone();
        let samples_clone = samples;
        thread::Builder::new()
            .name("audio-studio-wav".into())
            .spawn(move || {
                if let Err(err) = write_wav_f32(&path_clone, &samples_clone) {
                    warn!(error = %err, "failed to write replay WAV");
                    return;
                }
                let meta = SavedReplay {
                    id: None,
                    filename: filename_clone.clone(),
                    path: path_clone.display().to_string(),
                    timestamp: timestamp.to_rfc3339(),
                    duration_seconds,
                    source,
                    missing: false,
                };
                let sidecar = originals_dir.join(format!("{filename_clone}.json"));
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

        let mut clip = clip_from_wav(&path, "replay", &source_label(&settings))?;
        clip.name = filename.trim_end_matches(".wav").to_string();
        clip.duration_seconds = duration_seconds;
        self.library.insert(&clip)?;

        let saved = SavedReplay {
            id: Some(clip.id.clone()),
            filename: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            path: path.display().to_string(),
            timestamp: timestamp.to_rfc3339(),
            duration_seconds,
            source: source_label(&settings),
            missing: false,
        };
        *self.last_saved.lock() = Some(saved.clone());
        *self.last_saved_clip_id.lock() = Some(clip.id.clone());
        *self.selected_clip_id.lock() = Some(clip.id.clone());
        if settings.auto_open_editor_on_save {
            *self.open_editor_clip_id.lock() = Some(clip.id.clone());
        }
        *self.last_notice.lock() = Some(format!("Saved replay {}.", saved.filename));
        *self.last_error.lock() = None;
        info!(file = %saved.filename, clip_id = %clip.id, "saved instant replay");
        self.publish();
        self.snapshot()
    }

    pub fn take_open_editor_clip_id(&self) -> Option<String> {
        self.open_editor_clip_id.lock().take()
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
            recordings: self.list_recordings()?,
            last_error: self
                .last_error
                .lock()
                .clone()
                .or_else(|| self.engine.last_error()),
            last_notice: self.last_notice.lock().clone(),
            last_saved: self.last_saved.lock().clone(),
            last_saved_clip_id: self.last_saved_clip_id.lock().clone(),
            open_editor_clip_id: self.open_editor_clip_id.lock().clone(),
            shortcut_registered: *self.shortcut_registered.lock(),
            shortcut_error: self.shortcut_error.lock().clone(),
        })
    }

    pub fn originals_dir(&self) -> &Path {
        &self.paths.originals
    }

    pub fn paths(&self) -> &AudioPaths {
        &self.paths
    }

    pub fn library(&self) -> &ClipLibrary {
        &self.library
    }

    pub fn rolling_buffer(&self) -> std::sync::Arc<audio_engine::RollingBuffer> {
        self.engine.buffer()
    }

    pub fn editor_state(
        &self,
        query: Option<&str>,
        category: Option<&str>,
    ) -> StudioResult<ClipEditorState> {
        let clips = self.library.list(query, category)?;
        let selected = match self.selected_clip_id.lock().clone() {
            Some(id) => self.library.get(&id).ok(),
            None => clips.first().cloned(),
        };
        if let Some(clip) = &selected {
            *self.selected_clip_id.lock() = Some(clip.id.clone());
        }
        Ok(ClipEditorState {
            clips,
            categories: self.library.categories()?,
            selected,
            playback: self.playback.snapshot(),
            last_error: self.last_error.lock().clone(),
            last_notice: self.last_notice.lock().clone(),
        })
    }

    pub fn select_clip(&self, id: &str) -> StudioResult<ClipEditorState> {
        let clip = self.library.get(id)?;
        *self.selected_clip_id.lock() = Some(clip.id.clone());
        if !clip.missing {
            let rendered = self.render_clip(&clip)?;
            self.playback.load(rendered)?;
        }
        self.editor_state(None, None)
    }

    pub fn import_clip(&self, source: &Path) -> StudioResult<ClipEditorState> {
        if !source.exists() {
            return Err(StudioError::Message(format!(
                "could not find {}",
                source.display()
            )));
        }
        let filename = source
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "import.wav".into());
        let dest = unique_path(&self.paths.imports, &filename);
        fs::copy(source, &dest).map_err(|err| {
            StudioError::Message(format!("could not copy import into library: {err}"))
        })?;
        let decoded = decode_file(&dest)?;
        let now = now_rfc3339();
        let clip = ClipRecord {
            id: new_clip_id(),
            name: dest
                .file_stem()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Imported clip".into()),
            description: String::new(),
            category: "Imported".into(),
            source_kind: "import".into(),
            source_info: source.display().to_string(),
            original_path: dest.display().to_string(),
            rendered_path: None,
            duration_seconds: rendered_duration_seconds(&decoded.samples),
            sample_rate: audio_engine::SAMPLE_RATE,
            channels: audio_engine::CHANNELS,
            created_at: now.clone(),
            updated_at: now,
            edit_recipe: EditRecipe::default(),
            missing: false,
            rendered_duration_seconds: rendered_duration_seconds(&decoded.samples),
        };
        self.library.insert(&clip)?;
        *self.selected_clip_id.lock() = Some(clip.id.clone());
        self.playback.load(decoded.samples)?;
        *self.last_notice.lock() = Some(format!("Imported {}.", clip.name));
        self.editor_state(None, None)
    }

    pub fn update_clip_meta(
        &self,
        id: &str,
        name: Option<String>,
        description: Option<String>,
        category: Option<String>,
    ) -> StudioResult<ClipEditorState> {
        let mut clip = self.library.get(id)?;
        if let Some(name) = name {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return Err(StudioError::Message("Clip name cannot be empty.".into()));
            }
            clip.name = trimmed.to_string();
        }
        if let Some(description) = description {
            clip.description = description;
        }
        if let Some(category) = category {
            clip.category = category.trim().to_string();
        }
        clip.updated_at = now_rfc3339();
        self.library.update(&clip)?;
        self.editor_state(None, None)
    }

    pub fn update_recipe(&self, id: &str, recipe: EditRecipe) -> StudioResult<ClipEditorState> {
        let mut clip = self.library.get(id)?;
        if clip.missing {
            return Err(StudioError::Message(
                "The original audio file is missing, so edits cannot be previewed.".into(),
            ));
        }
        clip.edit_recipe = recipe.sanitized(clip.duration_seconds);
        clip.updated_at = now_rfc3339();
        self.library.update(&clip)?;
        self.invalidate_clip_peaks(id);
        self.invalidate_clip_pcm(id);
        let generation = self.render_generation.fetch_add(1, Ordering::AcqRel) + 1;
        match self.render_clip_cancellable(&clip, generation) {
            Ok(rendered) => {
                if self.render_generation.load(Ordering::Acquire) != generation {
                    *self.last_notice.lock() = Some("Preview render cancelled.".into());
                    return self.editor_state(None, None);
                }
                let position = self.playback.snapshot().position_seconds;
                self.playback.load(rendered)?;
                let _ = self.playback.seek(position);
            }
            Err(err) if err.to_string().contains("cancelled") => {
                *self.last_notice.lock() = Some("Preview render cancelled.".into());
            }
            Err(err) => return Err(err),
        }
        self.editor_state(None, None)
    }

    pub fn cancel_clip_render(&self) {
        self.render_generation.fetch_add(1, Ordering::AcqRel);
    }

    pub fn normalize_clip_gain(&self, id: &str) -> StudioResult<ClipEditorState> {
        let clip = self.library.get(id)?;
        if clip.missing {
            return Err(StudioError::Message(
                "The original audio file is missing, so gain cannot be normalized.".into(),
            ));
        }
        let decoded = decode_file(Path::new(&clip.original_path))?;
        let mut recipe = clip.edit_recipe.clone();
        recipe.gain = peak_normalize_gain(&decoded.samples, &recipe);
        self.update_recipe(id, recipe)
    }

    pub fn save_clip(&self, id: &str) -> StudioResult<ClipEditorState> {
        let mut clip = self.library.get(id)?;
        let rendered = self.render_clip(&clip)?;
        let rendered_path = self.paths.clips.join(format!("{}.wav", clip.id));
        write_wav(&rendered_path, &rendered)?;
        clip.rendered_path = Some(rendered_path.display().to_string());
        clip.updated_at = now_rfc3339();
        self.library.update(&clip)?;
        self.invalidate_clip_pcm(id);
        *self.last_notice.lock() = Some(format!("Saved {}.", clip.name));
        self.editor_state(None, None)
    }

    pub fn save_clip_as(&self, id: &str, name: &str) -> StudioResult<ClipEditorState> {
        let source = self.library.get(id)?;
        let rendered = self.render_clip(&source)?;
        let now = now_rfc3339();
        let mut clip = source.clone();
        clip.id = new_clip_id();
        clip.name = if name.trim().is_empty() {
            format!("{} copy", source.name)
        } else {
            name.trim().to_string()
        };
        clip.source_kind = "saveAs".into();
        clip.created_at = now.clone();
        clip.updated_at = now;
        let rendered_path = self.paths.clips.join(format!("{}.wav", clip.id));
        write_wav(&rendered_path, &rendered)?;
        clip.rendered_path = Some(rendered_path.display().to_string());
        self.library.insert(&clip)?;
        *self.selected_clip_id.lock() = Some(clip.id.clone());
        *self.last_notice.lock() = Some(format!("Saved new clip {}.", clip.name));
        self.editor_state(None, None)
    }

    pub fn split_clip(&self, id: &str, at_seconds: f32) -> StudioResult<ClipEditorState> {
        let source = self.library.get(id)?;
        if source.missing {
            return Err(StudioError::Message(
                "The original audio file is missing, so the clip cannot be split.".into(),
            ));
        }
        let (left, right) = split_recipes(&source.edit_recipe, at_seconds, source.duration_seconds);
        let now = now_rfc3339();
        let mut first = source.clone();
        first.id = new_clip_id();
        first.name = format!("{} A", source.name);
        first.edit_recipe = left;
        first.source_kind = "split".into();
        first.created_at = now.clone();
        first.updated_at = now.clone();
        first.rendered_path = None;
        let mut second = source;
        second.id = new_clip_id();
        second.name = format!("{} B", second.name);
        second.edit_recipe = right;
        second.source_kind = "split".into();
        second.created_at = now.clone();
        second.updated_at = now;
        second.rendered_path = None;
        self.library.insert(&first)?;
        self.library.insert(&second)?;
        *self.selected_clip_id.lock() = Some(first.id.clone());
        *self.last_notice.lock() = Some("Split clip into two library entries.".into());
        self.editor_state(None, None)
    }

    pub fn delete_clip(&self, id: &str) -> StudioResult<ClipEditorState> {
        let clip = self.library.delete(id)?;
        if let Some(rendered) = &clip.rendered_path {
            let _ = fs::remove_file(rendered);
        }
        let peaks = self.paths.clips.join(format!("{}.peaks.json", clip.id));
        let _ = fs::remove_file(peaks);
        if !self
            .library
            .original_in_use(&clip.original_path, &clip.id)?
        {
            let _ = fs::remove_file(&clip.original_path);
        }
        self.invalidate_clip_peaks(id);
        self.invalidate_clip_pcm(id);
        if self.selected_clip_id.lock().as_deref() == Some(id) {
            *self.selected_clip_id.lock() = None;
            let _ = self.playback.stop();
        }
        *self.last_notice.lock() = Some(format!("Deleted {}.", clip.name));
        self.editor_state(None, None)
    }

    pub fn export_clip(
        &self,
        id: &str,
        format: &str,
        dest: Option<&Path>,
    ) -> StudioResult<PathBuf> {
        let clip = self.library.get(id)?;
        let rendered = self.render_clip(&clip)?;
        let settings = self.load_settings()?;
        let format = if format.trim().is_empty() {
            settings.default_export_format.as_str()
        } else {
            format
        };
        let extension = if format.eq_ignore_ascii_case("ogg") {
            "ogg"
        } else {
            "wav"
        };
        let path = if let Some(dest) = dest {
            dest.to_path_buf()
        } else {
            unique_path(
                &self.paths.exports,
                &format!("{}.{}", sanitize_filename(&clip.name), extension),
            )
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).ok();
        }
        if extension == "ogg" {
            write_ogg(&path, &rendered)?;
        } else {
            write_wav(&path, &rendered)?;
        }
        *self.last_notice.lock() = Some(format!("Exported {}.", path.display()));
        Ok(path)
    }

    pub fn waveform(
        &self,
        id: &str,
        start_seconds: f32,
        end_seconds: f32,
        buckets: usize,
    ) -> StudioResult<WaveformView> {
        let clip = self.library.get(id)?;
        if clip.missing {
            return Ok(WaveformView {
                clip_id: clip.id,
                duration_seconds: clip.duration_seconds,
                frames: 0,
                peaks: Vec::new(),
            });
        }
        let peaks = self.cached_peaks(&clip)?;
        let start_frame = ((start_seconds.max(0.0) * audio_engine::SAMPLE_RATE as f32).round()
            as usize)
            .min(peaks.frames);
        let end_frame = if end_seconds <= start_seconds {
            peaks.frames
        } else {
            ((end_seconds * audio_engine::SAMPLE_RATE as f32).round() as usize).min(peaks.frames)
        };
        Ok(WaveformView {
            clip_id: clip.id,
            duration_seconds: rendered_duration_seconds_from_frames(peaks.frames),
            frames: peaks.frames,
            peaks: peaks_for_view(&peaks, start_frame, end_frame.max(start_frame + 1), buckets),
        })
    }

    pub fn play_preview(&self) -> StudioResult<PlaybackSnapshot> {
        Ok(self.playback.play()?)
    }

    pub fn pause_preview(&self) -> StudioResult<PlaybackSnapshot> {
        Ok(self.playback.pause()?)
    }

    pub fn stop_preview(&self) -> StudioResult<PlaybackSnapshot> {
        Ok(self.playback.stop()?)
    }

    pub fn seek_preview(&self, seconds: f32) -> StudioResult<PlaybackSnapshot> {
        Ok(self.playback.seek(seconds)?)
    }

    pub fn set_preview_selection(
        &self,
        start: Option<f32>,
        end: Option<f32>,
    ) -> StudioResult<PlaybackSnapshot> {
        Ok(self.playback.set_selection(start, end))
    }

    pub fn preview_selection(&self) -> StudioResult<PlaybackSnapshot> {
        Ok(self.playback.preview_selection()?)
    }

    pub fn set_preview_loop(&self, looping: bool) -> StudioResult<PlaybackSnapshot> {
        Ok(self.playback.set_looping(looping))
    }

    pub fn playback_snapshot(&self) -> PlaybackSnapshot {
        self.playback.snapshot()
    }

    pub fn shutdown(&self) {
        self.stop_virtual_mic_device_monitor();
        self.cancel_clip_render();
        self.virtual_mic.shutdown();
        self.mixer.shutdown();
        let _ = self.soundboard.set_direct_output_enabled(true);
        self.soundboard.shutdown();
        self.playback.shutdown();
        self.engine.shutdown();
        if let Err(err) = self.library.flush() {
            warn!(error = %err, "failed to flush audio library");
        }
        info!("audio studio capture shut down");
    }

    fn publish(&self) {
        self.event_bus.publish(HubEvent::AudioStudioChanged);
    }

    fn list_recordings(&self) -> StudioResult<Vec<SavedReplay>> {
        let clips = self.library.list(None, None)?;
        Ok(clips
            .into_iter()
            .filter(|clip| clip.source_kind == "replay")
            .map(|clip| SavedReplay {
                id: Some(clip.id),
                filename: Path::new(&clip.original_path)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or(clip.name),
                path: clip.original_path,
                timestamp: clip.created_at,
                duration_seconds: clip.duration_seconds,
                source: clip.source_info,
                missing: clip.missing,
            })
            .collect())
    }

    pub(crate) fn render_clip(&self, clip: &ClipRecord) -> StudioResult<Vec<f32>> {
        let generation = self.render_generation.load(Ordering::Acquire);
        self.render_clip_cancellable(clip, generation)
    }

    fn render_clip_cancellable(
        &self,
        clip: &ClipRecord,
        generation: u64,
    ) -> StudioResult<Vec<f32>> {
        if clip.missing {
            return Err(StudioError::Message(
                "The original audio file is missing.".into(),
            ));
        }
        let decoded = decode_file(Path::new(&clip.original_path))?;
        let cancelled = || self.render_generation.load(Ordering::Acquire) != generation;
        render_recipe_cancellable(&decoded.samples, &clip.edit_recipe, &cancelled)
            .map_err(|_| StudioError::Message("Clip render cancelled.".into()))
    }

    fn invalidate_clip_peaks(&self, clip_id: &str) {
        self.peak_cache.lock().remove(clip_id);
        let cache_path = self.paths.clips.join(format!("{clip_id}.peaks.json"));
        let _ = fs::remove_file(cache_path);
    }

    fn cached_peaks(&self, clip: &ClipRecord) -> StudioResult<WaveformPeaks> {
        if let Some(cached) = self.peak_cache.lock().get(&clip.id) {
            return Ok(cached);
        }
        let cache_path = self.paths.clips.join(format!("{}.peaks.json", clip.id));
        let stamp_path = self.paths.clips.join(format!("{}.peaks.stamp", clip.id));
        if cache_path.exists() {
            let stamp_ok = fs::read_to_string(&stamp_path)
                .ok()
                .is_some_and(|stamp| stamp == clip.updated_at);
            if stamp_ok {
                if let Ok(bytes) = fs::read(&cache_path) {
                    if let Ok(peaks) = serde_json::from_slice::<WaveformPeaks>(&bytes) {
                        self.peak_cache
                            .lock()
                            .insert(clip.id.clone(), peaks.clone());
                        return Ok(peaks);
                    }
                }
            }
        }
        let rendered = self.render_clip(clip)?;
        let peaks = compute_peaks(&rendered);
        if let Ok(json) = serde_json::to_vec(&peaks) {
            let _ = fs::write(&cache_path, json);
            let _ = fs::write(&stamp_path, &clip.updated_at);
        }
        self.peak_cache
            .lock()
            .insert(clip.id.clone(), peaks.clone());
        Ok(peaks)
    }

    pub fn handle_device_change(&self) {
        if let Err(err) = self.soundboard.recover_output() {
            warn!(error = %err, "soundboard output recovery failed");
        }
        if self.mixer.snapshot().status == "deviceDisconnected" {
            if let Err(err) = self.mixer.restart() {
                warn!(error = %err, "mixer recovery after device change failed");
            }
        }
        self.handle_virtual_mic_device_change();
        if matches!(
            self.engine.status(),
            CaptureStatus::Error | CaptureStatus::Recovering
        ) {
            let _ = self.engine.start();
        }
        if let Err(err) = self.playback.recover_output() {
            warn!(error = %err, "preview playback recovery failed");
        }
    }
}

const PEAK_CACHE_MAX: usize = 32;

#[derive(Default)]
struct PeakLru {
    entries: HashMap<String, WaveformPeaks>,
    order: VecDeque<String>,
}

impl PeakLru {
    fn get(&mut self, clip_id: &str) -> Option<WaveformPeaks> {
        let peaks = self.entries.get(clip_id).cloned();
        if peaks.is_some() {
            self.order.retain(|id| id != clip_id);
            self.order.push_back(clip_id.to_string());
        }
        peaks
    }

    fn insert(&mut self, clip_id: String, peaks: WaveformPeaks) {
        if self.entries.contains_key(&clip_id) {
            self.order.retain(|id| id != &clip_id);
        }
        self.entries.insert(clip_id.clone(), peaks);
        self.order.push_back(clip_id);
        while self.entries.len() > PEAK_CACHE_MAX {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
    }

    fn remove(&mut self, clip_id: &str) {
        self.entries.remove(clip_id);
        self.order.retain(|id| id != clip_id);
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

impl AudioStudioController {
    fn start_virtual_mic_device_monitor_inner(self: &std::sync::Arc<Self>) {
        #[cfg(windows)]
        {
            if self.use_mock {
                return;
            }
            if self.device_monitor_join.lock().is_some() {
                return;
            }
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            *self.device_monitor_stop.lock() = Some(stop.clone());
            let controller = std::sync::Arc::clone(self);
            match std::thread::Builder::new()
                .name("virtual-mic-devices".into())
                .spawn(move || {
                    let monitor = match audio_engine::NotificationMonitor::start() {
                        Ok(monitor) => monitor,
                        Err(err) => {
                            warn!(error = %err, "virtual mic device monitor failed to start");
                            return;
                        }
                    };
                    while !stop.load(std::sync::atomic::Ordering::Acquire) {
                        let changes = monitor.drain();
                        if !changes.is_empty() {
                            controller.handle_virtual_mic_device_change();
                        }
                        std::thread::sleep(std::time::Duration::from_millis(200));
                    }
                    let mut monitor = monitor;
                    monitor.shutdown();
                }) {
                Ok(join) => *self.device_monitor_join.lock() = Some(join),
                Err(err) => warn!(error = %err, "failed to spawn virtual mic device monitor"),
            }
        }
        #[cfg(not(windows))]
        {
            let _ = self;
        }
    }

    fn stop_virtual_mic_device_monitor(&self) {
        if let Some(stop) = self.device_monitor_stop.lock().take() {
            stop.store(true, std::sync::atomic::Ordering::Release);
        }
        if let Some(join) = self.device_monitor_join.lock().take() {
            let _ = join.join();
        }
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

fn unique_path(dir: &Path, filename: &str) -> PathBuf {
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let stem = Path::new(filename)
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "clip".into());
    let ext = Path::new(filename)
        .extension()
        .map(|ext| ext.to_string_lossy().into_owned())
        .unwrap_or_default();
    for index in 1..10_000 {
        let name = if ext.is_empty() {
            format!("{stem}-{index}")
        } else {
            format!("{stem}-{index}.{ext}")
        };
        let path = dir.join(name);
        if !path.exists() {
            return path;
        }
    }
    dir.join(format!("{stem}-{}", now_rfc3339().replace(':', "")))
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.trim_matches('_').is_empty() {
        "clip".into()
    } else {
        cleaned
    }
}

fn rendered_duration_seconds_from_frames(frames: usize) -> f32 {
    frames as f32 / audio_engine::SAMPLE_RATE as f32
}

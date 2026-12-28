//! Module 3: Audio Studio.
//!
//! Instant Replay keeps a rolling WASAPI capture buffer and writes WAV clips
//! on demand. Milestone 2 adds a clip library, non-destructive editor, and preview.
//! Milestone 3 adds a polyphonic soundboard with pages, buttons, and hotkeys.

mod board;
mod decode;
mod edit;
mod encode;
mod engine;
mod library;
mod mixer;
mod paths;
mod peaks;
mod settings;
mod stretch;
mod virtual_mic;
mod wav;

pub use board::{
    SoundboardButton, SoundboardButtonDraft, SoundboardPage, SoundboardSettings, SoundboardState,
};
pub use decode::{decode_file, DecodedAudio};
pub use edit::{
    db_to_gain, gain_to_db, peak_normalize_gain, render_recipe, render_recipe_cancellable,
    rendered_duration_for_recipe, sanitize_gain, split_recipes, CutRange, EditRecipe, MAX_GAIN_DB,
    MIN_GAIN_DB, WARN_GAIN_DB,
};
pub use encode::{write_ogg, write_wav};
pub use engine::{
    AudioStudioController, AudioStudioSnapshot, ClipEditorState, SavedReplay, StudioError,
    StudioResult, WaveformView,
};
pub use library::CompactSoundboardWindow;
pub use library::{ClipLibrary, ClipRecord};
pub use mixer::AudioMixerState;
pub use paths::AudioPaths;
pub use peaks::{compute_peaks, WaveformPeaks};
pub use settings::AudioStudioSettings;
pub use stretch::{estimate_frequency_hz, RenderCancelled};
pub use virtual_mic::AudioVirtualMicState;
pub use wav::{read_wav_f32, write_wav_f32, write_wav_i16};

use module_api::{
    Capability, ModuleContext, ModuleResult, ModuleSettingsSchema, SettingField, SettingKind,
    UtilityModule,
};
use serde_json::json;
use tracing::info;

pub const MODULE_ID: &str = "audio-studio";

const CAPABILITIES: &[Capability] = &[
    Capability::Settings,
    Capability::AudioDevices,
    Capability::GlobalShortcut,
];

pub struct AudioStudioModule {
    initialized: bool,
}

impl AudioStudioModule {
    pub fn new() -> Self {
        Self { initialized: false }
    }
}

impl Default for AudioStudioModule {
    fn default() -> Self {
        Self::new()
    }
}

impl UtilityModule for AudioStudioModule {
    fn id(&self) -> &'static str {
        MODULE_ID
    }

    fn name(&self) -> &'static str {
        "Audio Studio"
    }

    fn description(&self) -> &'static str {
        "Capture system, application, or microphone audio, save instant replays, edit clips, play a soundboard, mix live microphone audio, and send the mix to a virtual cable microphone."
    }

    fn icon(&self) -> &'static str {
        "waveform"
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn capabilities(&self) -> &'static [Capability] {
        CAPABILITIES
    }

    fn settings_schema(&self) -> ModuleSettingsSchema {
        let defaults = AudioStudioSettings::default();
        ModuleSettingsSchema {
            fields: vec![
                SettingField {
                    key: "bufferDurationSeconds".into(),
                    label: "Replay buffer duration".into(),
                    description:
                        "Seconds of audio kept in the rolling Instant Replay buffer (5–300).".into(),
                    kind: SettingKind::Integer,
                    default: json!(defaults.buffer_duration_seconds),
                },
                SettingField {
                    key: "captureMode".into(),
                    label: "Capture mode".into(),
                    description: "systemOutput, application, or microphone.".into(),
                    kind: SettingKind::String,
                    default: json!(defaults.capture_mode),
                },
                SettingField {
                    key: "saveReplayHotkey".into(),
                    label: "Save Replay hotkey".into(),
                    description:
                        "Global shortcut that writes the current replay buffer to a WAV file."
                            .into(),
                    kind: SettingKind::Shortcut,
                    default: json!(defaults.save_replay_hotkey),
                },
                SettingField {
                    key: "saveReplayHotkeyEnabled".into(),
                    label: "Enable Save Replay hotkey".into(),
                    description: "Turn the Instant Replay save shortcut on or off.".into(),
                    kind: SettingKind::Boolean,
                    default: json!(defaults.save_replay_hotkey_enabled),
                },
                SettingField {
                    key: "autoOpenEditorOnSave".into(),
                    label: "Auto-open in editor on save".into(),
                    description: "Open the Clip Editor with the new recording after Save Replay."
                        .into(),
                    kind: SettingKind::Boolean,
                    default: json!(defaults.auto_open_editor_on_save),
                },
                SettingField {
                    key: "defaultExportFormat".into(),
                    label: "Default export format".into(),
                    description: "wav or ogg. Used when an export does not name a format.".into(),
                    kind: SettingKind::String,
                    default: json!(defaults.default_export_format),
                },
            ],
        }
    }

    fn init(&mut self, ctx: &ModuleContext) -> ModuleResult<()> {
        let schema = self.settings_schema();
        let existing = ctx
            .settings()
            .get_all(MODULE_ID)
            .map_err(|err| module_api::ModuleError::Message(err.to_string()))?;

        if existing
            .as_object()
            .map(|map| map.is_empty())
            .unwrap_or(true)
        {
            if let Some(defaults) = schema.defaults_object().as_object() {
                for (key, value) in defaults {
                    ctx.settings()
                        .set(MODULE_ID, key, value.clone())
                        .map_err(|err| module_api::ModuleError::Message(err.to_string()))?;
                }
            }
            let extras = AudioStudioSettings::default().to_json();
            if let Some(object) = extras.as_object() {
                for (key, value) in object {
                    if schema.fields.iter().all(|field| field.key != *key) {
                        ctx.settings()
                            .set(MODULE_ID, key, value.clone())
                            .map_err(|err| module_api::ModuleError::Message(err.to_string()))?;
                    }
                }
            }
        }

        info!(module_id = MODULE_ID, "audio studio initialized");
        self.initialized = true;
        Ok(())
    }

    fn shutdown(&mut self) -> ModuleResult<()> {
        self.initialized = false;
        info!(module_id = MODULE_ID, "audio studio shut down");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::AudioStudioController;
    use audio_engine::fill_seconds;
    use module_api::ModuleContext;
    use std::sync::Arc;
    use windows_utils_core::{Database, EventBus};

    fn controller() -> (AudioStudioController, Arc<Database>) {
        let db = Arc::new(Database::open_in_memory().unwrap());
        let ctx = ModuleContext::new(EventBus::new(), db.clone());
        let mut module = AudioStudioModule::new();
        module.init(&ctx).unwrap();
        let dir = tempfile::tempdir().unwrap().keep();
        let controller = AudioStudioController::new_mock(db.clone(), EventBus::new(), dir).unwrap();
        (controller, db)
    }

    #[test]
    fn init_writes_default_settings() {
        let db = Arc::new(Database::open_in_memory().unwrap());
        let ctx = ModuleContext::new(EventBus::new(), db.clone());
        let mut module = AudioStudioModule::new();
        module.init(&ctx).unwrap();
        let stored = db.get_module_settings(MODULE_ID).unwrap();
        assert_eq!(stored["bufferDurationSeconds"], json!(10));
        assert_eq!(stored["saveReplayHotkey"], json!("Ctrl+Alt+R"));
        assert_eq!(stored["autoOpenEditorOnSave"], json!(false));
        assert_eq!(stored["defaultExportFormat"], json!("wav"));
        module.shutdown().unwrap();
    }

    #[test]
    fn clip_speed_pitch_persist_and_invalidate_soundboard_cache() {
        let (controller, _) = controller();
        controller.start().unwrap();
        fill_seconds(&controller.rolling_buffer(), 1, 0.4);
        let saved = controller.save_replay().unwrap();
        let clip_id = saved.last_saved_clip_id.expect("clip id");
        let page_id = controller.soundboard_state(None).unwrap().pages[0]
            .id
            .clone();
        let board = controller
            .add_clip_to_soundboard(&clip_id, Some(&page_id))
            .unwrap();
        let button_id = board.buttons[0].id.clone();
        controller.play_soundboard_button(&button_id).unwrap();
        assert!(controller.pcm_cache_len() >= 1);

        let mut recipe = controller.library().get(&clip_id).unwrap().edit_recipe;
        recipe.speed = 1.5;
        recipe.pitch_semitones = 2.0;
        recipe.gain = 0.5;
        controller.update_recipe(&clip_id, recipe.clone()).unwrap();
        assert_eq!(controller.pcm_cache_len(), 0);

        let reloaded = controller.library().get(&clip_id).unwrap();
        assert!((reloaded.edit_recipe.speed - 1.5).abs() < f32::EPSILON);
        assert!((reloaded.edit_recipe.pitch_semitones - 2.0).abs() < f32::EPSILON);
        assert!(
            (reloaded.rendered_duration_seconds - reloaded.duration_seconds / 1.5).abs() < 0.05
        );

        controller.play_soundboard_button(&button_id).unwrap();
        assert!(controller.pcm_cache_len() >= 1);
        controller.shutdown();
    }

    #[test]
    fn missing_clip_files_fail_playback_without_crashing() {
        let (controller, _) = controller();
        controller.start().unwrap();
        fill_seconds(&controller.rolling_buffer(), 1, 0.3);
        let saved = controller.save_replay().unwrap();
        let clip_id = saved.last_saved_clip_id.expect("clip id");
        let clip = controller.library().get(&clip_id).unwrap();
        std::fs::remove_file(&clip.original_path).unwrap();
        let selected = controller.select_clip(&clip_id).unwrap();
        assert!(selected.selected.unwrap().missing);
        let err = controller.save_clip(&clip_id).unwrap_err();
        assert!(err.to_string().contains("missing"));
        controller.shutdown();
    }

    #[test]
    fn stress_mixer_soundboard_and_repeated_start_stop() {
        let (controller, _) = controller();
        controller.start().unwrap();
        fill_seconds(&controller.rolling_buffer(), 1, 0.35);
        let clip_id = controller
            .save_replay()
            .unwrap()
            .last_saved_clip_id
            .expect("clip id");
        let page_id = controller.soundboard_state(None).unwrap().pages[0]
            .id
            .clone();
        let button_id = controller
            .add_clip_to_soundboard(&clip_id, Some(&page_id))
            .unwrap()
            .buttons[0]
            .id
            .clone();

        for _ in 0..12 {
            controller.start_mixer().unwrap();
            controller.play_soundboard_button(&button_id).unwrap();
            controller.mixer.pump_mock(480).unwrap();
            controller.stop_all_soundboard().unwrap();
            controller.stop_mixer().unwrap();
        }
        for _ in 0..20 {
            controller.play_soundboard_button(&button_id).unwrap();
            controller.stop_soundboard_button(&button_id).unwrap();
        }
        for _ in 0..8 {
            controller.stop().unwrap();
            controller.start().unwrap();
        }
        controller.handle_device_change();
        controller.shutdown();
    }

    #[test]
    fn mock_capture_fills_buffer_and_saves_wav() {
        let (controller, _) = controller();
        controller.start().unwrap();
        fill_seconds(&controller.rolling_buffer(), 1, 0.3);
        let snapshot = controller.snapshot().unwrap();
        assert_eq!(snapshot.capture_status, "capturing");
        assert!(snapshot.buffer_seconds > 0.0);

        let saved = controller.save_replay().unwrap();
        let replay = saved.last_saved.expect("saved replay");
        assert!(replay.filename.ends_with(".wav"));
        assert!(std::path::Path::new(&replay.path).exists());
        let (rate, channels, samples) = read_wav_f32(std::path::Path::new(&replay.path)).unwrap();
        assert_eq!(rate, 48_000);
        assert_eq!(channels, 2);
        assert!(!samples.is_empty());
        let clip_id = saved.last_saved_clip_id.expect("clip id");
        let clip = controller.library().get(&clip_id).unwrap();
        assert!(!clip.missing);
        controller.stop().unwrap();
        controller.shutdown();
    }

    #[test]
    fn soundboard_plays_rendered_clip_and_survives_missing_files() {
        let (controller, _) = controller();
        controller.start().unwrap();
        fill_seconds(&controller.rolling_buffer(), 1, 0.4);
        let saved = controller.save_replay().unwrap();
        let clip_id = saved.last_saved_clip_id.expect("clip id");
        let page_id = controller.soundboard_state(None).unwrap().pages[0]
            .id
            .clone();
        let board = controller
            .add_clip_to_soundboard(&clip_id, Some(&page_id))
            .unwrap();
        assert_eq!(board.buttons.len(), 1);
        let button_id = board.buttons[0].id.clone();
        let playing = controller.play_soundboard_button(&button_id).unwrap();
        assert_eq!(playing.playback.active_voice_count, 1);
        controller.pause_soundboard_button(&button_id).unwrap();
        controller.resume_soundboard_button(&button_id).unwrap();
        controller.restart_soundboard_button(&button_id).unwrap();
        controller
            .set_soundboard_button_loop(&button_id, true)
            .unwrap();
        controller.stop_soundboard_button(&button_id).unwrap();
        controller.stop_all_soundboard().unwrap();

        let clip = controller.library().get(&clip_id).unwrap();
        std::fs::remove_file(&clip.original_path).unwrap();
        let missing = controller.soundboard_state(None).unwrap();
        assert!(missing.buttons[0].missing);
        let err = controller.play_soundboard_button(&button_id).unwrap_err();
        assert!(err.to_string().contains("missing"));
        controller.shutdown();
    }

    #[test]
    fn mixer_starts_stops_and_persists_controls() {
        let (controller, _) = controller();
        let initial = controller.mixer_state().unwrap();
        assert_eq!(initial.status, "stopped");
        assert!((initial.controls.mic_volume - 1.0).abs() < f32::EPSILON);

        let started = controller.start_mixer().unwrap();
        assert_eq!(started.status, "running");
        assert!(!controller.soundboard.direct_output_enabled());

        let mut controls = started.controls.clone();
        controls.mic_volume = 0.6;
        controls.soundboard_muted = true;
        controls.limiter_enabled = false;
        controls.monitor_mode = "fullMix".into();
        let updated = controller.update_mixer_controls(controls).unwrap();
        assert!((updated.controls.mic_volume - 0.6).abs() < f32::EPSILON);
        assert!(updated.controls.soundboard_muted);
        assert!(!updated.controls.limiter_enabled);

        controller.clear_mixer_clips().unwrap();
        let stopped = controller.stop_mixer().unwrap();
        assert_eq!(stopped.status, "stopped");
        assert!(controller.soundboard.direct_output_enabled());

        let reloaded = controller.library().mixer_settings().unwrap();
        assert!((reloaded.mic_volume - 0.6).abs() < f32::EPSILON);
        assert!(reloaded.soundboard_muted);
        controller.shutdown();
    }

    #[test]
    fn pause_resume_and_clear_buffer() {
        let (controller, _) = controller();
        controller.start().unwrap();
        fill_seconds(&controller.rolling_buffer(), 1, 0.2);
        controller.pause().unwrap();
        assert_eq!(controller.snapshot().unwrap().capture_status, "paused");
        let cleared = controller.clear_buffer().unwrap();
        assert_eq!(cleared.buffer_seconds, 0.0);
        controller.resume().unwrap();
        assert_eq!(controller.snapshot().unwrap().capture_status, "capturing");
        controller.shutdown();
    }

    #[test]
    fn save_replay_registers_library_and_indexes_existing_wavs() {
        let db = Arc::new(Database::open_in_memory().unwrap());
        let ctx = ModuleContext::new(EventBus::new(), db.clone());
        let mut module = AudioStudioModule::new();
        module.init(&ctx).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let originals = dir.path().join("originals");
        std::fs::create_dir_all(&originals).unwrap();
        let existing = originals.join("legacy.wav");
        write_wav_f32(&existing, &[0.1, -0.1, 0.2, -0.2]).unwrap();

        let controller =
            AudioStudioController::new_mock(db, EventBus::new(), dir.path().to_path_buf()).unwrap();
        let listed = controller.library().list(None, None).unwrap();
        assert!(listed
            .iter()
            .any(|clip| clip.original_path.ends_with("legacy.wav")));
        controller.shutdown();
    }

    #[test]
    fn virtual_mic_without_cable_stays_available_and_does_not_crash() {
        let (controller, _) = controller();
        let state = controller.virtual_mic_state().unwrap();
        assert_eq!(state.status, "notInstalled");
        let enabled = controller
            .update_virtual_mic_settings(audio_engine::VirtualMicSettings {
                enabled: true,
                ..audio_engine::VirtualMicSettings::default()
            })
            .unwrap();
        assert_eq!(enabled.status, "notInstalled");
        controller.start_mixer().unwrap();
        controller.save_replay().ok();
        controller.reconnect_virtual_mic().unwrap();
        controller.stop_mixer().unwrap();
        controller.shutdown();
    }

    #[test]
    fn virtual_mic_persists_settings_across_reload() {
        let (controller, _) = controller();
        controller
            .update_virtual_mic_settings(audio_engine::VirtualMicSettings {
                enabled: false,
                target_device_id: Some("cable-in".into()),
                target_device_name: Some("CABLE Input".into()),
                sample_rate: "hz44100".into(),
            })
            .unwrap();
        let stored = controller.library().virtual_mic_settings().unwrap();
        assert_eq!(stored.target_device_id.as_deref(), Some("cable-in"));
        assert_eq!(stored.sample_rate, "hz44100");
        controller.shutdown();
    }

    #[test]
    fn replay_buffer_accepts_five_minutes_and_rejects_beyond() {
        let (controller, _) = controller();
        let snapshot = controller.set_buffer_duration(300).unwrap();
        assert_eq!(snapshot.settings.buffer_duration_seconds, 300);
        assert_eq!(controller.rolling_buffer().duration_secs(), 300);
        let clamped = controller.set_buffer_duration(900).unwrap();
        assert_eq!(clamped.settings.buffer_duration_seconds, 300);
        controller.shutdown();
    }

    #[test]
    fn soundboard_volume_allows_five_hundred_percent() {
        let (controller, _) = controller();
        controller.start().unwrap();
        fill_seconds(&controller.rolling_buffer(), 1, 0.4);
        let saved = controller.save_replay().unwrap();
        let clip_id = saved.last_saved_clip_id.expect("clip id");
        let page_id = controller.soundboard_state(None).unwrap().pages[0]
            .id
            .clone();
        let board = controller
            .create_soundboard_button(audio_studio_button_draft(&page_id, &clip_id, 5.0))
            .unwrap();
        assert!((board.buttons[0].volume - 5.0).abs() < f32::EPSILON);
        let settings = controller
            .update_soundboard_settings(crate::SoundboardSettings {
                master_volume: 5.0,
                ..board.settings
            })
            .unwrap();
        assert!((settings.settings.master_volume - 5.0).abs() < f32::EPSILON);
        controller
            .play_soundboard_button(&board.buttons[0].id)
            .unwrap();
        controller.shutdown();
    }

    #[test]
    fn extreme_clip_gain_persists_and_renders_finite_audio() {
        let (controller, _) = controller();
        controller.start().unwrap();
        fill_seconds(&controller.rolling_buffer(), 1, 0.4);
        let saved = controller.save_replay().unwrap();
        let clip_id = saved.last_saved_clip_id.expect("clip id");
        let mut recipe = controller.library().get(&clip_id).unwrap().edit_recipe;
        recipe.gain = crate::db_to_gain(1000.0);
        controller.update_recipe(&clip_id, recipe).unwrap();
        let loaded = controller.library().get(&clip_id).unwrap();
        assert!(loaded.edit_recipe.gain.is_finite());
        assert!(crate::gain_to_db(loaded.edit_recipe.gain) > 12.0);
        controller.select_clip(&clip_id).unwrap();
        controller.play_preview().unwrap();
        controller.shutdown();
    }

    fn audio_studio_button_draft(
        page_id: &str,
        clip_id: &str,
        volume: f32,
    ) -> crate::SoundboardButtonDraft {
        crate::SoundboardButtonDraft {
            page_id: Some(page_id.to_string()),
            clip_id: Some(clip_id.to_string()),
            volume: Some(volume),
            name: Some("Loud".into()),
            ..crate::SoundboardButtonDraft::default()
        }
    }
}

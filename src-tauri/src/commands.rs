use audio_engine::MixerControls;
use audio_engine::PlaybackSnapshot;
use audio_engine::VirtualMicSettings;
use audio_service::AudioDevice;
use audio_studio::{
    AudioMixerState, AudioStudioSettings, AudioStudioSnapshot, AudioVirtualMicState,
    ClipEditorState, EditRecipe, SoundboardButtonDraft, SoundboardSettings, SoundboardState,
    WaveformView,
};
use audio_switcher::{AudioSwitcherSettings, AudioSwitcherSnapshot};
use module_api::ModuleSettingsSchema;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use windows_utils_core::{
    AppSettings, Diagnostics, HealthStatus, HubEvent, ModuleInfo, ThemePreference,
};
use youtube_player::{YoutubePlayerSettings, YoutubePlayerSnapshot};
use youtube_service::{parse_youtube_url, YoutubeUrl};

use crate::compact;
use crate::error::{CommandError, CommandResult};
use crate::shortcut;
use crate::state::AppState;
use crate::tray;
use crate::updater::{self, UpdateCheckResult};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleCatalog {
    pub modules: Vec<ModuleInfo>,
    pub schemas: std::collections::HashMap<String, ModuleSettingsSchema>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSwitcherStateDto {
    #[serde(flatten)]
    pub snapshot: AudioSwitcherSnapshot,
    pub shortcut_registered: bool,
    pub shortcut_error: Option<String>,
}

#[tauri::command]
pub fn list_modules(state: State<AppState>) -> Vec<ModuleInfo> {
    state.modules.lock().list()
}

#[tauri::command]
pub fn get_module_catalog(state: State<AppState>) -> ModuleCatalog {
    let manager = state.modules.lock();
    ModuleCatalog {
        modules: manager.list(),
        schemas: manager.settings_schemas(),
    }
}

#[tauri::command]
pub fn get_settings(state: State<AppState>) -> CommandResult<AppSettings> {
    Ok(state.db.load_app_settings()?)
}

#[tauri::command]
pub fn update_settings(
    app: AppHandle,
    state: State<AppState>,
    settings: AppSettings,
) -> CommandResult<AppSettings> {
    let settings = settings.sanitized();
    state.db.save_app_settings(&settings)?;
    state.event_bus.publish(HubEvent::SettingsChanged);
    state.event_bus.publish(HubEvent::ThemeChanged {
        theme: settings.theme,
    });
    apply_window_preferences(&app, &settings);
    apply_autostart(&app, settings.launch_at_startup);
    Ok(settings)
}

#[tauri::command]
pub fn toggle_favorite_module(
    state: State<AppState>,
    module_id: String,
) -> CommandResult<AppSettings> {
    let mut settings = state.db.load_app_settings()?;
    settings.toggle_favorite(&module_id);
    state.db.save_app_settings(&settings)?;
    state.event_bus.publish(HubEvent::SettingsChanged);
    Ok(settings)
}

#[tauri::command]
pub fn record_recent_module(
    state: State<AppState>,
    module_id: String,
) -> CommandResult<AppSettings> {
    let mut settings = state.db.load_app_settings()?;
    settings.record_recent(&module_id);
    state.db.save_app_settings(&settings)?;
    state.event_bus.publish(HubEvent::SettingsChanged);
    Ok(settings)
}

#[tauri::command]
pub fn get_theme(state: State<AppState>) -> CommandResult<ThemePreference> {
    Ok(state.db.load_app_settings()?.theme)
}

#[tauri::command]
pub fn set_theme(state: State<AppState>, theme: ThemePreference) -> CommandResult<ThemePreference> {
    let mut settings = state.db.load_app_settings()?;
    settings.theme = theme;
    state.db.save_app_settings(&settings)?;
    state.event_bus.publish(HubEvent::ThemeChanged { theme });
    state.event_bus.publish(HubEvent::SettingsChanged);
    Ok(theme)
}

#[tauri::command]
pub fn get_module_settings(
    state: State<AppState>,
    module_id: String,
) -> CommandResult<serde_json::Value> {
    Ok(state.db.get_module_settings(&module_id)?)
}

#[tauri::command]
pub fn set_module_settings(
    app: AppHandle,
    state: State<AppState>,
    module_id: String,
    settings: serde_json::Value,
) -> CommandResult<serde_json::Value> {
    if !settings.is_object() {
        return Err(CommandError::new(
            "module settings payload must be a JSON object",
        ));
    }
    state.db.replace_module_settings(&module_id, &settings)?;
    state.event_bus.publish(HubEvent::ModuleSettingsChanged {
        module_id: module_id.clone(),
        key: "*".into(),
    });

    if module_id == audio_switcher::MODULE_ID {
        let parsed = AudioSwitcherSettings::from_json(&settings);
        shortcut::apply_from_settings(&app, &parsed);
        tray::refresh_tray(&app);
        if let Ok(snapshot) = state.audio_switcher.snapshot() {
            let _ = app.emit("audio-switcher://changed", snapshot);
        }
        if let Some(error) = state.shortcut_status.lock().error.clone() {
            return Err(CommandError::new(error));
        }
    }

    if module_id == youtube_player::MODULE_ID {
        let parsed = YoutubePlayerSettings::from_json(&settings);
        match state.youtube_player.apply_settings(&parsed) {
            Ok(snapshot) => {
                let _ = app.emit("youtube-player://changed", snapshot);
            }
            Err(err) => {
                warn_youtube_settings(&err.to_string());
                return Err(err.into());
            }
        }
    }

    if module_id == audio_studio::MODULE_ID {
        let parsed = AudioStudioSettings::from_json(&settings);
        shortcut::apply_audio_studio_from_settings(&app, &parsed);
        let snapshot = state.audio_studio.apply_settings(&parsed)?;
        let _ = app.emit("audio-studio://changed", snapshot);
        if let Some(error) = state.audio_studio.snapshot()?.shortcut_error {
            return Err(CommandError::new(error));
        }
    }

    Ok(state.db.get_module_settings(&module_id)?)
}

#[tauri::command]
pub fn health(state: State<AppState>) -> HealthStatus {
    let manager = state.modules.lock();
    let database_ok = state.db.ping().is_ok();
    HealthStatus {
        ok: database_ok && manager.failed_count() == 0,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        database_ok,
        module_count: manager.len(),
        failed_modules: manager.failed_count(),
    }
}

#[tauri::command]
pub fn diagnostics(state: State<AppState>) -> CommandResult<Diagnostics> {
    let manager = state.modules.lock();
    Ok(Diagnostics {
        app_name: "Windows Utils".into(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        database_path: state.db_path.display().to_string(),
        database_ok: state.db.ping().is_ok(),
        schema_version: state.db.schema_version()?,
        modules: manager.list(),
        audio_backend: state.audio_backend.clone(),
        youtube_router_backend: state.youtube_router_backend.clone(),
        started_at: state.started_at.clone(),
    })
}

#[tauri::command]
pub fn validate_youtube_url(url: String) -> CommandResult<YoutubeUrl> {
    Ok(parse_youtube_url(&url)?)
}

#[tauri::command]
pub fn list_audio_devices(state: State<AppState>) -> CommandResult<Vec<AudioDevice>> {
    Ok(state.audio.list_devices()?)
}

#[tauri::command]
pub fn get_audio_switcher_state(state: State<AppState>) -> CommandResult<AudioSwitcherStateDto> {
    let snapshot = state.audio_switcher.snapshot()?;
    let status = state.shortcut_status.lock().clone();
    Ok(AudioSwitcherStateDto {
        snapshot,
        shortcut_registered: status.registered,
        shortcut_error: status.error,
    })
}

#[tauri::command]
pub fn toggle_audio_output(
    app: AppHandle,
    state: State<AppState>,
) -> CommandResult<AudioSwitcherStateDto> {
    let snapshot = state.audio_switcher.toggle()?;
    let _ = app.emit("audio-switcher://changed", snapshot.clone());
    tray::refresh_tray(&app);
    get_audio_switcher_state(state)
}

#[tauri::command]
pub fn select_audio_device(
    app: AppHandle,
    state: State<AppState>,
    device_id: String,
) -> CommandResult<AudioSwitcherStateDto> {
    let snapshot = state.audio_switcher.select_device(&device_id)?;
    let _ = app.emit("audio-switcher://changed", snapshot.clone());
    tray::refresh_tray(&app);
    get_audio_switcher_state(state)
}

#[tauri::command]
pub fn get_youtube_player_state(state: State<AppState>) -> CommandResult<YoutubePlayerSnapshot> {
    Ok(state.youtube_player.snapshot()?)
}

#[tauri::command]
pub fn select_youtube_output_device(
    app: AppHandle,
    state: State<AppState>,
    device_id: String,
) -> CommandResult<YoutubePlayerSnapshot> {
    let snapshot = state.youtube_player.select_output_device(&device_id)?;
    let _ = app.emit("youtube-player://changed", snapshot.clone());
    Ok(snapshot)
}

#[tauri::command]
pub fn set_youtube_volume(
    app: AppHandle,
    state: State<AppState>,
    volume: u8,
) -> CommandResult<YoutubePlayerSnapshot> {
    let snapshot = state.youtube_player.set_volume(volume)?;
    let _ = app.emit("youtube-player://changed", snapshot.clone());
    Ok(snapshot)
}

#[tauri::command]
pub fn refresh_youtube_audio_routing(
    app: AppHandle,
    state: State<AppState>,
) -> CommandResult<YoutubePlayerSnapshot> {
    let snapshot = state.youtube_player.refresh_process_bindings()?;
    let _ = app.emit("youtube-player://changed", snapshot.clone());
    Ok(snapshot)
}

#[tauri::command]
pub fn clear_youtube_fallback_notice(
    app: AppHandle,
    state: State<AppState>,
) -> CommandResult<YoutubePlayerSnapshot> {
    let snapshot = state.youtube_player.clear_fallback_notice()?;
    let _ = app.emit("youtube-player://changed", snapshot.clone());
    Ok(snapshot)
}

fn warn_youtube_settings(message: &str) {
    tracing::warn!(error = message, "failed to apply YouTube player settings");
}

#[tauri::command]
pub async fn check_for_updates(app: AppHandle) -> UpdateCheckResult {
    let result = updater::check_for_updates(app.clone()).await;
    updater::emit_status(&app, &result);
    result
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> CommandResult<()> {
    updater::install_update(app)
        .await
        .map_err(CommandError::new)
}

#[tauri::command]
pub fn get_update_status(state: State<AppState>) -> Option<UpdateCheckResult> {
    state.last_update_check.lock().clone()
}

#[tauri::command]
pub fn get_audio_studio_state(state: State<AppState>) -> CommandResult<AudioStudioSnapshot> {
    Ok(state.audio_studio.snapshot()?)
}

#[tauri::command]
pub fn start_audio_studio_capture(
    app: AppHandle,
    state: State<AppState>,
) -> CommandResult<AudioStudioSnapshot> {
    let snapshot = state.audio_studio.start()?;
    let _ = app.emit("audio-studio://changed", snapshot.clone());
    Ok(snapshot)
}

#[tauri::command]
pub fn stop_audio_studio_capture(
    app: AppHandle,
    state: State<AppState>,
) -> CommandResult<AudioStudioSnapshot> {
    let snapshot = state.audio_studio.stop()?;
    let _ = app.emit("audio-studio://changed", snapshot.clone());
    Ok(snapshot)
}

#[tauri::command]
pub fn pause_audio_studio_capture(
    app: AppHandle,
    state: State<AppState>,
) -> CommandResult<AudioStudioSnapshot> {
    let snapshot = state.audio_studio.pause()?;
    let _ = app.emit("audio-studio://changed", snapshot.clone());
    Ok(snapshot)
}

#[tauri::command]
pub fn resume_audio_studio_capture(
    app: AppHandle,
    state: State<AppState>,
) -> CommandResult<AudioStudioSnapshot> {
    let snapshot = state.audio_studio.resume()?;
    let _ = app.emit("audio-studio://changed", snapshot.clone());
    Ok(snapshot)
}

#[tauri::command]
pub fn clear_audio_studio_buffer(
    app: AppHandle,
    state: State<AppState>,
) -> CommandResult<AudioStudioSnapshot> {
    let snapshot = state.audio_studio.clear_buffer()?;
    let _ = app.emit("audio-studio://changed", snapshot.clone());
    Ok(snapshot)
}

#[tauri::command]
pub fn set_audio_studio_buffer_duration(
    app: AppHandle,
    state: State<AppState>,
    seconds: u32,
) -> CommandResult<AudioStudioSnapshot> {
    let snapshot = state.audio_studio.set_buffer_duration(seconds)?;
    let _ = app.emit("audio-studio://changed", snapshot.clone());
    Ok(snapshot)
}

#[tauri::command]
pub fn set_audio_studio_capture_source(
    app: AppHandle,
    state: State<AppState>,
    settings: AudioStudioSettings,
) -> CommandResult<AudioStudioSnapshot> {
    let snapshot = state.audio_studio.set_capture_source(settings)?;
    let _ = app.emit("audio-studio://changed", snapshot.clone());
    Ok(snapshot)
}

#[tauri::command]
pub fn save_audio_studio_replay(
    app: AppHandle,
    state: State<AppState>,
) -> CommandResult<AudioStudioSnapshot> {
    let snapshot = state.audio_studio.save_replay()?;
    emit_studio_saved(&app, &snapshot);
    Ok(snapshot)
}

fn emit_studio_saved(app: &AppHandle, snapshot: &AudioStudioSnapshot) {
    let _ = app.emit("audio-studio://changed", snapshot.clone());
    let _ = app.emit("audio-studio://saved", snapshot.clone());
    if snapshot.settings.auto_open_editor_on_save {
        if let Some(clip_id) = snapshot.last_saved_clip_id.clone() {
            let _ = app.emit(
                "audio-studio://open-editor",
                serde_json::json!({ "clipId": clip_id }),
            );
        }
    }
}

#[tauri::command]
pub fn refresh_audio_studio_sources(
    app: AppHandle,
    state: State<AppState>,
) -> CommandResult<AudioStudioSnapshot> {
    let snapshot = state.audio_studio.snapshot()?;
    let _ = app.emit("audio-studio://changed", snapshot.clone());
    Ok(snapshot)
}

#[tauri::command]
pub fn get_audio_clip_editor_state(
    state: State<AppState>,
    query: Option<String>,
    category: Option<String>,
) -> CommandResult<ClipEditorState> {
    Ok(state
        .audio_studio
        .editor_state(query.as_deref(), category.as_deref())?)
}

#[tauri::command]
pub fn select_audio_clip(
    state: State<AppState>,
    clip_id: String,
) -> CommandResult<ClipEditorState> {
    Ok(state.audio_studio.select_clip(&clip_id)?)
}

#[tauri::command]
pub fn import_audio_clip(state: State<AppState>) -> CommandResult<ClipEditorState> {
    let picked = rfd::FileDialog::new()
        .add_filter("Audio", &["wav", "mp3", "ogg", "flac", "aac", "m4a", "mp4"])
        .set_title("Import audio")
        .pick_file();
    let Some(path) = picked else {
        return Ok(state.audio_studio.editor_state(None, None)?);
    };
    Ok(state.audio_studio.import_clip(&path)?)
}

#[tauri::command]
pub fn update_audio_clip_meta(
    state: State<AppState>,
    clip_id: String,
    name: Option<String>,
    description: Option<String>,
    category: Option<String>,
) -> CommandResult<ClipEditorState> {
    Ok(state
        .audio_studio
        .update_clip_meta(&clip_id, name, description, category)?)
}

#[tauri::command]
pub async fn update_audio_clip_recipe(
    state: State<'_, AppState>,
    clip_id: String,
    recipe: EditRecipe,
) -> CommandResult<ClipEditorState> {
    let studio = state.audio_studio.clone();
    tauri::async_runtime::spawn_blocking(move || studio.update_recipe(&clip_id, recipe))
        .await
        .map_err(|err| CommandError::new(err.to_string()))?
        .map_err(Into::into)
}

#[tauri::command]
pub fn cancel_audio_clip_render(state: State<AppState>) {
    state.audio_studio.cancel_clip_render();
}

#[tauri::command]
pub async fn normalize_audio_clip_gain(
    state: State<'_, AppState>,
    clip_id: String,
) -> CommandResult<ClipEditorState> {
    let studio = state.audio_studio.clone();
    tauri::async_runtime::spawn_blocking(move || studio.normalize_clip_gain(&clip_id))
        .await
        .map_err(|err| CommandError::new(err.to_string()))?
        .map_err(Into::into)
}

#[tauri::command]
pub async fn save_audio_clip(
    state: State<'_, AppState>,
    clip_id: String,
) -> CommandResult<ClipEditorState> {
    let studio = state.audio_studio.clone();
    tauri::async_runtime::spawn_blocking(move || studio.save_clip(&clip_id))
        .await
        .map_err(|err| CommandError::new(err.to_string()))?
        .map_err(Into::into)
}

#[tauri::command]
pub fn save_audio_clip_as(
    state: State<AppState>,
    clip_id: String,
    name: String,
) -> CommandResult<ClipEditorState> {
    Ok(state.audio_studio.save_clip_as(&clip_id, &name)?)
}

#[tauri::command]
pub fn split_audio_clip(
    state: State<AppState>,
    clip_id: String,
    at_seconds: f32,
) -> CommandResult<ClipEditorState> {
    Ok(state.audio_studio.split_clip(&clip_id, at_seconds)?)
}

#[tauri::command]
pub fn delete_audio_clip(
    state: State<AppState>,
    clip_id: String,
) -> CommandResult<ClipEditorState> {
    Ok(state.audio_studio.delete_clip(&clip_id)?)
}

#[tauri::command]
pub async fn export_audio_clip(
    state: State<'_, AppState>,
    clip_id: String,
    format: String,
) -> CommandResult<String> {
    let default_format = state
        .audio_studio
        .load_settings()
        .map(|settings| settings.default_export_format)
        .unwrap_or_else(|_| "wav".into());
    let format = if format.trim().is_empty() {
        default_format
    } else {
        format
    };
    let extension = if format.eq_ignore_ascii_case("ogg") {
        "ogg"
    } else {
        "wav"
    };
    let picked = rfd::FileDialog::new()
        .add_filter(extension.to_uppercase(), &[extension])
        .set_file_name(format!("clip.{extension}"))
        .set_title("Export clip")
        .save_file();
    let studio = state.audio_studio.clone();
    let path = tauri::async_runtime::spawn_blocking(move || {
        studio.export_clip(&clip_id, &format, picked.as_deref())
    })
    .await
    .map_err(|err| CommandError::new(err.to_string()))??;
    Ok(path.display().to_string())
}

#[tauri::command]
pub async fn get_audio_waveform(
    state: State<'_, AppState>,
    clip_id: String,
    start_seconds: f32,
    end_seconds: f32,
    buckets: usize,
) -> CommandResult<WaveformView> {
    let studio = state.audio_studio.clone();
    tauri::async_runtime::spawn_blocking(move || {
        studio.waveform(&clip_id, start_seconds, end_seconds, buckets)
    })
    .await
    .map_err(|err| CommandError::new(err.to_string()))?
    .map_err(Into::into)
}

#[tauri::command]
pub fn play_audio_preview(state: State<AppState>) -> CommandResult<PlaybackSnapshot> {
    Ok(state.audio_studio.play_preview()?)
}

#[tauri::command]
pub fn pause_audio_preview(state: State<AppState>) -> CommandResult<PlaybackSnapshot> {
    Ok(state.audio_studio.pause_preview()?)
}

#[tauri::command]
pub fn stop_audio_preview(state: State<AppState>) -> CommandResult<PlaybackSnapshot> {
    Ok(state.audio_studio.stop_preview()?)
}

#[tauri::command]
pub fn seek_audio_preview(state: State<AppState>, seconds: f32) -> CommandResult<PlaybackSnapshot> {
    Ok(state.audio_studio.seek_preview(seconds)?)
}

#[tauri::command]
pub fn set_audio_preview_selection(
    state: State<AppState>,
    start: Option<f32>,
    end: Option<f32>,
) -> CommandResult<PlaybackSnapshot> {
    Ok(state.audio_studio.set_preview_selection(start, end)?)
}

#[tauri::command]
pub fn preview_audio_selection(state: State<AppState>) -> CommandResult<PlaybackSnapshot> {
    Ok(state.audio_studio.preview_selection()?)
}

#[tauri::command]
pub fn set_audio_preview_loop(
    state: State<AppState>,
    looping: bool,
) -> CommandResult<PlaybackSnapshot> {
    Ok(state.audio_studio.set_preview_loop(looping)?)
}

#[tauri::command]
pub fn get_audio_playback_state(state: State<AppState>) -> CommandResult<PlaybackSnapshot> {
    Ok(state.audio_studio.playback_snapshot())
}

fn emit_soundboard(app: &AppHandle, state: SoundboardState) -> SoundboardState {
    let _ = app.emit("audio-studio://soundboard", state.clone());
    state
}

#[tauri::command]
pub fn get_soundboard_state(
    state: State<AppState>,
    query: Option<String>,
) -> CommandResult<SoundboardState> {
    Ok(state.audio_studio.soundboard_state(query.as_deref())?)
}

#[tauri::command]
pub fn create_soundboard_page(
    app: AppHandle,
    state: State<AppState>,
    name: String,
) -> CommandResult<SoundboardState> {
    Ok(emit_soundboard(
        &app,
        state.audio_studio.create_soundboard_page(&name)?,
    ))
}

#[tauri::command]
pub fn rename_soundboard_page(
    app: AppHandle,
    state: State<AppState>,
    page_id: String,
    name: String,
) -> CommandResult<SoundboardState> {
    Ok(emit_soundboard(
        &app,
        state.audio_studio.rename_soundboard_page(&page_id, &name)?,
    ))
}

#[tauri::command]
pub fn delete_soundboard_page(
    app: AppHandle,
    state: State<AppState>,
    page_id: String,
) -> CommandResult<SoundboardState> {
    shortcut::apply_soundboard_hotkeys(&app);
    Ok(emit_soundboard(
        &app,
        state.audio_studio.delete_soundboard_page(&page_id)?,
    ))
}

#[tauri::command]
pub fn reorder_soundboard_pages(
    app: AppHandle,
    state: State<AppState>,
    page_ids: Vec<String>,
) -> CommandResult<SoundboardState> {
    Ok(emit_soundboard(
        &app,
        state.audio_studio.reorder_soundboard_pages(&page_ids)?,
    ))
}

#[tauri::command]
pub fn create_soundboard_button(
    app: AppHandle,
    state: State<AppState>,
    draft: SoundboardButtonDraft,
) -> CommandResult<SoundboardState> {
    let snapshot = state.audio_studio.create_soundboard_button(draft)?;
    shortcut::apply_soundboard_hotkeys(&app);
    Ok(emit_soundboard(
        &app,
        state
            .audio_studio
            .soundboard_state(None)
            .unwrap_or(snapshot),
    ))
}

#[tauri::command]
pub fn update_soundboard_button(
    app: AppHandle,
    state: State<AppState>,
    button_id: String,
    draft: SoundboardButtonDraft,
) -> CommandResult<SoundboardState> {
    let snapshot = state
        .audio_studio
        .update_soundboard_button(&button_id, draft)?;
    shortcut::apply_soundboard_hotkeys(&app);
    Ok(emit_soundboard(
        &app,
        state
            .audio_studio
            .soundboard_state(None)
            .unwrap_or(snapshot),
    ))
}

#[tauri::command]
pub fn delete_soundboard_button(
    app: AppHandle,
    state: State<AppState>,
    button_id: String,
) -> CommandResult<SoundboardState> {
    let snapshot = state.audio_studio.delete_soundboard_button(&button_id)?;
    shortcut::apply_soundboard_hotkeys(&app);
    Ok(emit_soundboard(&app, snapshot))
}

#[tauri::command]
pub fn reorder_soundboard_buttons(
    app: AppHandle,
    state: State<AppState>,
    page_id: String,
    button_ids: Vec<String>,
) -> CommandResult<SoundboardState> {
    Ok(emit_soundboard(
        &app,
        state
            .audio_studio
            .reorder_soundboard_buttons(&page_id, &button_ids)?,
    ))
}

#[tauri::command]
pub fn add_clip_to_soundboard(
    app: AppHandle,
    state: State<AppState>,
    clip_id: String,
    page_id: Option<String>,
) -> CommandResult<SoundboardState> {
    Ok(emit_soundboard(
        &app,
        state
            .audio_studio
            .add_clip_to_soundboard(&clip_id, page_id.as_deref())?,
    ))
}

#[tauri::command]
pub fn update_soundboard_settings(
    app: AppHandle,
    state: State<AppState>,
    settings: SoundboardSettings,
) -> CommandResult<SoundboardState> {
    let snapshot = state.audio_studio.update_soundboard_settings(settings)?;
    shortcut::apply_soundboard_hotkeys(&app);
    Ok(emit_soundboard(
        &app,
        state
            .audio_studio
            .soundboard_state(None)
            .unwrap_or(snapshot),
    ))
}

#[tauri::command]
pub fn play_soundboard_button(
    app: AppHandle,
    state: State<AppState>,
    button_id: String,
) -> CommandResult<SoundboardState> {
    Ok(emit_soundboard(
        &app,
        state.audio_studio.play_soundboard_button(&button_id)?,
    ))
}

#[tauri::command]
pub fn stop_soundboard_button(
    app: AppHandle,
    state: State<AppState>,
    button_id: String,
) -> CommandResult<SoundboardState> {
    Ok(emit_soundboard(
        &app,
        state.audio_studio.stop_soundboard_button(&button_id)?,
    ))
}

#[tauri::command]
pub fn pause_soundboard_button(
    app: AppHandle,
    state: State<AppState>,
    button_id: String,
) -> CommandResult<SoundboardState> {
    Ok(emit_soundboard(
        &app,
        state.audio_studio.pause_soundboard_button(&button_id)?,
    ))
}

#[tauri::command]
pub fn resume_soundboard_button(
    app: AppHandle,
    state: State<AppState>,
    button_id: String,
) -> CommandResult<SoundboardState> {
    Ok(emit_soundboard(
        &app,
        state.audio_studio.resume_soundboard_button(&button_id)?,
    ))
}

#[tauri::command]
pub fn restart_soundboard_button(
    app: AppHandle,
    state: State<AppState>,
    button_id: String,
) -> CommandResult<SoundboardState> {
    Ok(emit_soundboard(
        &app,
        state.audio_studio.restart_soundboard_button(&button_id)?,
    ))
}

#[tauri::command]
pub fn set_soundboard_button_loop(
    app: AppHandle,
    state: State<AppState>,
    button_id: String,
    looping: bool,
) -> CommandResult<SoundboardState> {
    Ok(emit_soundboard(
        &app,
        state
            .audio_studio
            .set_soundboard_button_loop(&button_id, looping)?,
    ))
}

#[tauri::command]
pub fn stop_all_soundboard(
    app: AppHandle,
    state: State<AppState>,
) -> CommandResult<SoundboardState> {
    Ok(emit_soundboard(
        &app,
        state.audio_studio.stop_all_soundboard()?,
    ))
}

fn emit_mixer(app: &AppHandle, state: AudioMixerState) -> AudioMixerState {
    let _ = app.emit("audio-studio://mixer", state.clone());
    state
}

#[tauri::command]
pub fn get_audio_mixer_state(state: State<AppState>) -> CommandResult<AudioMixerState> {
    Ok(state.audio_studio.mixer_state()?)
}

#[tauri::command]
pub fn start_audio_mixer(app: AppHandle, state: State<AppState>) -> CommandResult<AudioMixerState> {
    Ok(emit_mixer(&app, state.audio_studio.start_mixer()?))
}

#[tauri::command]
pub fn stop_audio_mixer(app: AppHandle, state: State<AppState>) -> CommandResult<AudioMixerState> {
    Ok(emit_mixer(&app, state.audio_studio.stop_mixer()?))
}

#[tauri::command]
pub fn update_audio_mixer_controls(
    app: AppHandle,
    state: State<AppState>,
    controls: MixerControls,
) -> CommandResult<AudioMixerState> {
    Ok(emit_mixer(
        &app,
        state.audio_studio.update_mixer_controls(controls)?,
    ))
}

#[tauri::command]
pub fn clear_audio_mixer_clips(
    app: AppHandle,
    state: State<AppState>,
) -> CommandResult<AudioMixerState> {
    Ok(emit_mixer(&app, state.audio_studio.clear_mixer_clips()?))
}

#[tauri::command]
pub fn refresh_audio_mixer_devices(
    app: AppHandle,
    state: State<AppState>,
) -> CommandResult<AudioMixerState> {
    Ok(emit_mixer(
        &app,
        state.audio_studio.refresh_mixer_devices()?,
    ))
}

fn emit_virtual_mic(app: &AppHandle, state: AudioVirtualMicState) -> AudioVirtualMicState {
    let _ = app.emit("audio-studio://virtual-mic", state.clone());
    state
}

#[tauri::command]
pub fn get_audio_virtual_mic_state(state: State<AppState>) -> CommandResult<AudioVirtualMicState> {
    Ok(state.audio_studio.virtual_mic_state()?)
}

#[tauri::command]
pub fn update_audio_virtual_mic_settings(
    app: AppHandle,
    state: State<AppState>,
    settings: VirtualMicSettings,
) -> CommandResult<AudioVirtualMicState> {
    Ok(emit_virtual_mic(
        &app,
        state.audio_studio.update_virtual_mic_settings(settings)?,
    ))
}

#[tauri::command]
pub fn reconnect_audio_virtual_mic(
    app: AppHandle,
    state: State<AppState>,
) -> CommandResult<AudioVirtualMicState> {
    Ok(emit_virtual_mic(
        &app,
        state.audio_studio.reconnect_virtual_mic()?,
    ))
}

#[tauri::command]
pub fn refresh_audio_virtual_mic_devices(
    app: AppHandle,
    state: State<AppState>,
) -> CommandResult<AudioVirtualMicState> {
    Ok(emit_virtual_mic(
        &app,
        state.audio_studio.refresh_virtual_mic_devices()?,
    ))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyOverviewItem {
    pub action: String,
    pub shortcut: Option<String>,
    pub enabled: bool,
    pub conflict: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSettingsOverview {
    pub settings: AudioStudioSettings,
    pub storage_folder: String,
    pub hotkeys: Vec<HotkeyOverviewItem>,
    pub compact_soundboard_open: bool,
}

#[tauri::command]
pub fn get_audio_settings_overview(
    app: AppHandle,
    state: State<AppState>,
) -> CommandResult<AudioSettingsOverview> {
    let settings = state.audio_studio.load_settings()?;
    let board = state.audio_studio.library().soundboard_settings()?;
    let switcher = state.audio_switcher.load_settings().ok();
    let mut hotkeys = vec![HotkeyOverviewItem {
        action: "Audio Switcher toggle".into(),
        shortcut: switcher.as_ref().map(|value| value.global_shortcut.clone()),
        enabled: switcher
            .as_ref()
            .map(|value| value.shortcut_enabled)
            .unwrap_or(false),
        conflict: None,
    }];
    hotkeys.push(HotkeyOverviewItem {
        action: "Save Instant Replay".into(),
        shortcut: Some(settings.save_replay_hotkey.clone()),
        enabled: settings.save_replay_hotkey_enabled,
        conflict: state.audio_studio.snapshot()?.shortcut_error,
    });
    hotkeys.push(HotkeyOverviewItem {
        action: "Soundboard Stop All".into(),
        shortcut: board.stop_all_hotkey.clone(),
        enabled: board.stop_all_hotkey.is_some(),
        conflict: state
            .audio_studio
            .soundboard_state(None)
            .ok()
            .and_then(|board| board.stop_all_hotkey_error),
    });
    if let Ok(buttons) = state.audio_studio.library().list_soundboard_buttons(None) {
        let errors = state.audio_studio.soundboard_state(None).ok();
        for button in buttons {
            let conflict = errors.as_ref().and_then(|board| {
                board
                    .buttons
                    .iter()
                    .find(|entry| entry.id == button.id)
                    .and_then(|entry| entry.hotkey_error.clone())
            });
            hotkeys.push(HotkeyOverviewItem {
                action: format!("Soundboard: {}", button.name),
                shortcut: button.hotkey,
                enabled: true,
                conflict,
            });
        }
    }
    Ok(AudioSettingsOverview {
        settings,
        storage_folder: state.audio_studio.paths().root.display().to_string(),
        hotkeys,
        compact_soundboard_open: compact::compact_is_open(&app),
    })
}

#[tauri::command]
pub fn open_audio_studio_folder(state: State<AppState>) -> CommandResult<()> {
    let path = state.audio_studio.paths().root.clone();
    std::fs::create_dir_all(&path).ok();
    std::process::Command::new("explorer")
        .arg(path)
        .spawn()
        .map_err(|err| CommandError::new(format!("could not open storage folder: {err}")))?;
    Ok(())
}

#[tauri::command]
pub async fn open_compact_soundboard(app: AppHandle) -> CommandResult<()> {
    compact::open_compact_soundboard(&app).map_err(CommandError::new)?;
    tray::refresh_tray(&app);
    Ok(())
}

#[tauri::command]
pub async fn close_compact_soundboard(app: AppHandle) -> CommandResult<()> {
    compact::close_compact_soundboard(&app);
    tray::refresh_tray(&app);
    Ok(())
}

pub fn apply_window_preferences(app: &AppHandle, settings: &AppSettings) {
    if let Some(window) = app.get_webview_window("main") {
        if settings.start_minimized {
            if settings.minimize_to_tray {
                let _ = window.hide();
            } else {
                let _ = window.minimize();
            }
        }
    }
}

pub fn apply_autostart(app: &AppHandle, enabled: bool) {
    use tauri_plugin_autostart::ManagerExt;

    let manager = app.autolaunch();
    let result = if enabled {
        manager.enable()
    } else {
        manager.disable()
    };
    if let Err(err) = result {
        tracing::warn!(
            error = %err,
            enabled,
            "failed to apply Windows startup registration"
        );
    }
}

use module_api::ModuleSettingsSchema;
use serde::Serialize;
use tauri::State;
use windows_utils_core::{
    AppSettings, Diagnostics, HealthStatus, HubEvent, ModuleInfo, ThemePreference,
};
use youtube_service::{parse_youtube_url, YoutubeUrl};

use crate::error::{CommandError, CommandResult};
use crate::state::AppState;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleCatalog {
    pub modules: Vec<ModuleInfo>,
    pub schemas: std::collections::HashMap<String, ModuleSettingsSchema>,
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
    state: State<AppState>,
    settings: AppSettings,
) -> CommandResult<AppSettings> {
    state.db.save_app_settings(&settings)?;
    state.event_bus.publish(HubEvent::SettingsChanged);
    state.event_bus.publish(HubEvent::ThemeChanged {
        theme: settings.theme,
    });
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

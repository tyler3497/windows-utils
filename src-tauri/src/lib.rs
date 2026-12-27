mod commands;
mod error;
mod state;

use std::sync::Arc;

use audio_service::MockAudioService;
use audio_switcher::AudioSwitcherModule;
use module_api::{ModuleContext, ModuleManager};
use tauri::Manager;
use tracing::info;
use windows_utils_core::{init_logging, Database, EventBus, SETTINGS_DB_FILE};
use youtube_player::YoutubePlayerModule;
use youtube_service::MockProcessAudioRouter;

use crate::state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_logging();

    tauri::Builder::default()
        .setup(|app| {
            let app_data = app.path().app_data_dir().map_err(|err| {
                std::io::Error::other(format!("failed to resolve app data dir: {err}"))
            })?;
            std::fs::create_dir_all(&app_data)?;
            let db_path = app_data.join(SETTINGS_DB_FILE);

            info!(path = %db_path.display(), "opening settings database");
            let db = Arc::new(Database::open(&db_path)?);
            let event_bus = EventBus::new();
            let module_ctx = ModuleContext::new(event_bus.clone(), db.clone());

            // Phase 1 wires mock backends. Real Core Audio and process routing
            // land in Phase 2 and Phase 3.
            let audio = Arc::new(MockAudioService::default());
            let router = Arc::new(MockProcessAudioRouter::new());

            let mut manager = ModuleManager::new();
            manager.register(Box::new(AudioSwitcherModule::new(audio)))?;
            manager.register(Box::new(YoutubePlayerModule::new(router)))?;
            manager.init_all(&module_ctx);

            app.manage(AppState::new(
                db, db_path, event_bus, manager, module_ctx, "mock", "mock",
            ));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_modules,
            commands::get_module_catalog,
            commands::get_settings,
            commands::update_settings,
            commands::get_theme,
            commands::set_theme,
            commands::get_module_settings,
            commands::set_module_settings,
            commands::health,
            commands::diagnostics,
            commands::validate_youtube_url,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Windows Utils")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                if let Some(state) = app.try_state::<AppState>() {
                    state.modules.lock().shutdown_all(&state.module_ctx);
                }
            }
        });
}

mod commands;
mod error;
mod shortcut;
mod state;
mod tray;
mod updater;

use std::sync::Arc;

use audio_service::{create_audio_service, AudioEvent, MockAudioService};
use audio_switcher::{AudioSwitcherController, AudioSwitcherModule};
use discord_profiles::{DiscordProfilesController, DiscordProfilesModule};
use module_api::{ModuleContext, ModuleManager};
use tauri::{Emitter, Manager, WindowEvent};
use tauri_plugin_global_shortcut::Builder as GlobalShortcutBuilder;
use tracing::{error, info, warn};
use windows_utils_core::{init_logging, Database, EventBus, HubEvent, SETTINGS_DB_FILE};
use youtube_player::{YoutubePlayerController, YoutubePlayerModule};
use youtube_service::create_process_audio_router;

use crate::state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    init_logging();

    let app = tauri::Builder::default()
        .plugin(
            GlobalShortcutBuilder::new()
                .with_handler(|app, shortcut, event| {
                    shortcut::handle_shortcut(app, shortcut, event.state);
                })
                .build(),
        )
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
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

            let (audio, audio_backend) = match create_audio_service() {
                Ok(created) => created,
                Err(err) => {
                    error!(error = %err, "Windows Core Audio backend failed to start; using mock devices");
                    (
                        Arc::new(MockAudioService::default()) as Arc<dyn audio_service::AudioService>,
                        "mock-fallback",
                    )
                }
            };
            let (router, youtube_router_backend) = match create_process_audio_router() {
                Ok(created) => created,
                Err(err) => {
                    error!(error = %err, "YouTube process audio router failed to start");
                    return Err(std::io::Error::other(format!(
                        "failed to create YouTube audio router: {err}"
                    ))
                    .into());
                }
            };

            let mut manager = ModuleManager::new();
            manager.register(Box::new(AudioSwitcherModule::new(audio.clone())))?;
            manager.register(Box::new(YoutubePlayerModule::new(router.clone())))?;
            manager.register(Box::new(DiscordProfilesModule::new()))?;
            manager.init_all(&module_ctx);

            let audio_switcher = Arc::new(AudioSwitcherController::new(
                audio.clone(),
                db.clone(),
                event_bus.clone(),
            ));
            let youtube_player = Arc::new(YoutubePlayerController::new(
                audio.clone(),
                router.clone(),
                db.clone(),
                event_bus.clone(),
            ));
            if let Err(err) = youtube_player.restore_on_startup() {
                warn!(error = %err, "failed to restore YouTube player output on startup");
            }

            let discord_profiles = Arc::new(DiscordProfilesController::new(
                DiscordProfilesController::platform_service(),
                db.clone(),
                event_bus.clone(),
            ));
            discord_profiles.apply_hotkeys_from_settings();

            let settings = match db.load_app_settings() {
                Ok(settings) => settings,
                Err(err) => {
                    warn!(error = %err, "failed to load app settings; using defaults");
                    windows_utils_core::AppSettings::default()
                }
            };
            app.manage(AppState::new(
                db,
                db_path,
                event_bus.clone(),
                manager,
                module_ctx,
                audio_backend,
                youtube_router_backend,
                audio.clone(),
                audio_switcher.clone(),
                youtube_player.clone(),
                discord_profiles.clone(),
            ));

            tray::setup_tray(app.handle())?;
            if let Ok(switcher_settings) = audio_switcher.load_settings() {
                shortcut::apply_from_settings(app.handle(), &switcher_settings);
            }
            commands::apply_window_preferences(app.handle(), &settings);
            commands::apply_autostart(app.handle(), settings.launch_at_startup);
            updater::spawn_startup_update_check(app.handle().clone());

            spawn_audio_event_forwarder(
                app.handle().clone(),
                audio,
                audio_switcher,
                youtube_player.clone(),
                event_bus,
            );
            spawn_youtube_binding_refresh(youtube_player);
            spawn_discord_hotkey_forwarder(app.handle().clone(), discord_profiles);
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            let Some(state) = window.app_handle().try_state::<AppState>() else {
                return;
            };
            let settings = match state.db.load_app_settings() {
                Ok(settings) => settings,
                Err(err) => {
                    warn!(error = %err, "failed to load window preferences");
                    windows_utils_core::AppSettings::default()
                }
            };
            match event {
                WindowEvent::CloseRequested { api, .. } if settings.minimize_to_tray => {
                    api.prevent_close();
                    let _ = window.hide();
                }
                WindowEvent::Resized(_)
                    if settings.minimize_to_tray && window.is_minimized().unwrap_or(false) =>
                {
                    let _ = window.hide();
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_modules,
            commands::get_module_catalog,
            commands::get_settings,
            commands::update_settings,
            commands::toggle_favorite_module,
            commands::record_recent_module,
            commands::get_theme,
            commands::set_theme,
            commands::get_module_settings,
            commands::set_module_settings,
            commands::health,
            commands::diagnostics,
            commands::validate_youtube_url,
            commands::list_audio_devices,
            commands::get_audio_switcher_state,
            commands::toggle_audio_output,
            commands::select_audio_device,
            commands::get_youtube_player_state,
            commands::select_youtube_output_device,
            commands::set_youtube_volume,
            commands::refresh_youtube_audio_routing,
            commands::clear_youtube_fallback_notice,
            commands::check_for_updates,
            commands::install_update,
            commands::get_update_status,
            commands::get_discord_profiles_state,
            commands::test_discord_detection,
            commands::inspect_discord_accessibility,
            commands::test_discord_background_interaction,
            commands::switch_discord_profile,
            commands::probe_discord_rpc,
            commands::get_discord_profile_logs,
        ])
        .build(tauri::generate_context!())
        .map_err(|err| {
            error!(error = %err, "failed to build Windows Utils");
            err
        })?;

    app.run(|app, event| {
        if let tauri::RunEvent::Exit = event {
            shutdown_hub(app);
        }
    });
    Ok(())
}

fn shutdown_hub(app: &tauri::AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        if let Err(err) = state.youtube_player.shutdown() {
            warn!(error = %err, "failed to clear YouTube audio routing on exit");
        }
        state.discord_profiles.shutdown();
        state.audio.shutdown();
        state.modules.lock().shutdown_all(&state.module_ctx);
        if let Err(err) = state.db.flush() {
            warn!(error = %err, "failed to flush settings database on exit");
        }
    }
    shortcut::unregister_all(app);
    tray::remove_tray(app);
    info!("hub shutdown complete");
}

fn spawn_audio_event_forwarder(
    app: tauri::AppHandle,
    audio: Arc<dyn audio_service::AudioService>,
    audio_switcher: Arc<AudioSwitcherController>,
    youtube_player: Arc<YoutubePlayerController>,
    event_bus: EventBus,
) {
    tauri::async_runtime::spawn(async move {
        let mut rx = audio.subscribe_changes();
        loop {
            match rx.recv().await {
                Ok(event) => {
                    match &event {
                        AudioEvent::DevicesChanged => {
                            event_bus.publish(HubEvent::AudioDevicesChanged);
                        }
                        AudioEvent::DefaultDeviceChanged { device_id } => {
                            event_bus.publish(HubEvent::AudioDefaultDeviceChanged {
                                device_id: device_id.as_str().to_string(),
                            });
                        }
                    }
                    match audio_switcher.handle_device_change() {
                        Ok(snapshot) => {
                            let _ = app.emit("audio-switcher://changed", snapshot);
                        }
                        Err(err) => {
                            warn!(error = %err, "failed to refresh audio switcher after device change");
                        }
                    }
                    match youtube_player.handle_device_change() {
                        Ok(snapshot) => {
                            let _ = app.emit("youtube-player://changed", snapshot);
                        }
                        Err(err) => {
                            warn!(error = %err, "failed to refresh YouTube player after device change");
                        }
                    }
                    tray::refresh_tray(&app);
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    warn!(skipped, "audio event subscriber lagged");
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

fn spawn_discord_hotkey_forwarder(
    app: tauri::AppHandle,
    discord_profiles: Arc<DiscordProfilesController>,
) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_millis(50));
        loop {
            interval.tick().await;
            while let Some(slot) = discord_profiles.poll_hotkeys() {
                match discord_profiles.handle_hotkey(slot) {
                    Ok(snapshot) => {
                        let _ = app.emit("discord-profiles://changed", snapshot);
                    }
                    Err(err) => {
                        warn!(error = %err, "discord profile hotkey pipeline failed");
                        if let Ok(snapshot) = discord_profiles.snapshot() {
                            let _ = app.emit("discord-profiles://changed", snapshot);
                        }
                    }
                }
            }
        }
    });
}

fn spawn_youtube_binding_refresh(youtube_player: Arc<YoutubePlayerController>) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(2));
        loop {
            interval.tick().await;
            if youtube_player.is_shutdown() {
                break;
            }
            if let Err(err) = youtube_player.refresh_process_bindings() {
                warn!(error = %err, "failed to refresh YouTube process audio bindings");
            }
        }
    });
}

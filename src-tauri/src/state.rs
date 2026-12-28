use std::path::PathBuf;
use std::sync::Arc;

use audio_service::AudioService;
use audio_switcher::AudioSwitcherController;
use discord_profiles::DiscordProfilesController;
use module_api::{ModuleContext, ModuleManager};
use parking_lot::Mutex;
use windows_utils_core::{Database, EventBus};
use youtube_player::YoutubePlayerController;

use crate::updater::UpdateCheckResult;

pub struct AppState {
    pub db: Arc<Database>,
    pub db_path: PathBuf,
    pub event_bus: EventBus,
    pub modules: Mutex<ModuleManager>,
    pub module_ctx: ModuleContext,
    pub started_at: String,
    pub audio_backend: String,
    pub youtube_router_backend: String,
    pub audio: Arc<dyn AudioService>,
    pub audio_switcher: Arc<AudioSwitcherController>,
    pub youtube_player: Arc<YoutubePlayerController>,
    pub discord_profiles: Arc<DiscordProfilesController>,
    pub shortcut_status: Mutex<ShortcutStatus>,
    pub pending_update: Mutex<Option<tauri_plugin_updater::Update>>,
    pub last_update_check: Mutex<Option<UpdateCheckResult>>,
}

#[derive(Debug, Clone, Default)]
pub struct ShortcutStatus {
    pub registered: bool,
    pub error: Option<String>,
}

impl AppState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        db: Arc<Database>,
        db_path: PathBuf,
        event_bus: EventBus,
        modules: ModuleManager,
        module_ctx: ModuleContext,
        audio_backend: impl Into<String>,
        youtube_router_backend: impl Into<String>,
        audio: Arc<dyn AudioService>,
        audio_switcher: Arc<AudioSwitcherController>,
        youtube_player: Arc<YoutubePlayerController>,
        discord_profiles: Arc<DiscordProfilesController>,
    ) -> Self {
        Self {
            db,
            db_path,
            event_bus,
            modules: Mutex::new(modules),
            module_ctx,
            started_at: chrono::Utc::now().to_rfc3339(),
            audio_backend: audio_backend.into(),
            youtube_router_backend: youtube_router_backend.into(),
            audio,
            audio_switcher,
            youtube_player,
            discord_profiles,
            shortcut_status: Mutex::new(ShortcutStatus::default()),
            pending_update: Mutex::new(None),
            last_update_check: Mutex::new(None),
        }
    }
}

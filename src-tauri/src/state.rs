use std::path::PathBuf;
use std::sync::Arc;

use module_api::{ModuleContext, ModuleManager};
use parking_lot::Mutex;
use windows_utils_core::{Database, EventBus};

pub struct AppState {
    pub db: Arc<Database>,
    pub db_path: PathBuf,
    pub event_bus: EventBus,
    pub modules: Mutex<ModuleManager>,
    pub module_ctx: ModuleContext,
    pub started_at: String,
    pub audio_backend: String,
    pub youtube_router_backend: String,
}

impl AppState {
    pub fn new(
        db: Arc<Database>,
        db_path: PathBuf,
        event_bus: EventBus,
        modules: ModuleManager,
        module_ctx: ModuleContext,
        audio_backend: impl Into<String>,
        youtube_router_backend: impl Into<String>,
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
        }
    }
}

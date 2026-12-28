//! Enumerate audio-producing applications grouped by root process.

use crate::error::EngineResult;
use crate::types::AudioApp;

pub trait SessionCatalog: Send + Sync {
    fn list_apps(&self) -> EngineResult<Vec<AudioApp>>;
}

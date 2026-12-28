use serde::Serialize;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub message: String,
}

impl CommandError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<windows_utils_core::CoreError> for CommandError {
    fn from(value: windows_utils_core::CoreError) -> Self {
        Self::new(value.to_string())
    }
}

impl From<module_api::ModuleError> for CommandError {
    fn from(value: module_api::ModuleError) -> Self {
        Self::new(value.to_string())
    }
}

impl From<youtube_service::YoutubeUrlError> for CommandError {
    fn from(value: youtube_service::YoutubeUrlError) -> Self {
        Self::new(value.to_string())
    }
}

impl From<audio_service::AudioError> for CommandError {
    fn from(value: audio_service::AudioError) -> Self {
        Self::new(value.to_string())
    }
}

impl From<audio_switcher::SwitcherError> for CommandError {
    fn from(value: audio_switcher::SwitcherError) -> Self {
        Self::new(value.to_string())
    }
}

impl From<youtube_player::PlayerError> for CommandError {
    fn from(value: youtube_player::PlayerError) -> Self {
        Self::new(value.to_string())
    }
}

impl From<youtube_service::RouterError> for CommandError {
    fn from(value: youtube_service::RouterError) -> Self {
        Self::new(value.to_string())
    }
}

impl From<audio_studio::StudioError> for CommandError {
    fn from(value: audio_studio::StudioError) -> Self {
        Self::new(value.to_string())
    }
}

impl From<audio_engine::EngineError> for CommandError {
    fn from(value: audio_engine::EngineError) -> Self {
        Self::new(value.to_string())
    }
}

pub type CommandResult<T> = Result<T, CommandError>;

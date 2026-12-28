use thiserror::Error;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("{0}")]
    Message(String),
    #[error("audio capture is not supported on this platform")]
    UnsupportedPlatform,
    #[error("application loopback capture requires Windows 10 build 20348 or later")]
    ProcessLoopbackUnsupported,
    #[error("capture source is not available: {0}")]
    SourceUnavailable(String),
    #[error("the selected process is no longer running")]
    ProcessExited,
    #[error("the selected audio device disconnected")]
    DeviceDisconnected,
    #[error("audio playback is not supported on this platform")]
    PlaybackUnsupported,
    #[error("no preview audio is loaded")]
    NothingLoaded,
    #[error("buffer duration must be between {min} and {max} seconds")]
    InvalidDuration { min: u32, max: u32 },
}

pub type EngineResult<T> = Result<T, EngineError>;

impl EngineError {
    pub fn backend(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }
}

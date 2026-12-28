use thiserror::Error;

/// Errors returned by Discord profile service operations.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum DiscordServiceError {
    #[error("{0}")]
    Message(String),
    #[error("Discord is not running")]
    DiscordNotRunning,
    #[error("automation backend '{backend}' is unavailable: {reason}")]
    BackendUnavailable { backend: String, reason: String },
    #[error("Input Profile switching is not supported by backend '{backend}': {reason}")]
    SwitchingUnsupported { backend: String, reason: String },
    #[error("focus or foreground window changed during automation; operation aborted")]
    FocusChanged,
    #[error("profile verification failed: {0}")]
    VerificationFailed(String),
}

pub type DiscordServiceResult<T> = Result<T, DiscordServiceError>;

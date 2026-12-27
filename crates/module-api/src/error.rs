use thiserror::Error;

#[derive(Debug, Error)]
pub enum ModuleError {
    #[error("module '{id}' is already registered")]
    DuplicateId { id: String },

    #[error("module '{id}' failed to initialize: {message}")]
    InitFailed { id: String, message: String },

    #[error("module '{id}' panicked during {stage}")]
    Panic { id: String, stage: &'static str },

    #[error("module '{id}' is not registered")]
    NotFound { id: String },

    #[error("{0}")]
    Message(String),
}

pub type ModuleResult<T> = Result<T, ModuleError>;

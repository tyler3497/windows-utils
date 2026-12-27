use thiserror::Error;

/// Shared error type for core services.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("invalid setting: {0}")]
    InvalidSetting(String),

    #[error("migration failed at version {version}: {message}")]
    Migration { version: u32, message: String },

    #[error("{0}")]
    Message(String),
}

pub type CoreResult<T> = Result<T, CoreError>;

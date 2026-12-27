use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum RouterError {
    #[error("process {0} was not found")]
    ProcessNotFound(u32),

    #[error("audio device not found: {0}")]
    DeviceNotFound(String),

    #[error("routing backend error: {0}")]
    Backend(String),
}

pub type RouterResult<T> = Result<T, RouterError>;

/// Route a process tree to a specific playback device without changing the
/// system-wide default. Phase 3 will bind this to Windows Core Audio.
pub trait ProcessAudioRouter: Send + Sync {
    fn set_process_output_device(&self, pid: u32, device_id: &str) -> RouterResult<()>;
    fn clear_process_routing(&self, pid: u32) -> RouterResult<()>;
    fn routed_device(&self, pid: u32) -> RouterResult<Option<String>>;
}

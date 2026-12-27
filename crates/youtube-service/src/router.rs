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
/// system-wide default.
pub trait ProcessAudioRouter: Send + Sync {
    fn set_process_output_device(&self, pid: u32, device_id: &str) -> RouterResult<()>;
    fn clear_process_routing(&self, pid: u32) -> RouterResult<()>;
    fn routed_device(&self, pid: u32) -> RouterResult<Option<String>>;
}

/// Apply `device_id` to every pid, collecting the first error.
pub fn route_processes(
    router: &dyn ProcessAudioRouter,
    pids: &[u32],
    device_id: &str,
) -> RouterResult<()> {
    let mut first_error = None;
    let mut routed_any = false;
    for pid in pids {
        match router.set_process_output_device(*pid, device_id) {
            Ok(()) => routed_any = true,
            Err(err) => {
                if first_error.is_none() {
                    first_error = Some(err);
                }
            }
        }
    }
    if routed_any {
        Ok(())
    } else if let Some(err) = first_error {
        Err(err)
    } else {
        Ok(())
    }
}

/// Clear persisted routing for every pid. Missing processes are ignored.
pub fn clear_processes(router: &dyn ProcessAudioRouter, pids: &[u32]) -> RouterResult<()> {
    for pid in pids {
        match router.clear_process_routing(*pid) {
            Ok(()) | Err(RouterError::ProcessNotFound(_)) => {}
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

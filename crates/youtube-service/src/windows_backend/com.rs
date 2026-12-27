//! COM / WinRT initialization for per-process audio routing.

use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

use crate::router::{RouterError, RouterResult};

/// RAII guard that initializes COM and WinRT for the current thread.
pub struct ComGuard {
    should_uninitialize_com: bool,
}

impl ComGuard {
    pub fn new() -> RouterResult<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let should_uninitialize_com = if hr == S_OK {
            true
        } else if hr == S_FALSE || hr == RPC_E_CHANGED_MODE || hr.is_ok() {
            // COM was already initialized on this thread. Do not tear down an
            // apartment we did not create.
            false
        } else {
            return Err(RouterError::Backend(format!(
                "CoInitializeEx failed: {hr:?}"
            )));
        };

        // RoInitialize fails with RPC_E_CHANGED_MODE or S_FALSE when the
        // apartment is already initialized. Both are acceptable.
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };

        Ok(Self {
            should_uninitialize_com,
        })
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninitialize_com {
            unsafe { CoUninitialize() };
        }
    }
}

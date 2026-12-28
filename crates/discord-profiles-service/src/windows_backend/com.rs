//! COM initialization for UI Automation.

use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

use crate::error::{DiscordServiceError, DiscordServiceResult};

/// RAII guard that initializes COM as STA for UI Automation.
pub struct ComGuard {
    should_uninitialize: bool,
}

impl ComGuard {
    pub fn new() -> DiscordServiceResult<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let should_uninitialize = if hr == S_OK {
            true
        } else if hr == S_FALSE || hr == RPC_E_CHANGED_MODE || hr.is_ok() {
            false
        } else {
            return Err(DiscordServiceError::Message(format!(
                "CoInitializeEx failed: {hr:?}"
            )));
        };
        Ok(Self {
            should_uninitialize,
        })
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninitialize {
            unsafe { CoUninitialize() };
        }
    }
}

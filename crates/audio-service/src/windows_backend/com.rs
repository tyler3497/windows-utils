//! Per-thread COM initialization for Core Audio calls.
//!
//! Core Audio objects are apartment-sensitive. Each calling thread initializes
//! COM as multithreaded if it has not already done so, and uninitializes only
//! when this guard performed the initialization.

use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};

use crate::types::{AudioError, AudioResult};

/// RAII guard that initializes COM for the current thread.
pub struct ComGuard {
    should_uninitialize: bool,
}

impl ComGuard {
    pub fn new() -> AudioResult<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr == S_OK {
            return Ok(Self {
                should_uninitialize: true,
            });
        }
        if hr == S_FALSE || hr == RPC_E_CHANGED_MODE {
            // S_FALSE: COM is already initialized on this thread.
            // RPC_E_CHANGED_MODE: the thread is already STA. Core Audio still
            // works; we must not uninitialize someone else's apartment.
            return Ok(Self {
                should_uninitialize: false,
            });
        }
        if hr.is_ok() {
            return Ok(Self {
                should_uninitialize: false,
            });
        }
        Err(AudioError::Backend(format!(
            "CoInitializeEx failed: {hr:?}"
        )))
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninitialize {
            unsafe { CoUninitialize() };
        }
    }
}

pub fn create_enumerator() -> AudioResult<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .map_err(|err| AudioError::Backend(format!("failed to create IMMDeviceEnumerator: {err}")))
}

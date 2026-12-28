//! Per-thread COM initialization for WASAPI capture.

use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};

use crate::error::{EngineError, EngineResult};

pub struct ComGuard {
    should_uninitialize: bool,
}

impl ComGuard {
    pub fn new() -> EngineResult<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr == S_OK {
            return Ok(Self {
                should_uninitialize: true,
            });
        }
        if hr == S_FALSE || hr == RPC_E_CHANGED_MODE || hr.is_ok() {
            return Ok(Self {
                should_uninitialize: false,
            });
        }
        Err(EngineError::backend(format!(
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

pub fn create_enumerator() -> EngineResult<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .map_err(|err| EngineError::backend(format!("failed to create IMMDeviceEnumerator: {err}")))
}

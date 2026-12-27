//! Windows `ProcessAudioRouter` backed by `IAudioPolicyConfigFactory`.

mod com;
mod policy_config;
mod processes;

use std::collections::HashMap;

use parking_lot::Mutex;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

use crate::router::{ProcessAudioRouter, RouterError, RouterResult};

use self::policy_config::AudioPolicyConfigFactory;

pub use self::policy_config::{
    probe_factory_iid, IID_AUDIO_POLICY_CONFIG_1709, IID_AUDIO_POLICY_CONFIG_21H2,
    IID_AUDIO_POLICY_CONFIG_DOWNLEVEL,
};
pub use self::processes::discover_player_audio_pids;

/// Real Windows per-process playback router.
pub struct WindowsProcessAudioRouter {
    factory: AudioPolicyConfigFactory,
    routes: Mutex<HashMap<u32, String>>,
}

impl WindowsProcessAudioRouter {
    pub fn new() -> RouterResult<Self> {
        Ok(Self {
            factory: AudioPolicyConfigFactory::new()?,
            routes: Mutex::new(HashMap::new()),
        })
    }

    pub fn factory_iid(&self) -> windows::core::GUID {
        self.factory.iid
    }
}

impl ProcessAudioRouter for WindowsProcessAudioRouter {
    fn set_process_output_device(&self, pid: u32, device_id: &str) -> RouterResult<()> {
        ensure_process_exists(pid)?;
        if device_id.trim().is_empty() {
            return Err(RouterError::DeviceNotFound(device_id.to_string()));
        }
        if self.routes.lock().get(&pid).map(String::as_str) == Some(device_id) {
            return Ok(());
        }
        match self.factory.set_persisted_endpoint(pid, device_id) {
            Ok(()) => {
                self.routes.lock().insert(pid, device_id.to_string());
                Ok(())
            }
            Err(err) => {
                // Persisted routing can return E_INVALIDARG before the process
                // opens an audio session. Leave the PID uncached so a later
                // refresh can retry once WebView2 starts playback.
                tracing::warn!(pid, device_id, error = %err, "persisted endpoint set failed");
                Err(err)
            }
        }
    }

    fn clear_process_routing(&self, pid: u32) -> RouterResult<()> {
        self.routes.lock().remove(&pid);
        if !process_exists(pid) {
            return Ok(());
        }
        self.factory.clear_persisted_endpoint(pid)
    }

    fn routed_device(&self, pid: u32) -> RouterResult<Option<String>> {
        if process_exists(pid) {
            if let Ok(Some(device)) = self.factory.get_persisted_endpoint(pid) {
                self.routes.lock().insert(pid, device.clone());
                return Ok(Some(device));
            }
        }
        Ok(self.routes.lock().get(&pid).cloned())
    }
}

fn ensure_process_exists(pid: u32) -> RouterResult<()> {
    if pid == 0 || !process_exists(pid) {
        Err(RouterError::ProcessNotFound(pid))
    } else {
        Ok(())
    }
}

fn process_exists(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(handle) => {
                let _ = CloseHandle(handle);
                true
            }
            Err(_) => false,
        }
    }
}

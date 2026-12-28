//! `IMMNotificationClient` monitor for connect/disconnect and default-device changes.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use parking_lot::Mutex;
use tracing::{error, info, warn};
use windows::core::{implement, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, EDataFlow, ERole, IMMNotificationClient,
    IMMNotificationClient_Impl, DEVICE_STATE,
};

use crate::types::DeviceChange;

use super::com::{create_enumerator, ComGuard};

pub struct NotificationMonitor {
    stop: mpsc::Sender<()>,
    join: Option<JoinHandle<()>>,
    pending: Arc<Mutex<Vec<DeviceChange>>>,
    default_changed: Arc<AtomicBool>,
}

impl NotificationMonitor {
    pub fn start() -> crate::EngineResult<Self> {
        let pending = Arc::new(Mutex::new(Vec::new()));
        let default_changed = Arc::new(AtomicBool::new(false));
        let (stop, stop_rx) = mpsc::channel();
        let thread_pending = Arc::clone(&pending);
        let thread_default = Arc::clone(&default_changed);
        let join = thread::Builder::new()
            .name("audio-engine-monitor".into())
            .spawn(move || {
                if let Err(err) = run_monitor(thread_pending, thread_default, stop_rx) {
                    error!(error = %err, "audio engine device monitor exited with an error");
                }
            })
            .map_err(|err| {
                crate::EngineError::backend(format!("failed to start device monitor: {err}"))
            })?;
        Ok(Self {
            stop,
            join: Some(join),
            pending,
            default_changed,
        })
    }

    pub fn take_default_changed(&self) -> bool {
        self.default_changed.swap(false, Ordering::AcqRel)
    }

    pub fn drain(&self) -> Vec<DeviceChange> {
        std::mem::take(&mut *self.pending.lock())
    }

    pub fn shutdown(&mut self) {
        let _ = self.stop.send(());
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for NotificationMonitor {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_monitor(
    pending: Arc<Mutex<Vec<DeviceChange>>>,
    default_changed: Arc<AtomicBool>,
    stop_rx: mpsc::Receiver<()>,
) -> crate::EngineResult<()> {
    let _com = ComGuard::new()?;
    let enumerator = create_enumerator()?;
    let client: IMMNotificationClient = DeviceNotificationClient {
        pending,
        default_changed,
    }
    .into();
    unsafe { enumerator.RegisterEndpointNotificationCallback(&client) }.map_err(|err| {
        crate::EngineError::backend(format!(
            "RegisterEndpointNotificationCallback failed: {err}"
        ))
    })?;
    info!("registered IMMNotificationClient for capture device changes");

    loop {
        match stop_rx.recv_timeout(Duration::from_millis(250)) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }

    if let Err(err) = unsafe { enumerator.UnregisterEndpointNotificationCallback(&client) } {
        warn!(error = %err, "UnregisterEndpointNotificationCallback failed");
    }
    drop(client);
    drop(enumerator);
    Ok(())
}

#[implement(IMMNotificationClient)]
struct DeviceNotificationClient {
    pending: Arc<Mutex<Vec<DeviceChange>>>,
    default_changed: Arc<AtomicBool>,
}

impl DeviceNotificationClient {
    fn push(&self, change: DeviceChange) {
        self.pending.lock().push(change);
    }
}

impl IMMNotificationClient_Impl for DeviceNotificationClient_Impl {
    fn OnDeviceStateChanged(
        &self,
        _pwstrdeviceid: &PCWSTR,
        _dwnewstate: DEVICE_STATE,
    ) -> windows::core::Result<()> {
        self.push(DeviceChange::DevicesChanged);
        Ok(())
    }

    fn OnDeviceAdded(&self, _pwstrdeviceid: &PCWSTR) -> windows::core::Result<()> {
        self.push(DeviceChange::DevicesChanged);
        Ok(())
    }

    fn OnDeviceRemoved(&self, _pwstrdeviceid: &PCWSTR) -> windows::core::Result<()> {
        self.push(DeviceChange::DevicesChanged);
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        pwstrdefaultdeviceid: &PCWSTR,
    ) -> windows::core::Result<()> {
        if role == eConsole {
            let device_id = pcwstr_to_string(pwstrdefaultdeviceid);
            if flow == eRender {
                self.default_changed.store(true, Ordering::Release);
                self.push(DeviceChange::DefaultRenderChanged { device_id });
            } else if flow == eCapture {
                self.push(DeviceChange::DefaultCaptureChanged { device_id });
            }
        }
        self.push(DeviceChange::DevicesChanged);
        Ok(())
    }

    fn OnPropertyValueChanged(
        &self,
        _pwstrdeviceid: &PCWSTR,
        _key: &PROPERTYKEY,
    ) -> windows::core::Result<()> {
        self.push(DeviceChange::DevicesChanged);
        Ok(())
    }
}

fn pcwstr_to_string(value: &PCWSTR) -> Option<String> {
    if value.is_null() {
        return None;
    }
    unsafe { value.to_string().ok() }
}

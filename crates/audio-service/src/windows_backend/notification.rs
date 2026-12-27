//! Background `IMMNotificationClient` that watches the playback device graph.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tokio::sync::broadcast;
use tracing::{error, info, warn};
use windows::core::{implement, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    eConsole, eRender, ERole, IMMNotificationClient, IMMNotificationClient_Impl, DEVICE_STATE,
};

use crate::types::{AudioEvent, AudioResult, DeviceId};

use super::com::{create_enumerator, ComGuard};
use super::publish;

/// Owns the COM notification thread and stops it on drop/shutdown.
pub struct NotificationThread {
    stop: mpsc::Sender<()>,
    join: Option<JoinHandle<()>>,
}

impl NotificationThread {
    pub fn start(events: broadcast::Sender<AudioEvent>) -> AudioResult<Self> {
        let (stop, stop_rx) = mpsc::channel();
        let join = thread::Builder::new()
            .name("audio-device-monitor".into())
            .spawn(move || {
                if let Err(err) = run_monitor(events, stop_rx) {
                    error!(error = %err, "audio device monitor exited with an error");
                }
            })
            .map_err(|err| {
                crate::AudioError::Backend(format!("failed to start audio monitor thread: {err}"))
            })?;

        Ok(Self {
            stop,
            join: Some(join),
        })
    }

    pub fn shutdown(&mut self) {
        let _ = self.stop.send(());
        if let Some(join) = self.join.take() {
            if let Err(err) = join.join() {
                error!("audio device monitor thread panicked during shutdown: {err:?}");
            }
        }
    }
}

impl Drop for NotificationThread {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_monitor(
    events: broadcast::Sender<AudioEvent>,
    stop_rx: mpsc::Receiver<()>,
) -> AudioResult<()> {
    let _com = ComGuard::new()?;
    let enumerator = create_enumerator()?;
    let client: IMMNotificationClient = DeviceNotificationClient { events }.into();

    unsafe { enumerator.RegisterEndpointNotificationCallback(&client) }.map_err(|err| {
        crate::AudioError::Backend(format!(
            "RegisterEndpointNotificationCallback failed: {err}"
        ))
    })?;
    info!("registered IMMNotificationClient for playback device changes");

    loop {
        match stop_rx.recv_timeout(Duration::from_millis(250)) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }

    if let Err(err) = unsafe { enumerator.UnregisterEndpointNotificationCallback(&client) } {
        warn!(error = %err, "UnregisterEndpointNotificationCallback failed");
    }
    // Keep COM objects alive until after unregister.
    drop(client);
    drop(enumerator);
    Ok(())
}

#[implement(IMMNotificationClient)]
struct DeviceNotificationClient {
    events: broadcast::Sender<AudioEvent>,
}

impl DeviceNotificationClient {
    fn emit_devices_changed(&self) {
        publish(&self.events, AudioEvent::DevicesChanged);
    }
}

impl IMMNotificationClient_Impl for DeviceNotificationClient_Impl {
    fn OnDeviceStateChanged(
        &self,
        pwstrdeviceid: &PCWSTR,
        _dwnewstate: DEVICE_STATE,
    ) -> windows::core::Result<()> {
        let _ = pwstrdeviceid;
        self.emit_devices_changed();
        Ok(())
    }

    fn OnDeviceAdded(&self, pwstrdeviceid: &PCWSTR) -> windows::core::Result<()> {
        let _ = pwstrdeviceid;
        self.emit_devices_changed();
        Ok(())
    }

    fn OnDeviceRemoved(&self, pwstrdeviceid: &PCWSTR) -> windows::core::Result<()> {
        let _ = pwstrdeviceid;
        self.emit_devices_changed();
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: windows::Win32::Media::Audio::EDataFlow,
        role: ERole,
        pwstrdefaultdeviceid: &PCWSTR,
    ) -> windows::core::Result<()> {
        if flow == eRender && role == eConsole {
            if let Some(device_id) = pcwstr_to_string(pwstrdefaultdeviceid) {
                publish(
                    &self.events,
                    AudioEvent::DefaultDeviceChanged {
                        device_id: DeviceId::new(device_id),
                    },
                );
            }
        }
        self.emit_devices_changed();
        Ok(())
    }

    fn OnPropertyValueChanged(
        &self,
        pwstrdeviceid: &PCWSTR,
        _key: &PROPERTYKEY,
    ) -> windows::core::Result<()> {
        let _ = pwstrdeviceid;
        self.emit_devices_changed();
        Ok(())
    }
}

fn pcwstr_to_string(value: &PCWSTR) -> Option<String> {
    if value.is_null() {
        return None;
    }
    unsafe { value.to_string().ok() }
}

//! Windows Core Audio backend for [`crate::AudioService`].
//!
//! Enumeration and default-device reads use the documented MMDevice APIs.
//! Switching the default playback endpoint is isolated in [`policy_config`].
//! Device graph notifications run on a dedicated COM thread.

mod com;
mod notification;
mod policy_config;

use std::sync::Arc;

use parking_lot::Mutex;
use tokio::sync::broadcast;
use tracing::{debug, warn};
use windows::core::PWSTR;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    eConsole, eRender, IMMDevice, IMMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{CoTaskMemFree, STGM_READ};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;

use crate::types::{AudioDevice, AudioError, AudioEvent, AudioResult, DeviceId};
use crate::AudioService;

use self::com::{create_enumerator, ComGuard};
use self::notification::NotificationThread;
use self::policy_config::set_default_endpoint;

const EVENT_CAPACITY: usize = 32;

/// Real Windows playback-device service.
pub struct WindowsAudioService {
    events: broadcast::Sender<AudioEvent>,
    monitor: Mutex<Option<NotificationThread>>,
}

impl WindowsAudioService {
    pub fn new() -> AudioResult<Self> {
        let (events, _) = broadcast::channel(EVENT_CAPACITY);
        let monitor = NotificationThread::start(events.clone())?;
        Ok(Self {
            events,
            monitor: Mutex::new(Some(monitor)),
        })
    }

    fn with_enumerator<T>(
        &self,
        f: impl FnOnce(&IMMDeviceEnumerator) -> AudioResult<T>,
    ) -> AudioResult<T> {
        let _com = ComGuard::new()?;
        let enumerator = create_enumerator()?;
        f(&enumerator)
    }
}

impl Drop for WindowsAudioService {
    fn drop(&mut self) {
        self.stop_monitor();
    }
}

impl WindowsAudioService {
    fn stop_monitor(&self) {
        if let Some(mut monitor) = self.monitor.lock().take() {
            monitor.shutdown();
        }
    }
}

impl AudioService for WindowsAudioService {
    fn list_devices(&self) -> AudioResult<Vec<AudioDevice>> {
        self.with_enumerator(enumerate_render_devices)
    }

    fn default_playback_device(&self) -> AudioResult<AudioDevice> {
        self.with_enumerator(|enumerator| {
            let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }.map_err(
                |err| {
                    if err.code().0 as u32 == 0x80070490 {
                        AudioError::NoDefaultDevice
                    } else {
                        AudioError::Backend(format!("GetDefaultAudioEndpoint failed: {err}"))
                    }
                },
            )?;
            device_from_endpoint(&device, true)
        })
    }

    fn set_default_playback_device(&self, device_id: &DeviceId) -> AudioResult<()> {
        let devices = self.list_devices()?;
        let Some(device) = devices.iter().find(|device| device.id == *device_id) else {
            return Err(AudioError::NotFound(format!(
                "{} is not an active playback device. Reconnect it or choose another output.",
                device_id.as_str()
            )));
        };
        if !device.is_available {
            return Err(AudioError::Unavailable(format!(
                "{} ({}) is disconnected and cannot be selected.",
                device.name,
                device_id.as_str()
            )));
        }

        set_default_endpoint(device_id.as_str())?;

        let confirmed = self.default_playback_device()?;
        if confirmed.id != *device_id {
            return Err(AudioError::Backend(format!(
                "Windows reported '{}' as the default playback device after switching to {} ({}).",
                confirmed.name,
                device.name,
                device_id.as_str()
            )));
        }
        debug!(device_id = device_id.as_str(), name = %device.name, "switched default playback device");

        let _ = self.events.send(AudioEvent::DefaultDeviceChanged {
            device_id: device_id.clone(),
        });
        let _ = self.events.send(AudioEvent::DevicesChanged);
        Ok(())
    }

    fn subscribe_changes(&self) -> broadcast::Receiver<AudioEvent> {
        self.events.subscribe()
    }

    fn shutdown(&self) {
        self.stop_monitor();
    }
}

fn enumerate_render_devices(enumerator: &IMMDeviceEnumerator) -> AudioResult<Vec<AudioDevice>> {
    let default_id = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
        .ok()
        .and_then(|device| endpoint_id(&device).ok());

    let collection = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }
        .map_err(|err| AudioError::Backend(format!("EnumAudioEndpoints failed: {err}")))?;
    let count = unsafe { collection.GetCount() }
        .map_err(|err| AudioError::Backend(format!("GetCount failed: {err}")))?;

    let mut devices = Vec::with_capacity(count as usize);
    for index in 0..count {
        let endpoint = unsafe { collection.Item(index) }
            .map_err(|err| AudioError::Backend(format!("Item({index}) failed: {err}")))?;
        let id = endpoint_id(&endpoint)?;
        let is_default = default_id.as_ref() == Some(&id);
        match device_from_endpoint(&endpoint, is_default) {
            Ok(device) => devices.push(device),
            Err(err) => warn!(error = %err, "skipping playback device that could not be read"),
        }
    }
    Ok(devices)
}

fn device_from_endpoint(endpoint: &IMMDevice, is_default: bool) -> AudioResult<AudioDevice> {
    let id = endpoint_id(endpoint)?;
    let name = friendly_name(endpoint).unwrap_or_else(|_| id.as_str().to_string());
    Ok(AudioDevice {
        id,
        name,
        is_default,
        is_available: true,
    })
}

fn endpoint_id(endpoint: &IMMDevice) -> AudioResult<DeviceId> {
    let raw = unsafe { endpoint.GetId() }
        .map_err(|err| AudioError::Backend(format!("IMMDevice::GetId failed: {err}")))?;
    let id = pwstr_to_string(raw)?;
    Ok(DeviceId::new(id))
}

fn friendly_name(endpoint: &IMMDevice) -> AudioResult<String> {
    let store: IPropertyStore = unsafe { endpoint.OpenPropertyStore(STGM_READ) }
        .map_err(|err| AudioError::Backend(format!("OpenPropertyStore failed: {err}")))?;
    let value = unsafe { store.GetValue(&PKEY_Device_FriendlyName) }
        .map_err(|err| AudioError::Backend(format!("PKEY_Device_FriendlyName failed: {err}")))?;
    propvariant_to_string(&value)
}

fn pwstr_to_string(value: PWSTR) -> AudioResult<String> {
    if value.is_null() {
        return Err(AudioError::Backend("endpoint id was null".into()));
    }
    let text = unsafe { value.to_string() }
        .map_err(|err| AudioError::Backend(format!("invalid UTF-16 endpoint id: {err}")))?;
    unsafe { CoTaskMemFree(Some(value.0 as *const _)) };
    Ok(text)
}

fn propvariant_to_string(
    value: &windows::Win32::System::Com::StructuredStorage::PROPVARIANT,
) -> AudioResult<String> {
    // Friendly names are VT_LPWSTR. Display on PROPVARIANT is available in the
    // windows crate and avoids manual union access when the variant is a string.
    let rendered = value.to_string();
    if rendered.trim().is_empty() {
        return Err(AudioError::Backend("device friendly name was empty".into()));
    }
    Ok(rendered)
}

/// Shared event publisher used by the notification thread.
pub(crate) fn publish(sender: &broadcast::Sender<AudioEvent>, event: AudioEvent) {
    let _ = sender.send(event);
}

#[allow(dead_code)]
fn _keep_arc_send_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<WindowsAudioService>();
    let _: Option<Arc<WindowsAudioService>> = None;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AudioService;

    #[test]
    fn enumerates_windows_playback_devices() {
        let service = WindowsAudioService::new().expect("core audio backend");
        let devices = service.list_devices().expect("list playback devices");
        if let Ok(default) = service.default_playback_device() {
            assert!(
                devices.iter().any(|device| device.id == default.id),
                "default device should appear in the active playback list"
            );
            assert!(default.is_default);
        }
        for device in devices {
            assert!(!device.id.as_str().is_empty());
            assert!(!device.name.is_empty());
            assert!(device.is_available);
        }
    }
}

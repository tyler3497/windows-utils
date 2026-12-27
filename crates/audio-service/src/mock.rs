use parking_lot::Mutex;
use tokio::sync::broadcast;

use crate::types::{AudioDevice, AudioError, AudioEvent, AudioResult, DeviceId};
use crate::AudioService;

const EVENT_CAPACITY: usize = 32;

/// In-memory [`AudioService`] for unit tests and non-Windows hosts.
pub struct MockAudioService {
    inner: Mutex<MockState>,
    events: broadcast::Sender<AudioEvent>,
}

struct MockState {
    devices: Vec<AudioDevice>,
}

impl MockAudioService {
    pub fn new(devices: Vec<AudioDevice>) -> Self {
        let (events, _) = broadcast::channel(EVENT_CAPACITY);
        Self {
            inner: Mutex::new(MockState { devices }),
            events,
        }
    }

    /// Two playback devices with the first marked default.
    pub fn with_sample_devices() -> Self {
        Self::new(vec![
            sample_device("mock-speakers", "Mock Speakers", true, true),
            sample_device("mock-headset", "Mock Headset", false, true),
            sample_device("mock-hdmi", "Mock HDMI", false, true),
        ])
    }

    /// Mark a device connected or disconnected and publish graph-change events.
    ///
    /// If the disconnected device was the default, the first remaining available
    /// device becomes the default so tests can model unplug behavior.
    pub fn set_device_available(&self, device_id: &DeviceId, available: bool) -> AudioResult<()> {
        let mut state = self.inner.lock();
        let Some(index) = state
            .devices
            .iter()
            .position(|device| device.id == *device_id)
        else {
            return Err(AudioError::NotFound(device_id.as_str().to_string()));
        };

        let was_default = state.devices[index].is_default;
        state.devices[index].is_available = available;
        if !available {
            state.devices[index].is_default = false;
        }

        let mut new_default = None;
        if was_default && !available {
            if let Some(next) = state.devices.iter_mut().find(|device| device.is_available) {
                next.is_default = true;
                new_default = Some(next.id.clone());
            }
        }
        drop(state);

        if let Some(device_id) = new_default {
            self.publish(AudioEvent::DefaultDeviceChanged { device_id });
        }
        self.publish(AudioEvent::DevicesChanged);
        Ok(())
    }

    fn publish(&self, event: AudioEvent) {
        let _ = self.events.send(event);
    }
}

fn sample_device(id: &str, name: &str, is_default: bool, is_available: bool) -> AudioDevice {
    AudioDevice {
        id: DeviceId::new(id),
        name: name.into(),
        is_default,
        is_available,
    }
}

impl Default for MockAudioService {
    fn default() -> Self {
        Self::with_sample_devices()
    }
}

impl AudioService for MockAudioService {
    fn list_devices(&self) -> AudioResult<Vec<AudioDevice>> {
        Ok(self.inner.lock().devices.clone())
    }

    fn default_playback_device(&self) -> AudioResult<AudioDevice> {
        self.inner
            .lock()
            .devices
            .iter()
            .find(|device| device.is_default && device.is_available)
            .cloned()
            .ok_or(AudioError::NoDefaultDevice)
    }

    fn set_default_playback_device(&self, device_id: &DeviceId) -> AudioResult<()> {
        let mut state = self.inner.lock();
        let Some(device) = state.devices.iter().find(|device| device.id == *device_id) else {
            return Err(AudioError::NotFound(device_id.as_str().to_string()));
        };
        if !device.is_available {
            return Err(AudioError::Unavailable(device_id.as_str().to_string()));
        }

        for device in &mut state.devices {
            device.is_default = device.id == *device_id;
        }
        drop(state);

        self.publish(AudioEvent::DefaultDeviceChanged {
            device_id: device_id.clone(),
        });
        self.publish(AudioEvent::DevicesChanged);
        Ok(())
    }

    fn subscribe_changes(&self) -> broadcast::Receiver<AudioEvent> {
        self.events.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_and_switches_default_device() {
        let service = MockAudioService::with_sample_devices();
        let devices = service.list_devices().unwrap();
        assert_eq!(devices.len(), 3);
        assert_eq!(
            service.default_playback_device().unwrap().id.as_str(),
            "mock-speakers"
        );

        service
            .set_default_playback_device(&DeviceId::new("mock-headset"))
            .unwrap();
        assert_eq!(
            service.default_playback_device().unwrap().id.as_str(),
            "mock-headset"
        );
    }

    #[test]
    fn unknown_device_is_rejected() {
        let service = MockAudioService::with_sample_devices();
        let err = service
            .set_default_playback_device(&DeviceId::new("missing"))
            .unwrap_err();
        assert!(matches!(err, AudioError::NotFound(_)));
    }

    #[test]
    fn disconnected_device_cannot_become_default() {
        let service = MockAudioService::with_sample_devices();
        service
            .set_device_available(&DeviceId::new("mock-headset"), false)
            .unwrap();
        let err = service
            .set_default_playback_device(&DeviceId::new("mock-headset"))
            .unwrap_err();
        assert!(matches!(err, AudioError::Unavailable(_)));
    }

    #[tokio::test]
    async fn subscribers_observe_default_changes() {
        let service = MockAudioService::with_sample_devices();
        let mut rx = service.subscribe_changes();
        service
            .set_default_playback_device(&DeviceId::new("mock-headset"))
            .unwrap();

        let event = rx.recv().await.unwrap();
        assert_eq!(
            event,
            AudioEvent::DefaultDeviceChanged {
                device_id: DeviceId::new("mock-headset")
            }
        );
    }
}

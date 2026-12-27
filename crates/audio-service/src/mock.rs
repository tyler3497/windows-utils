use parking_lot::Mutex;
use tokio::sync::broadcast;

use crate::types::{AudioDevice, AudioError, AudioEvent, AudioResult, DeviceId};
use crate::AudioService;

const EVENT_CAPACITY: usize = 16;

/// In-memory [`AudioService`] for unit tests and Phase 1 host wiring.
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
            AudioDevice {
                id: DeviceId::new("mock-speakers"),
                name: "Mock Speakers".into(),
                is_default: true,
                is_available: true,
            },
            AudioDevice {
                id: DeviceId::new("mock-headset"),
                name: "Mock Headset".into(),
                is_default: false,
                is_available: true,
            },
        ])
    }

    fn publish(&self, event: AudioEvent) {
        let _ = self.events.send(event);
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
        if !state
            .devices
            .iter()
            .any(|device| device.id == *device_id && device.is_available)
        {
            return Err(AudioError::NotFound(device_id.as_str().to_string()));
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
        assert_eq!(devices.len(), 2);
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

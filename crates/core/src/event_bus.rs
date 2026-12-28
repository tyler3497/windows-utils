use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::types::ThemePreference;

const DEFAULT_CAPACITY: usize = 64;

/// Typed events published on the in-process hub bus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum HubEvent {
    SettingsChanged,
    ThemeChanged { theme: ThemePreference },
    ModuleInitialized { id: String },
    ModuleFailed { id: String, message: String },
    ModuleShutdown { id: String },
    ModuleSettingsChanged { module_id: String, key: String },
    AudioDevicesChanged,
    AudioDefaultDeviceChanged { device_id: String },
    AudioSwitcherChanged,
    YoutubePlayerChanged,
    DiscordProfilesChanged,
}

/// Cloneable broadcast bus used by the host and modules.
#[derive(Clone, Debug)]
pub struct EventBus {
    sender: broadcast::Sender<HubEvent>,
}

impl EventBus {
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_CAPACITY)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity.max(1));
        Self { sender }
    }

    pub fn publish(&self, event: HubEvent) {
        // A send error only means there are currently no subscribers.
        let _ = self.sender.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<HubEvent> {
        self.sender.subscribe()
    }

    pub fn receiver_count(&self) -> usize {
        self.sender.receiver_count()
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn subscribers_receive_published_events() {
        let bus = EventBus::new();
        let mut rx = bus.subscribe();

        bus.publish(HubEvent::SettingsChanged);

        let event = rx.recv().await.expect("event");
        assert_eq!(event, HubEvent::SettingsChanged);
    }

    #[tokio::test]
    async fn audio_events_reach_subscribers() {
        let bus = EventBus::new();
        let mut rx = bus.subscribe();

        bus.publish(HubEvent::AudioDefaultDeviceChanged {
            device_id: "speakers".into(),
        });
        bus.publish(HubEvent::AudioSwitcherChanged);

        assert_eq!(
            rx.recv().await.expect("default change"),
            HubEvent::AudioDefaultDeviceChanged {
                device_id: "speakers".into()
            }
        );
        assert_eq!(
            rx.recv().await.expect("switcher change"),
            HubEvent::AudioSwitcherChanged
        );
    }

    #[test]
    fn publish_without_subscribers_is_ok() {
        let bus = EventBus::new();
        bus.publish(HubEvent::ThemeChanged {
            theme: ThemePreference::Dark,
        });
        assert_eq!(bus.receiver_count(), 0);
    }
}

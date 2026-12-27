use std::collections::HashMap;

use parking_lot::Mutex;

use crate::router::{ProcessAudioRouter, RouterError, RouterResult};

/// In-memory router used by unit tests and non-Windows hosts.
#[derive(Default)]
pub struct MockProcessAudioRouter {
    routes: Mutex<HashMap<u32, String>>,
    known_devices: Mutex<Option<Vec<String>>>,
    set_calls: Mutex<u32>,
}

impl MockProcessAudioRouter {
    pub fn new() -> Self {
        Self {
            routes: Mutex::new(HashMap::new()),
            known_devices: Mutex::new(Some(vec![
                "mock-speakers".into(),
                "mock-headset".into(),
                "mock-hdmi".into(),
            ])),
            set_calls: Mutex::new(0),
        }
    }

    pub fn with_devices(devices: Vec<String>) -> Self {
        Self {
            routes: Mutex::new(HashMap::new()),
            known_devices: Mutex::new(Some(devices)),
            set_calls: Mutex::new(0),
        }
    }

    /// Accept any device id. Useful when tests drive routing from `AudioService`.
    pub fn accepting_any_device() -> Self {
        Self {
            routes: Mutex::new(HashMap::new()),
            known_devices: Mutex::new(None),
            set_calls: Mutex::new(0),
        }
    }

    pub fn snapshot(&self) -> HashMap<u32, String> {
        self.routes.lock().clone()
    }

    pub fn set_call_count(&self) -> u32 {
        *self.set_calls.lock()
    }
}

impl ProcessAudioRouter for MockProcessAudioRouter {
    fn set_process_output_device(&self, pid: u32, device_id: &str) -> RouterResult<()> {
        if pid == 0 {
            return Err(RouterError::ProcessNotFound(pid));
        }
        if let Some(known) = self.known_devices.lock().as_ref() {
            if !known.iter().any(|entry| entry == device_id) {
                return Err(RouterError::DeviceNotFound(device_id.to_string()));
            }
        }
        *self.set_calls.lock() += 1;
        self.routes.lock().insert(pid, device_id.to_string());
        Ok(())
    }

    fn clear_process_routing(&self, pid: u32) -> RouterResult<()> {
        self.routes.lock().remove(&pid);
        Ok(())
    }

    fn routed_device(&self, pid: u32) -> RouterResult<Option<String>> {
        Ok(self.routes.lock().get(&pid).cloned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::router::{clear_processes, route_processes};

    #[test]
    fn routes_and_clears_a_process() {
        let router = MockProcessAudioRouter::new();
        router
            .set_process_output_device(42, "mock-headset")
            .unwrap();
        assert_eq!(
            router.routed_device(42).unwrap().as_deref(),
            Some("mock-headset")
        );
        router.clear_process_routing(42).unwrap();
        assert_eq!(router.routed_device(42).unwrap(), None);
    }

    #[test]
    fn router_state_transitions_across_devices() {
        let router = MockProcessAudioRouter::new();
        assert_eq!(router.routed_device(7).unwrap(), None);

        router
            .set_process_output_device(7, "mock-speakers")
            .unwrap();
        assert_eq!(
            router.routed_device(7).unwrap().as_deref(),
            Some("mock-speakers")
        );

        router.set_process_output_device(7, "mock-headset").unwrap();
        assert_eq!(
            router.routed_device(7).unwrap().as_deref(),
            Some("mock-headset")
        );

        router.clear_process_routing(7).unwrap();
        assert_eq!(router.routed_device(7).unwrap(), None);
    }

    #[test]
    fn rejects_unknown_devices_and_missing_processes() {
        let router = MockProcessAudioRouter::new();
        assert_eq!(
            router.set_process_output_device(0, "mock-speakers"),
            Err(RouterError::ProcessNotFound(0))
        );
        assert_eq!(
            router.set_process_output_device(9, "missing-dac"),
            Err(RouterError::DeviceNotFound("missing-dac".into()))
        );
    }

    #[test]
    fn routes_and_clears_a_process_tree() {
        let router = MockProcessAudioRouter::new();
        route_processes(&router, &[11, 12, 13], "mock-hdmi").unwrap();
        assert_eq!(
            router.routed_device(12).unwrap().as_deref(),
            Some("mock-hdmi")
        );
        clear_processes(&router, &[11, 12, 13]).unwrap();
        assert_eq!(router.routed_device(11).unwrap(), None);
        assert_eq!(router.routed_device(13).unwrap(), None);
    }
}

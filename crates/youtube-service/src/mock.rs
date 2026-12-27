use std::collections::HashMap;

use parking_lot::Mutex;

use crate::router::{ProcessAudioRouter, RouterError, RouterResult};

/// In-memory router used by unit tests and Phase 1 host wiring.
#[derive(Default)]
pub struct MockProcessAudioRouter {
    routes: Mutex<HashMap<u32, String>>,
    known_devices: Mutex<Vec<String>>,
}

impl MockProcessAudioRouter {
    pub fn new() -> Self {
        Self {
            routes: Mutex::new(HashMap::new()),
            known_devices: Mutex::new(vec!["mock-speakers".into(), "mock-headset".into()]),
        }
    }

    pub fn with_devices(devices: Vec<String>) -> Self {
        Self {
            routes: Mutex::new(HashMap::new()),
            known_devices: Mutex::new(devices),
        }
    }
}

impl ProcessAudioRouter for MockProcessAudioRouter {
    fn set_process_output_device(&self, pid: u32, device_id: &str) -> RouterResult<()> {
        if pid == 0 {
            return Err(RouterError::ProcessNotFound(pid));
        }
        if !self
            .known_devices
            .lock()
            .iter()
            .any(|known| known == device_id)
        {
            return Err(RouterError::DeviceNotFound(device_id.to_string()));
        }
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
}

use std::sync::Arc;

use serde_json::Value;
use windows_utils_core::{CoreResult, Database, EventBus};

/// Narrow settings access granted to modules. Modules never see the raw database.
pub trait ModuleSettingsStore: Send + Sync {
    fn get(&self, module_id: &str, key: &str) -> CoreResult<Option<Value>>;
    fn set(&self, module_id: &str, key: &str, value: Value) -> CoreResult<()>;
    fn get_all(&self, module_id: &str) -> CoreResult<Value>;
}

impl ModuleSettingsStore for Database {
    fn get(&self, module_id: &str, key: &str) -> CoreResult<Option<Value>> {
        self.get_module_setting(module_id, key)
    }

    fn set(&self, module_id: &str, key: &str, value: Value) -> CoreResult<()> {
        self.set_module_setting(module_id, key, &value)
    }

    fn get_all(&self, module_id: &str) -> CoreResult<Value> {
        self.get_module_settings(module_id)
    }
}

/// Runtime services injected into every module during `init`.
#[derive(Clone)]
pub struct ModuleContext {
    event_bus: EventBus,
    settings: Arc<dyn ModuleSettingsStore>,
}

impl ModuleContext {
    pub fn new(event_bus: EventBus, settings: Arc<dyn ModuleSettingsStore>) -> Self {
        Self {
            event_bus,
            settings,
        }
    }

    pub fn event_bus(&self) -> &EventBus {
        &self.event_bus
    }

    pub fn settings(&self) -> &dyn ModuleSettingsStore {
        self.settings.as_ref()
    }
}

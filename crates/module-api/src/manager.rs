use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};

use tracing::{error, info, warn};
use windows_utils_core::{HubEvent, ModuleInfo};

use crate::context::ModuleContext;
use crate::error::{ModuleError, ModuleResult};
use crate::module::UtilityModule;
use crate::schema::ModuleSettingsSchema;

struct RegisteredModule {
    module: Box<dyn UtilityModule>,
    initialized: bool,
    error: Option<String>,
}

/// Owns registered modules and isolates init/shutdown failures.
pub struct ModuleManager {
    modules: Vec<RegisteredModule>,
}

impl ModuleManager {
    pub fn new() -> Self {
        Self {
            modules: Vec::new(),
        }
    }

    pub fn register(&mut self, module: Box<dyn UtilityModule>) -> ModuleResult<()> {
        let id = module.id().to_string();
        if self.modules.iter().any(|entry| entry.module.id() == id) {
            return Err(ModuleError::DuplicateId { id });
        }
        info!(module_id = %id, "registered module");
        self.modules.push(RegisteredModule {
            module,
            initialized: false,
            error: None,
        });
        Ok(())
    }

    /// Initialize every module. A failure or panic is recorded and does not
    /// prevent remaining modules from starting.
    pub fn init_all(&mut self, ctx: &ModuleContext) {
        for entry in &mut self.modules {
            let id = entry.module.id().to_string();
            let result = catch_unwind(AssertUnwindSafe(|| entry.module.init(ctx)));
            match result {
                Ok(Ok(())) => {
                    entry.initialized = true;
                    entry.error = None;
                    ctx.event_bus()
                        .publish(HubEvent::ModuleInitialized { id: id.clone() });
                    info!(module_id = %id, "module initialized");
                }
                Ok(Err(err)) => {
                    let message = err.to_string();
                    entry.initialized = false;
                    entry.error = Some(message.clone());
                    ctx.event_bus().publish(HubEvent::ModuleFailed {
                        id: id.clone(),
                        message: message.clone(),
                    });
                    error!(module_id = %id, error = %message, "module init failed");
                }
                Err(_) => {
                    let message = format!("module '{id}' panicked during init");
                    entry.initialized = false;
                    entry.error = Some(message.clone());
                    ctx.event_bus().publish(HubEvent::ModuleFailed {
                        id: id.clone(),
                        message: message.clone(),
                    });
                    error!(module_id = %id, "module panicked during init");
                }
            }
        }
    }

    pub fn shutdown_all(&mut self, ctx: &ModuleContext) {
        for entry in self.modules.iter_mut().rev() {
            let id = entry.module.id().to_string();
            if !entry.initialized {
                continue;
            }
            let result = catch_unwind(AssertUnwindSafe(|| entry.module.shutdown()));
            match result {
                Ok(Ok(())) => {
                    entry.initialized = false;
                    ctx.event_bus()
                        .publish(HubEvent::ModuleShutdown { id: id.clone() });
                    info!(module_id = %id, "module shut down");
                }
                Ok(Err(err)) => {
                    warn!(module_id = %id, error = %err, "module shutdown failed");
                    entry.initialized = false;
                }
                Err(_) => {
                    error!(module_id = %id, "module panicked during shutdown");
                    entry.initialized = false;
                }
            }
        }
    }

    pub fn list(&self) -> Vec<ModuleInfo> {
        self.modules
            .iter()
            .map(|entry| ModuleInfo {
                id: entry.module.id().to_string(),
                name: entry.module.name().to_string(),
                description: entry.module.description().to_string(),
                icon: entry.module.icon().to_string(),
                version: entry.module.version().to_string(),
                capabilities: entry
                    .module
                    .capabilities()
                    .iter()
                    .map(|cap| cap.as_str().to_string())
                    .collect(),
                initialized: entry.initialized,
                error: entry.error.clone(),
            })
            .collect()
    }

    pub fn settings_schemas(&self) -> HashMap<String, ModuleSettingsSchema> {
        self.modules
            .iter()
            .map(|entry| {
                (
                    entry.module.id().to_string(),
                    entry.module.settings_schema(),
                )
            })
            .collect()
    }

    pub fn failed_count(&self) -> usize {
        self.modules
            .iter()
            .filter(|entry| entry.error.is_some())
            .count()
    }

    pub fn len(&self) -> usize {
        self.modules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.modules.is_empty()
    }
}

impl Default for ModuleManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{Capability, SettingField, SettingKind};
    use serde_json::json;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use windows_utils_core::{Database, EventBus};

    struct TestModule {
        id: &'static str,
        fail: bool,
        panic_on_init: bool,
        initialized: Arc<AtomicBool>,
        shutdown: Arc<AtomicBool>,
    }

    impl UtilityModule for TestModule {
        fn id(&self) -> &'static str {
            self.id
        }
        fn name(&self) -> &'static str {
            "Test"
        }
        fn description(&self) -> &'static str {
            "test module"
        }
        fn icon(&self) -> &'static str {
            "box"
        }
        fn version(&self) -> &'static str {
            "0.0.1"
        }
        fn capabilities(&self) -> &'static [Capability] {
            &[Capability::Settings]
        }
        fn settings_schema(&self) -> ModuleSettingsSchema {
            ModuleSettingsSchema {
                fields: vec![SettingField {
                    key: "enabled".into(),
                    label: "Enabled".into(),
                    description: "toggle".into(),
                    kind: SettingKind::Boolean,
                    default: json!(true),
                }],
            }
        }
        fn init(&mut self, _ctx: &ModuleContext) -> ModuleResult<()> {
            if self.panic_on_init {
                panic!("boom");
            }
            if self.fail {
                return Err(ModuleError::Message("nope".into()));
            }
            self.initialized.store(true, Ordering::SeqCst);
            Ok(())
        }
        fn shutdown(&mut self) -> ModuleResult<()> {
            self.shutdown.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    fn context() -> ModuleContext {
        let db = Database::open_in_memory().unwrap();
        ModuleContext::new(EventBus::new(), Arc::new(db))
    }

    #[test]
    fn registers_modules_and_rejects_duplicates() {
        let mut manager = ModuleManager::new();
        manager
            .register(Box::new(TestModule {
                id: "alpha",
                fail: false,
                panic_on_init: false,
                initialized: Arc::new(AtomicBool::new(false)),
                shutdown: Arc::new(AtomicBool::new(false)),
            }))
            .unwrap();

        let err = manager
            .register(Box::new(TestModule {
                id: "alpha",
                fail: false,
                panic_on_init: false,
                initialized: Arc::new(AtomicBool::new(false)),
                shutdown: Arc::new(AtomicBool::new(false)),
            }))
            .unwrap_err();
        assert!(matches!(err, ModuleError::DuplicateId { .. }));
        assert_eq!(manager.len(), 1);
    }

    #[test]
    fn init_failure_and_panic_are_isolated() {
        let healthy_init = Arc::new(AtomicBool::new(false));
        let mut manager = ModuleManager::new();
        manager
            .register(Box::new(TestModule {
                id: "failing",
                fail: true,
                panic_on_init: false,
                initialized: Arc::new(AtomicBool::new(false)),
                shutdown: Arc::new(AtomicBool::new(false)),
            }))
            .unwrap();
        manager
            .register(Box::new(TestModule {
                id: "panicking",
                fail: false,
                panic_on_init: true,
                initialized: Arc::new(AtomicBool::new(false)),
                shutdown: Arc::new(AtomicBool::new(false)),
            }))
            .unwrap();
        manager
            .register(Box::new(TestModule {
                id: "healthy",
                fail: false,
                panic_on_init: false,
                initialized: healthy_init.clone(),
                shutdown: Arc::new(AtomicBool::new(false)),
            }))
            .unwrap();

        let ctx = context();
        manager.init_all(&ctx);

        assert!(healthy_init.load(Ordering::SeqCst));
        let listed = manager.list();
        assert_eq!(listed.len(), 3);
        assert!(!listed[0].initialized);
        assert!(listed[0].error.is_some());
        assert!(!listed[1].initialized);
        assert!(listed[1].error.as_deref().unwrap().contains("panicked"));
        assert!(listed[2].initialized);
        assert_eq!(manager.failed_count(), 2);
    }

    #[test]
    fn shutdown_runs_for_initialized_modules() {
        let shutdown = Arc::new(AtomicBool::new(false));
        let mut manager = ModuleManager::new();
        manager
            .register(Box::new(TestModule {
                id: "alpha",
                fail: false,
                panic_on_init: false,
                initialized: Arc::new(AtomicBool::new(false)),
                shutdown: shutdown.clone(),
            }))
            .unwrap();

        let ctx = context();
        manager.init_all(&ctx);
        manager.shutdown_all(&ctx);
        assert!(shutdown.load(Ordering::SeqCst));
        assert!(!manager.list()[0].initialized);
    }
}

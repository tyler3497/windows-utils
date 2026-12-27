//! Public module contract for the Windows Utility Hub.
//!
//! Feature crates implement [`UtilityModule`] and depend only on this API plus
//! shared service traits. The host registers modules through [`ModuleManager`].

pub mod context;
pub mod error;
pub mod manager;
pub mod module;
pub mod schema;

pub use context::{ModuleContext, ModuleSettingsStore};
pub use error::{ModuleError, ModuleResult};
pub use manager::ModuleManager;
pub use module::UtilityModule;
pub use schema::{Capability, ModuleSettingsSchema, SettingField, SettingKind};

use crate::context::ModuleContext;
use crate::error::ModuleResult;
use crate::schema::{Capability, ModuleSettingsSchema};

/// Contract every hub module must implement.
///
/// Modules depend only on this crate and shared service traits. They must never
/// depend on another module crate.
pub trait UtilityModule: Send {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn description(&self) -> &'static str;
    fn icon(&self) -> &'static str;
    fn version(&self) -> &'static str;
    fn capabilities(&self) -> &'static [Capability];
    fn settings_schema(&self) -> ModuleSettingsSchema;

    fn init(&mut self, ctx: &ModuleContext) -> ModuleResult<()>;
    fn shutdown(&mut self) -> ModuleResult<()>;
}

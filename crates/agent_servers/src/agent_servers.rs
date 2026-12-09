use std::{any::Any, rc::Rc, sync::Arc};

use acp_thread::AgentConnection;
use agent_client_protocol::v2::schema as acp_v2;
use anyhow::Result;
use collections::HashSet;
use fs::Fs;
use gpui::{App, Entity, Task};
use project::{AgentId, Project};
use settings::AgentConfigOptionValue;

#[cfg(any(test, feature = "test-support"))]
pub mod e2e_tests;

/// A native agent server on the shared Zed engine (the Z-K agent or Curator).
///
/// External/custom ACP harnesses were removed with the third-party agent
/// infrastructure. The native server implementations live in the `agent`
/// crate.
pub trait AgentServer: Send {
    fn logo(&self) -> ui::IconName;
    fn agent_id(&self) -> AgentId;
    fn connect(
        &self,
        project: Entity<Project>,
        cx: &mut App,
    ) -> Task<Result<Rc<dyn AgentConnection>>>;

    fn into_any(self: Rc<Self>) -> Rc<dyn Any>;

    /// Whether this server is a native agent on the shared Zed engine.
    /// Retained as a capability query for the UI gates; both production
    /// servers (Z-K and Curator) return true.
    fn is_native(&self) -> bool {
        false
    }

    // Native servers use the shared engine's per-thread configuration, so the
    // server-level defaults remain no-ops. The generic UI still calls these
    // capability methods, which keeps the removed external-agent settings
    // machinery out of the control path.
    fn default_mode(&self, _cx: &App) -> Option<acp_v2::SessionConfigValueId> {
        None
    }

    fn set_default_mode(
        &self,
        _mode_id: Option<acp_v2::SessionConfigValueId>,
        _fs: Arc<dyn Fs>,
        _cx: &mut App,
    ) {
    }

    fn default_config_option(&self, _config_id: &str, _cx: &App) -> Option<AgentConfigOptionValue> {
        None
    }

    fn set_default_config_option(
        &self,
        _config_id: &str,
        _value: Option<AgentConfigOptionValue>,
        _fs: Arc<dyn Fs>,
        _cx: &mut App,
    ) {
    }

    fn favorite_config_option_value_ids(
        &self,
        _config_id: &acp_v2::SessionConfigId,
        _cx: &mut App,
    ) -> HashSet<acp_v2::SessionConfigValueId> {
        HashSet::default()
    }

    fn toggle_favorite_config_option_value(
        &self,
        _config_id: acp_v2::SessionConfigId,
        _value_id: acp_v2::SessionConfigValueId,
        _should_be_favorite: bool,
        _fs: Arc<dyn Fs>,
        _cx: &App,
    ) {
    }
}

impl dyn AgentServer {
    pub fn downcast<T: 'static + AgentServer + Sized>(self: Rc<Self>) -> Option<Rc<T>> {
        self.into_any().downcast().ok()
    }
}

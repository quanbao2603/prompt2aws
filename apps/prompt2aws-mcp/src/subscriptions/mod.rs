//! Era-isolated live MCP workspace subscriptions & on-demand WAL/revision watcher (`M3-1`, `M-P0-5`).

mod core;
pub(crate) mod parse;
mod snapshot;
mod uri;
mod watcher;

use std::sync::Arc;

use p2a_application::AppServices;
use serde_json::Value;
use tokio::sync::{mpsc, Notify};

pub use crate::era::{MAX_SUBSCRIPTIONS_PER_OWNER, MAX_TOTAL_SUBSCRIPTIONS};
pub(crate) use core::SubscriptionGuard as SubscriptionCoreGuard;
pub(crate) use parse::{ModernListenSpec, SubscribableTarget};
pub(crate) use uri::{
    check_subscription_targets_allowed, parse_modern_listen_params, policy_toolsets,
    validate_subscribable_uri,
};

/// Bounded subscription registry & on-demand WAL/revision poller (`M3-1`, `S4-2`).
pub struct McpSubscriptionHub {
    core: Arc<core::SubscriptionHubCore>,
}

/// Backwards-compatible alias for [`McpSubscriptionHub`].
pub type SubscriptionManager = McpSubscriptionHub;

impl std::fmt::Debug for McpSubscriptionHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpSubscriptionHub")
            .field("active_count", &self.core.active_subscriber_count())
            .field("watcher_running", &self.core.is_watcher_running())
            .finish()
    }
}

impl Default for McpSubscriptionHub {
    fn default() -> Self {
        Self::new()
    }
}

impl McpSubscriptionHub {
    pub fn new() -> Self {
        Self {
            core: Arc::new(core::SubscriptionHubCore::new()),
        }
    }

    pub fn active_subscriber_count(&self) -> usize {
        self.core.active_subscriber_count()
    }

    pub fn is_watcher_running(&self) -> bool {
        self.core.is_watcher_running()
    }

    pub async fn wait_until_no_subscribers(&self) {
        self.core.wait_until_no_subscribers().await
    }

    pub(crate) fn rearm(&self) {
        self.core.rearm();
    }

    pub(crate) fn notify_tools_list_changed(&self) {
        self.core.notify_tools_list_changed();
    }

    pub(crate) async fn register_modern(
        &self,
        services: Arc<AppServices>,
        owner_key: String,
        req_id: Value,
        lifecycle_enabled: bool,
        spec: ModernListenSpec,
    ) -> Result<
        (
            String,
            mpsc::Receiver<String>,
            Arc<Notify>,
            core::SubscriptionGuard,
        ),
        (i32, String),
    > {
        self.core
            .register_modern(services, owner_key, req_id, lifecycle_enabled, spec)
            .await
    }

    pub(crate) fn register_legacy(
        &self,
        services: &Arc<AppServices>,
        owner_key: &str,
        uri: &str,
        target: SubscribableTarget,
        tx_opt: Option<mpsc::Sender<String>>,
    ) -> Result<(), (i32, String)> {
        self.core
            .register_legacy(services, owner_key, uri, target, tx_opt)
    }

    pub(crate) fn unregister_legacy(&self, owner_key: &str, uri: &str) -> bool {
        self.core.unregister_legacy(owner_key, uri)
    }

    pub(crate) fn unregister_owner(&self, owner_key: &str) -> usize {
        self.core.unregister_owner(owner_key)
    }

    pub async fn shutdown_and_await(&self) {
        self.core.shutdown_and_await().await;
    }

    pub(crate) fn begin_shutdown(&self) {
        self.core.begin_shutdown();
    }
}

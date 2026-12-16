//! JSON-RPC 2.0 MCP session coordinator and 4 cohesive protocol subsystems (`AGENTS.md` §10 & §16.0, `S4-2`).
//!
//! ZERO `p2a-infrastructure`, `p2a-security`, `p2a-persistence`, or concrete outbound adapter
//! imports live here: every tool dispatches cleanly through narrow `Arc<AppServices>` facades.

pub mod budget;
pub(crate) mod budget_sanitize;
pub(crate) mod budget_summary;
pub(crate) mod cancel_signal;
pub mod completions;
pub mod cursor;
pub mod dispatch;
pub mod era;
pub mod handoff_url;
pub mod http_bridge;
pub(crate) mod http_bridge_exec;
pub(crate) mod http_bridge_legacy;
pub(crate) mod http_bridge_legacy_sse;
pub(crate) mod http_bridge_types;
pub(crate) mod http_bridge_validate;
pub mod http_session_store;
pub mod logging;
pub mod mcp_apps;
pub(crate) mod policy_cache;
pub mod policy_guard;
pub mod policy_loader;
pub mod progress;
pub mod progress_tracker;
pub mod prompts;
pub mod resources;
pub(crate) mod resources_policy;
pub mod rpc_framing;
pub mod session;
pub mod subscriptions;
pub mod subscriptions_parse;
pub(crate) mod subscriptions_stdio;
pub mod subscriptions_wal;
pub mod tool_router;
pub(crate) mod tool_router_sync;
pub mod transport;
pub(crate) mod transport_writer;
pub mod waivers;
pub mod worker_exec;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use p2a_application::{AppServices, EffectiveMcpPolicy, WorkspacePolicySpec};
use p2a_ports::ApprovalActor;
use serde_json::Value;

pub use budget::{MAX_RESPONSE_BYTES, TARGET_PREVIEW_BYTES};
pub(crate) use cancel_signal::McpCancelSignal;
pub use dispatch::MAX_BATCH_ITEMS;
pub use era::{
    ProtocolEra, MCP_INITIALIZE_2025_06_18, MCP_MODERN_PROTOCOL_VERSION, MCP_PROTOCOL_VERSION,
    META_CLIENT_CAPABILITIES_KEY, META_CLIENT_INFO_KEY, META_PROTOCOL_VERSION_KEY,
    META_SERVER_INFO_KEY, META_SUBSCRIPTION_ID_KEY, SUPPORTED_INITIALIZE_VERSIONS,
    SUPPORTED_MODERN_PROTOCOL_VERSIONS, SUPPORTED_PROTOCOL_VERSIONS,
};
pub use handoff_url::{build_web_canvas_handoff_url, format_web_canvas_handoff_url};
pub use http_bridge::{
    McpHttpBridge, McpHttpConfig, McpHttpRejection, McpHttpRequest, McpHttpResponse,
    McpHttpSseItem, McpHttpSseRequest, MAX_MCP_HTTP_BODY_BYTES,
};
pub use http_session_store::HttpSessionStore;
pub use policy_guard::McpPolicyGuard;
pub use policy_loader::{compute_effective_mcp_policy, load_workspace_policy};
pub use progress_tracker::McpProgressTracker;
pub use rpc_framing::{
    json_rpc_line_too_long_error, read_bounded_line, BoundedLine, ToolExecError, MAX_MCP_LINE_BYTES,
};
pub use session::{McpExecutionContext, McpSession};
pub use subscriptions::{
    McpSubscriptionHub, SubscriptionManager, MAX_SUBSCRIPTIONS_PER_OWNER, MAX_TOTAL_SUBSCRIPTIONS,
};
pub use transport::{
    run_bounded_stdio_transport, run_transport_with_io, McpTransportConfig, DEFAULT_DEADLINE_SECS,
    DEFAULT_MAX_ACTIVE,
};
pub use waivers::TrustedWaiverLoaderFn;

pub use crate::tools::{ToolProfile, ToolToolset, MCP_RESULT_VERSION, MCP_TOOL_SCHEMA_VERSION};

pub const MCP_RESTORE_RUN_KIND: &str = "mcp_restore_request";

/// Injected path-safe atomic workspace export writer supplied by the composition root (`main.rs`).
pub type ExportWriteFn = Arc<dyn Fn(&Path, &[u8]) -> Result<PathBuf, String> + Send + Sync>;

/// Narrow CSPRNG nonce generator handle delegating to `AppServices::auth_model()`.
#[derive(Clone)]
pub(crate) struct McpEntropyHandle(Arc<AppServices>);

impl std::fmt::Debug for McpEntropyHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("McpEntropyHandle")
            .field(&"auth_model")
            .finish()
    }
}

impl McpEntropyHandle {
    pub(crate) fn new(services: Arc<AppServices>) -> Self {
        Self(services)
    }

    pub(crate) fn random_nonce_hex(&self) -> Result<String, ToolExecError> {
        self.0
            .auth_model()
            .random_nonce_hex()
            .map_err(ToolExecError::from_app_err)
    }
}

/// MCP `2025-03-26` session lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionLifecycleState {
    Uninitialized,
    Initializing,
    Ready,
    Closing,
}

/// Configuration for `McpSession` execution policy, `--profile`, and `--toolsets`.
#[derive(Debug, Clone)]
pub struct McpSessionConfig {
    pub read_only: bool,
    pub enabled_toolsets: BTreeSet<ToolToolset>,
    pub tool_profile: ToolProfile,
}

impl Default for McpSessionConfig {
    fn default() -> Self {
        Self {
            read_only: false,
            enabled_toolsets: ToolToolset::all(),
            tool_profile: ToolProfile::Full,
        }
    }
}

#[derive(Debug)]
pub(crate) struct SessionControlState {
    pub(crate) lifecycle: SessionLifecycleState,
    pub(crate) negotiated_initialize_era: ProtocolEra,
    pub(crate) discovery_seen: bool,
    pub(crate) startup_read_only: bool,
    pub(crate) read_only: bool,
    pub(crate) enabled_toolsets: BTreeSet<ToolToolset>,
    pub(crate) tool_profile: ToolProfile,
    pub(crate) client_name: String,
    pub(crate) min_log_level: logging::McpLogLevel,
    pub(crate) workspace_policy: Option<WorkspacePolicySpec>,
    pub(crate) effective_policy: EffectiveMcpPolicy,
    pub(crate) mcp_apps_enabled: bool,
    pub(crate) client_supports_mcp_apps: bool,
    pub(crate) client_supports_antigravity_ui: bool,
}

/// Thin coordinator composing the 4 cohesive MCP runtime subsystems (`S4-2`).
///
/// Handlers and protocol dispatchers borrow ONLY the narrow subsystem slice(s) they require via
/// [`progress()`](Self::progress), [`subscriptions()`](Self::subscriptions),
/// [`policy()`](Self::policy), [`sessions()`](Self::sessions), and [`services()`](Self::services).
pub struct McpSharedState {
    services: Arc<AppServices>,
    progress: Arc<McpProgressTracker>,
    subscriptions: Arc<McpSubscriptionHub>,
    policy: Arc<McpPolicyGuard>,
    sessions: Arc<HttpSessionStore>,
    nonce_source: McpEntropyHandle,
    export_writer: ExportWriteFn,
}

impl std::fmt::Debug for McpSharedState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpSharedState")
            .field("services", &self.services)
            .field("progress", &self.progress)
            .field("subscriptions", &self.subscriptions)
            .field("policy", &self.policy)
            .field("sessions", &self.sessions)
            .finish()
    }
}

impl McpSharedState {
    pub(crate) fn new(
        services: Arc<AppServices>,
        export_writer: ExportWriteFn,
        config: McpSessionConfig,
        max_http_concurrent_requests: usize,
    ) -> Self {
        let policy = Arc::new(McpPolicyGuard::new(Arc::clone(&services), config));
        let nonce_source = McpEntropyHandle::new(Arc::clone(&services));
        Self {
            services,
            progress: Arc::new(McpProgressTracker::new()),
            subscriptions: Arc::new(McpSubscriptionHub::new()),
            policy,
            sessions: Arc::new(HttpSessionStore::new(max_http_concurrent_requests)),
            nonce_source,
            export_writer,
        }
    }

    pub fn services(&self) -> &Arc<AppServices> {
        &self.services
    }

    pub fn progress(&self) -> &Arc<McpProgressTracker> {
        &self.progress
    }

    pub fn subscriptions(&self) -> &Arc<McpSubscriptionHub> {
        &self.subscriptions
    }

    pub fn policy(&self) -> &Arc<McpPolicyGuard> {
        &self.policy
    }

    pub fn sessions(&self) -> &Arc<HttpSessionStore> {
        &self.sessions
    }

    pub fn export_writer(&self) -> &ExportWriteFn {
        &self.export_writer
    }

    pub(crate) fn nonce_source(&self) -> &McpEntropyHandle {
        &self.nonce_source
    }

    pub(crate) fn cancel_request(&self, request_id: &Value) {
        self.progress.cancel_request(request_id);
    }

    pub(crate) fn cancel_all_active(&self) {
        self.progress.cancel_all_active();
    }

    pub(crate) fn refresh_workspace_policy(&self) -> bool {
        let outcome = self.policy.refresh_policy_state();
        if outcome.visibility_changed {
            self.subscriptions.notify_tools_list_changed();
            let level = if outcome.diagnostics.failed_closed {
                logging::McpLogLevel::Warning
            } else {
                logging::McpLogLevel::Notice
            };
            logging::emit_stdio_log(
                self,
                level,
                "policy",
                serde_json::json!({
                    "event": "workspace_policy_changed",
                    "policy_status": outcome.diagnostics.policy_status,
                    "failed_closed": outcome.diagnostics.failed_closed,
                }),
            );
        }
        outcome.visibility_changed
    }

    pub(crate) fn exec_ctx(self: &Arc<Self>) -> McpExecutionContext {
        let client = self.policy.client_name();
        McpExecutionContext {
            shared: Arc::clone(self),
            actor: ApprovalActor::McpAgent { client },
            legacy_mcp_apps_override: None,
        }
    }
}

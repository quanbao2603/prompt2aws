//! JSON-RPC 2.0 MCP session state machine, cooperative cancellation, and `Arc<AppServices>` wiring (`AGENTS.md` §10 & §16.0).
//!
//! ZERO `p2a-infrastructure`, `p2a-security`, `p2a-persistence`, or concrete outbound adapter
//! imports live here: every tool dispatches cleanly through `Arc<AppServices>`.

pub mod budget;
pub(crate) mod budget_sanitize;
pub(crate) mod budget_summary;
pub(crate) mod cancel_signal;
pub mod completions;
pub mod cursor;
pub mod dispatch;
pub mod era;
pub mod http_bridge;
pub(crate) mod http_bridge_exec;
pub(crate) mod http_bridge_legacy;
pub(crate) mod http_bridge_legacy_sse;
pub(crate) mod http_bridge_types;
pub(crate) mod http_bridge_validate;
pub mod logging;
pub mod mcp_apps;
pub(crate) mod policy_cache;
pub mod policy_loader;
pub mod progress;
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

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use p2a_application::{
    AppServices, EffectiveMcpPolicy, LoopbackRuntimeDescriptor, WorkspacePolicySpec,
};
use p2a_ports::ApprovalActor;
use serde_json::Value;

pub use budget::{MAX_RESPONSE_BYTES, TARGET_PREVIEW_BYTES};
pub(crate) use cancel_signal::McpCancelSignal;
pub use dispatch::MAX_BATCH_ITEMS;
pub use http_bridge::{
    McpHttpBridge, McpHttpConfig, McpHttpRejection, McpHttpRequest, McpHttpResponse,
    McpHttpSseItem, McpHttpSseRequest, MAX_MCP_HTTP_BODY_BYTES,
};
use policy_cache::PolicyCacheState;
pub use policy_loader::{compute_effective_mcp_policy, load_workspace_policy};
pub use rpc_framing::{
    json_rpc_line_too_long_error, read_bounded_line, BoundedLine, ToolExecError, MAX_MCP_LINE_BYTES,
};
pub use session::{McpExecutionContext, McpSession};
pub use subscriptions::{
    SubscriptionManager, MAX_SUBSCRIPTIONS_PER_OWNER, MAX_TOTAL_SUBSCRIPTIONS,
};
pub use transport::{
    run_bounded_stdio_transport, run_transport_with_io, McpTransportConfig, DEFAULT_DEADLINE_SECS,
    DEFAULT_MAX_ACTIVE,
};
pub use waivers::{make_workspace_waiver_loader, TrustedWaiverLoaderFn};

use crate::protocol::rpc_framing::request_id_key;
pub use crate::tools::{ToolProfile, ToolToolset, MCP_RESULT_VERSION, MCP_TOOL_SCHEMA_VERSION};

pub const MCP_RESTORE_RUN_KIND: &str = "mcp_restore_request";
pub use era::{
    ProtocolEra, MCP_INITIALIZE_2025_06_18, MCP_MODERN_PROTOCOL_VERSION, MCP_PROTOCOL_VERSION,
    META_CLIENT_CAPABILITIES_KEY, META_CLIENT_INFO_KEY, META_PROTOCOL_VERSION_KEY,
    META_SERVER_INFO_KEY, META_SUBSCRIPTION_ID_KEY, SUPPORTED_INITIALIZE_VERSIONS,
    SUPPORTED_MODERN_PROTOCOL_VERSIONS, SUPPORTED_PROTOCOL_VERSIONS,
};
const MAX_QUEUED_PRE_CANCEL_IDS: usize = 64;

/// Injected path-safe atomic workspace export writer supplied by the composition root (`main.rs`).
pub type ExportWriteFn = Arc<dyn Fn(&Path, &[u8]) -> Result<PathBuf, String> + Send + Sync>;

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

impl SessionControlState {
    pub(crate) fn recompute_effective_policy(&mut self) {
        self.effective_policy = policy_loader::compute_effective_mcp_policy_or_fail_closed(
            self.startup_read_only,
            self.tool_profile,
            &self.enabled_toolsets,
            self.workspace_policy.as_ref(),
        );
        self.read_only = self.effective_policy.read_only;
    }
}

/// Lock-light shared session state safe for concurrent async/blocking workers.
/// Never hold `control` across `.await` or `spawn_blocking`.
pub struct McpSharedState {
    pub(crate) services: Arc<AppServices>,
    pub(crate) export_writer: ExportWriteFn,
    pub(crate) trusted_waiver_loader: Mutex<Option<TrustedWaiverLoaderFn>>,
    pub(crate) workspace_root: Mutex<Option<PathBuf>>,
    pub(crate) runtime_descriptor_override: Mutex<Option<LoopbackRuntimeDescriptor>>,
    pub(crate) control: Mutex<SessionControlState>,
    pub(crate) policy_cache: Mutex<PolicyCacheState>,
    pub(crate) cancelled_request_ids: Mutex<BTreeSet<String>>,
    pub(crate) cancelled_order: Mutex<VecDeque<String>>,
    pub(crate) active_cancellations: Mutex<BTreeMap<String, McpCancelSignal>>,
    pub(crate) consumed_token_ids: Mutex<BTreeSet<String>>,
    pub(crate) preview_semaphore: Arc<tokio::sync::Semaphore>,
    pub(crate) subscriptions: Arc<SubscriptionManager>,
    pub(crate) stdio_notify_tx: Mutex<Option<tokio::sync::mpsc::Sender<String>>>,
}

impl std::fmt::Debug for McpSharedState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpSharedState")
            .field("services", &self.services)
            .finish()
    }
}

impl McpSharedState {
    pub(crate) fn cancel_request(&self, request_id: &Value) {
        let key = request_id_key(request_id);
        if let Ok(active) = self.active_cancellations.lock() {
            if let Some(sig) = active.get(&key) {
                sig.cancel();
                return;
            }
        }
        if let (Ok(mut set), Ok(mut order)) = (
            self.cancelled_request_ids.lock(),
            self.cancelled_order.lock(),
        ) {
            if !set.contains(&key) {
                while order.len() >= MAX_QUEUED_PRE_CANCEL_IDS {
                    if let Some(oldest) = order.pop_front() {
                        set.remove(&oldest);
                    }
                }
                order.push_back(key.clone());
                set.insert(key);
            }
        }
    }

    pub(crate) fn cancel_all_active(&self) {
        if let Ok(active) = self.active_cancellations.lock() {
            for sig in active.values() {
                sig.cancel();
            }
        }
    }

    pub(crate) fn remove_pre_cancelled(&self, key: &str) -> bool {
        let removed = self
            .cancelled_request_ids
            .lock()
            .map(|mut set| set.remove(key))
            .unwrap_or(false);
        if removed {
            if let Ok(mut order) = self.cancelled_order.lock() {
                order.retain(|item| item != key);
            }
        }
        removed
    }

    pub(crate) fn exec_ctx(self: &Arc<Self>) -> McpExecutionContext {
        let client = self
            .control
            .lock()
            .map(|c| c.client_name.clone())
            .unwrap_or_else(|_| "unknown".to_string());
        McpExecutionContext {
            shared: Arc::clone(self),
            actor: ApprovalActor::McpAgent { client },
            legacy_mcp_apps_override: None,
        }
    }

    pub(crate) fn set_stdio_notify_sender(&self, tx: tokio::sync::mpsc::Sender<String>) {
        if let Ok(mut guard) = self.stdio_notify_tx.lock() {
            *guard = Some(tx);
        }
    }

    pub(crate) fn clear_stdio_notify_sender(&self) {
        if let Ok(mut guard) = self.stdio_notify_tx.lock() {
            *guard = None;
        }
    }

    pub(crate) fn stdio_notify_sender(&self) -> Option<tokio::sync::mpsc::Sender<String>> {
        self.stdio_notify_tx.lock().ok().and_then(|g| g.clone())
    }
}

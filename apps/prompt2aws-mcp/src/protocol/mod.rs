//! JSON-RPC 2.0 MCP session state machine, cooperative cancellation, and `Arc<AppServices>` wiring (`AGENTS.md` §10 & §16.0).
//!
//! ZERO `p2a-infrastructure`, `p2a-security`, `p2a-persistence`, or concrete outbound adapter
//! imports live here: every tool dispatches cleanly through `Arc<AppServices>`.

pub mod budget;
pub mod dispatch;
pub mod logging;
pub mod progress;
pub mod prompts;
pub mod resources;
pub mod rpc_framing;
pub mod tool_router;
pub mod transport;
pub mod worker_exec;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use p2a_application::AppServices;
use p2a_ports::{ApprovalActor, AtomicCancelFlag, AuditEventRecord};
use p2a_schema::ArchitectureDocument;
use serde_json::Value;

pub use budget::{MAX_RESPONSE_BYTES, TARGET_PREVIEW_BYTES};
pub use dispatch::MAX_BATCH_ITEMS;
pub use rpc_framing::{
    json_rpc_line_too_long_error, read_bounded_line, BoundedLine, ToolExecError, MAX_MCP_LINE_BYTES,
};
pub use transport::{
    run_bounded_stdio_transport, run_transport_with_io, McpTransportConfig, DEFAULT_DEADLINE_SECS,
    DEFAULT_MAX_ACTIVE,
};

use crate::protocol::budget::whitelist_audit_details;
use crate::protocol::rpc_framing::request_id_key;
pub use crate::tools::ToolToolset;
pub use crate::tools::{MCP_RESULT_VERSION, MCP_TOOL_SCHEMA_VERSION};

pub const MCP_RESTORE_RUN_KIND: &str = "mcp_restore_request";
pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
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

/// Configuration for `McpSession` execution policy and visible toolsets.
#[derive(Debug, Clone)]
pub struct McpSessionConfig {
    pub read_only: bool,
    pub enabled_toolsets: BTreeSet<ToolToolset>,
}

impl Default for McpSessionConfig {
    fn default() -> Self {
        Self {
            read_only: false,
            enabled_toolsets: ToolToolset::all(),
        }
    }
}

#[derive(Debug)]
pub(crate) struct SessionControlState {
    pub(crate) lifecycle: SessionLifecycleState,
    pub(crate) read_only: bool,
    pub(crate) enabled_toolsets: BTreeSet<ToolToolset>,
    pub(crate) client_name: String,
    pub(crate) min_log_level: logging::McpLogLevel,
}

/// Lock-light shared session state safe for concurrent async/blocking workers.
/// Never hold `control` across `.await` or `spawn_blocking`.
pub struct McpSharedState {
    pub(crate) services: Arc<AppServices>,
    pub(crate) export_writer: ExportWriteFn,
    pub(crate) control: Mutex<SessionControlState>,
    pub(crate) cancelled_request_ids: Mutex<BTreeSet<String>>,
    pub(crate) cancelled_order: Mutex<VecDeque<String>>,
    pub(crate) active_cancellations: Mutex<BTreeMap<String, Arc<AtomicCancelFlag>>>,
    pub(crate) consumed_token_ids: Mutex<BTreeSet<String>>,
}

impl std::fmt::Debug for McpSharedState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpSharedState")
            .field("services", &self.services)
            .finish()
    }
}

/// Lock-free per-request execution snapshot passed to async and `spawn_blocking` workers.
#[derive(Clone, Debug)]
pub struct McpExecutionContext {
    pub(crate) shared: Arc<McpSharedState>,
    pub(crate) actor: ApprovalActor,
}

impl McpExecutionContext {
    pub fn actor(&self) -> &ApprovalActor {
        &self.actor
    }

    pub(crate) fn open_document_or_not_found(
        &self,
        document_id: &str,
    ) -> Result<ArchitectureDocument, ToolExecError> {
        self.shared
            .services
            .workspace()
            .open_document(document_id)
            .map_err(ToolExecError::from_app_err)?
            .ok_or_else(|| {
                ToolExecError::not_found(
                    "DOC_NOT_FOUND",
                    format!("document '{document_id}' not found"),
                )
            })
    }

    pub(crate) fn audit(
        &self,
        doc_id: Option<&str>,
        action: &str,
        status: &str,
        details: Value,
        now: u64,
    ) -> Result<(), ToolExecError> {
        let actor_label = self.actor.audit_label();
        let nonce = crate::protocol::rpc_framing::generate_random_nonce()?;
        let id = crate::protocol::rpc_framing::make_hash(
            "aud",
            &[
                doc_id.unwrap_or("workspace"),
                &actor_label,
                action,
                &now.to_string(),
                &nonce,
            ],
        );
        let safe_details = whitelist_audit_details(details);
        self.shared
            .services
            .audit
            .record_event(&AuditEventRecord {
                event_id: id,
                document_id: doc_id.map(str::to_string),
                actor: actor_label,
                action: action.to_string(),
                status: status.to_string(),
                details_redacted: safe_details,
                created_at_epoch_secs: now,
            })
            .map_err(|e| {
                ToolExecError::internal(
                    "AUDIT_FAILED",
                    format!("failed recording MCP audit event: {e}"),
                )
            })
    }

    pub(crate) fn is_token_consumed(&self, token_id: &str) -> bool {
        self.shared
            .consumed_token_ids
            .lock()
            .map(|set| set.contains(token_id))
            .unwrap_or(false)
    }

    pub(crate) fn mark_token_consumed(&self, token_id: String) {
        if let Ok(mut set) = self.shared.consumed_token_ids.lock() {
            set.insert(token_id);
        }
    }
}

/// Stateful per-stdio MCP session maintaining lifecycle state, client identity, cancellation, and policy.
pub struct McpSession {
    pub(crate) shared: Arc<McpSharedState>,
    pub(crate) rt_handle: Option<tokio::runtime::Handle>,
    pub(crate) fallback_rt: Option<tokio::runtime::Runtime>,
}

impl std::fmt::Debug for McpSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpSession")
            .field("shared", &self.shared)
            .field("state", &self.lifecycle_state())
            .finish()
    }
}

impl McpSession {
    pub fn new(services: Arc<AppServices>, export_writer: ExportWriteFn) -> Self {
        Self::with_config(services, export_writer, None, McpSessionConfig::default())
    }

    /// Creates an `McpSession` wired to a single process-wide shared Tokio runtime handle.
    pub fn with_runtime_handle(
        services: Arc<AppServices>,
        export_writer: ExportWriteFn,
        rt_handle: tokio::runtime::Handle,
    ) -> Self {
        Self::with_config(
            services,
            export_writer,
            Some(rt_handle),
            McpSessionConfig::default(),
        )
    }

    /// Creates an `McpSession` with explicit runtime handle, `--read-only`, and `--toolsets` policy.
    pub fn with_config(
        services: Arc<AppServices>,
        export_writer: ExportWriteFn,
        rt_handle: Option<tokio::runtime::Handle>,
        config: McpSessionConfig,
    ) -> Self {
        let shared = Arc::new(McpSharedState {
            services,
            export_writer,
            control: Mutex::new(SessionControlState {
                lifecycle: SessionLifecycleState::Uninitialized,
                read_only: config.read_only,
                enabled_toolsets: config.enabled_toolsets,
                client_name: "unknown".to_string(),
                min_log_level: logging::McpLogLevel::Info,
            }),
            cancelled_request_ids: Mutex::new(BTreeSet::new()),
            cancelled_order: Mutex::new(VecDeque::new()),
            active_cancellations: Mutex::new(BTreeMap::new()),
            consumed_token_ids: Mutex::new(BTreeSet::new()),
        });
        Self {
            shared,
            rt_handle,
            fallback_rt: None,
        }
    }

    pub fn shared_state(&self) -> Arc<McpSharedState> {
        Arc::clone(&self.shared)
    }

    pub fn set_read_only(&mut self, read_only: bool) {
        if let Ok(mut ctrl) = self.shared.control.lock() {
            ctrl.read_only = read_only;
        }
    }

    pub fn set_toolsets(&mut self, enabled: BTreeSet<ToolToolset>) {
        if let Ok(mut ctrl) = self.shared.control.lock() {
            ctrl.enabled_toolsets = enabled;
        }
    }

    pub fn lifecycle_state(&self) -> SessionLifecycleState {
        self.shared
            .control
            .lock()
            .map(|c| c.lifecycle)
            .unwrap_or(SessionLifecycleState::Closing)
    }

    pub fn is_shutdown(&self) -> bool {
        self.lifecycle_state() == SessionLifecycleState::Closing
    }

    pub fn actor(&self) -> ApprovalActor {
        let client = self
            .shared
            .control
            .lock()
            .map(|c| c.client_name.clone())
            .unwrap_or_else(|_| "unknown".to_string());
        ApprovalActor::McpAgent { client }
    }

    pub(crate) fn resolve_runtime_handle(
        &mut self,
    ) -> Result<tokio::runtime::Handle, ToolExecError> {
        if let Some(ref handle) = self.rt_handle {
            return Ok(handle.clone());
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            return Ok(handle);
        }
        if self.fallback_rt.is_none() {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .map_err(|e| {
                    ToolExecError::internal(
                        "RUNTIME_INIT_FAILED",
                        format!("failed initializing MCP Tokio runtime: {e}"),
                    )
                })?;
            self.fallback_rt = Some(rt);
        }
        self.fallback_rt
            .as_ref()
            .map(|rt| rt.handle().clone())
            .ok_or_else(|| {
                ToolExecError::internal("RUNTIME_UNAVAILABLE", "MCP Tokio runtime unavailable")
            })
    }

    /// Cancels an active or queued JSON-RPC request by its `requestId` value.
    pub fn cancel_request(&mut self, request_id: &Value) {
        self.shared.cancel_request(request_id);
    }
}

impl McpSharedState {
    pub(crate) fn cancel_request(&self, request_id: &Value) {
        let key = request_id_key(request_id);
        if let Ok(active) = self.active_cancellations.lock() {
            if let Some(flag) = active.get(&key) {
                flag.cancel();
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
            for flag in active.values() {
                flag.cancel();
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
        }
    }
}

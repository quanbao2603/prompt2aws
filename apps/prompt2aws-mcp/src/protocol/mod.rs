//! JSON-RPC 2.0 MCP session state machine, cooperative cancellation, and `Arc<AppServices>` wiring (`AGENTS.md` §10 & §16.0).
//!
//! ZERO `p2a-infrastructure`, `p2a-security`, `p2a-persistence`, or concrete outbound adapter
//! imports live here: every tool dispatches cleanly through `Arc<AppServices>`.

pub mod budget;
pub mod dispatch;
pub mod resources;
pub mod rpc_framing;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use p2a_application::{next_audit_event_id, AppServices};
use p2a_ports::{ApprovalActor, AtomicCancelFlag, AuditEventRecord};
use p2a_schema::ArchitectureDocument;
use serde_json::Value;

pub use budget::{MAX_RESPONSE_BYTES, TARGET_PREVIEW_BYTES};
pub use dispatch::MAX_BATCH_ITEMS;
pub use rpc_framing::{
    json_rpc_line_too_long_error, read_bounded_line, BoundedLine, ToolExecError, MAX_MCP_LINE_BYTES,
};

use crate::protocol::budget::whitelist_audit_details;
use crate::protocol::rpc_framing::request_id_key;
use crate::tools::ToolToolset;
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

/// Stateful per-stdio MCP session maintaining lifecycle state, client identity, cancellation, and policy.
pub struct McpSession {
    pub(crate) services: Arc<AppServices>,
    pub(crate) export_writer: ExportWriteFn,
    pub(crate) rt_handle: Option<tokio::runtime::Handle>,
    pub(crate) fallback_rt: Option<tokio::runtime::Runtime>,
    pub(crate) state: SessionLifecycleState,
    pub(crate) read_only: bool,
    pub(crate) enabled_toolsets: BTreeSet<ToolToolset>,
    pub(crate) client_name: String,
    pub(crate) cancelled_request_ids: BTreeSet<String>,
    pub(crate) cancelled_order: VecDeque<String>,
    pub(crate) active_cancellations: BTreeMap<String, Arc<AtomicCancelFlag>>,
    pub(crate) consumed_token_ids: BTreeSet<String>,
}

impl std::fmt::Debug for McpSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpSession")
            .field("services", &self.services)
            .field("state", &self.state)
            .field("read_only", &self.read_only)
            .field("client_name", &self.client_name)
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
        Self {
            services,
            export_writer,
            rt_handle,
            fallback_rt: None,
            state: SessionLifecycleState::Uninitialized,
            read_only: config.read_only,
            enabled_toolsets: config.enabled_toolsets,
            client_name: "unknown".to_string(),
            cancelled_request_ids: BTreeSet::new(),
            cancelled_order: VecDeque::new(),
            active_cancellations: BTreeMap::new(),
            consumed_token_ids: BTreeSet::new(),
        }
    }

    pub fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
    }

    pub fn set_toolsets(&mut self, enabled: BTreeSet<ToolToolset>) {
        self.enabled_toolsets = enabled;
    }

    pub fn lifecycle_state(&self) -> SessionLifecycleState {
        self.state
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
        let key = request_id_key(request_id);
        if let Some(flag) = self.active_cancellations.get(&key) {
            flag.cancel();
            return;
        }
        if !self.cancelled_request_ids.contains(&key) {
            while self.cancelled_order.len() >= MAX_QUEUED_PRE_CANCEL_IDS {
                if let Some(oldest) = self.cancelled_order.pop_front() {
                    self.cancelled_request_ids.remove(&oldest);
                }
            }
            self.cancelled_order.push_back(key.clone());
            self.cancelled_request_ids.insert(key);
        }
    }

    pub(crate) fn remove_pre_cancelled(&mut self, key: &str) -> bool {
        if self.cancelled_request_ids.remove(key) {
            self.cancelled_order.retain(|item| item != key);
            true
        } else {
            false
        }
    }

    /// True once a JSON-RPC `shutdown` request has transitioned the session to `Closing`.
    pub fn is_shutdown(&self) -> bool {
        self.state == SessionLifecycleState::Closing
    }

    pub fn actor(&self) -> ApprovalActor {
        ApprovalActor::McpAgent {
            client: self.client_name.clone(),
        }
    }

    pub(crate) fn open_document_or_not_found(
        &self,
        document_id: &str,
    ) -> Result<ArchitectureDocument, ToolExecError> {
        self.services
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
        let actor_label = self.actor().audit_label();
        let id = next_audit_event_id(doc_id, &actor_label, action, now);
        let safe_details = whitelist_audit_details(details);
        self.services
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
}

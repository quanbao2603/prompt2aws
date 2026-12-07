//! JSON-RPC 2.0 MCP session state machine, cooperative cancellation, and `Arc<AppServices>` wiring (`AGENTS.md` §10 & §16.0).
//!
//! ZERO `p2a-infrastructure`, `p2a-security`, `p2a-persistence`, or concrete outbound adapter
//! imports live here: every tool dispatches cleanly through `Arc<AppServices>`.

pub mod dispatch;
pub mod rpc_framing;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use p2a_application::{next_audit_event_id, AppServices};
use p2a_ports::{ApprovalActor, AtomicCancelFlag, AuditEventRecord};
use p2a_schema::ArchitectureDocument;
use serde_json::Value;

pub use crate::tools::MCP_TOOL_SCHEMA_VERSION;
pub use rpc_framing::{
    json_rpc_line_too_long_error, read_bounded_line, BoundedLine, MAX_MCP_LINE_BYTES,
};

pub const MCP_RESTORE_RUN_KIND: &str = "mcp_restore_request";
pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

/// Injected path-safe atomic workspace export writer supplied by the composition root (`main.rs`).
pub type ExportWriteFn = Arc<dyn Fn(&Path, &[u8]) -> Result<PathBuf, String> + Send + Sync>;

/// Stateful per-stdio MCP session maintaining client identity, cooperative cancellation, and replay tracking.
pub struct McpSession {
    pub(crate) services: Arc<AppServices>,
    pub(crate) export_writer: ExportWriteFn,
    pub(crate) rt_handle: Option<tokio::runtime::Handle>,
    pub(crate) fallback_rt: Option<tokio::runtime::Runtime>,
    pub(crate) client_name: String,
    pub(crate) shutdown_requested: bool,
    pub(crate) cancelled_request_ids: BTreeSet<String>,
    pub(crate) active_cancellations: BTreeMap<String, Arc<AtomicCancelFlag>>,
    pub(crate) consumed_token_ids: BTreeSet<String>,
}

impl std::fmt::Debug for McpSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpSession")
            .field("services", &self.services)
            .field("client_name", &self.client_name)
            .field("shutdown_requested", &self.shutdown_requested)
            .finish()
    }
}

impl McpSession {
    pub fn new(services: Arc<AppServices>, export_writer: ExportWriteFn) -> Self {
        Self {
            services,
            export_writer,
            rt_handle: None,
            fallback_rt: None,
            client_name: "unknown".to_string(),
            shutdown_requested: false,
            cancelled_request_ids: BTreeSet::new(),
            active_cancellations: BTreeMap::new(),
            consumed_token_ids: BTreeSet::new(),
        }
    }

    /// Creates an `McpSession` wired to a single process-wide shared Tokio runtime handle (`P1-6`).
    pub fn with_runtime_handle(
        services: Arc<AppServices>,
        export_writer: ExportWriteFn,
        rt_handle: tokio::runtime::Handle,
    ) -> Self {
        Self {
            rt_handle: Some(rt_handle),
            ..Self::new(services, export_writer)
        }
    }

    pub(crate) fn resolve_runtime_handle(
        &mut self,
    ) -> Result<tokio::runtime::Handle, (i32, String)> {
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
                    (
                        -32000,
                        format!("failed initializing MCP Tokio runtime: {e}"),
                    )
                })?;
            self.fallback_rt = Some(rt);
        }
        self.fallback_rt
            .as_ref()
            .map(|rt| rt.handle().clone())
            .ok_or_else(|| (-32000, "MCP Tokio runtime unavailable".to_string()))
    }

    /// Cancels an active or queued JSON-RPC request by its `requestId` value (`P1-6`, `P2-2`).
    pub fn cancel_request(&mut self, request_id: &Value) {
        let key = request_id.to_string();
        if let Some(flag) = self.active_cancellations.get(&key) {
            flag.cancel();
        }
        self.cancelled_request_ids.insert(key);
    }

    /// True once a JSON-RPC `shutdown` request has been acknowledged.
    pub fn is_shutdown(&self) -> bool {
        self.shutdown_requested
    }

    pub fn actor(&self) -> ApprovalActor {
        ApprovalActor::McpAgent {
            client: self.client_name.clone(),
        }
    }

    pub(crate) fn open_document_or_not_found(
        &self,
        document_id: &str,
    ) -> Result<ArchitectureDocument, (i32, String)> {
        self.services
            .workspace()
            .open_document(document_id)
            .map_err(|e| (-32000, e.to_string()))?
            .ok_or_else(|| (-32004, format!("document '{document_id}' not found")))
    }

    pub(crate) fn audit(
        &self,
        doc_id: Option<&str>,
        action: &str,
        status: &str,
        details: Value,
        now: u64,
    ) -> Result<(), (i32, String)> {
        let actor_label = self.actor().audit_label();
        let id = next_audit_event_id(doc_id, &actor_label, action, now);
        self.services
            .audit
            .record_event(&AuditEventRecord {
                event_id: id,
                document_id: doc_id.map(str::to_string),
                actor: actor_label,
                action: action.to_string(),
                status: status.to_string(),
                details_redacted: details,
                created_at_epoch_secs: now,
            })
            .map_err(|e| (-32000, format!("failed recording MCP audit event: {e}")))
    }
}

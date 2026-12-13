//! Library-only MCP `2026-07-28` Streamable HTTP bridge for `prompt2aws-server` (`M3-3`, `ADR-020`).
//!
//! Exposes a framework-agnostic async handler for a single `POST /mcp` endpoint without pulling
//! `axum`, `hyper`, or `tower` into `prompt2aws-mcp` (Gate 1/2 clean).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use p2a_application::{
    AppServices, ApplicationError, EffectiveMcpPolicy, LoopbackRuntimeDescriptor,
};
use p2a_ports::{ApprovalActor, AtomicCancelFlag};
use serde_json::{json, Value};
use tokio::sync::{mpsc, Semaphore};

use crate::protocol::dispatch::{extract_progress_token, is_async_work, QueuedWorkItem};
use crate::protocol::era::{
    handle_server_discover, resolve_modern_stateless_era, ProtocolEra, MCP_MODERN_PROTOCOL_VERSION,
};
use crate::protocol::http_bridge_exec::{
    clone_scratch_control, handle_http_subscriptions_listen, run_http_work_with_deadline,
    spawn_http_sse_work, HttpInflightGuard, InflightCancelMap, UiClientCache,
};
pub use crate::protocol::http_bridge_validate::MAX_MCP_HTTP_BODY_BYTES;
use crate::protocol::http_bridge_validate::{
    cap_http_json_reply, reject, sanitize_http_client_label, validate_http_request,
};
use crate::protocol::logging::apply_logging_set_level;
use crate::protocol::policy_loader::load_workspace_policy;
use crate::protocol::rpc_framing::{json_rpc_error_value, request_id_key};
use crate::protocol::subscriptions_wal::handle_subscription_control_rpc;
use crate::protocol::{
    ExportWriteFn, McpExecutionContext, McpSession, McpSessionConfig, McpSharedState,
    SubscriptionManager, ToolProfile, ToolToolset, DEFAULT_DEADLINE_SECS, DEFAULT_MAX_ACTIVE,
};

/// Configuration for [`McpHttpBridge`] bound inside `prompt2aws-server` (`M3-3`).
#[derive(Debug, Clone)]
pub struct McpHttpConfig {
    pub workspace_root: PathBuf,
    pub read_only: bool,
    pub enabled_toolsets: BTreeSet<ToolToolset>,
    pub tool_profile: ToolProfile,
    pub enable_mcp_apps: bool,
    pub deadline_secs: u64,
    pub max_concurrent_requests: usize,
    pub runtime_descriptor: Option<LoopbackRuntimeDescriptor>,
}

impl McpHttpConfig {
    pub fn new(workspace_root: impl Into<PathBuf>) -> Self {
        Self {
            workspace_root: workspace_root.into(),
            read_only: false,
            enabled_toolsets: ToolToolset::all(),
            tool_profile: ToolProfile::Full,
            enable_mcp_apps: false,
            deadline_secs: DEFAULT_DEADLINE_SECS,
            max_concurrent_requests: DEFAULT_MAX_ACTIVE,
            runtime_descriptor: None,
        }
    }
}

impl Default for McpHttpConfig {
    fn default() -> Self {
        Self::new(".")
    }
}

/// Framework-agnostic HTTP `POST /mcp` request input passed from `prompt2aws-server`.
#[derive(Debug, Clone, Default)]
pub struct McpHttpRequest {
    pub body: Vec<u8>,
    pub content_type: Option<String>,
    pub accept: Option<String>,
    pub mcp_protocol_version: Option<String>,
    pub mcp_method: Option<String>,
    pub mcp_name: Option<String>,
    pub client_label: Option<String>,
}

/// Single SSE frame emitted by [`McpHttpResponse::SseStream`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpHttpSseItem {
    pub event: &'static str,
    pub data: String,
}

/// Successful HTTP `POST /mcp` outcome mapped to HTTP 202, JSON 200, or SSE 200 by the server.
#[derive(Debug)]
pub enum McpHttpResponse {
    AcceptedNotification,
    Json(Value),
    SseStream(mpsc::Receiver<McpHttpSseItem>),
}

/// Pre-JSON-RPC HTTP status rejection (400/406/413/415/429).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpHttpRejection {
    pub status_code: u16,
    pub code: String,
    pub message: String,
}

/// Stateless `2026-07-28` MCP Streamable HTTP bridge bound to one workspace & `Arc<AppServices>`.
#[derive(Debug)]
pub struct McpHttpBridge {
    shared: Arc<McpSharedState>,
    request_semaphore: Arc<Semaphore>,
    deadline: Duration,
    ui_clients: Mutex<UiClientCache>,
    http_inflight: Mutex<InflightCancelMap>,
    next_uid: AtomicU64,
}

impl McpHttpBridge {
    /// Builds an [`McpHttpBridge`], loading `.prompt2aws/mcp-policy.yaml` fail-closed.
    pub fn new(
        services: Arc<AppServices>,
        export_writer: ExportWriteFn,
        config: McpHttpConfig,
    ) -> Result<Self, ApplicationError> {
        let policy = load_workspace_policy(&config.workspace_root)?;
        let mut session = McpSession::with_config(
            services,
            export_writer,
            tokio::runtime::Handle::try_current().ok(),
            McpSessionConfig {
                read_only: config.read_only,
                enabled_toolsets: config.enabled_toolsets,
                tool_profile: config.tool_profile,
            },
        )
        .with_workspace_root(config.workspace_root)
        .with_mcp_apps_enabled(config.enable_mcp_apps)
        .with_workspace_policy(policy.as_ref())?;
        if let Some(desc) = config.runtime_descriptor {
            session = session.with_runtime_descriptor(desc);
        }
        let shared = session.shared_state();
        shared.subscriptions.rearm();
        let max_req = config.max_concurrent_requests.clamp(1, 32);
        let deadline = Duration::from_secs(config.deadline_secs.clamp(5, 600));
        Ok(Self {
            shared,
            request_semaphore: Arc::new(Semaphore::new(max_req)),
            deadline,
            ui_clients: Mutex::new(UiClientCache::default()),
            http_inflight: Mutex::new(BTreeMap::new()),
            next_uid: AtomicU64::new(1),
        })
    }

    pub fn effective_policy(&self) -> EffectiveMcpPolicy {
        self.shared.exec_ctx().effective_policy()
    }

    pub fn subscriptions(&self) -> Arc<SubscriptionManager> {
        Arc::clone(&self.shared.subscriptions)
    }

    pub fn set_runtime_descriptor(&self, descriptor: LoopbackRuntimeDescriptor) {
        if let Ok(mut guard) = self.shared.runtime_descriptor_override.lock() {
            *guard = Some(descriptor);
        }
    }

    pub async fn shutdown_and_await(&self) {
        self.shared.cancel_all_active();
        if let Ok(guard) = self.http_inflight.lock() {
            for list in guard.values() {
                for (_, flag) in list {
                    flag.cancel();
                }
            }
        }
        self.shared.subscriptions.shutdown_and_await().await;
    }

    /// Processes a single MCP `2026-07-28` `POST /mcp` request (JSON 200, 202 notification, or SSE 200).
    pub async fn handle_post(
        &self,
        req: McpHttpRequest,
        cancel: Arc<AtomicCancelFlag>,
    ) -> Result<McpHttpResponse, McpHttpRejection> {
        let validated = validate_http_request(&req)?;
        let client_label = sanitize_http_client_label(req.client_label.as_deref());
        let Some(req_id) = validated.id.clone() else {
            return self.handle_http_notification(
                &client_label,
                &validated.method,
                &validated.params,
            );
        };

        if matches!(
            validated.method.as_str(),
            "initialize"
                | "resources/subscribe"
                | "resources/unsubscribe"
                | "roots/list"
                | "shutdown"
        ) {
            return Ok(McpHttpResponse::Json(json_rpc_error_value(
                req_id,
                -32601,
                &format!(
                    "method '{}' is unavailable on HTTP /mcp ({})",
                    validated.method, MCP_MODERN_PROTOCOL_VERSION
                ),
            )));
        }

        if validated.method == "server/discover" {
            return Ok(McpHttpResponse::Json(cap_http_json_reply(
                self.handle_http_discover(&client_label, &req_id, &validated.params),
            )));
        }

        if let Err(err_reply) = resolve_modern_stateless_era(&req_id, &validated.params) {
            return Ok(McpHttpResponse::Json(cap_http_json_reply(err_reply)));
        }

        let permit = self
            .request_semaphore
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                reject(
                    429,
                    "TOO_MANY_CONCURRENT_REQUESTS",
                    "MCP HTTP bridge busy; retry shortly",
                )
            })?;

        let ctx = self.make_http_context(&client_label);
        if validated.method == "subscriptions/listen" {
            return handle_http_subscriptions_listen(
                &self.shared,
                ctx,
                &client_label,
                req_id,
                validated,
                permit,
                cancel,
            )
            .await;
        }

        let owner_key = format!("http:{client_label}");
        if validated.method == "logging/setLevel" {
            return Ok(McpHttpResponse::Json(
                self.handle_http_log_level(&req_id, &validated.params),
            ));
        }
        if matches!(
            validated.method.as_str(),
            "subscriptions/unsubscribe" | "subscriptions/cancel"
        ) {
            let reply = match handle_subscription_control_rpc(
                &self.shared,
                &owner_key,
                ProtocolEra::Modern20260728,
                &validated.method,
                &validated.params,
            ) {
                Ok(v) => json!({ "jsonrpc": "2.0", "id": req_id, "result": v }),
                Err((code, msg)) => json_rpc_error_value(req_id, code, &msg),
            };
            return Ok(McpHttpResponse::Json(cap_http_json_reply(reply)));
        }

        let uid = self.next_uid.fetch_add(1, Ordering::Relaxed);
        let req_key = request_id_key(&req_id);
        let inflight_key = (client_label, req_key.clone());
        if let Ok(mut guard) = self.http_inflight.lock() {
            guard
                .entry(inflight_key.clone())
                .or_default()
                .push((uid, Arc::clone(&cancel)));
        }
        let _inflight_guard = HttpInflightGuard {
            map: &self.http_inflight,
            key: inflight_key,
            uid,
        };

        let work = QueuedWorkItem {
            req_id: req_id.clone(),
            req_key: format!("http_uid_{uid}"),
            method: validated.method,
            params: validated.params,
            protocol_era: ProtocolEra::Modern20260728,
            cancel_flag: Arc::clone(&cancel),
            progress_token: None,
            ctx,
        };
        let progress_token = extract_progress_token(&work.params);
        let use_sse = validated.accepts_sse
            && (!validated.accepts_json || (progress_token.is_some() && is_async_work(&work)));

        if use_sse {
            drop(_inflight_guard);
            return Ok(spawn_http_sse_work(
                work,
                self.deadline,
                permit,
                cancel,
                progress_token,
            ));
        }

        let _permit = permit;
        let reply = run_http_work_with_deadline(work, self.deadline, cancel, None).await;
        match reply {
            Some(v) => Ok(McpHttpResponse::Json(cap_http_json_reply(v))),
            None => Ok(McpHttpResponse::Json(json_rpc_error_value(
                req_id,
                -32001,
                "Request cancelled",
            ))),
        }
    }

    fn handle_http_notification(
        &self,
        client_label: &str,
        method: &str,
        params: &Value,
    ) -> Result<McpHttpResponse, McpHttpRejection> {
        if method == "notifications/initialized" {
            return Err(reject(
                400,
                "LEGACY_ERA_REJECTED",
                "notifications/initialized is legacy 2025-03-26 only and invalid on HTTP /mcp",
            ));
        }
        if method == "notifications/cancelled" {
            if let Some(req_id) = params.get("requestId") {
                let key = (client_label.to_string(), request_id_key(req_id));
                if let Ok(guard) = self.http_inflight.lock() {
                    if let Some(list) = guard.get(&key) {
                        for (_, flag) in list {
                            flag.cancel();
                        }
                    }
                }
            }
        }
        Ok(McpHttpResponse::AcceptedNotification)
    }

    fn handle_http_discover(&self, client_label: &str, req_id: &Value, params: &Value) -> Value {
        let Some(mut scratch) = clone_scratch_control(&self.shared, client_label) else {
            return json_rpc_error_value(req_id.clone(), -32603, "internal control lock error");
        };
        let reply = handle_server_discover(&mut scratch, req_id, params);
        if reply.get("result").is_some() {
            if let Ok(mut cache) = self.ui_clients.lock() {
                cache.record(client_label, scratch.client_supports_mcp_apps);
            }
        }
        reply
    }

    fn handle_http_log_level(&self, req_id: &Value, params: &Value) -> Value {
        let Some(mut scratch) = clone_scratch_control(&self.shared, "http") else {
            return json_rpc_error_value(req_id.clone(), -32603, "internal control lock error");
        };
        match apply_logging_set_level(&mut scratch, params) {
            Ok(v) => json!({ "jsonrpc": "2.0", "id": req_id, "result": v }),
            Err((code, msg)) => json_rpc_error_value(req_id.clone(), code, &msg),
        }
    }

    fn make_http_context(&self, client_label: &str) -> McpExecutionContext {
        let ui_supported = self
            .ui_clients
            .lock()
            .map(|c| c.get(client_label))
            .unwrap_or(false);
        McpExecutionContext {
            shared: Arc::clone(&self.shared),
            actor: ApprovalActor::McpAgent {
                client: client_label.to_string(),
            },
            client_ui_override: Some(ui_supported),
        }
    }
}

//! Library-only MCP `2026-07-28` Streamable HTTP bridge for `prompt2aws-server` (`M3-3`, `ADR-020`, `S4-2`).
//!
//! Exposes a framework-agnostic async handler for a single `POST /mcp` endpoint without pulling
//! `axum`, `hyper`, or `tower` into `prompt2aws-mcp` (Gate 1/2 clean).
//! Delegates HTTP sessions, SSE stream permits, policy, subscriptions, and cancellation to
//! `McpSharedState`'s 4 narrow subsystems (`HttpSessionStore`, `McpPolicyGuard`,
//! `McpSubscriptionHub`, `McpProgressTracker`).

use std::sync::Arc;
use std::time::Duration;

use p2a_application::{
    AppServices, ApplicationError, EffectiveMcpPolicy, LoopbackRuntimeDescriptor,
};
use p2a_ports::{ApprovalActor, AtomicCancelFlag};
use serde_json::{json, Value};

use crate::protocol::dispatch::{extract_progress_token, is_async_work, QueuedWorkItem};
use crate::protocol::era::{
    extract_modern_client_name, handle_server_discover, resolve_modern_stateless_era, ProtocolEra,
    MCP_MODERN_PROTOCOL_VERSION,
};
use crate::protocol::http_bridge_exec::{
    handle_http_subscriptions_listen, run_http_work_with_deadline, spawn_http_sse_work,
};
use crate::protocol::http_bridge_legacy::{
    handle_legacy_delete, handle_legacy_get, handle_legacy_post, shutdown_all_legacy,
};
pub use crate::protocol::http_bridge_types::{
    McpHttpConfig, McpHttpRejection, McpHttpRequest, McpHttpResponse, McpHttpSseItem,
    McpHttpSseRequest,
};
pub use crate::protocol::http_bridge_validate::MAX_MCP_HTTP_BODY_BYTES;
use crate::protocol::http_bridge_validate::{
    cap_http_json_reply, reject, sanitize_http_client_label, validate_http_request_envelope,
    validate_mcp_headers,
};
use crate::protocol::http_session_store::HttpSessionStore;
use crate::protocol::logging::apply_logging_set_level;
use crate::protocol::policy_guard::McpPolicyGuard;
use crate::protocol::policy_loader::load_workspace_policy;
use crate::protocol::progress_tracker::McpProgressTracker;
use crate::protocol::rpc_framing::{json_rpc_error_value, request_id_key};
use crate::protocol::{
    ExportWriteFn, McpCancelSignal, McpExecutionContext, McpSession, McpSessionConfig,
    McpSharedState, McpSubscriptionHub, SubscriptionManager,
};

/// Stateless `2026-07-28` MCP Streamable HTTP bridge bound to one workspace & `Arc<AppServices>`.
#[derive(Debug)]
pub struct McpHttpBridge {
    shared: Arc<McpSharedState>,
    deadline: Duration,
    enable_mcp_http_legacy: bool,
}

impl McpHttpBridge {
    /// Builds an [`McpHttpBridge`], loading `.prompt2aws/mcp-policy.yaml` fail-closed.
    pub fn new(
        services: Arc<AppServices>,
        export_writer: ExportWriteFn,
        config: McpHttpConfig,
    ) -> Result<Self, ApplicationError> {
        let policy = load_workspace_policy(&services)?;
        let mut session = McpSession::with_config_and_http_concurrency(
            services,
            export_writer,
            tokio::runtime::Handle::try_current().ok(),
            McpSessionConfig {
                read_only: config.read_only,
                enabled_toolsets: config.enabled_toolsets,
                tool_profile: config.tool_profile,
            },
            config.max_concurrent_requests,
        )
        .with_workspace_root(config.workspace_root)
        .with_mcp_apps_enabled(config.enable_mcp_apps)
        .with_workspace_policy(policy.as_ref())?;
        if let Some(desc) = config.runtime_descriptor {
            session = session.with_runtime_descriptor(desc);
        }
        let shared = session.shared_state();
        shared.subscriptions().rearm();
        let deadline = Duration::from_secs(config.deadline_secs.clamp(5, 600));
        Ok(Self {
            shared,
            deadline,
            enable_mcp_http_legacy: config.enable_mcp_http_legacy,
        })
    }

    pub fn is_legacy_enabled(&self) -> bool {
        self.enable_mcp_http_legacy
    }

    pub fn effective_policy(&self) -> EffectiveMcpPolicy {
        self.shared.policy().effective_policy()
    }

    pub fn subscriptions(&self) -> Arc<SubscriptionManager> {
        Arc::clone(self.shared.subscriptions())
    }

    pub fn subscription_hub(&self) -> &Arc<McpSubscriptionHub> {
        self.shared.subscriptions()
    }

    pub fn sessions(&self) -> &Arc<HttpSessionStore> {
        self.shared.sessions()
    }

    pub fn policy(&self) -> &Arc<McpPolicyGuard> {
        self.shared.policy()
    }

    pub fn progress(&self) -> &Arc<McpProgressTracker> {
        self.shared.progress()
    }

    pub fn set_runtime_descriptor(&self, descriptor: LoopbackRuntimeDescriptor) {
        self.shared.policy().set_runtime_descriptor(descriptor);
    }

    pub async fn shutdown_and_await(&self) {
        shutdown_all_legacy(&self.shared);
        self.shared.cancel_all_active();
        self.shared.sessions().cancel_all_inflight();
        self.shared.subscriptions().shutdown_and_await().await;
    }

    /// Handles opt-in legacy `GET /mcp` SSE stream when `--enable-mcp-http-legacy` is enabled.
    pub fn handle_legacy_get(
        &self,
        req: McpHttpSseRequest,
        cancel: Arc<AtomicCancelFlag>,
    ) -> Result<McpHttpResponse, McpHttpRejection> {
        if !self.enable_mcp_http_legacy {
            return Err(reject(
                405,
                "METHOD_NOT_ALLOWED",
                "GET /mcp requires --enable-mcp-http-legacy",
            ));
        }
        handle_legacy_get(&self.shared, &req, cancel)
    }

    /// Handles opt-in legacy `DELETE /mcp` session termination when `--enable-mcp-http-legacy` is enabled.
    pub fn handle_legacy_delete(&self, session_id: Option<&str>) -> Result<(), McpHttpRejection> {
        if !self.enable_mcp_http_legacy {
            return Err(reject(
                405,
                "METHOD_NOT_ALLOWED",
                "DELETE /mcp requires --enable-mcp-http-legacy",
            ));
        }
        handle_legacy_delete(&self.shared, session_id)
    }

    /// Processes a single MCP `2026-07-28` `POST /mcp` request (JSON 200, 202 notification, or SSE 200),
    /// delegating to isolated legacy sessions only when `enable_mcp_http_legacy` is true.
    pub async fn handle_post(
        &self,
        req: McpHttpRequest,
        cancel: Arc<AtomicCancelFlag>,
    ) -> Result<McpHttpResponse, McpHttpRejection> {
        let validated = validate_http_request_envelope(&req)?;
        if self.enable_mcp_http_legacy
            && (req.mcp_session_id.is_some()
                || (validated.id.is_some() && validated.method == "initialize"))
        {
            return handle_legacy_post(&self.shared, &req, validated, self.deadline, cancel).await;
        }
        validate_mcp_headers(
            &req,
            validated.id.is_some(),
            &validated.method,
            &validated.params,
        )?;
        let mut client_label = sanitize_http_client_label(req.client_label.as_deref());
        if req.client_label.is_none() {
            if let Some(meta_client) = extract_modern_client_name(&validated.params) {
                client_label = meta_client;
            }
        }
        let Some(req_id) = validated.id.clone() else {
            return self.handle_http_notification(&validated.method);
        };

        if matches!(
            validated.method.as_str(),
            "initialize"
                | "resources/subscribe"
                | "resources/unsubscribe"
                | "subscriptions/unsubscribe"
                | "subscriptions/cancel"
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

        self.shared.refresh_workspace_policy();
        let ctx = self.make_http_context(&client_label);
        let cancel_signal = McpCancelSignal::from_flag(cancel);
        if validated.method == "subscriptions/listen" {
            let sub_permit = self.shared.sessions().try_acquire_subscription_permit()?;
            return handle_http_subscriptions_listen(
                &self.shared,
                ctx,
                &client_label,
                req_id,
                validated,
                sub_permit,
                cancel_signal,
            )
            .await;
        }

        let permit = self.shared.sessions().try_acquire_request_permit()?;

        if validated.method == "logging/setLevel" {
            return Ok(McpHttpResponse::Json(
                self.handle_http_log_level(&req_id, &validated.params),
            ));
        }

        let req_key = request_id_key(&req_id);
        let (uid, inflight_guard) =
            self.shared
                .sessions()
                .register_inflight(client_label, req_key, cancel_signal.clone());

        let work = QueuedWorkItem {
            req_id: req_id.clone(),
            req_key: format!("http_uid_{uid}"),
            method: validated.method,
            params: validated.params,
            protocol_era: ProtocolEra::Modern20260728,
            cancel_signal: cancel_signal.clone(),
            progress_token: None,
            ctx,
        };
        let progress_token = extract_progress_token(&work.params);
        let use_sse = validated.accepts_sse
            && (!validated.accepts_json || (progress_token.is_some() && is_async_work(&work)));

        if use_sse {
            return Ok(spawn_http_sse_work(
                work,
                self.deadline,
                permit,
                inflight_guard,
                cancel_signal,
                progress_token,
            ));
        }

        let _inflight_guard = inflight_guard;
        let _permit = permit;
        let reply = run_http_work_with_deadline(work, self.deadline, cancel_signal, None).await;
        match reply {
            Some(v) => Ok(McpHttpResponse::Json(cap_http_json_reply(v))),
            None => Ok(McpHttpResponse::Json(json_rpc_error_value(
                req_id,
                -32001,
                "Request cancelled",
            ))),
        }
    }

    fn handle_http_notification(&self, method: &str) -> Result<McpHttpResponse, McpHttpRejection> {
        if method == "notifications/initialized" {
            return Err(reject(
                400,
                "LEGACY_ERA_REJECTED",
                "notifications/initialized is legacy 2025-03-26 only and invalid on HTTP /mcp",
            ));
        }
        // Modern HTTP `2026-07-28` cancels in-flight SSE requests by closing the stream (`CancelOnDrop`).
        Ok(McpHttpResponse::AcceptedNotification)
    }

    fn handle_http_discover(&self, client_label: &str, req_id: &Value, params: &Value) -> Value {
        let Some(mut scratch) = self.shared.policy().clone_scratch_control(client_label) else {
            return json_rpc_error_value(req_id.clone(), -32603, "internal control lock error");
        };
        handle_server_discover(&mut scratch, req_id, params)
    }

    fn handle_http_log_level(&self, req_id: &Value, params: &Value) -> Value {
        let Some(mut scratch) = self.shared.policy().clone_scratch_control("http") else {
            return json_rpc_error_value(req_id.clone(), -32603, "internal control lock error");
        };
        match apply_logging_set_level(&mut scratch, params) {
            Ok(v) => json!({ "jsonrpc": "2.0", "id": req_id, "result": v }),
            Err((code, msg)) => json_rpc_error_value(req_id.clone(), code, &msg),
        }
    }

    fn make_http_context(&self, client_label: &str) -> McpExecutionContext {
        McpExecutionContext {
            shared: Arc::clone(&self.shared),
            actor: ApprovalActor::McpAgent {
                client: client_label.to_string(),
            },
            legacy_mcp_apps_override: None,
        }
    }
}

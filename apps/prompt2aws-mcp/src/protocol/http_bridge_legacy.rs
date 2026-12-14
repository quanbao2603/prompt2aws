//! Opt-in isolated Streamable HTTP legacy (`2025-06-18` / `2025-03-26`) session adapter
//! (`ADR-020` §1.5, `P2-1`). Strictly unmounted unless `--enable-mcp-http-legacy` is set.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use p2a_ports::{ApprovalActor, AtomicCancelFlag};
use serde_json::{json, Value};
use tokio::sync::{mpsc, Notify, Semaphore};

use crate::protocol::dispatch::{extract_progress_token, is_async_work, QueuedWorkItem};
use crate::protocol::era::{
    handle_legacy_initialize, ProtocolEra, MCP_MODERN_PROTOCOL_VERSION, META_PROTOCOL_VERSION_KEY,
};
use crate::protocol::http_bridge::{
    McpHttpRejection, McpHttpRequest, McpHttpResponse, McpHttpSseRequest,
};
use crate::protocol::http_bridge_exec::{
    clone_scratch_control, run_http_work_with_deadline, spawn_http_sse_work, HttpInflightGuard,
    InflightCancelMap,
};
use crate::protocol::http_bridge_legacy_sse::{
    delete_legacy_session, generate_legacy_session_id, handle_legacy_http_subscription,
    legacy_owner_key, lookup_and_validate_session, reap_expired_sessions, spawn_legacy_sse_pump,
    validate_session_id_header, LegacySessionEntry, MAX_LEGACY_HTTP_SESSIONS,
};
use crate::protocol::http_bridge_validate::{
    cap_http_json_reply, reject, sanitize_http_client_label, ValidatedHttpRpc,
};
use crate::protocol::logging::apply_logging_set_level;
use crate::protocol::rpc_framing::{
    is_valid_request_id, json_rpc_error_value, request_id_key, unix_now_secs,
};
use crate::protocol::{
    McpCancelSignal, McpExecutionContext, McpSharedState, SessionLifecycleState,
};

const LEGACY_SUB_CHANNEL_CAPACITY: usize = 32;

#[derive(Debug)]
pub(crate) struct LegacyHttpBridgeState {
    sessions: Arc<Mutex<BTreeMap<String, LegacySessionEntry>>>,
}

impl LegacyHttpBridgeState {
    pub(crate) fn new() -> Self {
        Self {
            sessions: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    pub(crate) fn shutdown_all(&self, shared: &McpSharedState) {
        let removed_ids: Vec<(String, Arc<Notify>)> = self
            .sessions
            .lock()
            .map(|mut map| {
                std::mem::take(&mut *map)
                    .into_iter()
                    .map(|(id, entry)| (id, entry.stream_cancel))
                    .collect()
            })
            .unwrap_or_default();
        for (sid, cancel) in removed_ids {
            cancel.notify_waiters();
            shared
                .subscriptions
                .unregister_owner(&legacy_owner_key(&sid));
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn handle_post(
        &self,
        shared: &Arc<McpSharedState>,
        req: &McpHttpRequest,
        validated: ValidatedHttpRpc,
        request_semaphore: &Arc<Semaphore>,
        http_inflight: &Arc<Mutex<InflightCancelMap>>,
        next_uid: &AtomicU64,
        deadline: Duration,
        cancel: Arc<AtomicCancelFlag>,
    ) -> Result<McpHttpResponse, McpHttpRejection> {
        if validated
            .params
            .get("_meta")
            .and_then(|m| m.get(META_PROTOCOL_VERSION_KEY))
            .is_some()
        {
            return Err(reject(
                400,
                "HEADER_MISMATCH",
                "legacy HTTP session requests cannot carry modern _meta protocolVersion",
            ));
        }

        if req.mcp_session_id.is_none()
            && validated.id.is_some()
            && validated.method == "initialize"
        {
            return self.handle_initialize(shared, req, validated);
        }

        let raw_sid = req.mcp_session_id.as_deref().ok_or_else(|| {
            reject(
                400,
                "HEADER_MISMATCH",
                "missing Mcp-Session-Id header on legacy HTTP request",
            )
        })?;
        let sid = validate_session_id_header(raw_sid)?;
        let (era, lifecycle, client_label, apps_active, sub_tx) = lookup_and_validate_session(
            &self.sessions,
            shared,
            &sid,
            req.mcp_protocol_version.as_deref(),
            &validated.method,
            unix_now_secs(),
        )?;

        let Some(req_id) = validated.id.clone() else {
            return self.handle_notification(
                &sid,
                &validated.method,
                &validated.params,
                http_inflight,
            );
        };

        if lifecycle != SessionLifecycleState::Ready {
            return Ok(McpHttpResponse::LegacySessionJson {
                value: json_rpc_error_value(
                    req_id,
                    -32600,
                    "legacy MCP session is not ready; send notifications/initialized first",
                ),
                session_id: sid,
            });
        }

        if matches!(
            validated.method.as_str(),
            "initialize"
                | "server/discover"
                | "subscriptions/listen"
                | "subscriptions/unsubscribe"
                | "subscriptions/cancel"
                | "roots/list"
                | "shutdown"
        ) {
            return Ok(McpHttpResponse::LegacySessionJson {
                value: json_rpc_error_value(
                    req_id,
                    -32601,
                    &format!(
                        "method '{}' is unavailable in legacy HTTP session ({})",
                        validated.method,
                        era.as_str()
                    ),
                ),
                session_id: sid,
            });
        }

        if validated.method == "ping" {
            return Ok(McpHttpResponse::LegacySessionJson {
                value: json!({ "jsonrpc": "2.0", "id": req_id, "result": { "status": "ok" } }),
                session_id: sid,
            });
        }

        if validated.method == "logging/setLevel" {
            let reply = self.update_session_log_level(&sid, &req_id, &validated.params);
            return Ok(McpHttpResponse::LegacySessionJson {
                value: cap_http_json_reply(reply),
                session_id: sid,
            });
        }

        if matches!(
            validated.method.as_str(),
            "resources/subscribe" | "resources/unsubscribe"
        ) {
            let reply = handle_legacy_http_subscription(
                shared,
                &sid,
                &req_id,
                &validated.method,
                &validated.params,
                sub_tx,
            );
            return Ok(McpHttpResponse::LegacySessionJson {
                value: cap_http_json_reply(reply),
                session_id: sid,
            });
        }

        let permit = request_semaphore.clone().try_acquire_owned().map_err(|_| {
            reject(
                429,
                "TOO_MANY_CONCURRENT_REQUESTS",
                "MCP HTTP bridge busy; retry shortly",
            )
        })?;

        let cancel_signal = McpCancelSignal::from_flag(cancel);
        let uid = next_uid.fetch_add(1, Ordering::Relaxed);
        let owner = legacy_owner_key(&sid);
        let inflight_key = (owner, request_id_key(&req_id));
        if let Ok(mut guard) = http_inflight.lock() {
            guard
                .entry(inflight_key.clone())
                .or_default()
                .push((uid, cancel_signal.clone()));
        }
        let inflight_guard = HttpInflightGuard {
            map: Arc::clone(http_inflight),
            key: inflight_key,
            uid,
        };

        let ctx = McpExecutionContext {
            shared: Arc::clone(shared),
            actor: ApprovalActor::McpAgent {
                client: client_label,
            },
            legacy_mcp_apps_override: Some(apps_active),
        };
        let work = QueuedWorkItem {
            req_id: req_id.clone(),
            req_key: format!("http_legacy_uid_{uid}"),
            method: validated.method,
            params: validated.params,
            protocol_era: era,
            cancel_signal: cancel_signal.clone(),
            progress_token: None,
            ctx,
        };
        let progress_token = extract_progress_token(&work.params);
        let use_sse = validated.accepts_sse
            && (!validated.accepts_json || (progress_token.is_some() && is_async_work(&work)));

        if use_sse {
            let resp = spawn_http_sse_work(
                work,
                deadline,
                permit,
                inflight_guard,
                cancel_signal,
                progress_token,
            );
            return match resp {
                McpHttpResponse::SseStream(rx) => Ok(McpHttpResponse::LegacySseStream {
                    rx,
                    session_id: sid,
                }),
                other => Ok(other),
            };
        }

        let _inflight_guard = inflight_guard;
        let _permit = permit;
        let reply = run_http_work_with_deadline(work, deadline, cancel_signal, None).await;
        match reply {
            Some(v) => Ok(McpHttpResponse::LegacySessionJson {
                value: cap_http_json_reply(v),
                session_id: sid,
            }),
            None => Ok(McpHttpResponse::LegacySessionJson {
                value: json_rpc_error_value(req_id, -32001, "Request cancelled"),
                session_id: sid,
            }),
        }
    }

    pub(crate) fn handle_get(
        &self,
        shared: &McpSharedState,
        req: &McpHttpSseRequest,
        cancel: Arc<AtomicCancelFlag>,
    ) -> Result<McpHttpResponse, McpHttpRejection> {
        spawn_legacy_sse_pump(&self.sessions, shared, req, cancel)
    }

    pub(crate) fn handle_delete(
        &self,
        shared: &McpSharedState,
        http_inflight: &Arc<Mutex<InflightCancelMap>>,
        session_id: Option<&str>,
    ) -> Result<(), McpHttpRejection> {
        delete_legacy_session(&self.sessions, shared, http_inflight, session_id)
    }

    fn handle_initialize(
        &self,
        shared: &McpSharedState,
        req: &McpHttpRequest,
        validated: ValidatedHttpRpc,
    ) -> Result<McpHttpResponse, McpHttpRejection> {
        let req_id = validated.id.unwrap_or(Value::Null);
        if req.mcp_protocol_version.as_deref().map(str::trim) == Some(MCP_MODERN_PROTOCOL_VERSION) {
            return Err(reject(
                400,
                "HEADER_MISMATCH",
                "legacy initialize cannot specify modern 2026-07-28 MCP-Protocol-Version",
            ));
        }
        let client_fallback = sanitize_http_client_label(req.client_label.as_deref());
        let mut scratch = clone_scratch_control(shared, &client_fallback).ok_or_else(|| {
            reject(
                500,
                "SESSION_LOCK_ERROR",
                "internal control lock error during legacy initialize",
            )
        })?;
        scratch.lifecycle = SessionLifecycleState::Uninitialized;
        scratch.negotiated_initialize_era = ProtocolEra::Initialize20250618;
        scratch.discovery_seen = false;
        scratch.client_supports_mcp_apps = false;

        let reply = handle_legacy_initialize(&mut scratch, &req_id, &validated.params);
        if reply.get("error").is_some() {
            return Ok(McpHttpResponse::Json(cap_http_json_reply(reply)));
        }

        let sid = generate_legacy_session_id()?;
        let now = unix_now_secs();
        let (sub_tx, sub_rx) = mpsc::channel(LEGACY_SUB_CHANNEL_CAPACITY);
        let client_label = if scratch.client_name != "unknown" && !scratch.client_name.is_empty() {
            scratch.client_name.clone()
        } else {
            client_fallback
        };
        let mut map = self
            .sessions
            .lock()
            .map_err(|_| reject(500, "SESSION_LOCK_ERROR", "legacy session lock error"))?;
        reap_expired_sessions(&mut map, shared, now);
        if map.len() >= MAX_LEGACY_HTTP_SESSIONS {
            return Err(reject(
                429,
                "TOO_MANY_LEGACY_SESSIONS",
                "maximum concurrent legacy HTTP MCP sessions reached",
            ));
        }
        map.insert(
            sid.clone(),
            LegacySessionEntry {
                control: scratch,
                client_label,
                last_seen_secs: now,
                sub_tx,
                sub_rx: Some(sub_rx),
                stream_cancel: Arc::new(Notify::new()),
            },
        );
        Ok(McpHttpResponse::LegacySessionJson {
            value: cap_http_json_reply(reply),
            session_id: sid,
        })
    }

    fn handle_notification(
        &self,
        sid: &str,
        method: &str,
        params: &Value,
        http_inflight: &Arc<Mutex<InflightCancelMap>>,
    ) -> Result<McpHttpResponse, McpHttpRejection> {
        if method == "notifications/initialized" {
            if let Ok(mut map) = self.sessions.lock() {
                if let Some(entry) = map.get_mut(sid) {
                    if entry.control.lifecycle == SessionLifecycleState::Initializing {
                        entry.control.lifecycle = SessionLifecycleState::Ready;
                    }
                    entry.last_seen_secs = unix_now_secs();
                }
            }
        } else if method == "notifications/cancelled" {
            if let Some(req_id_val) = params.get("requestId") {
                if is_valid_request_id(req_id_val) {
                    let key = (legacy_owner_key(sid), request_id_key(req_id_val));
                    if let Ok(guard) = http_inflight.lock() {
                        if let Some(list) = guard.get(&key) {
                            for (_, sig) in list {
                                sig.cancel();
                            }
                        }
                    }
                }
            }
        }
        Ok(McpHttpResponse::LegacySessionAccepted {
            session_id: sid.to_string(),
        })
    }

    fn update_session_log_level(&self, sid: &str, req_id: &Value, params: &Value) -> Value {
        let Ok(mut map) = self.sessions.lock() else {
            return json_rpc_error_value(req_id.clone(), -32603, "legacy session lock error");
        };
        let Some(entry) = map.get_mut(sid) else {
            return json_rpc_error_value(req_id.clone(), -32600, "legacy session expired");
        };
        match apply_logging_set_level(&mut entry.control, params) {
            Ok(v) => json!({ "jsonrpc": "2.0", "id": req_id, "result": v }),
            Err((code, msg)) => json_rpc_error_value(req_id.clone(), code, &msg),
        }
    }
}

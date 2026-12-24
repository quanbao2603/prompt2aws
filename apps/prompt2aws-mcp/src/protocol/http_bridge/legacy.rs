//! Opt-in isolated Streamable HTTP legacy (`2025-06-18` / `2025-03-26`) session adapter
//! (`ADR-020` §1.5, `P2-1`, `S4-2`). Strictly unmounted unless `--enable-mcp-http-legacy` is set.

use std::sync::Arc;
use std::time::Duration;

use p2a_ports::{ApprovalActor, AtomicCancelFlag};
use serde_json::{json, Value};
use tokio::sync::{mpsc, Notify};

use super::exec::{run_http_work_with_deadline, spawn_http_sse_work};
use super::legacy_sse::{
    generate_legacy_session_id, handle_legacy_http_subscription, spawn_legacy_sse_pump,
};
use super::session_store::{
    legacy_owner_key, validate_session_id_header, HttpSessionStore, LegacySessionEntry,
};
use super::types::{McpHttpRejection, McpHttpRequest, McpHttpResponse, McpHttpSseRequest};
use super::validate::{cap_http_json_reply, reject, sanitize_http_client_label, ValidatedHttpRpc};
use crate::era::{ProtocolEra, MCP_MODERN_PROTOCOL_VERSION, META_PROTOCOL_VERSION_KEY};
use crate::protocol::handshake::handle_legacy_initialize;
use crate::protocol::worker_exec::{extract_progress_token, is_async_work, QueuedWorkItem};
use crate::protocol::{
    McpCancelSignal, McpExecutionContext, McpSharedState, SessionLifecycleState,
};
use crate::rpc_framing::{
    is_valid_request_id, json_rpc_error_value, request_id_key, unix_now_secs,
};
use crate::state::McpEntropyView;

const LEGACY_SUB_CHANNEL_CAPACITY: usize = 32;

pub(crate) fn shutdown_all_legacy(shared: &McpSharedState, sessions: &HttpSessionStore) {
    sessions.shutdown_all_legacy(|owner| {
        shared.unregister_subscription_owner(owner);
    });
}

pub(crate) async fn handle_legacy_post(
    shared: &Arc<McpSharedState>,
    sessions: &Arc<HttpSessionStore>,
    req: &McpHttpRequest,
    validated: ValidatedHttpRpc,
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

    if req.mcp_session_id.is_none() && validated.id.is_some() && validated.method == "initialize" {
        return handle_legacy_session_initialize(shared, sessions, req, validated);
    }

    let raw_sid = req.mcp_session_id.as_deref().ok_or_else(|| {
        reject(
            400,
            "HEADER_MISMATCH",
            "missing Mcp-Session-Id header on legacy HTTP request",
        )
    })?;
    let sid = validate_session_id_header(raw_sid)?;
    let snap = sessions.lookup_and_validate_legacy_session(
        &sid,
        req.mcp_protocol_version.as_deref(),
        &validated.method,
        unix_now_secs(),
        |owner| {
            shared.unregister_subscription_owner(owner);
        },
    )?;

    let Some(req_id) = validated.id.clone() else {
        return handle_legacy_notification(
            shared,
            sessions,
            &sid,
            &validated.method,
            &validated.params,
        );
    };

    if snap.lifecycle != SessionLifecycleState::Ready {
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
                    snap.era.as_str()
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
        let reply = sessions.update_legacy_log_level(&sid, &req_id, &validated.params);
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
            snap.sub_tx,
        );
        return Ok(McpHttpResponse::LegacySessionJson {
            value: cap_http_json_reply(reply),
            session_id: sid,
        });
    }

    let permit = sessions.try_acquire_request_permit()?;
    let cancel_signal = McpCancelSignal::from_flag(cancel);
    let owner = legacy_owner_key(&sid);
    let (uid, inflight_guard) =
        sessions.register_inflight(owner, request_id_key(&req_id), cancel_signal.clone());

    let ctx = McpExecutionContext::new(
        Arc::clone(shared),
        ApprovalActor::McpAgent {
            client: snap.client_label,
        },
        Some(snap.apps_active),
    );
    let work = QueuedWorkItem {
        req_id: req_id.clone(),
        req_key: format!("http_legacy_uid_{uid}"),
        method: validated.method,
        params: validated.params,
        protocol_era: snap.era,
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

pub(crate) fn handle_legacy_get(
    shared: &Arc<McpSharedState>,
    sessions: &Arc<HttpSessionStore>,
    req: &McpHttpSseRequest,
    cancel: Arc<AtomicCancelFlag>,
) -> Result<McpHttpResponse, McpHttpRejection> {
    spawn_legacy_sse_pump(shared, sessions, req, cancel)
}

pub(crate) fn handle_legacy_delete(
    shared: &McpSharedState,
    sessions: &HttpSessionStore,
    session_id: Option<&str>,
) -> Result<(), McpHttpRejection> {
    sessions.delete_legacy_session(session_id, |owner| {
        shared.unregister_subscription_owner(owner);
    })
}

fn handle_legacy_session_initialize(
    shared: &McpSharedState,
    sessions: &HttpSessionStore,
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
    let mut scratch = shared
        .clone_scratch_control(&client_fallback)
        .ok_or_else(|| {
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

    let sid = generate_legacy_session_id(shared, McpEntropyView(shared))?;
    let now = unix_now_secs();
    let (sub_tx, sub_rx) = mpsc::channel(LEGACY_SUB_CHANNEL_CAPACITY);
    let client_label = if scratch.client_name != "unknown" && !scratch.client_name.is_empty() {
        scratch.client_name.clone()
    } else {
        client_fallback
    };
    sessions.insert_legacy_session(
        sid.clone(),
        LegacySessionEntry {
            control: scratch,
            client_label,
            last_seen_secs: now,
            sub_tx,
            sub_rx: Some(sub_rx),
            stream_cancel: Arc::new(Notify::new()),
        },
        now,
        |owner| {
            shared.unregister_subscription_owner(owner);
        },
    )?;
    Ok(McpHttpResponse::LegacySessionJson {
        value: cap_http_json_reply(reply),
        session_id: sid,
    })
}

fn handle_legacy_notification(
    _shared: &McpSharedState,
    sessions: &HttpSessionStore,
    sid: &str,
    method: &str,
    params: &Value,
) -> Result<McpHttpResponse, McpHttpRejection> {
    if method == "notifications/initialized" {
        sessions.mark_legacy_initialized(sid, unix_now_secs());
    } else if method == "notifications/cancelled" {
        if let Some(req_id_val) = params.get("requestId") {
            if is_valid_request_id(req_id_val) {
                sessions
                    .cancel_inflight_for_key(&legacy_owner_key(sid), &request_id_key(req_id_val));
            }
        }
    }
    Ok(McpHttpResponse::LegacySessionAccepted {
        session_id: sid.to_string(),
    })
}

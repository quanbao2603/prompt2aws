//! Legacy Streamable HTTP (`GET /mcp` SSE stream pump & subscription binding, `S4-2`).

use std::sync::Arc;

use p2a_ports::AtomicCancelFlag;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::protocol::http_bridge::{
    McpHttpRejection, McpHttpResponse, McpHttpSseItem, McpHttpSseRequest,
};
use crate::protocol::http_bridge_exec::SSE_CHANNEL_CAPACITY;
use crate::protocol::http_bridge_validate::{parse_accept_header, reject};
use crate::protocol::http_session_store::{legacy_owner_key, validate_session_id_header};
use crate::protocol::rpc_framing::{json_rpc_error_value, unix_now_secs};
use crate::protocol::subscriptions::validate_subscribable_uri;
use crate::protocol::subscriptions_parse::{check_subscription_targets_allowed, policy_toolsets};
use crate::protocol::{McpCancelSignal, McpEntropyHandle, McpSharedState};

pub(crate) fn spawn_legacy_sse_pump(
    shared: &McpSharedState,
    req: &McpHttpSseRequest,
    cancel: Arc<AtomicCancelFlag>,
) -> Result<McpHttpResponse, McpHttpRejection> {
    let (_, accepts_sse) = parse_accept_header(req.accept.as_deref())?;
    if !accepts_sse {
        return Err(reject(
            406,
            "SSE_ACCEPT_REQUIRED",
            "GET /mcp legacy SSE stream requires Accept: text/event-stream",
        ));
    }
    let raw_sid = req.mcp_session_id.as_deref().ok_or_else(|| {
        reject(
            400,
            "HEADER_MISMATCH",
            "GET /mcp requires Mcp-Session-Id header",
        )
    })?;
    let sid = validate_session_id_header(raw_sid)?;
    let (sub_rx, stream_cancel) = shared.sessions().take_legacy_sse_stream(
        shared.subscriptions(),
        &sid,
        req.mcp_protocol_version.as_deref(),
        unix_now_secs(),
    )?;

    let (tx, rx) = mpsc::channel::<McpHttpSseItem>(SSE_CHANNEL_CAPACITY);
    let sessions_ref = Arc::clone(shared.sessions());
    let sid_clone = sid.clone();
    let cancel_signal = McpCancelSignal::from_flag(cancel);
    tokio::spawn(async move {
        let mut sub_rx = sub_rx;
        let mut session_terminated = false;
        loop {
            if cancel_signal.is_cancelled() || tx.is_closed() {
                break;
            }
            tokio::select! {
                biased;
                _ = tx.closed() => break,
                _ = cancel_signal.notified() => break,
                _ = stream_cancel.notified() => {
                    session_terminated = true;
                    break;
                }
                maybe_msg = sub_rx.recv() => match maybe_msg {
                    Some(data) => {
                        if tx.send(McpHttpSseItem { event: "message", data }).await.is_err() {
                            break;
                        }
                    }
                    None => {
                        session_terminated = true;
                        break;
                    }
                }
            }
        }
        if !session_terminated {
            sessions_ref.restore_legacy_sse_stream(&sid_clone, sub_rx);
        }
    });

    Ok(McpHttpResponse::LegacySseStream {
        rx,
        session_id: sid,
    })
}

pub(crate) fn handle_legacy_http_subscription(
    shared: &Arc<McpSharedState>,
    sid: &str,
    req_id: &Value,
    method: &str,
    params: &Value,
    sub_tx: mpsc::Sender<String>,
) -> Value {
    shared.refresh_workspace_policy();
    let policy = shared.policy().effective_policy();
    let enabled = policy_toolsets(&policy);
    let Some(uri) = params.get("uri").and_then(Value::as_str) else {
        return json_rpc_error_value(req_id.clone(), -32602, "missing 'uri' parameter");
    };
    let owner = legacy_owner_key(sid);
    let res = if method == "resources/subscribe" {
        match validate_subscribable_uri(uri, &enabled).and_then(|target| {
            check_subscription_targets_allowed(&policy, &[(uri.to_string(), target)])
                .map(|_| validate_subscribable_uri(uri, &enabled).ok())
        }) {
            Ok(Some(target)) => shared
                .subscriptions()
                .register_legacy(shared.services(), &owner, uri, target, Some(sub_tx))
                .map(|_| json!({ "subscribed": true, "uri": uri })),
            Ok(None) => Err((-32602, "invalid subscription uri".to_string())),
            Err(e) => Err(e),
        }
    } else {
        let removed = shared.subscriptions().unregister_legacy(&owner, uri);
        Ok(json!({ "unsubscribed": removed, "uri": uri }))
    };
    match res {
        Ok(v) => json!({ "jsonrpc": "2.0", "id": req_id, "result": v }),
        Err((code, msg)) => json_rpc_error_value(req_id.clone(), code, &msg),
    }
}

pub(crate) fn generate_legacy_session_id(
    nonce_source: &McpEntropyHandle,
) -> Result<String, McpHttpRejection> {
    nonce_source.random_nonce_hex().map_err(|_| {
        reject(
            500,
            "ENTROPY_UNAVAILABLE",
            "OS CSPRNG unavailable for legacy session token generation",
        )
    })
}

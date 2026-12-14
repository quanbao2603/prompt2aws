//! Legacy Streamable HTTP (`GET /mcp`, `DELETE /mcp`, session table & subscription helpers).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use p2a_ports::AtomicCancelFlag;
use serde_json::{json, Value};
use tokio::sync::{mpsc, Notify};

use crate::protocol::era::ProtocolEra;
use crate::protocol::http_bridge::{
    McpHttpRejection, McpHttpResponse, McpHttpSseItem, McpHttpSseRequest,
};
use crate::protocol::http_bridge_exec::{InflightCancelMap, SSE_CHANNEL_CAPACITY};
use crate::protocol::http_bridge_validate::{parse_accept_header, reject};
use crate::protocol::rpc_framing::{json_rpc_error_value, unix_now_secs};
use crate::protocol::subscriptions::validate_subscribable_uri;
use crate::protocol::subscriptions_parse::{check_subscription_targets_allowed, policy_toolsets};
use crate::protocol::{
    McpCancelSignal, McpSharedState, SessionControlState, SessionLifecycleState,
};

pub const MAX_LEGACY_HTTP_SESSIONS: usize = 16;
pub const LEGACY_SESSION_TTL_SECS: u64 = 1800;

pub(crate) struct LegacySessionEntry {
    pub control: SessionControlState,
    pub client_label: String,
    pub last_seen_secs: u64,
    pub sub_tx: mpsc::Sender<String>,
    pub sub_rx: Option<mpsc::Receiver<String>>,
    pub stream_cancel: Arc<Notify>,
}

impl std::fmt::Debug for LegacySessionEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LegacySessionEntry")
            .field("era", &self.control.negotiated_initialize_era)
            .field("lifecycle", &self.control.lifecycle)
            .field("last_seen_secs", &self.last_seen_secs)
            .finish()
    }
}

pub(crate) fn spawn_legacy_sse_pump(
    sessions: &Arc<Mutex<BTreeMap<String, LegacySessionEntry>>>,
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
    let now = unix_now_secs();
    let (sub_rx, stream_cancel) = {
        let mut map = sessions
            .lock()
            .map_err(|_| reject(500, "SESSION_LOCK_ERROR", "legacy session lock error"))?;
        reap_expired_sessions(&mut map, shared, now);
        let entry = map.get_mut(&sid).ok_or_else(|| {
            reject(
                404,
                "SESSION_NOT_FOUND",
                "unknown or expired Mcp-Session-Id",
            )
        })?;
        validate_legacy_version_header(
            req.mcp_protocol_version.as_deref(),
            entry.control.negotiated_initialize_era,
            true,
        )?;
        if entry.control.lifecycle != SessionLifecycleState::Ready {
            return Err(reject(
                400,
                "SESSION_NOT_READY",
                "legacy MCP session has not completed notifications/initialized",
            ));
        }
        entry.last_seen_secs = now;
        let rx = entry.sub_rx.take().ok_or_else(|| {
            reject(
                409,
                "STREAM_ALREADY_OPEN",
                "a legacy GET /mcp SSE stream is already active for this session",
            )
        })?;
        (rx, Arc::clone(&entry.stream_cancel))
    };

    let (tx, rx) = mpsc::channel::<McpHttpSseItem>(SSE_CHANNEL_CAPACITY);
    let sessions_ref = Arc::clone(sessions);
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
            if let Ok(mut map) = sessions_ref.lock() {
                if let Some(entry) = map.get_mut(&sid_clone) {
                    entry.sub_rx = Some(sub_rx);
                }
            }
        }
    });

    Ok(McpHttpResponse::LegacySseStream {
        rx,
        session_id: sid,
    })
}

pub(crate) fn delete_legacy_session(
    sessions: &Arc<Mutex<BTreeMap<String, LegacySessionEntry>>>,
    shared: &McpSharedState,
    http_inflight: &Arc<Mutex<InflightCancelMap>>,
    session_id: Option<&str>,
) -> Result<(), McpHttpRejection> {
    let raw_sid = session_id.ok_or_else(|| {
        reject(
            400,
            "HEADER_MISMATCH",
            "DELETE /mcp requires Mcp-Session-Id header",
        )
    })?;
    let sid = validate_session_id_header(raw_sid)?;
    let now = unix_now_secs();
    let removed = {
        let mut map = sessions
            .lock()
            .map_err(|_| reject(500, "SESSION_LOCK_ERROR", "legacy session lock error"))?;
        reap_expired_sessions(&mut map, shared, now);
        map.remove(&sid)
    };
    let Some(entry) = removed else {
        return Err(reject(
            404,
            "SESSION_NOT_FOUND",
            "unknown or expired Mcp-Session-Id",
        ));
    };
    entry.stream_cancel.notify_waiters();
    let owner = legacy_owner_key(&sid);
    shared.subscriptions.unregister_owner(&owner);
    cancel_owner_inflight(http_inflight, &owner);
    Ok(())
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
    let policy = shared.exec_ctx().effective_policy();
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
                .subscriptions
                .register_legacy(&shared.services, &owner, uri, target, Some(sub_tx))
                .map(|_| json!({ "subscribed": true, "uri": uri })),
            Ok(None) => Err((-32602, "invalid subscription uri".to_string())),
            Err(e) => Err(e),
        }
    } else {
        let removed = shared.subscriptions.unregister_legacy(&owner, uri);
        Ok(json!({ "unsubscribed": removed, "uri": uri }))
    };
    match res {
        Ok(v) => json!({ "jsonrpc": "2.0", "id": req_id, "result": v }),
        Err((code, msg)) => json_rpc_error_value(req_id.clone(), code, &msg),
    }
}

pub(crate) fn lookup_and_validate_session(
    sessions: &Arc<Mutex<BTreeMap<String, LegacySessionEntry>>>,
    shared: &McpSharedState,
    sid: &str,
    raw_ver: Option<&str>,
    method: &str,
    now: u64,
) -> Result<
    (
        ProtocolEra,
        SessionLifecycleState,
        String,
        bool,
        mpsc::Sender<String>,
    ),
    McpHttpRejection,
> {
    let mut map = sessions
        .lock()
        .map_err(|_| reject(500, "SESSION_LOCK_ERROR", "legacy session lock error"))?;
    reap_expired_sessions(&mut map, shared, now);
    let entry = map.get_mut(sid).ok_or_else(|| {
        reject(
            404,
            "SESSION_NOT_FOUND",
            "unknown or expired Mcp-Session-Id",
        )
    })?;
    let allow_omitted = entry.control.negotiated_initialize_era == ProtocolEra::Legacy20250326
        || method == "notifications/initialized";
    validate_legacy_version_header(
        raw_ver,
        entry.control.negotiated_initialize_era,
        allow_omitted,
    )?;
    entry.last_seen_secs = now;
    Ok((
        entry.control.negotiated_initialize_era,
        entry.control.lifecycle,
        entry.client_label.clone(),
        entry.control.mcp_apps_enabled && entry.control.client_supports_mcp_apps,
        entry.sub_tx.clone(),
    ))
}

pub(crate) fn legacy_owner_key(sid: &str) -> String {
    format!("http-legacy:{sid}")
}

pub(crate) fn validate_session_id_header(raw: &str) -> Result<String, McpHttpRejection> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(reject(
            400,
            "HEADER_MISMATCH",
            "invalid Mcp-Session-Id header format",
        ));
    }
    Ok(trimmed.to_string())
}

pub(crate) fn validate_legacy_version_header(
    raw_ver: Option<&str>,
    negotiated: ProtocolEra,
    allow_omitted: bool,
) -> Result<(), McpHttpRejection> {
    let expected = negotiated.as_str();
    match raw_ver.map(str::trim).filter(|s| !s.is_empty()) {
        Some(actual) if actual == expected => Ok(()),
        Some(actual) => Err(reject(
            400,
            "HEADER_MISMATCH",
            format!("MCP-Protocol-Version header '{actual}' must match negotiated '{expected}'"),
        )),
        None if allow_omitted => Ok(()),
        None => Err(reject(
            400,
            "HEADER_MISMATCH",
            format!("missing mandatory MCP-Protocol-Version header (expected '{expected}')"),
        )),
    }
}

pub(crate) fn generate_legacy_session_id() -> Result<String, McpHttpRejection> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| {
        reject(
            500,
            "ENTROPY_UNAVAILABLE",
            "OS CSPRNG unavailable for legacy session token generation",
        )
    })?;
    Ok(hex::encode(bytes))
}

pub(crate) fn reap_expired_sessions(
    map: &mut BTreeMap<String, LegacySessionEntry>,
    shared: &McpSharedState,
    now: u64,
) {
    let expired: Vec<String> = map
        .iter()
        .filter(|(_, entry)| now.saturating_sub(entry.last_seen_secs) > LEGACY_SESSION_TTL_SECS)
        .map(|(k, _)| k.clone())
        .collect();
    for sid in expired {
        if let Some(entry) = map.remove(&sid) {
            entry.stream_cancel.notify_waiters();
            shared
                .subscriptions
                .unregister_owner(&legacy_owner_key(&sid));
        }
    }
}

fn cancel_owner_inflight(http_inflight: &Arc<Mutex<InflightCancelMap>>, owner: &str) {
    if let Ok(guard) = http_inflight.lock() {
        for ((entry_owner, _), list) in guard.iter() {
            if entry_owner == owner {
                for (_, sig) in list {
                    sig.cancel();
                }
            }
        }
    }
}

//! Stdio `subscriptions/listen` streaming handler and legacy subscription control RPC (`M3-1`, `M-P1-4`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::Notify;

use crate::era::{ProtocolEra, META_SUBSCRIPTION_ID_KEY};
use crate::protocol::logging::refresh_workspace_policy_logged;
use crate::protocol::progress::WriterHandle;
use crate::protocol::worker_exec::{finish_active_request, QueuedWorkItem};
use crate::rpc_framing::json_rpc_error_value;
use crate::state::McpSharedState;
use crate::subscriptions::{
    check_subscription_targets_allowed, parse_modern_listen_params, policy_toolsets,
    validate_subscribable_uri,
};
use crate::tools::ToolToolset;

/// Handles legacy `2025-03-26` / `2025-06-18` `resources/subscribe` & `resources/unsubscribe`.
pub(crate) fn handle_subscription_control_rpc(
    shared: &McpSharedState,
    owner_key: &str,
    era: ProtocolEra,
    method: &str,
    params: &Value,
) -> Result<Value, (i32, String)> {
    refresh_workspace_policy_logged(shared);
    let policy = shared.effective_policy();
    let enabled = policy_toolsets(&policy);
    match method {
        "resources/subscribe" => {
            if !era.is_legacy_session_era() {
                return Err((
                    -32601,
                    "resources/subscribe is legacy only; use subscriptions/listen in 2026-07-28"
                        .to_string(),
                ));
            }
            let uri = params
                .get("uri")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "missing 'uri' parameter".to_string()))?;
            let target = validate_subscribable_uri(uri, &enabled)?;
            let pairs = [(uri.to_string(), target.clone())];
            check_subscription_targets_allowed(&policy, &pairs)?;
            shared.register_legacy_subscription(
                owner_key,
                uri,
                target,
                shared.stdio_notify_sender(),
            )?;
            Ok(json!({}))
        }
        "resources/unsubscribe" => {
            if !era.is_legacy_session_era() {
                return Err((-32601, "resources/unsubscribe is legacy only".to_string()));
            }
            let uri = params
                .get("uri")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "missing 'uri' parameter".to_string()))?;
            let _ = validate_subscribable_uri(uri, &ToolToolset::all())?;
            let _ = shared.unregister_legacy_subscription(owner_key, uri);
            Ok(json!({}))
        }
        _ => Err((-32601, format!("Method not found: '{method}'"))),
    }
}

/// Runs a long-lived modern `2026-07-28` `subscriptions/listen` request over stdio (`M3-1`).
pub(crate) async fn run_stdio_subscription_listen(
    shared: Arc<McpSharedState>,
    work: QueuedWorkItem,
    writer: WriterHandle,
    stop_notify: Arc<Notify>,
    broken_flag: Arc<AtomicBool>,
) {
    if work.protocol_era != ProtocolEra::Modern20260728 {
        finish_active_request(&shared, &work.req_key);
        let reply = json_rpc_error_value(
            work.req_id,
            -32601,
            "subscriptions/listen requires modern 2026-07-28 protocol era",
        );
        let _ = writer.send_reply(reply.to_string()).await;
        return;
    }
    refresh_workspace_policy_logged(&shared);
    let policy = work.ctx.effective_policy();
    let enabled = policy_toolsets(&policy);
    let spec = match parse_modern_listen_params(&work.params, &enabled) {
        Ok(s) => s,
        Err((code, msg)) => {
            finish_active_request(&shared, &work.req_key);
            let _ = writer
                .send_reply(json_rpc_error_value(work.req_id, code, &msg).to_string())
                .await;
            return;
        }
    };
    if let Err((code, msg)) = check_subscription_targets_allowed(&policy, &spec.targets) {
        finish_active_request(&shared, &work.req_key);
        let _ = writer
            .send_reply(json_rpc_error_value(work.req_id, code, &msg).to_string())
            .await;
        return;
    }

    let lifecycle_enabled = policy.allowed_toolsets.contains("lifecycle");
    let reg = shared
        .register_modern_subscription(
            "stdio".to_string(),
            work.req_id.clone(),
            lifecycle_enabled,
            spec,
        )
        .await;
    let (ack_frame, mut rx, cancel_notify, _sub_guard) = match reg {
        Ok(v) => v,
        Err((code, msg)) => {
            finish_active_request(&shared, &work.req_key);
            let _ = writer
                .send_reply(json_rpc_error_value(work.req_id, code, &msg).to_string())
                .await;
            return;
        }
    };

    if writer.send_notification(ack_frame).await.is_err() {
        finish_active_request(&shared, &work.req_key);
        return;
    }

    let exit_status = loop {
        if work.cancel_signal.is_cancelled() || broken_flag.load(Ordering::Acquire) {
            break "cancelled";
        }
        tokio::select! {
            biased;
            _ = work.cancel_signal.notified() => {
                break "cancelled";
            }
            _ = stop_notify.notified() => {
                break "transport_closed";
            }
            _ = cancel_notify.notified() => {
                break "unsubscribed";
            }
            maybe_msg = rx.recv() => match maybe_msg {
                Some(msg) => {
                    if writer.send_notification(msg).await.is_err() {
                        break "transport_closed";
                    }
                }
                None => {
                    break "server_shutdown";
                }
            },
        }
    };

    drop(_sub_guard);
    finish_active_request(&shared, &work.req_key);
    if !broken_flag.load(Ordering::Acquire) {
        let reply = if work.cancel_signal.is_cancelled() {
            json_rpc_error_value(work.req_id, -32001, "Request cancelled")
        } else {
            json!({
                "jsonrpc": "2.0",
                "id": work.req_id,
                "result": {
                    "resultType": "complete",
                    "status": exit_status,
                    "_meta": {
                        META_SUBSCRIPTION_ID_KEY: work.req_id
                    }
                }
            })
        };
        let _ = writer.send_reply(reply.to_string()).await;
    }
}

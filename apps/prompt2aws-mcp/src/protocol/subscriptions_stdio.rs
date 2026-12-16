//! Stdio `resources/subscribe`, `resources/unsubscribe`, and modern `subscriptions/listen` handlers (`M3-1`, `M-P1-4`).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::Notify;

use crate::protocol::dispatch::{finish_active_request, QueuedWorkItem};
use crate::protocol::era::{ProtocolEra, META_SUBSCRIPTION_ID_KEY};
use crate::protocol::progress::WriterHandle;
use crate::protocol::rpc_framing::json_rpc_error_value;
use crate::protocol::subscriptions::{
    parse_modern_listen_params, validate_subscribable_uri, ModernListenSpec, SubscriptionEntry,
    MAX_SUBSCRIPTIONS_PER_OWNER, MAX_TOTAL_SUBSCRIPTIONS,
};
use crate::protocol::subscriptions_parse::{check_subscription_targets_allowed, policy_toolsets};
use crate::protocol::McpSharedState;
use crate::tools::ToolToolset;

pub(crate) fn check_subscription_capacity(
    entries: &BTreeMap<String, SubscriptionEntry>,
    owner_key: &str,
    existing_key: Option<&str>,
) -> Result<(), (i32, String)> {
    if existing_key.is_some_and(|k| entries.contains_key(k)) {
        return Ok(());
    }
    if entries.len() >= MAX_TOTAL_SUBSCRIPTIONS {
        return Err((
            -32000,
            format!(
                "SUBSCRIPTION_LIMIT_EXCEEDED: max {MAX_TOTAL_SUBSCRIPTIONS} active subscriptions"
            ),
        ));
    }
    let owner_count = entries
        .values()
        .filter(|e| e.owner_key == owner_key)
        .count();
    if owner_count >= MAX_SUBSCRIPTIONS_PER_OWNER {
        return Err((
            -32000,
            format!("SUBSCRIPTION_LIMIT_EXCEEDED: max {MAX_SUBSCRIPTIONS_PER_OWNER} subscriptions per client"),
        ));
    }
    Ok(())
}

pub(crate) fn build_ack_frame(req_id: &Value, spec: &ModernListenSpec) -> String {
    let mut notifs = serde_json::Map::new();
    if spec.notify_tools_list_changed {
        notifs.insert("toolsListChanged".to_string(), json!(true));
    }
    if spec.notify_prompts_list_changed {
        notifs.insert("promptsListChanged".to_string(), json!(true));
    }
    if spec.notify_resources_list_changed {
        notifs.insert("resourcesListChanged".to_string(), json!(true));
    }
    if !spec.targets.is_empty() {
        let uris_out: Vec<&str> = spec.targets.iter().map(|(u, _)| u.as_str()).collect();
        notifs.insert("resourceSubscriptions".to_string(), json!(uris_out));
    }
    json!({
        "jsonrpc": "2.0",
        "method": "notifications/subscriptions/acknowledged",
        "params": {
            "notifications": Value::Object(notifs),
            "_meta": {
                META_SUBSCRIPTION_ID_KEY: req_id
            }
        }
    })
    .to_string()
}

/// Handles legacy `2025-03-26` / `2025-06-18` `resources/subscribe` & `resources/unsubscribe`.
pub(crate) fn handle_subscription_control_rpc(
    shared: &Arc<McpSharedState>,
    owner_key: &str,
    era: ProtocolEra,
    method: &str,
    params: &Value,
) -> Result<Value, (i32, String)> {
    shared.refresh_workspace_policy();
    let policy = shared.exec_ctx().effective_policy();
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
            shared.subscriptions().register_legacy(
                shared.services(),
                owner_key,
                uri,
                target,
                shared.progress().stdio_notify_sender(),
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
            let _ = shared.subscriptions().unregister_legacy(owner_key, uri);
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
    work.ctx.shared.refresh_workspace_policy();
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
        .subscriptions()
        .register_modern(
            Arc::clone(shared.services()),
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

//! On-demand WAL/revision polling loop via `Arc<AppServices>` facades inside `spawn_blocking` (`M3-1`).

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use p2a_application::{AppServices, ApplicationError, EffectiveMcpPolicy, ALL_PROPOSAL_KINDS};
use p2a_ports::{CancellationCheck, ProposalSyncSummary};
use serde_json::{json, Value};
use tokio::sync::{mpsc, Notify};

use crate::protocol::dispatch::{finish_active_request, QueuedWorkItem};
use crate::protocol::era::ProtocolEra;
use crate::protocol::progress::WriterHandle;
use crate::protocol::resources::resource_required_toolset;
use crate::protocol::rpc_framing::{json_rpc_error_value, unix_now_secs};
use crate::protocol::subscriptions::{
    parse_modern_listen_params, validate_subscribable_uri, SubscribableTarget, SubscriptionManager,
};
use crate::protocol::subscriptions_parse::{
    collect_matching_notifications, compute_delta, WalSnapshot,
};
use crate::protocol::McpSharedState;
use crate::tools::ToolToolset;

const BASE_POLL_MS: u64 = 250;
const MAX_BACKOFF_MS: u64 = 5_000;
const SUMMARY_PAGE_SIZE: usize = 200;

pub(crate) async fn run_watcher_loop(
    manager: Arc<SubscriptionManager>,
    services: Arc<AppServices>,
) {
    let mut backoff_ms = BASE_POLL_MS;
    loop {
        if manager.shutting_down.load(Ordering::Acquire) || try_park_watcher_if_idle(&manager) {
            break;
        }
        let wait_ms = match poll_once_and_dispatch(&manager, Arc::clone(&services)).await {
            Ok(()) => {
                backoff_ms = BASE_POLL_MS;
                BASE_POLL_MS
            }
            Err(e) => {
                let cur = backoff_ms;
                backoff_ms = if e.is_retryable() {
                    (backoff_ms * 2).min(MAX_BACKOFF_MS)
                } else {
                    BASE_POLL_MS
                };
                cur
            }
        };
        if manager.shutting_down.load(Ordering::Acquire) || try_park_watcher_if_idle(&manager) {
            break;
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(wait_ms)) => {}
            _ = manager.poll_wake.notified() => {}
        }
    }
    manager.watcher_running.store(false, Ordering::Release);
}

fn try_park_watcher_if_idle(manager: &SubscriptionManager) -> bool {
    let Ok(mut guard) = manager.inner.lock() else {
        manager.watcher_running.store(false, Ordering::Release);
        return true;
    };
    if guard.entries.is_empty() {
        guard.baseline = None;
        guard.watcher_handle = None;
        manager.active_count.store(0, Ordering::Release);
        manager.watcher_running.store(false, Ordering::Release);
        true
    } else {
        false
    }
}

async fn poll_once_and_dispatch(
    manager: &SubscriptionManager,
    services: Arc<AppServices>,
) -> Result<(), ApplicationError> {
    let next_snap = snapshot_workspace_state(services).await?;
    let dispatches: Vec<(mpsc::Sender<String>, String)> = {
        let mut guard = manager
            .inner
            .lock()
            .map_err(|_| ApplicationError::InvalidInput {
                code: "LOCK_ERROR",
                message: "subscription lock error".to_string(),
            })?;
        guard.entries.retain(|_, e| !e.tx.is_closed());
        if guard.entries.is_empty() {
            guard.baseline = None;
            manager.active_count.store(0, Ordering::Release);
            return Ok(());
        }
        let Some(prev) = guard.baseline.replace(next_snap.clone()) else {
            return Ok(());
        };
        let delta = compute_delta(&prev, &next_snap);
        if delta.is_empty() {
            return Ok(());
        }
        let mut out = Vec::new();
        for entry in guard.entries.values() {
            for msg in collect_matching_notifications(
                entry.era,
                &entry.subscription_id,
                &entry.targets,
                entry.notify_updated,
                entry.notify_list_changed,
                &delta,
            ) {
                out.push((entry.tx.clone(), msg));
            }
        }
        manager
            .active_count
            .store(guard.entries.len(), Ordering::Release);
        out
    };
    for (tx, msg) in dispatches {
        let _ = tx.try_send(msg);
    }
    Ok(())
}

pub(crate) async fn snapshot_workspace_state(
    services: Arc<AppServices>,
) -> Result<WalSnapshot, ApplicationError> {
    tokio::task::spawn_blocking(move || snapshot_workspace_sync(&services))
        .await
        .map_err(|e| ApplicationError::InvalidInput {
            code: "SUBSCRIPTION_JOIN",
            message: e.to_string(),
        })?
}

pub(crate) fn snapshot_workspace_sync(
    services: &Arc<AppServices>,
) -> Result<WalSnapshot, ApplicationError> {
    let docs = services.workspace().list_documents()?;
    let mut all_summaries: Vec<ProposalSyncSummary> = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..50 {
        let (page, next_cursor) = services.runtime_runs.list_proposal_sync_summaries_paged(
            &ALL_PROPOSAL_KINDS,
            cursor.as_deref(),
            SUMMARY_PAGE_SIZE,
        )?;
        all_summaries.extend(page);
        match next_cursor {
            Some(c) if cursor.as_deref() != Some(c.as_str()) => cursor = Some(c),
            _ => break,
        }
    }
    let now = unix_now_secs();
    Ok(WalSnapshot {
        docs: docs
            .into_iter()
            .map(|d| (d.id, (d.document_revision, d.full_fingerprint)))
            .collect(),
        proposals: all_summaries
            .into_iter()
            .map(|p| {
                let eff = effective_sync_status(&p.status, p.expires_at_epoch_secs, now);
                (p.run_id, (p.target_document_id, p.state_revision, eff))
            })
            .collect(),
    })
}

fn effective_sync_status(status: &str, expires_at: Option<u64>, now: u64) -> String {
    if matches!(status, "committed" | "applied" | "rejected" | "deleted") {
        return status.to_string();
    }
    if status == "expired" || expires_at.is_some_and(|e| now >= e) {
        "expired".to_string()
    } else {
        status.to_string()
    }
}

/// Checks all subscription URI targets against active `EffectiveMcpPolicy` toolsets.
pub(crate) fn check_subscription_targets_allowed(
    policy: &EffectiveMcpPolicy,
    targets: &[(String, SubscribableTarget)],
) -> Result<(), (i32, String)> {
    for (uri, target) in targets {
        let allowed = match target {
            SubscribableTarget::DocumentCollection | SubscribableTarget::CatalogSummary => {
                policy.allowed_toolsets.contains("core")
            }
            SubscribableTarget::Samples => {
                policy.allowed_toolsets.contains("core")
                    || policy.allowed_toolsets.contains("workbench")
            }
            SubscribableTarget::Models => policy.allowed_toolsets.contains("ai"),
            SubscribableTarget::ProposalCollection
            | SubscribableTarget::ProposalResource { .. } => {
                policy.allowed_toolsets.contains("lifecycle")
            }
            SubscribableTarget::DocumentResource { .. } => {
                let base = uri.split_once('?').map_or(uri.as_str(), |(b, _)| b);
                resource_required_toolset(base)
                    .is_some_and(|ts| policy.allowed_toolsets.contains(ts.as_str()))
            }
        };
        if !allowed {
            return Err((
                -32601,
                format!(
                    "subscription target '{uri}' is disabled by active toolset/workspace policy"
                ),
            ));
        }
    }
    Ok(())
}

pub(crate) fn policy_toolsets(policy: &EffectiveMcpPolicy) -> BTreeSet<ToolToolset> {
    ToolToolset::all()
        .into_iter()
        .filter(|ts| policy.allowed_toolsets.contains(ts.as_str()))
        .collect()
}

/// Handles legacy `2025-03-26` `resources/subscribe`/`resources/unsubscribe` and
/// modern `2026-07-28` `subscriptions/unsubscribe`/`subscriptions/cancel` cleanly.
pub(crate) fn handle_subscription_control_rpc(
    shared: &Arc<McpSharedState>,
    owner_key: &str,
    era: ProtocolEra,
    method: &str,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let policy = shared.exec_ctx().effective_policy();
    let enabled = policy_toolsets(&policy);
    match method {
        "resources/subscribe" => {
            if era != ProtocolEra::Legacy20250326 {
                return Err((
                    -32601,
                    "resources/subscribe is legacy 2025-03-26 only; use subscriptions/listen in 2026-07-28".to_string(),
                ));
            }
            let uri = params
                .get("uri")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "missing 'uri' parameter".to_string()))?;
            let target = validate_subscribable_uri(uri, &enabled)?;
            let pairs = [(uri.to_string(), target.clone())];
            check_subscription_targets_allowed(&policy, &pairs)?;
            shared.subscriptions.register_legacy(
                &shared.services,
                owner_key,
                uri,
                target,
                shared.stdio_notify_sender(),
            )?;
            Ok(json!({}))
        }
        "resources/unsubscribe" => {
            if era != ProtocolEra::Legacy20250326 {
                return Err((
                    -32601,
                    "resources/unsubscribe is legacy 2025-03-26 only".to_string(),
                ));
            }
            let uri = params
                .get("uri")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "missing 'uri' parameter".to_string()))?;
            let _ = validate_subscribable_uri(uri, &ToolToolset::all())?;
            let _ = shared.subscriptions.unregister_legacy(owner_key, uri);
            Ok(json!({}))
        }
        "subscriptions/unsubscribe" | "subscriptions/cancel" => {
            if era != ProtocolEra::Modern20260728 {
                return Err((
                    -32601,
                    format!("{method} requires modern 2026-07-28 protocol era"),
                ));
            }
            let sub_id = params
                .get("subscriptionId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
                .ok_or_else(|| (-32602, "missing or invalid 'subscriptionId'".to_string()))?;
            let cancelled = shared
                .subscriptions
                .cancel_modern_by_owner(owner_key, sub_id);
            Ok(json!({ "subscriptionId": sub_id, "cancelled": cancelled }))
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

    let reg = shared
        .subscriptions
        .register_modern(Arc::clone(&shared.services), "stdio".to_string(), spec)
        .await;
    let (sub_id, ack_frame, mut rx, cancel_notify, _sub_guard) = match reg {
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
        if work.cancel_flag.is_cancelled() || broken_flag.load(Ordering::Acquire) {
            break "cancelled";
        }
        tokio::select! {
            biased;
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
            _ = tokio::time::sleep(Duration::from_millis(50)) => {}
        }
    };

    drop(_sub_guard);
    finish_active_request(&shared, &work.req_key);
    if !broken_flag.load(Ordering::Acquire) {
        let reply = if work.cancel_flag.is_cancelled() {
            json_rpc_error_value(work.req_id, -32001, "Request cancelled")
        } else {
            json!({
                "jsonrpc": "2.0",
                "id": work.req_id,
                "result": {
                    "subscriptionId": sub_id,
                    "status": exit_status
                }
            })
        };
        let _ = writer.send_reply(reply.to_string()).await;
    }
}

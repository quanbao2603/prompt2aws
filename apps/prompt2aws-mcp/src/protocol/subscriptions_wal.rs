//! On-demand O(1)-watermark WAL/revision polling loop via `Arc<AppServices>` (`M3-1`, `M-P1-4`).

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use p2a_application::{AppServices, ApplicationError, ALL_PROPOSAL_KINDS};
use p2a_ports::ProposalSyncSummary;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::protocol::rpc_framing::unix_now_secs;
use crate::protocol::subscriptions::{SubscribableTarget, SubscriptionEntry, SubscriptionManager};
use crate::protocol::subscriptions_parse::{
    collect_matching_notifications, compute_delta, format_list_changed, format_resource_updated,
    format_tools_list_changed, SnapshotDelta, WalSnapshot,
};
pub(crate) use crate::protocol::subscriptions_stdio::{
    handle_subscription_control_rpc, run_stdio_subscription_listen,
};

const BASE_POLL_MS: u64 = 500;
const MID_POLL_MS: u64 = 1_000;
const MAX_IDLE_POLL_MS: u64 = 2_000;
const MAX_ERR_BACKOFF_MS: u64 = 5_000;
const SUMMARY_PAGE_SIZE: usize = 200;

struct PollState {
    last_watermark: Option<(u64, u64)>,
    next_proposal_expiry: Option<u64>,
    baseline_has_proposals: bool,
    idle_ms: u64,
    err_backoff_ms: u64,
}

impl Default for PollState {
    fn default() -> Self {
        Self {
            last_watermark: None,
            next_proposal_expiry: None,
            baseline_has_proposals: false,
            idle_ms: BASE_POLL_MS,
            err_backoff_ms: BASE_POLL_MS,
        }
    }
}

pub(crate) async fn run_watcher_loop(
    manager: Arc<SubscriptionManager>,
    services: Arc<AppServices>,
) {
    let mut state = PollState::default();
    loop {
        if manager.shutting_down.load(Ordering::Acquire) || try_park_watcher_if_idle(&manager) {
            break;
        }
        let wait_ms =
            match poll_once_and_dispatch(&manager, Arc::clone(&services), &mut state).await {
                Ok(had_activity) => {
                    state.err_backoff_ms = BASE_POLL_MS;
                    if had_activity {
                        state.idle_ms = BASE_POLL_MS;
                        BASE_POLL_MS
                    } else {
                        let cur = state.idle_ms;
                        state.idle_ms = if cur < MID_POLL_MS {
                            MID_POLL_MS
                        } else {
                            MAX_IDLE_POLL_MS
                        };
                        cur
                    }
                }
                Err(e) => {
                    let cur = state.err_backoff_ms;
                    state.err_backoff_ms = if e.is_retryable() {
                        (cur * 2).min(MAX_ERR_BACKOFF_MS)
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
            _ = manager.poll_wake.notified() => {
                state.idle_ms = BASE_POLL_MS;
            }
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

fn entry_has_pending(e: &SubscriptionEntry) -> bool {
    e.dirty_resync_pending
        || e.pending_coalesced_list_changed
        || e.pending_coalesced_tools_list_changed
        || !e.pending_coalesced_uris.is_empty()
}

fn entry_needs_proposals(e: &SubscriptionEntry) -> bool {
    (e.notify_list_changed && e.lifecycle_enabled)
        || e.targets.iter().any(|(_, t)| {
            matches!(
                t,
                SubscribableTarget::ProposalCollection
                    | SubscribableTarget::ProposalResource { .. }
            )
        })
}

async fn poll_once_and_dispatch(
    manager: &SubscriptionManager,
    services: Arc<AppServices>,
    state: &mut PollState,
) -> Result<bool, ApplicationError> {
    let (needs_baseline, has_pending, has_proposal_subs) = {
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
            return Ok(false);
        }
        let needs_baseline = guard.baseline.is_none();
        let has_pending = guard.entries.values().any(entry_has_pending);
        let has_proposal_subs = guard.entries.values().any(entry_needs_proposals);
        (needs_baseline, has_pending, has_proposal_subs)
    };

    let svc_wm = Arc::clone(&services);
    let wm =
        tokio::task::spawn_blocking(move || svc_wm.document_queries().workspace_change_watermark())
            .await
            .map_err(|e| ApplicationError::InvalidInput {
                code: "SUBSCRIPTION_JOIN",
                message: e.to_string(),
            })??;

    let now = unix_now_secs();
    let wm_changed = state.last_watermark != Some(wm);
    let expiry_reached =
        has_proposal_subs && state.next_proposal_expiry.is_some_and(|exp| now >= exp);
    let proposal_coverage_needed = has_proposal_subs && !state.baseline_has_proposals;
    let rescan_needed = wm_changed || expiry_reached || needs_baseline || proposal_coverage_needed;

    if !rescan_needed && !has_pending {
        return Ok(false);
    }

    let next_snap_opt = if rescan_needed {
        let (snap, next_exp) =
            snapshot_workspace_state_filtered(Arc::clone(&services), has_proposal_subs).await?;
        state.last_watermark = Some(wm);
        state.next_proposal_expiry = next_exp;
        state.baseline_has_proposals = has_proposal_subs;
        Some(snap)
    } else {
        None
    };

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
        return Ok(false);
    }

    let delta = match next_snap_opt {
        Some(next_snap) => match guard.baseline.replace(next_snap.clone()) {
            None => SnapshotDelta {
                changed_docs: Default::default(),
                doc_list_changed: false,
                changed_proposals: Default::default(),
                proposal_list_changed: false,
            },
            Some(prev) => compute_delta(&prev, &next_snap),
        },
        None => SnapshotDelta {
            changed_docs: Default::default(),
            doc_list_changed: false,
            changed_proposals: Default::default(),
            proposal_list_changed: false,
        },
    };

    let has_coalesced = guard.entries.values().any(entry_has_pending);
    if delta.is_empty() && !has_coalesced {
        return Ok(false);
    }

    dispatch_notifications_to_entries(&mut guard.entries, &delta);
    manager
        .active_count
        .store(guard.entries.len(), Ordering::Release);
    Ok(true)
}

#[derive(Clone, Copy)]
enum PendingKind {
    ToolsListChanged,
    ResourcesListChanged,
    ResourceUri,
}

fn dispatch_notifications_to_entries(
    entries: &mut BTreeMap<String, SubscriptionEntry>,
    delta: &SnapshotDelta,
) {
    let mut drop_keys = Vec::new();
    for (key, entry) in entries.iter_mut() {
        let mut msgs: Vec<(Option<String>, PendingKind, String)> = Vec::new();
        if entry.pending_coalesced_tools_list_changed {
            msgs.push((
                None,
                PendingKind::ToolsListChanged,
                format_tools_list_changed(&entry.request_id),
            ));
        }
        if entry.pending_coalesced_list_changed {
            msgs.push((
                None,
                PendingKind::ResourcesListChanged,
                format_list_changed(entry.era, &entry.request_id),
            ));
        }
        let coalesced_uris: Vec<String> = entry.pending_coalesced_uris.iter().cloned().collect();
        for uri in coalesced_uris {
            msgs.push((
                Some(uri.clone()),
                PendingKind::ResourceUri,
                format_resource_updated(entry.era, &entry.request_id, &uri),
            ));
        }
        entry.pending_coalesced_tools_list_changed = false;
        entry.pending_coalesced_list_changed = false;
        entry.pending_coalesced_uris.clear();
        entry.dirty_resync_pending = false;

        if !delta.is_empty() {
            for msg in collect_matching_notifications(
                entry.era,
                &entry.request_id,
                &entry.targets,
                entry.notify_updated,
                entry.notify_list_changed,
                entry.lifecycle_enabled,
                delta,
            ) {
                let parsed = serde_json::from_str::<Value>(&msg).ok();
                let is_lc = parsed
                    .as_ref()
                    .and_then(|v| v.get("method"))
                    .and_then(Value::as_str)
                    == Some("notifications/resources/list_changed");
                let kind = if is_lc {
                    PendingKind::ResourcesListChanged
                } else {
                    PendingKind::ResourceUri
                };
                let uri = parsed
                    .as_ref()
                    .and_then(|v| v.get("params"))
                    .and_then(|p| p.get("uri"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                msgs.push((uri, kind, msg));
            }
        }

        let mut hit_full = false;
        let mut closed = false;
        for (uri_opt, kind, msg) in msgs {
            if hit_full {
                coalesce_pending_item(entry, uri_opt, kind);
                continue;
            }
            match entry.tx.try_send(msg) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(_)) => {
                    hit_full = true;
                    entry.dirty_resync_pending = true;
                    coalesce_pending_item(entry, uri_opt, kind);
                }
                Err(mpsc::error::TrySendError::Closed(_)) => {
                    closed = true;
                    break;
                }
            }
        }
        if closed {
            drop_keys.push(key.clone());
        } else if hit_full {
            entry.overflow_strikes = entry.overflow_strikes.saturating_add(1);
            if entry.overflow_strikes >= 4 {
                entry.cancel_notify.notify_waiters();
                drop_keys.push(key.clone());
            }
        } else {
            entry.overflow_strikes = 0;
        }
    }
    for k in drop_keys {
        entries.remove(&k);
    }
}

fn coalesce_pending_item(
    entry: &mut SubscriptionEntry,
    uri_opt: Option<String>,
    kind: PendingKind,
) {
    match kind {
        PendingKind::ToolsListChanged => entry.pending_coalesced_tools_list_changed = true,
        PendingKind::ResourcesListChanged => entry.pending_coalesced_list_changed = true,
        PendingKind::ResourceUri => {
            if let Some(u) = uri_opt {
                entry.pending_coalesced_uris.insert(u);
            }
        }
    }
}

pub(crate) async fn snapshot_workspace_state(
    services: Arc<AppServices>,
) -> Result<WalSnapshot, ApplicationError> {
    let (snap, _) = snapshot_workspace_state_filtered(services, true).await?;
    Ok(snap)
}

async fn snapshot_workspace_state_filtered(
    services: Arc<AppServices>,
    include_proposals: bool,
) -> Result<(WalSnapshot, Option<u64>), ApplicationError> {
    tokio::task::spawn_blocking(move || {
        snapshot_workspace_sync_filtered(&services, include_proposals)
    })
    .await
    .map_err(|e| ApplicationError::InvalidInput {
        code: "SUBSCRIPTION_JOIN",
        message: e.to_string(),
    })?
}

pub(crate) fn snapshot_workspace_sync(
    services: &Arc<AppServices>,
) -> Result<WalSnapshot, ApplicationError> {
    let (snap, _) = snapshot_workspace_sync_filtered(services, true)?;
    Ok(snap)
}

fn snapshot_workspace_sync_filtered(
    services: &Arc<AppServices>,
    include_proposals: bool,
) -> Result<(WalSnapshot, Option<u64>), ApplicationError> {
    let docs = services.document_queries().list_documents()?;
    let now = unix_now_secs();
    let mut next_expiry: Option<u64> = None;
    let mut proposals_map = BTreeMap::new();

    if include_proposals {
        let mut all_summaries: Vec<ProposalSyncSummary> = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..50 {
            let (page, next_cursor) = services
                .proposal_workflow()
                .list_proposal_sync_summaries_paged(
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
        for p in all_summaries {
            let eff = effective_sync_status(&p.status, p.expires_at_epoch_secs, now);
            if !matches!(
                eff.as_str(),
                "committed" | "applied" | "rejected" | "deleted" | "expired"
            ) {
                if let Some(exp) = p.expires_at_epoch_secs.filter(|exp| *exp > now) {
                    next_expiry = Some(next_expiry.map_or(exp, |cur| cur.min(exp)));
                }
            }
            proposals_map.insert(p.run_id, (p.target_document_id, p.state_revision, eff));
        }
    }

    let snap = WalSnapshot {
        docs: docs
            .into_iter()
            .map(|d| (d.id, (d.document_revision, d.full_fingerprint)))
            .collect(),
        proposals: proposals_map,
    };
    Ok((snap, next_expiry))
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

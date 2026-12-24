//! Pure workspace snapshot & notification dispatch helpers for MCP subscriptions (`M3-1`, `M-P1-4`).

use std::collections::BTreeMap;
use std::sync::Arc;

use p2a_application::{AppServices, ApplicationError, ALL_PROPOSAL_KINDS};
use p2a_ports::ProposalSyncSummary;
use serde_json::Value;
use tokio::sync::mpsc;

use super::parse::{
    collect_matching_notifications, format_list_changed, format_resource_updated,
    format_tools_list_changed, SnapshotDelta, SubscribableTarget, SubscriptionEntry, WalSnapshot,
};
use crate::rpc_framing::unix_now_secs;

const SUMMARY_PAGE_SIZE: usize = 200;

pub(crate) fn entry_has_pending(e: &SubscriptionEntry) -> bool {
    e.dirty_resync_pending
        || e.pending_coalesced_list_changed
        || e.pending_coalesced_tools_list_changed
        || !e.pending_coalesced_uris.is_empty()
}

pub(crate) fn entry_needs_proposals(e: &SubscriptionEntry) -> bool {
    (e.notify_list_changed && e.lifecycle_enabled)
        || e.targets.iter().any(|(_, t)| {
            matches!(
                t,
                SubscribableTarget::ProposalCollection
                    | SubscribableTarget::ProposalResource { .. }
            )
        })
}

pub(crate) async fn snapshot_workspace_state(
    services: Arc<AppServices>,
) -> Result<WalSnapshot, ApplicationError> {
    let (snap, _) = snapshot_workspace_state_filtered(services, true).await?;
    Ok(snap)
}

pub(crate) async fn snapshot_workspace_state_filtered(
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

#[derive(Clone, Copy)]
enum PendingKind {
    ToolsListChanged,
    ResourcesListChanged,
    ResourceUri,
}

pub(crate) fn dispatch_notifications_to_entries(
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

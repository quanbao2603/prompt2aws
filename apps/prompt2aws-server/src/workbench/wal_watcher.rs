//! Cross-process SQLite WAL SSE sync watcher (`WLP-3`, `WLP-C11`, `ADR-013`).
//!
//! Strictly uses `p2a-application` port facades inside `tokio::task::spawn_blocking`
//! (zero `rusqlite`, zero SQL literals, zero `p2a_persistence`/`p2a_infrastructure` imports).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;
use std::time::Duration;

use p2a_application::{ApplicationError, ALL_PROPOSAL_KINDS};
use p2a_ports::ProposalSyncSummary;
use serde_json::{json, Value};
use tokio::{sync::watch, task::JoinHandle};

use crate::runtime_support::unix_now_secs;
use crate::state::{AppFacadeState, SseEventHub};

const BASE_POLL_MS: u64 = 2_500;
const MAX_BACKOFF_MS: u64 = 20_000;
const IDLE_SLEEP_SECS: u64 = 30;
const MAX_EVENTS_PER_TICK: usize = 32;
const SUMMARY_PAGE_SIZE: usize = 200;

/// Digest per `run_id`: `(kind, effective_status, state_revision, is_pre_document_draft)`.
type ProposalDigestEntry = (String, String, u64, bool);

#[derive(Debug, Default)]
pub struct WalWatcherState {
    initialized: bool,
    last_watermark: Option<(u64, u64)>,
    next_expiry_epoch: Option<u64>,
    doc_revisions: BTreeMap<String, u64>,
    proposal_digests: BTreeMap<String, BTreeMap<String, ProposalDigestEntry>>,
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

fn is_active_inbox_status(effective_status: &str) -> bool {
    matches!(effective_status, "pending_approval" | "approved_by_human")
}

/// Checks O(1) `WorkspaceChangeWatchService::current_watermark()` first and only runs
/// `DocumentQueries::list_documents` + paged `ProposalWorkflowFacade::list_proposal_sync_summaries_paged`
/// on initialization, watermark change, or pending proposal expiry boundary (`S2-7` #7).
pub async fn poll_wal_once(
    app: &AppFacadeState,
    sse_hub: &SseEventHub,
    watcher: &mut WalWatcherState,
) -> Result<usize, ApplicationError> {
    let now = unix_now_secs();
    let skip_scan =
        if watcher.initialized && !watcher.next_expiry_epoch.is_some_and(|exp| now >= exp) {
            if let Some(prev_wm) = watcher.last_watermark {
                let svc_wm = app.services_arc();
                let cur_wm = tokio::task::spawn_blocking(move || {
                    svc_wm
                        .document_queries()
                        .watch_service()
                        .map(|w| w.current_watermark())
                        .transpose()
                })
                .await
                .map_err(|e| ApplicationError::InvalidInput {
                    code: "SERVER_JOIN",
                    message: e.to_string(),
                })??;
                cur_wm.is_some_and(|wm| wm == prev_wm)
            } else {
                false
            }
        } else {
            false
        };
    if skip_scan {
        return Ok(0);
    }

    let services = app.services_arc();
    let (wm, docs, summaries) = tokio::task::spawn_blocking(move || {
        let queries = services.document_queries();
        let wm = queries
            .watch_service()
            .map(|w| w.current_watermark())
            .transpose()?;
        let d = queries.list_documents()?;
        let proposals = services.proposal_workflow();
        let mut all_summaries: Vec<ProposalSyncSummary> = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..50 {
            let (page, next_cursor) = proposals.list_proposal_sync_summaries_paged(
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
        Ok::<_, ApplicationError>((wm, d, all_summaries))
    })
    .await
    .map_err(|e| ApplicationError::InvalidInput {
        code: "SERVER_JOIN",
        message: e.to_string(),
    })??;

    let mut next_expiry_epoch: Option<u64> = None;
    let next_docs: BTreeMap<String, u64> = docs
        .into_iter()
        .map(|d| (d.id, d.document_revision))
        .collect();
    let mut next_digests: BTreeMap<String, BTreeMap<String, ProposalDigestEntry>> = BTreeMap::new();
    for run in summaries {
        let eff = effective_sync_status(&run.status, run.expires_at_epoch_secs, now);
        if matches!(eff.as_str(), "pending_approval" | "approved_by_human") {
            if let Some(exp) = run.expires_at_epoch_secs {
                next_expiry_epoch = Some(next_expiry_epoch.map_or(exp, |cur| cur.min(exp)));
            }
        }
        next_digests
            .entry(run.target_document_id)
            .or_default()
            .insert(
                run.run_id,
                (run.kind, eff, run.state_revision, run.is_pre_document_draft),
            );
    }
    sse_hub.set_workspace_revision_digest(compute_workspace_digest(&next_docs, &next_digests));
    watcher.last_watermark = wm;
    watcher.next_expiry_epoch = next_expiry_epoch;

    if !watcher.initialized {
        watcher.doc_revisions = next_docs;
        watcher.proposal_digests = next_digests;
        watcher.initialized = true;
        return Ok(0);
    }

    let events = collect_delta_events(sse_hub, watcher, &next_docs, &next_digests);
    watcher.doc_revisions = next_docs;
    watcher.proposal_digests = next_digests;
    if events.len() > MAX_EVENTS_PER_TICK {
        sse_hub.emit_event(
            "external_workspace_changed",
            json!({ "schema_version": 1, "changed_count": events.len() }),
        );
        return Ok(1);
    }
    let count = events.len();
    for (event_type, payload) in events {
        sse_hub.emit_event(event_type, payload);
    }
    Ok(count)
}

fn collect_delta_events(
    sse_hub: &SseEventHub,
    w: &WalWatcherState,
    docs: &BTreeMap<String, u64>,
    digests: &BTreeMap<String, BTreeMap<String, ProposalDigestEntry>>,
) -> Vec<(&'static str, Value)> {
    let mut ev = Vec::new();
    for (id, rev) in docs {
        if w.doc_revisions.get(id) != Some(rev) && !sse_hub.is_recent_internal_revision(id, *rev) {
            ev.push((
                "external_doc_updated",
                json!({ "schema_version": 1, "document_id": id, "revision": rev }),
            ));
        }
    }
    for old_id in w.doc_revisions.keys() {
        if !docs.contains_key(old_id) {
            ev.push((
                "document_deleted",
                json!({ "schema_version": 1, "document_id": old_id }),
            ));
        }
    }
    let keys: BTreeSet<&str> = w
        .proposal_digests
        .keys()
        .chain(digests.keys())
        .map(String::as_str)
        .collect();
    for id in keys {
        let curr = digests.get(id);
        let prev = w.proposal_digests.get(id);
        if curr != prev {
            let pending_count = curr
                .map(|m| {
                    m.values()
                        .filter(|(_, st, _, _)| is_active_inbox_status(st))
                        .count()
                })
                .unwrap_or(0);
            let is_pre_document_draft = curr
                .map(|m| m.values().any(|(_, _, _, pre)| *pre))
                .unwrap_or(false);
            ev.push((
                "mcp_proposals_changed",
                json!({
                    "schema_version": 1,
                    "document_id": id,
                    "pending_count": pending_count,
                    "is_pre_document_draft": is_pre_document_draft
                }),
            ));
        }
    }
    ev
}

fn compute_workspace_digest(
    docs: &BTreeMap<String, u64>,
    digests: &BTreeMap<String, BTreeMap<String, ProposalDigestEntry>>,
) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        hash ^= 0xff;
        hash = hash.wrapping_mul(0x100000001b3);
    };
    for (id, rev) in docs {
        feed(id.as_bytes());
        feed(&rev.to_le_bytes());
    }
    for (doc_id, runs) in digests {
        feed(doc_id.as_bytes());
        for (run_id, (kind, st, srev, pre)) in runs {
            feed(run_id.as_bytes());
            feed(kind.as_bytes());
            feed(st.as_bytes());
            feed(&srev.to_le_bytes());
            feed(&[u8::from(*pre)]);
        }
    }
    format!("{hash:016x}")
}

/// Spawns the bounded WAL polling loop; shuts down promptly when `shutdown_rx` becomes `true`.
pub fn spawn_wal_watcher(
    app: AppFacadeState,
    sse_hub: SseEventHub,
    mut shutdown_rx: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let (mut watcher, mut backoff_ms) = (WalWatcherState::default(), BASE_POLL_MS);
        while !*shutdown_rx.borrow() {
            if sse_hub.active_sse_streams().load(Ordering::Relaxed) == 0 {
                // Keep watcher baseline across SSE disconnects so deltas occurring while
                // clients are offline emit immediately on reconnect (`W-P0-2`).
                backoff_ms = BASE_POLL_MS;
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(IDLE_SLEEP_SECS)) => {}
                    _ = sse_hub.sse_notify().notified() => {}
                    _ = shutdown_rx.changed() => break,
                }
                continue;
            }
            let wait_ms = match poll_wal_once(&app, &sse_hub, &mut watcher).await {
                Ok(_) => {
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
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(wait_ms)) => {}
                _ = shutdown_rx.changed() => break,
            }
        }
    })
}

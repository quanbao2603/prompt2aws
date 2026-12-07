//! Cross-process SQLite WAL SSE sync watcher (`WLP-3`, `WLP-C11`).
//!
//! Strictly uses `p2a-application` port facades inside `tokio::task::spawn_blocking`
//! (zero `rusqlite`, zero SQL literals, zero `p2a_persistence`/`p2a_infrastructure` imports).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{atomic::Ordering, Arc};
use std::time::Duration;

use p2a_application::{ApplicationError, MCP_PROPOSAL_RUN_KIND};
use serde_json::{json, Value};
use tokio::{sync::watch, task::JoinHandle};

use crate::{routes::unix_now_secs, state::ServerState};

const BASE_POLL_MS: u64 = 2_500;
const MAX_BACKOFF_MS: u64 = 20_000;
const IDLE_SLEEP_SECS: u64 = 30;
const MAX_EVENTS_PER_TICK: usize = 32;

#[derive(Debug, Default)]
pub struct WalWatcherState {
    initialized: bool,
    doc_revisions: BTreeMap<String, u64>,
    proposal_counts: BTreeMap<String, (usize, u64)>,
}

/// Polls `list_documents` and `list_run_sync_summaries` once, capturing an initial baseline
/// without emitting events or emitting coalesced cross-process change events (`<= 32/tick`).
pub async fn poll_wal_once(
    state: &Arc<ServerState>,
    watcher: &mut WalWatcherState,
) -> Result<usize, ApplicationError> {
    let services = Arc::clone(&state.services);
    let (docs, runs) = tokio::task::spawn_blocking(move || {
        let d = services.workspace().list_documents()?;
        let r = services
            .runtime_runs
            .list_run_sync_summaries(MCP_PROPOSAL_RUN_KIND, 500)?;
        Ok::<_, ApplicationError>((d, r))
    })
    .await
    .map_err(|e| ApplicationError::InvalidInput {
        code: "SERVER_JOIN",
        message: e.to_string(),
    })??;

    let now = unix_now_secs();
    let next_docs: BTreeMap<String, u64> = docs
        .into_iter()
        .map(|d| (d.id, d.document_revision))
        .collect();
    let mut next_props: BTreeMap<String, (usize, u64)> = BTreeMap::new();
    for run in runs {
        if run.status == "pending_approval" && !run.expires_at_epoch_secs.is_some_and(|e| now >= e)
        {
            let e = next_props.entry(run.document_id).or_insert((0, 0));
            e.0 += 1;
            e.1 = e.1.max(run.created_at_epoch_secs);
        }
    }
    if !watcher.initialized {
        watcher.doc_revisions = next_docs;
        watcher.proposal_counts = next_props;
        watcher.initialized = true;
        return Ok(0);
    }

    let events = collect_delta_events(state, watcher, &next_docs, &next_props);
    watcher.doc_revisions = next_docs;
    watcher.proposal_counts = next_props;
    if events.len() > MAX_EVENTS_PER_TICK {
        state.emit_event(
            "external_workspace_changed",
            json!({ "schema_version": 1, "changed_count": events.len() }),
        );
        return Ok(1);
    }
    let count = events.len();
    for (event_type, payload) in events {
        state.emit_event(event_type, payload);
    }
    Ok(count)
}

fn collect_delta_events(
    state: &ServerState,
    w: &WalWatcherState,
    docs: &BTreeMap<String, u64>,
    props: &BTreeMap<String, (usize, u64)>,
) -> Vec<(&'static str, Value)> {
    let mut ev = Vec::new();
    for (id, rev) in docs {
        if w.doc_revisions.get(id) != Some(rev) && !state.is_recent_internal_revision(id, *rev) {
            ev.push((
                "external_doc_updated",
                json!({ "schema_version": 1, "document_id": id, "revision": rev }),
            ));
        }
    }
    let keys: BTreeSet<&str> = w
        .proposal_counts
        .keys()
        .chain(props.keys())
        .map(String::as_str)
        .collect();
    for id in keys {
        let curr = props.get(id).copied().unwrap_or((0, 0));
        if curr != w.proposal_counts.get(id).copied().unwrap_or((0, 0)) {
            ev.push((
                "mcp_proposals_changed",
                json!({ "schema_version": 1, "document_id": id, "pending_count": curr.0 }),
            ));
        }
    }
    ev
}

/// Spawns the bounded WAL polling loop; shuts down promptly when `shutdown_rx` becomes `true`.
pub fn spawn_wal_watcher(
    state: Arc<ServerState>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let (mut watcher, mut backoff_ms) = (WalWatcherState::default(), BASE_POLL_MS);
        while !*shutdown_rx.borrow() {
            if state.active_sse_streams.load(Ordering::Relaxed) == 0 {
                watcher = WalWatcherState::default();
                backoff_ms = BASE_POLL_MS;
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(IDLE_SLEEP_SECS)) => {}
                    _ = state.sse_notify.notified() => {}
                    _ = shutdown_rx.changed() => break,
                }
                continue;
            }
            let wait_ms = match poll_wal_once(&state, &mut watcher).await {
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

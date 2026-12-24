//! Bounded SSE broadcast hub, active stream counter, and internal echo suppression (`S4-1`).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use tokio::sync::{broadcast, Notify};

pub const MAX_CONCURRENT_SSE_STREAMS: usize = 16;
const MAX_INTERNAL_DOC_REVISIONS: usize = 512;
const INTERNAL_REVISION_SUPPRESS_TTL: Duration = Duration::from_secs(10);

struct SseEventHubInner {
    events_tx: broadcast::Sender<String>,
    active_sse_streams: AtomicUsize,
    sse_notify: Notify,
    internal_doc_revisions: RwLock<BTreeMap<(String, u64), Instant>>,
    workspace_revision_digest: RwLock<Option<String>>,
}

impl std::fmt::Debug for SseEventHubInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SseEventHub")
            .field(
                "active_sse",
                &self.active_sse_streams.load(Ordering::Relaxed),
            )
            .finish()
    }
}

/// Narrow Axum `FromRef` sub-state owning the SSE broadcast channel, bounded stream counter,
/// WAL watcher wake notify, and HTTP self-echo suppression cache.
#[derive(Debug, Clone)]
pub struct SseEventHub {
    inner: Arc<SseEventHubInner>,
}

impl Default for SseEventHub {
    fn default() -> Self {
        Self::new()
    }
}

impl SseEventHub {
    pub fn new() -> Self {
        let (events_tx, _) = broadcast::channel(64);
        Self {
            inner: Arc::new(SseEventHubInner {
                events_tx,
                active_sse_streams: AtomicUsize::new(0),
                sse_notify: Notify::new(),
                internal_doc_revisions: RwLock::new(BTreeMap::new()),
                workspace_revision_digest: RwLock::new(None),
            }),
        }
    }

    pub fn emit_event(&self, event_type: &str, payload: serde_json::Value) {
        let envelope = serde_json::json!({
            "schema_version": 1,
            "event": event_type,
            "data": payload
        });
        let _ = self.inner.events_tx.send(envelope.to_string());
    }

    pub fn subscribe(&self) -> broadcast::Receiver<String> {
        self.inner.events_tx.subscribe()
    }

    pub fn active_sse_streams(&self) -> &AtomicUsize {
        &self.inner.active_sse_streams
    }

    pub fn sse_notify(&self) -> &Notify {
        &self.inner.sse_notify
    }

    /// Records a `(document_id, revision)` mutated internally by this HTTP server so `wal_watcher`
    /// suppresses self-echo for ~10 seconds (`WLP-3`).
    pub fn record_internal_doc_revision(&self, doc_id: &str, revision: u64) {
        let now = Instant::now();
        if let Ok(mut guard) = self.inner.internal_doc_revisions.write() {
            guard.retain(|_, ts| {
                now.saturating_duration_since(*ts) <= INTERNAL_REVISION_SUPPRESS_TTL
            });
            while guard.len() >= MAX_INTERNAL_DOC_REVISIONS {
                let Some(oldest) = guard
                    .iter()
                    .min_by_key(|(_, ts)| *ts)
                    .map(|(k, _)| k.clone())
                else {
                    break;
                };
                guard.remove(&oldest);
            }
            guard.insert((doc_id.to_string(), revision), now);
        }
    }

    /// Returns `true` if `(doc_id, revision)` was recently mutated by this HTTP server.
    pub fn is_recent_internal_revision(&self, doc_id: &str, revision: u64) -> bool {
        let now = Instant::now();
        self.inner
            .internal_doc_revisions
            .read()
            .ok()
            .and_then(|guard| guard.get(&(doc_id.to_string(), revision)).copied())
            .is_some_and(|ts| now.saturating_duration_since(ts) <= INTERNAL_REVISION_SUPPRESS_TTL)
    }

    pub fn set_workspace_revision_digest(&self, digest: String) {
        if let Ok(mut guard) = self.inner.workspace_revision_digest.write() {
            *guard = Some(digest);
        }
    }

    pub fn workspace_revision_digest(&self) -> Option<String> {
        self.inner
            .workspace_revision_digest
            .read()
            .ok()
            .and_then(|g| g.clone())
    }
}

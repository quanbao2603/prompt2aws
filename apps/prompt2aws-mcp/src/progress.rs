//! Event-driven cancellation signal, bounded pre-cancel queue, stdio notification channel, and preview semaphore (`S4-2`).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use p2a_ports::{AtomicCancelFlag, CancellationCheck};
use serde_json::Value;
use tokio::sync::{mpsc, Notify, OwnedSemaphorePermit, Semaphore};

use crate::rpc_framing::{request_id_key, ToolExecError};

const MAX_QUEUED_PRE_CANCEL_IDS: usize = 64;
pub(crate) const MAX_CONCURRENT_PREVIEW_RENDERS: usize = 2;
const PREVIEW_SEMAPHORE_WAIT_MS: u64 = 2_000;

/// Event-driven cancellation wrapper combining `p2a_ports::AtomicCancelFlag` with `tokio::sync::Notify` (`M-P1-4`).
#[derive(Debug, Clone)]
pub struct McpCancelSignal {
    flag: Arc<AtomicCancelFlag>,
    notify: Arc<Notify>,
}

impl McpCancelSignal {
    pub fn new() -> Self {
        Self {
            flag: Arc::new(AtomicCancelFlag::new()),
            notify: Arc::new(Notify::new()),
        }
    }

    pub fn from_flag(flag: Arc<AtomicCancelFlag>) -> Self {
        Self {
            flag,
            notify: Arc::new(Notify::new()),
        }
    }

    pub fn cancel(&self) {
        self.flag.cancel();
        self.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.is_cancelled()
    }

    pub fn flag_arc(&self) -> Arc<AtomicCancelFlag> {
        Arc::clone(&self.flag)
    }

    pub fn as_check(&self) -> &dyn CancellationCheck {
        self.flag.as_ref()
    }

    pub(crate) async fn notified(&self) {
        loop {
            let fut = self.notify.notified();
            if self.flag.is_cancelled() {
                return;
            }
            fut.await;
            if self.flag.is_cancelled() {
                return;
            }
        }
    }
}

impl Default for McpCancelSignal {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Default)]
struct PreCancelQueue {
    ids: BTreeSet<String>,
    order: VecDeque<String>,
}

/// Tracks active/pre-cancelled JSON-RPC requests, stdio notification channel, log throttle,
/// and bounded preview-render permits (`S4-2`).
pub struct McpProgressTracker {
    pre_cancelled: Mutex<PreCancelQueue>,
    active_cancellations: Mutex<BTreeMap<String, McpCancelSignal>>,
    stdio_notify_tx: Mutex<Option<mpsc::Sender<String>>>,
    preview_semaphore: Arc<Semaphore>,
    last_log_ms: AtomicU64,
}

impl std::fmt::Debug for McpProgressTracker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpProgressTracker")
            .field("active_requests", &self.active_request_count())
            .field(
                "preview_available_permits",
                &self.preview_semaphore.available_permits(),
            )
            .finish()
    }
}

impl Default for McpProgressTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl McpProgressTracker {
    pub fn new() -> Self {
        Self {
            pre_cancelled: Mutex::new(PreCancelQueue::default()),
            active_cancellations: Mutex::new(BTreeMap::new()),
            stdio_notify_tx: Mutex::new(None),
            preview_semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_PREVIEW_RENDERS)),
            last_log_ms: AtomicU64::new(u64::MAX),
        }
    }

    pub fn active_request_count(&self) -> usize {
        self.active_cancellations
            .lock()
            .map(|active| active.len())
            .unwrap_or(0)
    }

    pub(crate) fn cancel_request(&self, request_id: &Value) {
        let key = request_id_key(request_id);
        if let Ok(active) = self.active_cancellations.lock() {
            if let Some(sig) = active.get(&key) {
                sig.cancel();
                return;
            }
        }
        if let Ok(mut queue) = self.pre_cancelled.lock() {
            if !queue.ids.contains(&key) {
                while queue.order.len() >= MAX_QUEUED_PRE_CANCEL_IDS {
                    if let Some(oldest) = queue.order.pop_front() {
                        queue.ids.remove(&oldest);
                    }
                }
                queue.order.push_back(key.clone());
                queue.ids.insert(key);
            }
        }
    }

    pub(crate) fn cancel_all_active(&self) {
        if let Ok(active) = self.active_cancellations.lock() {
            for sig in active.values() {
                sig.cancel();
            }
        }
    }

    pub(crate) fn remove_pre_cancelled(&self, key: &str) -> bool {
        let Ok(mut queue) = self.pre_cancelled.lock() else {
            return false;
        };
        let removed = queue.ids.remove(key);
        if removed {
            queue.order.retain(|item| item != key);
        }
        removed
    }

    /// Registers an active JSON-RPC request signal. Returns `Ok(false)` on duplicate active ID,
    /// or `Err(())` if the lock is poisoned.
    pub(crate) fn register_active_request(
        &self,
        req_key: String,
        signal: McpCancelSignal,
    ) -> Result<bool, ()> {
        let mut active = self.active_cancellations.lock().map_err(|_| ())?;
        if active.contains_key(&req_key) {
            return Ok(false);
        }
        active.insert(req_key, signal);
        Ok(true)
    }

    pub(crate) fn finish_active_request(&self, req_key: &str) {
        if let Ok(mut active) = self.active_cancellations.lock() {
            active.remove(req_key);
        }
    }

    pub(crate) fn set_stdio_notify_sender(&self, tx: mpsc::Sender<String>) {
        if let Ok(mut guard) = self.stdio_notify_tx.lock() {
            *guard = Some(tx);
        }
    }

    pub(crate) fn clear_stdio_notify_sender(&self) {
        if let Ok(mut guard) = self.stdio_notify_tx.lock() {
            *guard = None;
        }
    }

    pub(crate) fn stdio_notify_sender(&self) -> Option<mpsc::Sender<String>> {
        self.stdio_notify_tx.lock().ok().and_then(|g| g.clone())
    }

    #[cfg(test)]
    pub(crate) fn available_preview_permits(&self) -> usize {
        self.preview_semaphore.available_permits()
    }

    pub(crate) fn try_acquire_preview_permit(&self) -> Result<OwnedSemaphorePermit, ToolExecError> {
        self.preview_semaphore
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                ToolExecError::new(
                    "PREVIEW_RENDER_BUSY",
                    "preview renderer concurrency limit reached; retry shortly",
                    true,
                    -32000,
                )
            })
    }

    pub(crate) async fn acquire_preview_permit(
        &self,
        cancel: &McpCancelSignal,
    ) -> Result<OwnedSemaphorePermit, ToolExecError> {
        if cancel.is_cancelled() {
            return Err(ToolExecError::cancelled());
        }
        if let Ok(permit) = self.preview_semaphore.clone().try_acquire_owned() {
            return Ok(permit);
        }
        tokio::select! {
            biased;
            _ = cancel.notified() => Err(ToolExecError::cancelled()),
            res = self.preview_semaphore.clone().acquire_owned() => res.map_err(|_| {
                ToolExecError::new(
                    "PREVIEW_RENDER_BUSY",
                    "preview renderer semaphore closed",
                    false,
                    -32000,
                )
            }),
            _ = tokio::time::sleep(Duration::from_millis(PREVIEW_SEMAPHORE_WAIT_MS)) => Err(ToolExecError::new(
                "PREVIEW_RENDER_BUSY",
                "preview renderer concurrency limit reached; retry shortly",
                true,
                -32000,
            )),
        }
    }

    pub(crate) fn try_claim_log_window(
        &self,
        now_ms: u64,
        min_interval_ms: u64,
        force: bool,
    ) -> bool {
        let prev = self.last_log_ms.load(Ordering::Relaxed);
        if !force && prev != u64::MAX && now_ms.saturating_sub(prev) < min_interval_ms {
            return false;
        }
        self.last_log_ms.store(now_ms, Ordering::Relaxed);
        true
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{McpCancelSignal, McpProgressTracker, MAX_CONCURRENT_PREVIEW_RENDERS};
    use crate::rpc_framing::request_id_key;

    const MAX_QUEUED_PRE_CANCEL_IDS: usize = 64;

    #[test]
    fn tracker_cancels_active_and_bounds_pre_cancel_fifo() {
        let tracker = McpProgressTracker::new();
        assert_eq!(tracker.active_request_count(), 0);
        assert_eq!(
            tracker.available_preview_permits(),
            MAX_CONCURRENT_PREVIEW_RENDERS
        );

        let sig = McpCancelSignal::new();
        let req_id = json!("req-active");
        let key = request_id_key(&req_id);
        assert_eq!(
            tracker.register_active_request(key.clone(), sig.clone()),
            Ok(true)
        );
        assert_eq!(
            tracker.register_active_request(key.clone(), sig.clone()),
            Ok(false)
        );
        assert_eq!(tracker.active_request_count(), 1);
        assert!(!sig.is_cancelled());

        tracker.cancel_request(&req_id);
        assert!(sig.is_cancelled());
        tracker.finish_active_request(&key);
        assert_eq!(tracker.active_request_count(), 0);

        for idx in 0..=MAX_QUEUED_PRE_CANCEL_IDS {
            tracker.cancel_request(&json!(idx as u64));
        }
        assert!(!tracker.remove_pre_cancelled(&request_id_key(&json!(0u64))));
        assert!(
            tracker.remove_pre_cancelled(&request_id_key(&json!(MAX_QUEUED_PRE_CANCEL_IDS as u64)))
        );
    }

    #[test]
    fn tracker_log_window_is_instance_isolated() {
        let t1 = McpProgressTracker::new();
        let t2 = McpProgressTracker::new();
        assert!(t1.try_claim_log_window(1_000, 500, false));
        assert!(!t1.try_claim_log_window(1_200, 500, false));
        assert!(t1.try_claim_log_window(1_200, 500, true));
        assert!(t2.try_claim_log_window(1_100, 500, false));
    }
}

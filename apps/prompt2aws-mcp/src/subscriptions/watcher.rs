//! Background WAL/revision polling loop for live MCP subscriptions (`M3-1`, `S4-2`).

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use p2a_application::{AppServices, ApplicationError};

use super::core::SubscriptionHubCore;
use super::parse::{compute_delta, SnapshotDelta};
use super::snapshot::{
    dispatch_notifications_to_entries, entry_has_pending, entry_needs_proposals,
    snapshot_workspace_state_filtered,
};
use crate::rpc_framing::unix_now_secs;

const BASE_POLL_MS: u64 = 500;
const MID_POLL_MS: u64 = 1_000;
const MAX_IDLE_POLL_MS: u64 = 2_000;
const MAX_ERR_BACKOFF_MS: u64 = 5_000;

pub(super) struct PollState {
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

impl SubscriptionHubCore {
    pub(super) async fn run_watcher_loop(self: Arc<Self>, services: Arc<AppServices>) {
        let mut state = PollState::default();
        loop {
            if self.shutting_down.load(Ordering::Acquire) || self.try_park_watcher_if_idle() {
                break;
            }
            let wait_ms = match self
                .poll_once_and_dispatch(Arc::clone(&services), &mut state)
                .await
            {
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
            if self.shutting_down.load(Ordering::Acquire) || self.try_park_watcher_if_idle() {
                break;
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(wait_ms)) => {}
                _ = self.poll_wake.notified() => {
                    state.idle_ms = BASE_POLL_MS;
                }
            }
        }
        self.watcher_running.store(false, Ordering::Release);
    }

    fn try_park_watcher_if_idle(&self) -> bool {
        let Ok(mut guard) = self.inner.lock() else {
            self.watcher_running.store(false, Ordering::Release);
            return true;
        };
        if guard.entries.is_empty() {
            guard.baseline = None;
            guard.watcher_handle = None;
            self.active_count.store(0, Ordering::Release);
            self.watcher_running.store(false, Ordering::Release);
            true
        } else {
            false
        }
    }

    async fn poll_once_and_dispatch(
        &self,
        services: Arc<AppServices>,
        state: &mut PollState,
    ) -> Result<bool, ApplicationError> {
        let (needs_baseline, has_pending, has_proposal_subs) = {
            let mut guard = self.inner.lock().map_err(|_| {
                Self::park_application_error("LOCK_ERROR", "subscription lock error")
            })?;
            guard.entries.retain(|_, e| !e.tx.is_closed());
            if guard.entries.is_empty() {
                guard.baseline = None;
                self.active_count.store(0, Ordering::Release);
                return Ok(false);
            }
            (
                guard.baseline.is_none(),
                guard.entries.values().any(entry_has_pending),
                guard.entries.values().any(entry_needs_proposals),
            )
        };

        let svc_wm = Arc::clone(&services);
        let wm = tokio::task::spawn_blocking(move || {
            svc_wm.document_queries().workspace_change_watermark()
        })
        .await
        .map_err(|e| Self::park_application_error("SUBSCRIPTION_JOIN", e.to_string()))??;

        let now = unix_now_secs();
        let wm_changed = state.last_watermark != Some(wm);
        let expiry_reached =
            has_proposal_subs && state.next_proposal_expiry.is_some_and(|exp| now >= exp);
        let proposal_coverage_needed = has_proposal_subs && !state.baseline_has_proposals;
        let rescan_needed =
            wm_changed || expiry_reached || needs_baseline || proposal_coverage_needed;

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

        let mut guard = self
            .inner
            .lock()
            .map_err(|_| Self::park_application_error("LOCK_ERROR", "subscription lock error"))?;
        guard.entries.retain(|_, e| !e.tx.is_closed());
        if guard.entries.is_empty() {
            guard.baseline = None;
            self.active_count.store(0, Ordering::Release);
            return Ok(false);
        }

        let delta = match next_snap_opt {
            Some(next_snap) => match guard.baseline.replace(next_snap.clone()) {
                None => SnapshotDelta::empty(),
                Some(prev) => compute_delta(&prev, &next_snap),
            },
            None => SnapshotDelta::empty(),
        };

        let has_coalesced = guard.entries.values().any(entry_has_pending);
        if delta.is_empty() && !has_coalesced {
            return Ok(false);
        }

        dispatch_notifications_to_entries(&mut guard.entries, &delta);
        self.active_count
            .store(guard.entries.len(), Ordering::Release);
        Ok(true)
    }
}

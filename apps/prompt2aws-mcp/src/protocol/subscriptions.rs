//! Era-isolated live MCP workspace subscriptions & WAL/revision watcher (`M3-1`, `M-P0-5`).
//!
//! - Modern `2026-07-28`: `subscriptions/listen` emitting `notifications/subscriptions/acknowledged`
//!   first and correlating every notification/completion via `_meta["io.modelcontextprotocol/subscriptionId"] = request_id`.
//! - Legacy `2025-03-26` / `2025-06-18`: isolated `resources/subscribe` & `resources/unsubscribe`.
//! - Drives WAL/revision polling via `tokio::task::spawn_blocking` and `Arc<AppServices>` narrow
//!   facades ONLY when `active_subscribers > 0` (zero `p2a-persistence`/`rusqlite`/`notify`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use p2a_application::AppServices;
use serde_json::Value;
use tokio::sync::{mpsc, Notify};
use tokio::task::JoinHandle;

use crate::protocol::era::ProtocolEra;
use crate::protocol::rpc_framing::request_id_key;
pub(crate) use crate::protocol::subscriptions_parse::{
    format_tools_list_changed, parse_modern_listen_params, validate_subscribable_uri,
    ModernListenSpec, SubscribableTarget, WalSnapshot,
};
use crate::protocol::subscriptions_stdio::{build_ack_frame, check_subscription_capacity};
use crate::protocol::subscriptions_wal::{
    run_watcher_loop, snapshot_workspace_state, snapshot_workspace_sync,
};

pub const MAX_TOTAL_SUBSCRIPTIONS: usize = 64;
pub const MAX_SUBSCRIPTIONS_PER_OWNER: usize = 16;
const SUBSCRIPTION_CHANNEL_CAPACITY: usize = 32;

pub(crate) struct SubscriptionEntry {
    pub(crate) request_id: Value,
    pub(crate) era: ProtocolEra,
    pub(crate) owner_key: String,
    pub(crate) targets: Vec<(String, SubscribableTarget)>,
    pub(crate) notify_updated: bool,
    pub(crate) notify_list_changed: bool,
    pub(crate) notify_tools_list_changed: bool,
    pub(crate) lifecycle_enabled: bool,
    pub(crate) pending_coalesced_uris: BTreeSet<String>,
    pub(crate) pending_coalesced_list_changed: bool,
    pub(crate) pending_coalesced_tools_list_changed: bool,
    pub(crate) dirty_resync_pending: bool,
    pub(crate) overflow_strikes: u8,
    pub(crate) tx: mpsc::Sender<String>,
    pub(crate) _keepalive_rx: Option<mpsc::Receiver<String>>,
    pub(crate) cancel_notify: Arc<Notify>,
}

pub(crate) struct SubscriptionRegistryInner {
    pub(crate) entries: BTreeMap<String, SubscriptionEntry>,
    pub(crate) baseline: Option<WalSnapshot>,
    pub(crate) watcher_handle: Option<JoinHandle<()>>,
}

/// Bounded subscription registry & on-demand WAL/revision poller (`M3-1`, `S4-2`).
pub struct McpSubscriptionHub {
    pub(crate) inner: Mutex<SubscriptionRegistryInner>,
    pub(crate) active_count: AtomicUsize,
    pub(crate) watcher_running: AtomicBool,
    pub(crate) shutting_down: AtomicBool,
    pub(crate) poll_wake: Arc<Notify>,
}

/// Backwards-compatible alias for [`McpSubscriptionHub`].
pub type SubscriptionManager = McpSubscriptionHub;

impl std::fmt::Debug for McpSubscriptionHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpSubscriptionHub")
            .field("active_count", &self.active_count.load(Ordering::Relaxed))
            .field(
                "watcher_running",
                &self.watcher_running.load(Ordering::Relaxed),
            )
            .finish()
    }
}

/// RAII cleanup handle unregistering a subscription when its stream/request ends.
#[derive(Debug)]
pub(crate) struct SubscriptionGuard {
    manager: Arc<McpSubscriptionHub>,
    subscription_id: String,
}

impl Drop for SubscriptionGuard {
    fn drop(&mut self) {
        self.manager.unregister(&self.subscription_id);
    }
}

impl Default for McpSubscriptionHub {
    fn default() -> Self {
        Self::new()
    }
}

impl McpSubscriptionHub {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(SubscriptionRegistryInner {
                entries: BTreeMap::new(),
                baseline: None,
                watcher_handle: None,
            }),
            active_count: AtomicUsize::new(0),
            watcher_running: AtomicBool::new(false),
            shutting_down: AtomicBool::new(false),
            poll_wake: Arc::new(Notify::new()),
        }
    }

    pub fn active_subscriber_count(&self) -> usize {
        self.active_count.load(Ordering::Acquire)
    }

    pub fn is_watcher_running(&self) -> bool {
        self.watcher_running.load(Ordering::Acquire)
    }

    pub(crate) fn rearm(&self) {
        self.shutting_down.store(false, Ordering::Release);
    }

    pub(crate) fn notify_tools_list_changed(&self) {
        let mut need_wake = false;
        if let Ok(mut guard) = self.inner.lock() {
            let mut drop_keys = Vec::new();
            for (key, entry) in guard.entries.iter_mut() {
                if entry.era != ProtocolEra::Modern20260728 || !entry.notify_tools_list_changed {
                    continue;
                }
                let frame = format_tools_list_changed(&entry.request_id);
                match entry.tx.try_send(frame) {
                    Ok(()) => {}
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        entry.pending_coalesced_tools_list_changed = true;
                        entry.dirty_resync_pending = true;
                        entry.overflow_strikes = entry.overflow_strikes.saturating_add(1);
                        need_wake = true;
                        if entry.overflow_strikes >= 4 {
                            entry.cancel_notify.notify_waiters();
                            drop_keys.push(key.clone());
                        }
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => {
                        drop_keys.push(key.clone());
                    }
                }
            }
            for k in drop_keys {
                guard.entries.remove(&k);
            }
            self.active_count
                .store(guard.entries.len(), Ordering::Release);
        }
        if need_wake {
            self.poll_wake.notify_waiters();
        }
    }

    pub(crate) async fn register_modern(
        self: &Arc<Self>,
        services: Arc<AppServices>,
        owner_key: String,
        req_id: Value,
        lifecycle_enabled: bool,
        spec: ModernListenSpec,
    ) -> Result<
        (
            String,
            mpsc::Receiver<String>,
            Arc<Notify>,
            SubscriptionGuard,
        ),
        (i32, String),
    > {
        if self.shutting_down.load(Ordering::Acquire) {
            return Err((-32600, "MCP server is shutting down".to_string()));
        }
        let entry_key = format!("modern:{owner_key}:{}", request_id_key(&req_id));
        let needs_baseline = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| (-32603, "internal subscription lock error".to_string()))?;
            if guard.entries.contains_key(&entry_key) {
                return Err((
                    -32600,
                    "duplicate active subscriptions/listen request id".to_string(),
                ));
            }
            check_subscription_capacity(&guard.entries, &owner_key, None)?;
            guard.baseline.is_none()
        };

        let initial_snap = if needs_baseline {
            Some(
                snapshot_workspace_state(Arc::clone(&services))
                    .await
                    .map_err(|e| (-32000, e.to_string()))?,
            )
        } else {
            None
        };

        let (tx, rx) = mpsc::channel(SUBSCRIPTION_CHANNEL_CAPACITY);
        let cancel_notify = Arc::new(Notify::new());
        let ack_frame = build_ack_frame(&req_id, &spec);

        {
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| (-32603, "internal subscription lock error".to_string()))?;
            if guard.entries.contains_key(&entry_key) {
                return Err((
                    -32600,
                    "duplicate active subscriptions/listen request id".to_string(),
                ));
            }
            check_subscription_capacity(&guard.entries, &owner_key, None)?;
            if guard.baseline.is_none() {
                guard.baseline = initial_snap;
            }
            let notify_updated = !spec.targets.is_empty();
            guard.entries.insert(
                entry_key.clone(),
                SubscriptionEntry {
                    request_id: req_id,
                    era: ProtocolEra::Modern20260728,
                    owner_key,
                    targets: spec.targets,
                    notify_updated,
                    notify_list_changed: spec.notify_resources_list_changed,
                    notify_tools_list_changed: spec.notify_tools_list_changed,
                    lifecycle_enabled,
                    pending_coalesced_uris: BTreeSet::new(),
                    pending_coalesced_list_changed: false,
                    pending_coalesced_tools_list_changed: false,
                    dirty_resync_pending: false,
                    overflow_strikes: 0,
                    tx,
                    _keepalive_rx: None,
                    cancel_notify: Arc::clone(&cancel_notify),
                },
            );
            self.active_count
                .store(guard.entries.len(), Ordering::Release);
            self.ensure_watcher_locked(&mut guard, services);
        }
        self.poll_wake.notify_waiters();

        let guard = SubscriptionGuard {
            manager: Arc::clone(self),
            subscription_id: entry_key,
        };
        Ok((ack_frame, rx, cancel_notify, guard))
    }

    pub(crate) fn register_legacy(
        self: &Arc<Self>,
        services: &Arc<AppServices>,
        owner_key: &str,
        uri: &str,
        target: SubscribableTarget,
        tx_opt: Option<mpsc::Sender<String>>,
    ) -> Result<(), (i32, String)> {
        if self.shutting_down.load(Ordering::Acquire) {
            return Err((-32600, "MCP server is shutting down".to_string()));
        }
        let legacy_key = format!("legacy:{owner_key}:{uri}");
        let need_snap = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| (-32603, "internal subscription lock error".to_string()))?;
            check_subscription_capacity(&guard.entries, owner_key, Some(&legacy_key))?;
            guard.baseline.is_none()
        };

        let snap_opt = if need_snap {
            Some(snapshot_workspace_sync(services).map_err(|e| (-32000, e.to_string()))?)
        } else {
            None
        };
        let (tx, keepalive_rx) = match tx_opt {
            Some(sender) => (sender, None),
            None => {
                let (s, r) = mpsc::channel(4);
                (s, Some(r))
            }
        };

        {
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| (-32603, "internal subscription lock error".to_string()))?;
            check_subscription_capacity(&guard.entries, owner_key, Some(&legacy_key))?;
            if guard.baseline.is_none() {
                guard.baseline = snap_opt;
            }
            guard.entries.insert(
                legacy_key.clone(),
                SubscriptionEntry {
                    request_id: Value::Null,
                    era: ProtocolEra::Legacy20250326,
                    owner_key: owner_key.to_string(),
                    targets: vec![(uri.to_string(), target)],
                    notify_updated: true,
                    notify_list_changed: false,
                    notify_tools_list_changed: false,
                    lifecycle_enabled: false,
                    pending_coalesced_uris: BTreeSet::new(),
                    pending_coalesced_list_changed: false,
                    pending_coalesced_tools_list_changed: false,
                    dirty_resync_pending: false,
                    overflow_strikes: 0,
                    tx,
                    _keepalive_rx: keepalive_rx,
                    cancel_notify: Arc::new(Notify::new()),
                },
            );
            self.active_count
                .store(guard.entries.len(), Ordering::Release);
            if tokio::runtime::Handle::try_current().is_ok() {
                self.ensure_watcher_locked(&mut guard, Arc::clone(services));
            }
        }
        self.poll_wake.notify_waiters();
        Ok(())
    }

    pub(crate) fn unregister_legacy(&self, owner_key: &str, uri: &str) -> bool {
        self.unregister(&format!("legacy:{owner_key}:{uri}"))
    }

    pub(crate) fn unregister_owner(&self, owner_key: &str) -> usize {
        let removed_count = {
            let Ok(mut guard) = self.inner.lock() else {
                return 0;
            };
            let before = guard.entries.len();
            guard.entries.retain(|_, entry| {
                if entry.owner_key == owner_key {
                    entry.cancel_notify.notify_waiters();
                    false
                } else {
                    true
                }
            });
            let removed = before.saturating_sub(guard.entries.len());
            if guard.entries.is_empty() {
                guard.baseline = None;
            }
            self.active_count
                .store(guard.entries.len(), Ordering::Release);
            removed
        };
        if removed_count > 0 {
            self.poll_wake.notify_waiters();
        }
        removed_count
    }

    pub(crate) fn unregister(&self, sub_id: &str) -> bool {
        let removed = {
            let Ok(mut guard) = self.inner.lock() else {
                return false;
            };
            let entry = guard.entries.remove(sub_id);
            if guard.entries.is_empty() {
                guard.baseline = None;
            }
            self.active_count
                .store(guard.entries.len(), Ordering::Release);
            entry.is_some()
        };
        if removed {
            self.poll_wake.notify_waiters();
        }
        removed
    }

    pub async fn shutdown_and_await(&self) {
        self.begin_shutdown();
        let handle = {
            let Ok(mut guard) = self.inner.lock() else {
                return;
            };
            guard.watcher_handle.take()
        };
        if let Some(h) = handle {
            let _ = h.await;
        }
        self.watcher_running.store(false, Ordering::Release);
    }

    /// Signals shutdown synchronously (without awaiting the background watcher task) so all active
    /// `subscriptions/listen` streams and legacy watchers stop immediately.
    pub(crate) fn begin_shutdown(&self) {
        self.shutting_down.store(true, Ordering::Release);
        if let Ok(mut guard) = self.inner.lock() {
            let entries = std::mem::take(&mut guard.entries);
            for (_, entry) in entries {
                entry.cancel_notify.notify_waiters();
            }
            guard.baseline = None;
            self.active_count.store(0, Ordering::Release);
        }
        self.poll_wake.notify_waiters();
    }

    fn ensure_watcher_locked(
        self: &Arc<Self>,
        guard: &mut SubscriptionRegistryInner,
        services: Arc<AppServices>,
    ) {
        if self.watcher_running.load(Ordering::Acquire)
            || self.shutting_down.load(Ordering::Acquire)
        {
            return;
        }
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let mgr = Arc::clone(self);
            self.watcher_running.store(true, Ordering::Release);
            guard.watcher_handle = Some(rt.spawn(run_watcher_loop(mgr, services)));
        }
    }
}

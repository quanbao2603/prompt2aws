//! Era-isolated live MCP workspace subscriptions & WAL/revision watcher (`M3-1`).
//!
//! - Modern `2026-07-28`: `subscriptions/listen` + `subscriptions/unsubscribe` / `subscriptions/cancel`,
//!   emitting `notifications/subscriptions/acknowledged` as the first message with `subscriptionId`
//!   and demultiplexing updates by `subscriptionId`.
//! - Legacy `2025-03-26`: isolated `resources/subscribe` & `resources/unsubscribe`.
//! - Drives WAL/revision polling via `tokio::task::spawn_blocking` and `Arc<AppServices>` narrow
//!   facades ONLY when `active_subscribers > 0` (zero `p2a-persistence`/`rusqlite`/`notify`).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use p2a_application::AppServices;
use serde_json::json;
use tokio::sync::{mpsc, Notify};
use tokio::task::JoinHandle;

use crate::protocol::era::ProtocolEra;
use crate::protocol::rpc_framing::{generate_random_nonce, ToolExecError};
pub(crate) use crate::protocol::subscriptions_parse::{
    parse_modern_listen_params, validate_subscribable_uri, ModernListenSpec, SubscribableTarget,
    WalSnapshot,
};
use crate::protocol::subscriptions_wal::{
    run_watcher_loop, snapshot_workspace_state, snapshot_workspace_sync,
};

pub const MAX_TOTAL_SUBSCRIPTIONS: usize = 64;
pub const MAX_SUBSCRIPTIONS_PER_OWNER: usize = 16;
const SUBSCRIPTION_CHANNEL_CAPACITY: usize = 32;

pub(crate) struct SubscriptionEntry {
    pub(crate) subscription_id: String,
    pub(crate) era: ProtocolEra,
    pub(crate) owner_key: String,
    pub(crate) targets: Vec<(String, SubscribableTarget)>,
    pub(crate) notify_updated: bool,
    pub(crate) notify_list_changed: bool,
    pub(crate) tx: mpsc::Sender<String>,
    pub(crate) _keepalive_rx: Option<mpsc::Receiver<String>>,
    pub(crate) cancel_notify: Arc<Notify>,
}

pub(crate) struct SubscriptionRegistryInner {
    pub(crate) entries: BTreeMap<String, SubscriptionEntry>,
    pub(crate) baseline: Option<WalSnapshot>,
    pub(crate) watcher_handle: Option<JoinHandle<()>>,
}

/// Bounded subscription registry & on-demand WAL/revision poller (`M3-1`).
pub struct SubscriptionManager {
    pub(crate) inner: Mutex<SubscriptionRegistryInner>,
    pub(crate) active_count: AtomicUsize,
    pub(crate) watcher_running: AtomicBool,
    pub(crate) shutting_down: AtomicBool,
    pub(crate) poll_wake: Arc<Notify>,
}

impl std::fmt::Debug for SubscriptionManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SubscriptionManager")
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
    manager: Arc<SubscriptionManager>,
    subscription_id: String,
}

impl Drop for SubscriptionGuard {
    fn drop(&mut self) {
        self.manager.unregister(&self.subscription_id);
    }
}

impl Default for SubscriptionManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SubscriptionManager {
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

    pub(crate) async fn register_modern(
        self: &Arc<Self>,
        services: Arc<AppServices>,
        owner_key: String,
        spec: ModernListenSpec,
    ) -> Result<
        (
            String,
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
        let needs_baseline = {
            let guard = self
                .inner
                .lock()
                .map_err(|_| (-32603, "internal subscription lock error".to_string()))?;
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

        let nonce = generate_random_nonce().map_err(ToolExecError::into_rpc_pair)?;
        let sub_id = format!("sub_{nonce}");
        let (tx, rx) = mpsc::channel(SUBSCRIPTION_CHANNEL_CAPACITY);
        let cancel_notify = Arc::new(Notify::new());
        let ack_frame = build_ack_frame(&sub_id, &spec);

        {
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| (-32603, "internal subscription lock error".to_string()))?;
            check_subscription_capacity(&guard.entries, &owner_key, None)?;
            if guard.baseline.is_none() {
                guard.baseline = initial_snap;
            }
            guard.entries.insert(
                sub_id.clone(),
                SubscriptionEntry {
                    subscription_id: sub_id.clone(),
                    era: ProtocolEra::Modern20260728,
                    owner_key,
                    targets: spec.targets,
                    notify_updated: spec.notify_updated,
                    notify_list_changed: spec.notify_list_changed,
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
            subscription_id: sub_id.clone(),
        };
        Ok((sub_id, ack_frame, rx, cancel_notify, guard))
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
                    subscription_id: legacy_key,
                    era: ProtocolEra::Legacy20250326,
                    owner_key: owner_key.to_string(),
                    targets: vec![(uri.to_string(), target)],
                    notify_updated: true,
                    notify_list_changed: false,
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

    pub(crate) fn cancel_modern_by_owner(&self, owner_key: &str, sub_id: &str) -> bool {
        let removed = {
            let Ok(mut guard) = self.inner.lock() else {
                return false;
            };
            let matches_owner = guard
                .entries
                .get(sub_id)
                .is_some_and(|e| e.era == ProtocolEra::Modern20260728 && e.owner_key == owner_key);
            if !matches_owner {
                return false;
            }
            let entry = guard.entries.remove(sub_id);
            if guard.entries.is_empty() {
                guard.baseline = None;
            }
            self.active_count
                .store(guard.entries.len(), Ordering::Release);
            entry
        };
        if let Some(e) = removed {
            e.cancel_notify.notify_waiters();
            self.poll_wake.notify_waiters();
            true
        } else {
            false
        }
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

fn check_subscription_capacity(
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

fn build_ack_frame(sub_id: &str, spec: &ModernListenSpec) -> String {
    let uris_out: Vec<&str> = spec.targets.iter().map(|(u, _)| u.as_str()).collect();
    let mut types_out = Vec::new();
    if spec.notify_updated {
        types_out.push("notifications/resources/updated");
    }
    if spec.notify_list_changed {
        types_out.push("notifications/resources/list_changed");
    }
    json!({
        "jsonrpc": "2.0",
        "method": "notifications/subscriptions/acknowledged",
        "params": {
            "subscriptionId": sub_id,
            "uris": uris_out,
            "notificationTypes": types_out
        }
    })
    .to_string()
}

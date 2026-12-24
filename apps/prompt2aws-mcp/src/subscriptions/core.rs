//! Core subscription registry and registration lifecycle (`M3-1`, `M-P1-4`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use p2a_application::{AppServices, ApplicationError};
use serde_json::Value;
use tokio::sync::{mpsc, Notify};
use tokio::task::JoinHandle;

use super::parse::{
    build_ack_frame, check_subscription_capacity, format_tools_list_changed, ModernListenSpec,
    SubscribableTarget, SubscriptionEntry, WalSnapshot,
};
use super::snapshot::{snapshot_workspace_state, snapshot_workspace_sync};
use crate::era::ProtocolEra;
use crate::rpc_framing::request_id_key;

pub(crate) const SUBSCRIPTION_CHANNEL_CAPACITY: usize = 32;

pub(crate) struct SubscriptionGuard {
    pub(crate) core: Arc<SubscriptionHubCore>,
    pub(crate) subscription_id: String,
}

impl Drop for SubscriptionGuard {
    fn drop(&mut self) {
        self.core.unregister(&self.subscription_id);
    }
}

pub(crate) struct SubscriptionRegistryInner {
    pub(super) entries: BTreeMap<String, SubscriptionEntry>,
    pub(super) baseline: Option<WalSnapshot>,
    pub(super) watcher_handle: Option<JoinHandle<()>>,
}

pub(crate) struct SubscriptionHubCore {
    pub(super) inner: Mutex<SubscriptionRegistryInner>,
    pub(super) active_count: AtomicUsize,
    pub(super) watcher_running: AtomicBool,
    pub(super) shutting_down: AtomicBool,
    pub(super) poll_wake: Arc<Notify>,
    pub(super) idle_notify: Arc<Notify>,
}

impl SubscriptionHubCore {
    pub(crate) fn new() -> Self {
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
            idle_notify: Arc::new(Notify::new()),
        }
    }

    pub(crate) fn active_subscriber_count(&self) -> usize {
        self.active_count.load(Ordering::Acquire)
    }

    pub(crate) fn is_watcher_running(&self) -> bool {
        self.watcher_running.load(Ordering::Acquire)
    }

    pub(crate) async fn wait_until_no_subscribers(&self) {
        loop {
            let notified = self.idle_notify.notified();
            if self.active_subscriber_count() == 0 {
                return;
            }
            notified.await;
        }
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
            if guard.entries.is_empty() {
                self.idle_notify.notify_waiters();
            }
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
            core: Arc::clone(self),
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
            let now_empty = guard.entries.is_empty();
            self.active_count
                .store(guard.entries.len(), Ordering::Release);
            if now_empty {
                self.idle_notify.notify_waiters();
            }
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
            if guard.entries.is_empty() {
                self.idle_notify.notify_waiters();
            }
            entry.is_some()
        };
        if removed {
            self.poll_wake.notify_waiters();
        }
        removed
    }

    pub(crate) async fn shutdown_and_await(&self) {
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

    pub(crate) fn begin_shutdown(&self) {
        self.shutting_down.store(true, Ordering::Release);
        if let Ok(mut guard) = self.inner.lock() {
            let entries = std::mem::take(&mut guard.entries);
            for (_, entry) in entries {
                entry.cancel_notify.notify_waiters();
            }
            guard.baseline = None;
            self.active_count.store(0, Ordering::Release);
            self.idle_notify.notify_waiters();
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
            let core = Arc::clone(self);
            self.watcher_running.store(true, Ordering::Release);
            guard.watcher_handle = Some(rt.spawn(async move {
                core.run_watcher_loop(services).await;
            }));
        }
    }

    pub(super) fn park_application_error(
        code: &'static str,
        message: impl Into<String>,
    ) -> ApplicationError {
        ApplicationError::InvalidInput {
            code,
            message: message.into(),
        }
    }
}

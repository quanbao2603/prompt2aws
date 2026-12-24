//! Streamable HTTP MCP session store, bounded concurrency permits, and inflight cancellation guards (`S4-2`).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::sync::{mpsc, Notify, OwnedSemaphorePermit, Semaphore};

use super::types::McpHttpRejection;
use super::validate::reject;
use crate::era::{
    apply_logging_set_level, ProtocolEra, SessionControlState, SessionLifecycleState,
    MAX_TOTAL_SUBSCRIPTIONS,
};
use crate::progress::McpCancelSignal;
use crate::rpc_framing::{json_rpc_error_value, unix_now_secs};

pub const MAX_LEGACY_HTTP_SESSIONS: usize = 16;
pub const LEGACY_SESSION_TTL_SECS: u64 = 1800;

pub(crate) type InflightCancelMap = BTreeMap<(String, String), Vec<(u64, McpCancelSignal)>>;

pub(crate) struct HttpInflightGuard {
    pub(crate) map: Arc<Mutex<InflightCancelMap>>,
    pub(crate) key: (String, String),
    pub(crate) uid: u64,
}

impl Drop for HttpInflightGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.map.lock() {
            let remove_key = if let Some(list) = guard.get_mut(&self.key) {
                list.retain(|(id, _)| *id != self.uid);
                list.is_empty()
            } else {
                false
            };
            if remove_key {
                guard.remove(&self.key);
            }
        }
    }
}

pub(crate) struct LegacySessionEntry {
    pub control: SessionControlState,
    pub client_label: String,
    pub last_seen_secs: u64,
    pub sub_tx: mpsc::Sender<String>,
    pub sub_rx: Option<mpsc::Receiver<String>>,
    pub stream_cancel: Arc<Notify>,
}

impl std::fmt::Debug for LegacySessionEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LegacySessionEntry")
            .field("era", &self.control.negotiated_initialize_era)
            .field("lifecycle", &self.control.lifecycle)
            .field("last_seen_secs", &self.last_seen_secs)
            .finish()
    }
}

pub(crate) struct LegacySessionSnapshot {
    pub era: ProtocolEra,
    pub lifecycle: SessionLifecycleState,
    pub client_label: String,
    pub apps_active: bool,
    pub sub_tx: mpsc::Sender<String>,
}

/// Manages Streamable HTTP MCP sessions, bounded HTTP/SSE permits, and inflight cancellations (`S4-2`).
pub struct HttpSessionStore {
    legacy_sessions: Mutex<BTreeMap<String, LegacySessionEntry>>,
    http_inflight: Arc<Mutex<InflightCancelMap>>,
    request_semaphore: Arc<Semaphore>,
    subscription_semaphore: Arc<Semaphore>,
    next_uid: AtomicU64,
}

impl std::fmt::Debug for HttpSessionStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpSessionStore")
            .field(
                "active_legacy_sessions",
                &self.active_legacy_session_count(),
            )
            .field(
                "request_permits_available",
                &self.request_semaphore.available_permits(),
            )
            .finish()
    }
}

impl HttpSessionStore {
    pub fn new(max_concurrent_requests: usize) -> Self {
        let bounded = max_concurrent_requests.clamp(1, 32);
        Self {
            legacy_sessions: Mutex::new(BTreeMap::new()),
            http_inflight: Arc::new(Mutex::new(BTreeMap::new())),
            request_semaphore: Arc::new(Semaphore::new(bounded)),
            subscription_semaphore: Arc::new(Semaphore::new(MAX_TOTAL_SUBSCRIPTIONS)),
            next_uid: AtomicU64::new(1),
        }
    }

    pub fn active_legacy_session_count(&self) -> usize {
        self.legacy_sessions.lock().map(|m| m.len()).unwrap_or(0)
    }

    pub(crate) fn try_acquire_request_permit(
        &self,
    ) -> Result<OwnedSemaphorePermit, McpHttpRejection> {
        self.request_semaphore
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                reject(
                    429,
                    "TOO_MANY_CONCURRENT_REQUESTS",
                    "MCP HTTP bridge busy; retry shortly",
                )
            })
    }

    pub(crate) fn try_acquire_subscription_permit(
        &self,
    ) -> Result<OwnedSemaphorePermit, McpHttpRejection> {
        self.subscription_semaphore
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                reject(
                    429,
                    "TOO_MANY_CONCURRENT_SUBSCRIPTIONS",
                    "MCP HTTP subscription limit reached; close an existing stream and retry",
                )
            })
    }

    pub(crate) fn register_inflight(
        &self,
        owner_or_client: String,
        req_key: String,
        cancel_signal: McpCancelSignal,
    ) -> (u64, HttpInflightGuard) {
        let uid = self.next_uid.fetch_add(1, Ordering::Relaxed);
        let inflight_key = (owner_or_client, req_key);
        if let Ok(mut guard) = self.http_inflight.lock() {
            guard
                .entry(inflight_key.clone())
                .or_default()
                .push((uid, cancel_signal));
        }
        let guard = HttpInflightGuard {
            map: Arc::clone(&self.http_inflight),
            key: inflight_key,
            uid,
        };
        (uid, guard)
    }

    pub(crate) fn cancel_inflight_for_key(&self, owner: &str, req_key: &str) {
        let key = (owner.to_string(), req_key.to_string());
        if let Ok(guard) = self.http_inflight.lock() {
            if let Some(list) = guard.get(&key) {
                for (_, sig) in list {
                    sig.cancel();
                }
            }
        }
    }

    pub(crate) fn cancel_owner_inflight(&self, owner: &str) {
        if let Ok(guard) = self.http_inflight.lock() {
            for ((entry_owner, _), list) in guard.iter() {
                if entry_owner == owner {
                    for (_, sig) in list {
                        sig.cancel();
                    }
                }
            }
        }
    }

    pub(crate) fn cancel_all_inflight(&self) {
        if let Ok(guard) = self.http_inflight.lock() {
            for list in guard.values() {
                for (_, sig) in list {
                    sig.cancel();
                }
            }
        }
    }

    pub(crate) fn insert_legacy_session(
        &self,
        sid: String,
        entry: LegacySessionEntry,
        now: u64,
        mut on_owner_removed: impl FnMut(&str),
    ) -> Result<(), McpHttpRejection> {
        let mut map = self
            .legacy_sessions
            .lock()
            .map_err(|_| reject(500, "SESSION_LOCK_ERROR", "legacy session lock error"))?;
        reap_expired_sessions_locked(&mut map, now, &mut on_owner_removed);
        if map.len() >= MAX_LEGACY_HTTP_SESSIONS {
            return Err(reject(
                429,
                "TOO_MANY_LEGACY_SESSIONS",
                "maximum concurrent legacy HTTP MCP sessions reached",
            ));
        }
        map.insert(sid, entry);
        Ok(())
    }

    pub(crate) fn lookup_and_validate_legacy_session(
        &self,
        sid: &str,
        raw_ver: Option<&str>,
        method: &str,
        now: u64,
        mut on_owner_removed: impl FnMut(&str),
    ) -> Result<LegacySessionSnapshot, McpHttpRejection> {
        let mut map = self
            .legacy_sessions
            .lock()
            .map_err(|_| reject(500, "SESSION_LOCK_ERROR", "legacy session lock error"))?;
        reap_expired_sessions_locked(&mut map, now, &mut on_owner_removed);
        let entry = map.get_mut(sid).ok_or_else(|| {
            reject(
                404,
                "SESSION_NOT_FOUND",
                "unknown or expired Mcp-Session-Id",
            )
        })?;
        let allow_omitted = entry.control.negotiated_initialize_era == ProtocolEra::Legacy20250326
            || method == "notifications/initialized";
        validate_legacy_version_header(
            raw_ver,
            entry.control.negotiated_initialize_era,
            allow_omitted,
        )?;
        entry.last_seen_secs = now;
        Ok(LegacySessionSnapshot {
            era: entry.control.negotiated_initialize_era,
            lifecycle: entry.control.lifecycle,
            client_label: entry.client_label.clone(),
            apps_active: entry.control.mcp_apps_enabled && entry.control.client_supports_mcp_apps,
            sub_tx: entry.sub_tx.clone(),
        })
    }

    pub(crate) fn mark_legacy_initialized(&self, sid: &str, now: u64) {
        if let Ok(mut map) = self.legacy_sessions.lock() {
            if let Some(entry) = map.get_mut(sid) {
                if entry.control.lifecycle == SessionLifecycleState::Initializing {
                    entry.control.lifecycle = SessionLifecycleState::Ready;
                }
                entry.last_seen_secs = now;
            }
        }
    }

    pub(crate) fn update_legacy_log_level(
        &self,
        sid: &str,
        req_id: &Value,
        params: &Value,
    ) -> Value {
        let Ok(mut map) = self.legacy_sessions.lock() else {
            return json_rpc_error_value(req_id.clone(), -32603, "legacy session lock error");
        };
        let Some(entry) = map.get_mut(sid) else {
            return json_rpc_error_value(req_id.clone(), -32600, "legacy session expired");
        };
        match apply_logging_set_level(&mut entry.control, params) {
            Ok(v) => json!({ "jsonrpc": "2.0", "id": req_id, "result": v }),
            Err((code, msg)) => json_rpc_error_value(req_id.clone(), code, &msg),
        }
    }

    pub(crate) fn take_legacy_sse_stream(
        &self,
        sid: &str,
        raw_ver: Option<&str>,
        now: u64,
        mut on_owner_removed: impl FnMut(&str),
    ) -> Result<(mpsc::Receiver<String>, Arc<Notify>), McpHttpRejection> {
        let mut map = self
            .legacy_sessions
            .lock()
            .map_err(|_| reject(500, "SESSION_LOCK_ERROR", "legacy session lock error"))?;
        reap_expired_sessions_locked(&mut map, now, &mut on_owner_removed);
        let entry = map.get_mut(sid).ok_or_else(|| {
            reject(
                404,
                "SESSION_NOT_FOUND",
                "unknown or expired Mcp-Session-Id",
            )
        })?;
        validate_legacy_version_header(raw_ver, entry.control.negotiated_initialize_era, true)?;
        if entry.control.lifecycle != SessionLifecycleState::Ready {
            return Err(reject(
                400,
                "SESSION_NOT_READY",
                "legacy MCP session has not completed notifications/initialized",
            ));
        }
        entry.last_seen_secs = now;
        let rx = entry.sub_rx.take().ok_or_else(|| {
            reject(
                409,
                "STREAM_ALREADY_OPEN",
                "a legacy GET /mcp SSE stream is already active for this session",
            )
        })?;
        Ok((rx, Arc::clone(&entry.stream_cancel)))
    }

    pub(crate) fn restore_legacy_sse_stream(&self, sid: &str, sub_rx: mpsc::Receiver<String>) {
        if let Ok(mut map) = self.legacy_sessions.lock() {
            if let Some(entry) = map.get_mut(sid) {
                entry.sub_rx = Some(sub_rx);
            }
        }
    }

    pub(crate) fn delete_legacy_session(
        &self,
        session_id: Option<&str>,
        mut on_owner_removed: impl FnMut(&str),
    ) -> Result<(), McpHttpRejection> {
        let raw_sid = session_id.ok_or_else(|| {
            reject(
                400,
                "HEADER_MISMATCH",
                "DELETE /mcp requires Mcp-Session-Id header",
            )
        })?;
        let sid = validate_session_id_header(raw_sid)?;
        let now = unix_now_secs();
        let removed = {
            let mut map = self
                .legacy_sessions
                .lock()
                .map_err(|_| reject(500, "SESSION_LOCK_ERROR", "legacy session lock error"))?;
            reap_expired_sessions_locked(&mut map, now, &mut on_owner_removed);
            map.remove(&sid)
        };
        let Some(entry) = removed else {
            return Err(reject(
                404,
                "SESSION_NOT_FOUND",
                "unknown or expired Mcp-Session-Id",
            ));
        };
        entry.stream_cancel.notify_waiters();
        let owner = legacy_owner_key(&sid);
        on_owner_removed(&owner);
        self.cancel_owner_inflight(&owner);
        Ok(())
    }

    pub(crate) fn shutdown_all_legacy(&self, mut on_owner_removed: impl FnMut(&str)) {
        let removed_ids: Vec<(String, Arc<Notify>)> = self
            .legacy_sessions
            .lock()
            .map(|mut map| {
                std::mem::take(&mut *map)
                    .into_iter()
                    .map(|(id, entry)| (id, entry.stream_cancel))
                    .collect()
            })
            .unwrap_or_default();
        for (sid, cancel) in removed_ids {
            cancel.notify_waiters();
            on_owner_removed(&legacy_owner_key(&sid));
        }
    }
}

pub(crate) fn legacy_owner_key(sid: &str) -> String {
    format!("http-legacy:{sid}")
}

pub(crate) fn validate_session_id_header(raw: &str) -> Result<String, McpHttpRejection> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(reject(
            400,
            "HEADER_MISMATCH",
            "invalid Mcp-Session-Id header format",
        ));
    }
    Ok(trimmed.to_string())
}

pub(crate) fn validate_legacy_version_header(
    raw_ver: Option<&str>,
    negotiated: ProtocolEra,
    allow_omitted: bool,
) -> Result<(), McpHttpRejection> {
    let expected = negotiated.as_str();
    match raw_ver.map(str::trim).filter(|s| !s.is_empty()) {
        Some(actual) if actual == expected => Ok(()),
        Some(actual) => Err(reject(
            400,
            "HEADER_MISMATCH",
            format!("MCP-Protocol-Version header '{actual}' must match negotiated '{expected}'"),
        )),
        None if allow_omitted => Ok(()),
        None => Err(reject(
            400,
            "HEADER_MISMATCH",
            format!("missing mandatory MCP-Protocol-Version header (expected '{expected}')"),
        )),
    }
}

fn reap_expired_sessions_locked(
    map: &mut BTreeMap<String, LegacySessionEntry>,
    now: u64,
    on_owner_removed: &mut impl FnMut(&str),
) {
    let expired: Vec<String> = map
        .iter()
        .filter(|(_, entry)| now.saturating_sub(entry.last_seen_secs) > LEGACY_SESSION_TTL_SECS)
        .map(|(k, _)| k.clone())
        .collect();
    for sid in expired {
        if let Some(entry) = map.remove(&sid) {
            entry.stream_cancel.notify_waiters();
            on_owner_removed(&legacy_owner_key(&sid));
        }
    }
}

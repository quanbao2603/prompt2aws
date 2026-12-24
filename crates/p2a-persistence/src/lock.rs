//! Cross-process atomic lockfile (`WorkspaceWriteLock`) and lease managers (`ADR-017`).

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use p2a_ports::{port_error_codes, CancellationCheck, EntropySourcePort};
use p2a_security::OsEntropySource;
use serde::{Deserialize, Serialize};

use crate::error::{persistence_error_codes, PersistenceError};
pub use crate::lease_managers::{FileWorkspaceLeaseManager, InMemoryWorkspaceLeaseManager};

/// Lease metadata written atomically into the lock file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteLockLease {
    pub owner: String,
    #[serde(default)]
    pub owner_token: String,
    pub pid: u32,
    pub acquired_at_epoch_secs: u64,
    pub expires_at_epoch_secs: u64,
}

/// RAII single-writer lock file guard preventing concurrent destructive writes across processes.
#[derive(Debug)]
pub struct WorkspaceWriteLock {
    lock_path: PathBuf,
    lease: WriteLockLease,
}

pub(crate) fn generate_owner_token(
    entropy: &dyn EntropySourcePort,
) -> Result<String, PersistenceError> {
    let token_bytes = entropy.random_nonce_128().map_err(|err| {
        PersistenceError::coded(
            persistence_error_codes::CSPRNG_UNAVAILABLE,
            format!("entropy source failed while generating workspace write-lock token: {err}"),
        )
    })?;
    Ok(hex::encode(token_bytes))
}

/// Default bounded jittered retry budget (`200 ms`, inside `150–250 ms`) for transient lock contention (`CORE-P0-5`).
pub const DEFAULT_LOCK_RETRY_BUDGET: Duration = Duration::from_millis(200);
const CORRUPT_LOCK_GRACE: Duration = Duration::from_millis(40);
const STALE_CORRUPT_AGE: Duration = Duration::from_secs(5);

struct TempFileGuard<'a>(&'a Path);

impl Drop for TempFileGuard<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0);
    }
}

fn io_err(context: &str, err: std::io::Error) -> PersistenceError {
    PersistenceError::coded(
        persistence_error_codes::IO_FAILED,
        format!("{context}: {err}"),
    )
}

fn jittered_backoff(attempt: u32, remaining: Duration) -> Duration {
    let jitter_ms = u64::from((std::process::id() ^ attempt.wrapping_mul(13)) % 15);
    let base_ms = 15u64.saturating_add(u64::from(attempt).saturating_mul(10));
    Duration::from_millis((base_ms + jitter_ms).min(45)).min(remaining)
}

pub(crate) fn retry_on_busy<T, E, F>(
    max_wait: Duration,
    cancel: &dyn CancellationCheck,
    is_busy: impl Fn(&E) -> bool,
    cancel_err: impl Fn() -> E,
    mut op: F,
) -> Result<T, E>
where
    F: FnMut() -> Result<T, E>,
{
    let deadline = Instant::now() + max_wait;
    let mut attempt = 0u32;
    loop {
        if cancel.is_cancelled() {
            return Err(cancel_err());
        }
        match op() {
            Ok(v) => return Ok(v),
            Err(err) if is_busy(&err) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(err);
                }
                std::thread::sleep(jittered_backoff(attempt, remaining));
                attempt = attempt.saturating_add(1);
            }
            Err(err) => return Err(err),
        }
    }
}

impl WorkspaceWriteLock {
    /// Acquires an exclusive single-writer lease at `lock_path` atomically via
    /// temp-file + `sync_all` + `fs::hard_link` using [`OsEntropySource`].
    pub fn acquire(
        lock_path: &Path,
        owner: &str,
        now_epoch_secs: u64,
        lease_ttl_secs: u64,
    ) -> Result<Self, PersistenceError> {
        Self::acquire_with_entropy(
            lock_path,
            owner,
            now_epoch_secs,
            lease_ttl_secs,
            &OsEntropySource,
        )
    }

    /// Acquires an exclusive single-writer lease at `lock_path` atomically using an injected
    /// [`EntropySourcePort`] (`ADR-016`, DIP).
    pub fn acquire_with_entropy(
        lock_path: &Path,
        owner: &str,
        now_epoch_secs: u64,
        lease_ttl_secs: u64,
        entropy: &dyn EntropySourcePort,
    ) -> Result<Self, PersistenceError> {
        if let Some(parent) = lock_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(|e| io_err("failed creating lock directory", e))?;
        }
        let owner_token = generate_owner_token(entropy)?;
        let lease = WriteLockLease {
            owner: owner.to_string(),
            owner_token,
            pid: std::process::id(),
            acquired_at_epoch_secs: now_epoch_secs,
            expires_at_epoch_secs: now_epoch_secs.saturating_add(lease_ttl_secs.max(5)),
        };
        let payload = serde_json::to_string(&lease).map_err(|e| {
            PersistenceError::coded(persistence_error_codes::SERIALIZATION_FAILED, e.to_string())
        })?;

        let file_name = lock_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(".workspace_write.lock");
        let token_prefix = &lease.owner_token[..8.min(lease.owner_token.len())];
        let tmp_path = lock_path.with_file_name(format!(
            "{file_name}.tmp.{}.{token_prefix}",
            std::process::id()
        ));
        let _tmp_guard = TempFileGuard(&tmp_path);
        {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_path)
                .map_err(|e| io_err("failed creating workspace lock temp file", e))?;
            file.write_all(payload.as_bytes())
                .and_then(|()| file.sync_all())
                .map_err(|e| io_err("failed writing workspace lock lease", e))?;
        }

        for attempt in 0..3 {
            match fs::hard_link(&tmp_path, lock_path) {
                Ok(()) => {
                    return Ok(Self {
                        lock_path: lock_path.to_path_buf(),
                        lease,
                    })
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    if attempt < 2 && is_stale_lock(lock_path, now_epoch_secs) {
                        let _ = fs::remove_file(lock_path);
                        continue;
                    }
                    let holder = fs::read_to_string(lock_path)
                        .ok()
                        .and_then(|s| serde_json::from_str::<WriteLockLease>(&s).ok())
                        .map(|l| format!("owner='{}' pid={}", l.owner, l.pid))
                        .unwrap_or_else(|| "active writer".to_string());
                    return Err(PersistenceError::coded(
                        persistence_error_codes::LOCK_BUSY,
                        format!("workspace write lock busy ({holder})"),
                    ));
                }
                Err(err) => return Err(io_err("failed acquiring workspace lock", err)),
            }
        }
        Err(PersistenceError::coded(
            persistence_error_codes::LOCK_BUSY,
            "workspace write lock busy after stale check",
        ))
    }

    /// Acquires `lock_path` with bounded jittered retry up to `max_wait`, honoring `cancel`.
    pub fn acquire_with_retry(
        lock_path: &Path,
        owner: &str,
        now_epoch_secs: u64,
        lease_ttl_secs: u64,
        max_wait: Duration,
        cancel: &dyn CancellationCheck,
    ) -> Result<Self, PersistenceError> {
        Self::acquire_with_retry_with_entropy(
            lock_path,
            owner,
            now_epoch_secs,
            lease_ttl_secs,
            max_wait,
            cancel,
            &OsEntropySource,
        )
    }

    /// Acquires `lock_path` with bounded jittered retry using an injected [`EntropySourcePort`].
    pub fn acquire_with_retry_with_entropy(
        lock_path: &Path,
        owner: &str,
        now_epoch_secs: u64,
        lease_ttl_secs: u64,
        max_wait: Duration,
        cancel: &dyn CancellationCheck,
        entropy: &dyn EntropySourcePort,
    ) -> Result<Self, PersistenceError> {
        let cancel_err = || PersistenceError::coded(port_error_codes::CANCELLED, "lock cancelled");
        let is_busy = |err: &PersistenceError| err.code() == persistence_error_codes::LOCK_BUSY;
        retry_on_busy(max_wait, cancel, is_busy, cancel_err, || {
            Self::acquire_with_entropy(lock_path, owner, now_epoch_secs, lease_ttl_secs, entropy)
        })
    }

    pub fn lease(&self) -> &WriteLockLease {
        &self.lease
    }

    pub fn owner_token(&self) -> &str {
        &self.lease.owner_token
    }

    pub fn lock_path(&self) -> &Path {
        &self.lock_path
    }
}

impl Drop for WorkspaceWriteLock {
    fn drop(&mut self) {
        // Verify ownership token before unlinking so a stale/expired lock reclaimed by a newer
        // writer is NEVER accidentally deleted when the superseded handle drops (`P1-5`).
        let Ok(bytes) = fs::read(&self.lock_path) else {
            return;
        };
        let Some(existing) = parse_valid_lease(&bytes) else {
            return;
        };
        if !self.lease.owner_token.is_empty() && existing.owner_token == self.lease.owner_token {
            let _ = fs::remove_file(&self.lock_path);
        }
    }
}

fn parse_valid_lease(bytes: &[u8]) -> Option<WriteLockLease> {
    let raw = std::str::from_utf8(bytes)
        .ok()
        .filter(|s| !s.trim().is_empty())?;
    serde_json::from_str::<WriteLockLease>(raw).ok()
}

fn is_stale_lock(path: &Path, now_epoch_secs: u64) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    if let Some(existing) = parse_valid_lease(&bytes) {
        return existing.expires_at_epoch_secs <= now_epoch_secs;
    }
    let old = fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|d| d >= STALE_CORRUPT_AGE);
    if old {
        return true;
    }
    std::thread::sleep(CORRUPT_LOCK_GRACE);
    match fs::read(path) {
        Ok(recheck) => {
            parse_valid_lease(&recheck).is_none_or(|l| l.expires_at_epoch_secs <= now_epoch_secs)
        }
        Err(err) => err.kind() == std::io::ErrorKind::NotFound,
    }
}

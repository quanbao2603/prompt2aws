//! Cross-process single-writer lease lock coordinating CLI, Web Server, and MCP (Refactor R4).

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{persistence_error_codes, PersistenceError};

/// Lease metadata written atomically into the lock file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteLockLease {
    pub owner: String,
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

impl WorkspaceWriteLock {
    /// Acquires an exclusive single-writer lease at `lock_path`.
    ///
    /// If an existing lock file has expired (`existing.expires_at_epoch_secs <= now_epoch_secs`),
    /// it is treated as a crashed writer's stale lock and safely reclaimed.
    pub fn acquire(
        lock_path: &Path,
        owner: &str,
        now_epoch_secs: u64,
        lease_ttl_secs: u64,
    ) -> Result<Self, PersistenceError> {
        if let Some(parent) = lock_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|err| {
                    PersistenceError::coded(
                        persistence_error_codes::IO_FAILED,
                        format!("failed creating lock directory: {err}"),
                    )
                })?;
            }
        }

        let lease = WriteLockLease {
            owner: owner.to_string(),
            pid: std::process::id(),
            acquired_at_epoch_secs: now_epoch_secs,
            expires_at_epoch_secs: now_epoch_secs.saturating_add(lease_ttl_secs.max(5)),
        };

        for attempt in 0..2 {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(lock_path)
            {
                Ok(mut file) => {
                    let payload = serde_json::to_string(&lease).map_err(|err| {
                        PersistenceError::coded(
                            persistence_error_codes::SERIALIZATION_FAILED,
                            err.to_string(),
                        )
                    })?;
                    let _ = file.write_all(payload.as_bytes());
                    let _ = file.sync_all();
                    return Ok(Self {
                        lock_path: lock_path.to_path_buf(),
                        lease,
                    });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    if attempt == 0 && is_stale_lock(lock_path, now_epoch_secs) {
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
                Err(err) => {
                    return Err(PersistenceError::coded(
                        persistence_error_codes::IO_FAILED,
                        format!("failed acquiring workspace lock: {err}"),
                    ));
                }
            }
        }

        Err(PersistenceError::coded(
            persistence_error_codes::LOCK_BUSY,
            "workspace write lock busy after stale check",
        ))
    }

    pub fn lease(&self) -> &WriteLockLease {
        &self.lease
    }

    pub fn lock_path(&self) -> &Path {
        &self.lock_path
    }
}

impl Drop for WorkspaceWriteLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.lock_path);
    }
}

fn is_stale_lock(path: &Path, now_epoch_secs: u64) -> bool {
    let Ok(raw) = fs::read_to_string(path) else {
        return false;
    };
    let Ok(existing) = serde_json::from_str::<WriteLockLease>(&raw) else {
        return false;
    };
    existing.expires_at_epoch_secs <= now_epoch_secs
}

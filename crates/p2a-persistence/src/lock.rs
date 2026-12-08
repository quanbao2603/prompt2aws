//! Single-owner workspace write lease managers (intra-process + cross-process, `ADR-017`).

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, TryLockError};

use p2a_ports::{
    PortError, WorkspaceLeaseGuard, WorkspaceLeaseHandle, WorkspaceLeaseInfo, WorkspaceLeasePort,
};
use serde::{Deserialize, Serialize};

use crate::error::{persistence_error_codes, PersistenceError};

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

fn generate_owner_token() -> Result<String, PersistenceError> {
    let mut token_bytes = [0u8; 16];
    getrandom::fill(&mut token_bytes).map_err(|err| {
        PersistenceError::coded(
            persistence_error_codes::CSPRNG_UNAVAILABLE,
            format!("OS CSPRNG failed while generating workspace write-lock token: {err}"),
        )
    })?;
    Ok(hex::encode(token_bytes))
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

        let owner_token = generate_owner_token()?;
        let lease = WriteLockLease {
            owner: owner.to_string(),
            owner_token,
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
                        let _ = fs::remove_file(lock_path);
                        PersistenceError::coded(
                            persistence_error_codes::SERIALIZATION_FAILED,
                            err.to_string(),
                        )
                    })?;
                    if let Err(err) = file
                        .write_all(payload.as_bytes())
                        .and_then(|()| file.sync_all())
                    {
                        let _ = fs::remove_file(lock_path);
                        return Err(PersistenceError::coded(
                            persistence_error_codes::IO_FAILED,
                            format!("failed writing workspace lock lease: {err}"),
                        ));
                    }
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
        let Ok(raw) = fs::read_to_string(&self.lock_path) else {
            return;
        };
        let Ok(existing) = serde_json::from_str::<WriteLockLease>(&raw) else {
            return;
        };
        if !self.lease.owner_token.is_empty() && existing.owner_token == self.lease.owner_token {
            let _ = fs::remove_file(&self.lock_path);
        }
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

fn lock_busy_port_err(msg: impl Into<String>) -> PortError {
    PortError::from(PersistenceError::coded(
        persistence_error_codes::LOCK_BUSY,
        msg,
    ))
}

fn try_lock_intra_slot(
    intra: &Mutex<Option<WorkspaceLeaseInfo>>,
) -> Result<std::sync::MutexGuard<'_, Option<WorkspaceLeaseInfo>>, PortError> {
    match intra.try_lock() {
        Ok(guard) => Ok(guard),
        Err(TryLockError::WouldBlock) => Err(lock_busy_port_err(
            "workspace write lock busy (intra-process writer active)",
        )),
        Err(TryLockError::Poisoned(poisoned)) => Ok(poisoned.into_inner()),
    }
}

fn release_intra_slot(intra: &Mutex<Option<WorkspaceLeaseInfo>>, owner_token: &str) {
    let mut slot = intra
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if slot
        .as_ref()
        .is_some_and(|active| active.owner_token == owner_token)
    {
        *slot = None;
    }
}

/// Single-owner workspace write lease manager coordinating BOTH intra-process writers
/// (non-blocking `Mutex::try_lock()` -> immediate `LOCK_BUSY`) and cross-process writers
/// (`.workspace_write.lock` atomic `create_new` + CSPRNG `owner_token` + TTL reclamation).
#[derive(Debug, Clone)]
pub struct FileWorkspaceLeaseManager {
    lock_path: PathBuf,
    intra_lease: Arc<Mutex<Option<WorkspaceLeaseInfo>>>,
}

impl FileWorkspaceLeaseManager {
    pub fn new(lock_path: PathBuf) -> Self {
        Self {
            lock_path,
            intra_lease: Arc::new(Mutex::new(None)),
        }
    }

    pub fn lock_path(&self) -> &Path {
        &self.lock_path
    }
}

#[derive(Debug)]
struct FileWorkspaceLeaseHandle {
    info: WorkspaceLeaseInfo,
    file_lock: Option<WorkspaceWriteLock>,
    intra_lease: Arc<Mutex<Option<WorkspaceLeaseInfo>>>,
}

impl WorkspaceLeaseHandle for FileWorkspaceLeaseHandle {
    fn info(&self) -> &WorkspaceLeaseInfo {
        &self.info
    }
}

impl Drop for FileWorkspaceLeaseHandle {
    fn drop(&mut self) {
        let _ = self.file_lock.take();
        release_intra_slot(&self.intra_lease, &self.info.owner_token);
    }
}

impl WorkspaceLeasePort for FileWorkspaceLeaseManager {
    fn try_acquire_write_lease(
        &self,
        owner: &str,
        now_epoch_secs: u64,
        lease_ttl_secs: u64,
    ) -> Result<WorkspaceLeaseGuard, PortError> {
        let mut slot = try_lock_intra_slot(&self.intra_lease)?;
        if let Some(active) = slot.as_ref() {
            if active.expires_at_epoch_secs > now_epoch_secs {
                return Err(lock_busy_port_err(format!(
                    "workspace write lock busy (intra-process owner='{}')",
                    active.owner
                )));
            }
        }

        let file_lock =
            WorkspaceWriteLock::acquire(&self.lock_path, owner, now_epoch_secs, lease_ttl_secs)
                .map_err(PortError::from)?;
        let lease = file_lock.lease();
        let info = WorkspaceLeaseInfo {
            owner: lease.owner.clone(),
            owner_token: lease.owner_token.clone(),
            acquired_at_epoch_secs: lease.acquired_at_epoch_secs,
            expires_at_epoch_secs: lease.expires_at_epoch_secs,
        };
        *slot = Some(info.clone());

        Ok(WorkspaceLeaseGuard::new(Box::new(
            FileWorkspaceLeaseHandle {
                info,
                file_lock: Some(file_lock),
                intra_lease: Arc::clone(&self.intra_lease),
            },
        )))
    }
}

/// Non-blocking in-memory single-writer lease manager for `:memory:` DBs and unit tests (`ADR-017`).
#[derive(Debug, Clone, Default)]
pub struct InMemoryWorkspaceLeaseManager {
    intra_lease: Arc<Mutex<Option<WorkspaceLeaseInfo>>>,
}

impl InMemoryWorkspaceLeaseManager {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Debug)]
struct InMemoryWorkspaceLeaseHandle {
    info: WorkspaceLeaseInfo,
    intra_lease: Arc<Mutex<Option<WorkspaceLeaseInfo>>>,
}

impl WorkspaceLeaseHandle for InMemoryWorkspaceLeaseHandle {
    fn info(&self) -> &WorkspaceLeaseInfo {
        &self.info
    }
}

impl Drop for InMemoryWorkspaceLeaseHandle {
    fn drop(&mut self) {
        release_intra_slot(&self.intra_lease, &self.info.owner_token);
    }
}

impl WorkspaceLeasePort for InMemoryWorkspaceLeaseManager {
    fn try_acquire_write_lease(
        &self,
        owner: &str,
        now_epoch_secs: u64,
        lease_ttl_secs: u64,
    ) -> Result<WorkspaceLeaseGuard, PortError> {
        let mut slot = try_lock_intra_slot(&self.intra_lease)?;
        if let Some(active) = slot.as_ref() {
            if active.expires_at_epoch_secs > now_epoch_secs {
                return Err(lock_busy_port_err(format!(
                    "workspace write lock busy (in-memory owner='{}')",
                    active.owner
                )));
            }
        }
        let owner_token = generate_owner_token().map_err(PortError::from)?;
        let info = WorkspaceLeaseInfo {
            owner: owner.to_string(),
            owner_token,
            acquired_at_epoch_secs: now_epoch_secs,
            expires_at_epoch_secs: now_epoch_secs.saturating_add(lease_ttl_secs.max(5)),
        };
        *slot = Some(info.clone());

        Ok(WorkspaceLeaseGuard::new(Box::new(
            InMemoryWorkspaceLeaseHandle {
                info,
                intra_lease: Arc::clone(&self.intra_lease),
            },
        )))
    }
}

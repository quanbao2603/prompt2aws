//! Intra-process and cross-process [`WorkspaceLeasePort`] implementations (`ADR-017`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::Duration;

use p2a_ports::{
    CancellationCheck, EntropySourcePort, PortError, PortErrorCategory, WorkspaceLeaseGuard,
    WorkspaceLeaseHandle, WorkspaceLeaseInfo, WorkspaceLeasePort,
};
use p2a_security::OsEntropySource;

use crate::error::{persistence_error_codes, PersistenceError};
use crate::lock::{generate_owner_token, retry_on_busy, WorkspaceWriteLock};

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
#[derive(Clone)]
pub struct FileWorkspaceLeaseManager {
    lock_path: PathBuf,
    intra_lease: Arc<Mutex<Option<WorkspaceLeaseInfo>>>,
    entropy: Arc<dyn EntropySourcePort>,
}

impl std::fmt::Debug for FileWorkspaceLeaseManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileWorkspaceLeaseManager")
            .field("lock_path", &self.lock_path)
            .finish()
    }
}

impl FileWorkspaceLeaseManager {
    pub fn new(lock_path: PathBuf) -> Self {
        Self::with_entropy(lock_path, Arc::new(OsEntropySource))
    }

    pub fn with_entropy(lock_path: PathBuf, entropy: Arc<dyn EntropySourcePort>) -> Self {
        Self {
            lock_path,
            intra_lease: Arc::new(Mutex::new(None)),
            entropy,
        }
    }

    pub fn lock_path(&self) -> &Path {
        &self.lock_path
    }

    /// Acquires the write lease with bounded jittered retry up to `max_wait`, honoring `cancel`.
    pub fn acquire_write_lease_with_retry(
        &self,
        owner: &str,
        now_epoch_secs: u64,
        lease_ttl_secs: u64,
        max_wait: Duration,
        cancel: &dyn CancellationCheck,
    ) -> Result<WorkspaceLeaseGuard, PortError> {
        retry_on_busy(
            max_wait,
            cancel,
            |err| err.category == PortErrorCategory::Conflict,
            PortError::cancelled,
            || self.try_acquire_write_lease(owner, now_epoch_secs, lease_ttl_secs),
        )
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

        let file_lock = WorkspaceWriteLock::acquire_with_entropy(
            &self.lock_path,
            owner,
            now_epoch_secs,
            lease_ttl_secs,
            self.entropy.as_ref(),
        )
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
#[derive(Clone)]
pub struct InMemoryWorkspaceLeaseManager {
    intra_lease: Arc<Mutex<Option<WorkspaceLeaseInfo>>>,
    entropy: Arc<dyn EntropySourcePort>,
}

impl std::fmt::Debug for InMemoryWorkspaceLeaseManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InMemoryWorkspaceLeaseManager").finish()
    }
}

impl Default for InMemoryWorkspaceLeaseManager {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryWorkspaceLeaseManager {
    pub fn new() -> Self {
        Self::with_entropy(Arc::new(OsEntropySource))
    }

    pub fn with_entropy(entropy: Arc<dyn EntropySourcePort>) -> Self {
        Self {
            intra_lease: Arc::new(Mutex::new(None)),
            entropy,
        }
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
        let owner_token = generate_owner_token(self.entropy.as_ref()).map_err(PortError::from)?;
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

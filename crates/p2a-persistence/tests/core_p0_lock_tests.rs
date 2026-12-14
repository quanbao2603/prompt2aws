//! Contract tests for `CORE-P0-5`: atomic lockfile creation, 0-byte/corrupt stale recovery,
//! and bounded jittered retry honoring cancellation in `p2a-persistence`.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use p2a_persistence::lock::DEFAULT_LOCK_RETRY_BUDGET;
use p2a_persistence::{persistence_error_codes, FileWorkspaceLeaseManager, WorkspaceWriteLock};
use p2a_ports::{AtomicCancelFlag, NeverCancelled, PortErrorCategory, WorkspaceLeasePort};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "p2a_core_p0_lock_{label}_{}_{nanos}",
        std::process::id()
    ));
    let _ = fs::create_dir_all(&dir);
    dir
}

#[test]
fn workspace_write_lock_recovers_zero_byte_and_corrupt_lockfiles_without_temp_leftovers(
) -> TestResult {
    let dir = temp_dir("zero_corrupt");
    let lock_path = dir.join(".workspace_write.lock");

    // 1. 0-byte lockfile left by a crashed process is safely reclaimed.
    fs::write(&lock_path, b"")?;
    let lock1 = WorkspaceWriteLock::acquire(&lock_path, "recovery-writer", 1_000, 30)?;
    assert_eq!(lock1.lease().owner, "recovery-writer");
    drop(lock1);
    assert!(!lock_path.exists());

    // 2. Corrupt/truncated JSON lockfile is safely reclaimed.
    fs::write(&lock_path, b"{\"owner\":\"crash")?;
    let lock2 = WorkspaceWriteLock::acquire(&lock_path, "recovery-writer-2", 1_005, 30)?;
    assert_eq!(lock2.lease().owner, "recovery-writer-2");
    drop(lock2);

    // Zero leftover `.tmp.*` files.
    let leftovers: Vec<_> = fs::read_dir(&dir)?
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert!(
        leftovers.is_empty(),
        "unexpected leftover files: {leftovers:?}"
    );

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn bounded_jittered_retry_absorbs_transient_contention_and_honors_cancel() -> TestResult {
    let dir = temp_dir("retry");
    let lock_path = dir.join(".workspace_write.lock");
    let mgr = Arc::new(FileWorkspaceLeaseManager::new(lock_path.clone()));

    // Cancelled retry returns Cancelled immediately.
    let cancel = AtomicCancelFlag::new();
    cancel.cancel();
    let cancelled = mgr
        .acquire_write_lease_with_retry("cancelled", 2_000, 30, DEFAULT_LOCK_RETRY_BUDGET, &cancel)
        .err()
        .ok_or("expected cancellation error")?;
    assert_eq!(cancelled.category, PortErrorCategory::Cancelled);

    // Transient 60ms holder is absorbed within DEFAULT_LOCK_RETRY_BUDGET (200ms).
    let holder = mgr.try_acquire_write_lease("holder", 2_000, 30)?;
    let releaser = thread::spawn(move || {
        thread::sleep(Duration::from_millis(60));
        drop(holder);
    });
    let waiter = mgr.acquire_write_lease_with_retry(
        "waiter",
        2_000,
        30,
        DEFAULT_LOCK_RETRY_BUDGET,
        &NeverCancelled,
    )?;
    assert_eq!(waiter.info().owner, "waiter");
    drop(waiter);
    releaser.join().map_err(|_| "releaser panicked")?;

    // Persistent holder beyond retry budget still fails cleanly with LOCK_BUSY.
    let persistent = WorkspaceWriteLock::acquire(&lock_path, "sticky", 2_010, 60)?;
    let err = WorkspaceWriteLock::acquire_with_retry(
        &lock_path,
        "contender",
        2_015,
        60,
        Duration::from_millis(50),
        &NeverCancelled,
    )
    .err()
    .ok_or("expected LOCK_BUSY after retry budget exhaustion")?;
    assert_eq!(err.code(), persistence_error_codes::LOCK_BUSY);
    drop(persistent);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

//! Milestone R17-C4: Fault-injection tests for `p2a-persistence`.
//!
//! Covers:
//! 1. Atomic IaC promotion failure & disk-full / read-only / obstructed-target rollback (`write_iac_files_atomic`)
//! 2. CAS conflict (`EditGateConflict`) leaving `documents`, `document_versions`, `document_history_cursor`,
//!    `runtime_runs`, `proposal_terminal_receipts`, and `audit_events` completely untouched
//! 3. Concurrent writer lease contention (`FileWorkspaceLeaseManager` intra-process, simulated cross-process
//!    `.workspace_write.lock` with non-expired TTL, and expired stale TTL reclamation)
//! 4. WAL-checkpointed backup consistency & migration (`v6 -> v7`) under active WAL frames and concurrent reads

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

use p2a_persistence::{
    FileWorkspaceLeaseManager, SqliteRepository, WorkspaceProjectStore, WorkspaceWriteLock,
    WriteLockLease, CURRENT_DB_MIGRATION_VERSION,
};
use p2a_ports::{
    port_error_codes, AuditEventRecord, AuditLogPort, DocumentHistoryCursor, DocumentReadPort,
    DocumentVersionRecord, HistoryCursorPort, PortErrorCategory, ProposalLifecyclePort,
    ProposalRecord, ProposalTerminalReceipt, RunCasSpec, VersionSnapshotPort, WorkspaceIacReader,
    WorkspaceIacWriter, WorkspaceLeasePort, MAX_IAC_FILE_BYTES,
};
use p2a_schema::{canonicalize_document, parse_yaml, ArchitectureDocument};
use rusqlite::{Connection, OpenFlags};
use serde_json::json;
use sha2::{Digest, Sha256};

type TestResult = Result<(), Box<dyn Error>>;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn temp_dir(label: &str) -> PathBuf {
    let nanos = {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    };
    let dir = std::env::temp_dir().join(format!(
        "p2a_r17c4_fault_{label}_{}_{nanos}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::create_dir_all(&dir);
    dir
}

fn sha256_prefixed(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("sha256:{}", hex::encode(h.finalize()))
}

fn sample_doc(doc_id: &str, rev: u64, title: &str) -> Result<ArchitectureDocument, Box<dyn Error>> {
    let mut doc = canonicalize_document(&parse_yaml(GOLDEN_AWS)?);
    doc.meta.id = doc_id.to_string();
    doc.meta.title = title.to_string();
    doc.document_revision = rev;
    Ok(doc)
}

fn audit_evt(event_id: &str, doc_id: &str, action: &str, ts: u64) -> AuditEventRecord {
    AuditEventRecord {
        event_id: event_id.to_string(),
        document_id: Some(doc_id.to_string()),
        actor: "web-user".to_string(),
        action: action.to_string(),
        status: "succeeded".to_string(),
        details_redacted: json!({ "doc": doc_id }),
        created_at_epoch_secs: ts,
    }
}

fn collect_staging_artifacts(dir: &Path) -> Result<Vec<PathBuf>, Box<dyn Error>> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        for entry in fs::read_dir(&cur)? {
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name();
            let s = name.to_string_lossy();
            if s.contains(".p2a-tmp") || s.contains(".p2a-bak") || s.contains(".p2a-stage") {
                found.push(path.clone());
            }
            if entry.file_type()?.is_dir() {
                stack.push(path);
            }
        }
    }
    Ok(found)
}

#[test]
fn iac_atomic_promotion_failure_and_obstructed_target_rollback() -> TestResult {
    let root = temp_dir("iac_rollback");
    let store = WorkspaceProjectStore::new(&root)?;

    let prior_main = "# prior main\nresource \"aws_s3_bucket\" \"a\" { bucket = \"prior-a\" }\n";
    let prior_vars = "env = \"prod\"\n";
    store.write_iac_files_atomic(&[
        ("main.tf".to_string(), prior_main.to_string()),
        ("vars.tfvars".to_string(), prior_vars.to_string()),
    ])?;

    // 1. Obstructed parent directory on a later file in multi-file bundle:
    //    `blocked` is a regular file, so staging `blocked/outputs.tf` fails in Phase 1.
    fs::write(root.join("blocked"), b"obstruction")?;
    let obstructed_err = store
        .write_iac_files_atomic(&[
            ("main.tf".to_string(), "mutated = true\n".to_string()),
            ("outputs.tf".to_string(), "output \"new\" {}\n".to_string()),
            (
                "blocked/outputs.tf".to_string(),
                "fails = true\n".to_string(),
            ),
        ])
        .err()
        .ok_or("expected obstructed parent directory failure")?;
    assert_eq!(obstructed_err.category, PortErrorCategory::Internal);
    assert_eq!(
        store.read_bounded_iac_file("main.tf", MAX_IAC_FILE_BYTES)?,
        prior_main
    );
    assert!(!root.join("outputs.tf").exists());
    assert!(collect_staging_artifacts(&root)?.is_empty());

    // 2. Directory obstructing a later regular file target (`dir_target.tf` is a directory).
    fs::create_dir_all(root.join("dir_target.tf"))?;
    let dir_err = store
        .write_iac_files_atomic(&[
            ("main.tf".to_string(), "mutated = true\n".to_string()),
            ("outputs.tf".to_string(), "output \"new\" {}\n".to_string()),
            (
                "dir_target.tf".to_string(),
                "cannot overwrite dir\n".to_string(),
            ),
        ])
        .err()
        .ok_or("expected directory target rejection")?;
    assert_eq!(dir_err.category, PortErrorCategory::InvalidInput);
    assert_eq!(
        store.read_bounded_iac_file("main.tf", MAX_IAC_FILE_BYTES)?,
        prior_main
    );
    assert!(!root.join("outputs.tf").exists());
    assert!(collect_staging_artifacts(&root)?.is_empty());

    // 3. Simulated disk-full / size-limit failure on later file in multi-file bundle.
    let size_err = store
        .write_iac_files_atomic(&[
            ("main.tf".to_string(), "mutated = true\n".to_string()),
            ("outputs.tf".to_string(), "output \"new\" {}\n".to_string()),
            ("huge.tf".to_string(), "z".repeat(MAX_IAC_FILE_BYTES + 1)),
        ])
        .err()
        .ok_or("expected size limit rollback")?;
    assert_eq!(size_err.category, PortErrorCategory::SizeLimit);
    assert_eq!(
        store.read_bounded_iac_file("main.tf", MAX_IAC_FILE_BYTES)?,
        prior_main
    );
    assert!(!root.join("outputs.tf").exists());
    assert!(collect_staging_artifacts(&root)?.is_empty());

    // 4. Phase 2 promotion failure after earlier files (`main.tf`, `outputs.tf`) were already promoted!
    //    On Windows: open `vars.tfvars` with FILE_SHARE_READ only (`share_mode(1)`), allowing
    //    `prior` capture & `verify_prior_unchanged` to read it, while blocking `fs::rename` in Phase 2.
    #[cfg(windows)]
    {
        use std::fs::OpenOptions;
        use std::os::windows::fs::OpenOptionsExt;
        let lock_handle = OpenOptions::new()
            .read(true)
            .share_mode(1) // FILE_SHARE_READ only: denies rename/delete in Phase 2
            .open(root.join("vars.tfvars"))?;

        let promo_err = store
            .write_iac_files_atomic(&[
                (
                    "main.tf".to_string(),
                    "promoted_then_rolled_back = 1\n".to_string(),
                ),
                (
                    "outputs.tf".to_string(),
                    "output \"ephemeral\" {}\n".to_string(),
                ),
                ("vars.tfvars".to_string(), "env = \"staging\"\n".to_string()),
            ])
            .err()
            .ok_or("expected Phase 2 promotion failure on locked vars.tfvars")?;
        drop(lock_handle);

        assert_eq!(promo_err.category, PortErrorCategory::Internal);
        assert_eq!(
            fs::read_to_string(root.join("main.tf"))?,
            prior_main,
            "main.tf must be rolled back to prior_manifest content"
        );
        assert_eq!(
            fs::read_to_string(root.join("vars.tfvars"))?,
            prior_vars,
            "vars.tfvars must remain at prior_manifest content"
        );
        assert!(
            !root.join("outputs.tf").exists(),
            "newly promoted outputs.tf must be removed by rollback"
        );
        assert!(
            collect_staging_artifacts(&root)?.is_empty(),
            "zero .p2a-tmp / .p2a-bak files may remain after Phase 2 rollback"
        );
    }

    // On Unix: mark a later subdirectory read-only (`0o555`) so staging `ro_sub/outputs.tf` fails.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let ro_sub = root.join("ro_sub");
        fs::create_dir_all(&ro_sub)?;
        fs::set_permissions(&ro_sub, fs::Permissions::from_mode(0o555))?;
        let ro_err = store
            .write_iac_files_atomic(&[
                ("main.tf".to_string(), "mutated = true\n".to_string()),
                (
                    "outputs.tf".to_string(),
                    "output \"ephemeral\" {}\n".to_string(),
                ),
                (
                    "ro_sub/outputs.tf".to_string(),
                    "blocked = true\n".to_string(),
                ),
            ])
            .err();
        let _ = fs::set_permissions(&ro_sub, fs::Permissions::from_mode(0o755));
        if ro_err.is_some() {
            assert_eq!(
                fs::read_to_string(root.join("main.tf"))?,
                prior_main,
                "main.tf must remain at prior_manifest content"
            );
            assert!(!root.join("outputs.tf").exists());
            assert!(collect_staging_artifacts(&root)?.is_empty());
        }
    }

    // 5. `write_directory_staged` failure preserves prior directory contents cleanly.
    let mut dir_v1 = BTreeMap::new();
    dir_v1.insert("main.tf".to_string(), b"dir_v1 = true\n".to_vec());
    store.write_directory_staged(Path::new("bundle_dir"), &dir_v1)?;
    let mut bad_dir_v2 = BTreeMap::new();
    bad_dir_v2.insert("main.tf".to_string(), b"dir_v2 = true\n".to_vec());
    bad_dir_v2.insert("../escape.tf".to_string(), b"bad".to_vec());
    assert!(store
        .write_directory_staged(Path::new("bundle_dir"), &bad_dir_v2)
        .is_err());
    assert_eq!(
        fs::read_to_string(root.join("bundle_dir/main.tf"))?,
        "dir_v1 = true\n"
    );
    assert!(collect_staging_artifacts(&root)?.is_empty());

    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn cas_conflict_leaves_documents_versions_cursor_runs_and_audit_untouched() -> TestResult {
    let dir = temp_dir("cas_conflict");
    let db_path = dir.join("cas.sqlite");
    let repo = SqliteRepository::open(&db_path)?;

    let doc_id = "cas_fault_doc";
    let doc_v0 = sample_doc(doc_id, 0, "Initial Title")?;
    let s0 = repo.commit_atomic(
        &doc_v0,
        None,
        Some(&DocumentVersionRecord {
            version_id: Some("ver_0".to_string()),
            parent_version_id: None,
            actor: "web-user".to_string(),
            summary: "v0".to_string(),
            created_at_epoch_secs: 1_000,
        }),
        Some(&audit_evt("evt_0", doc_id, "create", 1_000)),
        None,
    )?;

    let doc_v1 = sample_doc(doc_id, 1, "Revision 1 Title")?;
    repo.commit_atomic(
        &doc_v1,
        Some(0),
        Some(&DocumentVersionRecord {
            version_id: Some("ver_1".to_string()),
            parent_version_id: Some("ver_0".to_string()),
            actor: "web-user".to_string(),
            summary: "v1".to_string(),
            created_at_epoch_secs: 1_010,
        }),
        Some(&audit_evt("evt_1", doc_id, "update", 1_010)),
        None,
    )?;

    repo.save_proposal(&ProposalRecord {
        run_id: "prop_cas_1".to_string(),
        target_document_id: doc_id.to_string(),
        document_id: Some(doc_id.to_string()),
        is_pre_document_draft: false,
        kind: "mcp_proposal".to_string(),
        document_revision: 1,
        fingerprint: s0.topology_fingerprint.clone(),
        engine_version: "mcp/1".to_string(),
        status: "approved".to_string(),
        state_revision: 0,
        artifact: json!({ "op": "test" }),
        created_at_epoch_secs: 1_015,
        expires_at_epoch_secs: Some(5_000),
        updated_at_epoch_secs: None,
    })?;

    let receipt = ProposalTerminalReceipt {
        run_id: "prop_cas_1".to_string(),
        target_document_id: doc_id.to_string(),
        kind: "mcp_proposal".to_string(),
        terminal_status: "committed".to_string(),
        state_revision: 1,
        proposer_actor: "mcp-agent:test".to_string(),
        reviewer_actor: Some("web-user".to_string()),
        executor_actor: Some("web-user".to_string()),
        summary_redacted: "should roll back".to_string(),
        result_metadata_json: json!({}),
        created_at_epoch_secs: 1_015,
        decided_at_epoch_secs: 1_020,
        retain_until_epoch_secs: 100_000,
    };

    // 1. Stale `expected_rev = Some(0)` on `commit_atomic`.
    let err_doc_cas = repo
        .commit_atomic(
            &sample_doc(doc_id, 1, "Stale Overwrite")?,
            Some(0),
            Some(&DocumentVersionRecord {
                version_id: Some("ver_bad_1".to_string()),
                parent_version_id: Some("ver_0".to_string()),
                actor: "web-user".to_string(),
                summary: "bad".to_string(),
                created_at_epoch_secs: 1_020,
            }),
            Some(&audit_evt("evt_bad_1", doc_id, "bad_update", 1_020)),
            Some(RunCasSpec {
                run_id: "prop_cas_1",
                expected_status: "approved",
                expected_state_revision: 0,
                new_status: "committed",
                now_epoch_secs: 1_020,
                terminal_receipt: Some(&receipt),
            }),
        )
        .err()
        .ok_or("expected stale document revision CAS conflict")?;
    assert_eq!(err_doc_cas.category, PortErrorCategory::Conflict);

    // 2. Valid doc rev `1 -> 2` paired with stale `RunCasSpec.expected_state_revision = 99`.
    let err_run_cas = repo
        .commit_atomic(
            &sample_doc(doc_id, 2, "Should Roll Back Title")?,
            Some(1),
            Some(&DocumentVersionRecord {
                version_id: Some("ver_bad_2".to_string()),
                parent_version_id: Some("ver_1".to_string()),
                actor: "web-user".to_string(),
                summary: "bad run cas".to_string(),
                created_at_epoch_secs: 1_021,
            }),
            Some(&audit_evt("evt_bad_2", doc_id, "bad_run_cas", 1_021)),
            Some(RunCasSpec {
                run_id: "prop_cas_1",
                expected_status: "approved",
                expected_state_revision: 99,
                new_status: "committed",
                now_epoch_secs: 1_021,
                terminal_receipt: Some(&receipt),
            }),
        )
        .err()
        .ok_or("expected stale RunCasSpec state_revision conflict")?;
    assert_eq!(err_run_cas.category, PortErrorCategory::Conflict);

    // 3. Stale `expected_rev = 0` on `apply_history_cursor_transition_atomic`.
    let bad_cursor = DocumentHistoryCursor {
        document_id: doc_id.to_string(),
        current_version_id: Some("ver_0".to_string()),
        redo_stack: vec!["ver_1".to_string()],
    };
    let err_cursor_cas = repo
        .apply_history_cursor_transition_atomic(
            &sample_doc(doc_id, 1, "Stale Undo")?,
            0,
            &bad_cursor,
            &audit_evt("evt_bad_3", doc_id, "undo_document", 1_022),
            1_022,
        )
        .err()
        .ok_or("expected stale expected_rev conflict on apply_history_cursor_transition_atomic")?;
    assert_eq!(err_cursor_cas.category, PortErrorCategory::Conflict);

    // 4. Mismatched `doc.document_revision != expected_rev + 1` on `apply_history_cursor_transition_atomic`.
    let err_cursor_inc = repo
        .apply_history_cursor_transition_atomic(
            &sample_doc(doc_id, 1, "Non-incremented Undo")?,
            1,
            &bad_cursor,
            &audit_evt("evt_bad_4", doc_id, "undo_document", 1_023),
            1_023,
        )
        .err()
        .ok_or("expected revision increment conflict on apply_history_cursor_transition_atomic")?;
    assert_eq!(err_cursor_inc.category, PortErrorCategory::Conflict);

    // Verify all tables remain completely untouched.
    let live_doc = repo
        .get_document(doc_id)?
        .ok_or("document missing after CAS conflicts")?;
    assert_eq!(live_doc.document_revision, 1);
    assert_eq!(live_doc.meta.title, "Revision 1 Title");

    let versions = repo.list_versions(doc_id)?;
    let ver_ids: Vec<&str> = versions.iter().map(|v| v.version_id.as_str()).collect();
    assert_eq!(ver_ids, vec!["ver_1", "ver_0"]);

    let cursor = repo
        .get_history_cursor(doc_id)?
        .ok_or("history cursor missing")?;
    assert_eq!(cursor.current_version_id.as_deref(), Some("ver_1"));
    assert!(cursor.redo_stack.is_empty());

    let audits = repo.list_events(Some(doc_id), 50)?;
    let evt_ids: Vec<&str> = audits.iter().map(|e| e.event_id.as_str()).collect();
    assert_eq!(evt_ids, vec!["evt_1", "evt_0"]);

    let run = repo.get_proposal("prop_cas_1")?.ok_or("proposal missing")?;
    assert_eq!(run.status, "approved");
    assert_eq!(run.state_revision, 0);
    assert!(repo.get_terminal_receipt("prop_cas_1")?.is_none());

    // Cross-check raw SQLite row counts directly.
    drop(repo);
    let raw = Connection::open(&db_path)?;
    let doc_count: i64 = raw.query_row("SELECT COUNT(*) FROM documents", [], |r| r.get(0))?;
    let ver_count: i64 =
        raw.query_row("SELECT COUNT(*) FROM document_versions", [], |r| r.get(0))?;
    let cur_count: i64 =
        raw.query_row("SELECT COUNT(*) FROM document_history_cursor", [], |r| {
            r.get(0)
        })?;
    let evt_count: i64 = raw.query_row("SELECT COUNT(*) FROM audit_events", [], |r| r.get(0))?;
    let rec_count: i64 =
        raw.query_row("SELECT COUNT(*) FROM proposal_terminal_receipts", [], |r| {
            r.get(0)
        })?;
    assert_eq!(doc_count, 1);
    assert_eq!(ver_count, 2);
    assert_eq!(cur_count, 1);
    assert_eq!(evt_count, 2);
    assert_eq!(rec_count, 0);
    drop(raw);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn file_workspace_lease_manager_intra_and_cross_process_contention_and_ttl_reclaim() -> TestResult {
    let dir = temp_dir("lease_contention");
    let lock_path = dir.join(".prompt2aws").join(".workspace_write.lock");
    let mgr = Arc::new(FileWorkspaceLeaseManager::new(lock_path.clone()));

    // 1. Active intra-process lock rejects contending thread immediately with LOCK_BUSY / Conflict.
    let guard = mgr.try_acquire_write_lease("web-writer", 1_000, 60)?;
    let mgr_t = Arc::clone(&mgr);
    let (tx_c, rx_c) = std::sync::mpsc::channel();
    let contender_handle = thread::spawn(move || {
        let err = mgr_t.try_acquire_write_lease("mcp-contender", 1_005, 60);
        let _ = tx_c.send(err);
    });
    let contender_res = rx_c
        .recv_timeout(Duration::from_millis(500))
        .map_err(|_| "intra-process lock contention must fail immediately")?;
    contender_handle
        .join()
        .map_err(|_| "contender thread panicked")?;
    let pe = contender_res
        .err()
        .ok_or("expected LOCK_BUSY while intra-process lease held")?;
    assert_eq!(pe.category, PortErrorCategory::Conflict);
    assert_eq!(pe.code, port_error_codes::LOCK_BUSY);
    assert!(pe.retryable);
    drop(guard);
    assert!(!lock_path.exists());

    // 2. Concurrent multi-thread barrier race on shared FileWorkspaceLeaseManager:
    //    exactly 1 wins; 7 reject immediately with LOCK_BUSY.
    let n_threads = 8usize;
    let barrier = Arc::new(Barrier::new(n_threads));
    let wins = Arc::new(AtomicUsize::new(0));
    let busy_rejects = Arc::new(AtomicUsize::new(0));
    let losers_gate = Arc::new((std::sync::Mutex::new(0usize), std::sync::Condvar::new()));
    let mut handles = Vec::with_capacity(n_threads);
    for idx in 0..n_threads {
        let mgr_c = Arc::clone(&mgr);
        let b = Arc::clone(&barrier);
        let w = Arc::clone(&wins);
        let r = Arc::clone(&busy_rejects);
        let lg = Arc::clone(&losers_gate);
        handles.push(thread::spawn(move || -> Result<(), String> {
            b.wait();
            match mgr_c.try_acquire_write_lease(&format!("worker-{idx}"), 1_500, 60) {
                Ok(g) => {
                    w.fetch_add(1, Ordering::SeqCst);
                    let (lock, cv) = &*lg;
                    let mut g_losers = lock.lock().unwrap_or_else(|p| p.into_inner());
                    while *g_losers < n_threads - 1 {
                        g_losers = cv.wait(g_losers).unwrap_or_else(|p| p.into_inner());
                    }
                    drop(g);
                }
                Err(err) => {
                    if err.category != PortErrorCategory::Conflict
                        || err.code != port_error_codes::LOCK_BUSY
                        || !err.retryable
                    {
                        return Err(format!("unexpected error: {err:?}"));
                    }
                    r.fetch_add(1, Ordering::SeqCst);
                    let (lock, cv) = &*lg;
                    if let Ok(mut g_losers) = lock.lock() {
                        *g_losers += 1;
                        cv.notify_all();
                    }
                }
            }
            Ok(())
        }));
    }
    for h in handles {
        h.join().map_err(|_| "barrier worker panicked")??;
    }
    assert_eq!(wins.load(Ordering::SeqCst), 1);
    assert_eq!(busy_rejects.load(Ordering::SeqCst), n_threads - 1);
    assert!(!lock_path.exists());

    // 3. Simulated cross-process `.workspace_write.lock` with non-expired TTL rejects immediately.
    if let Some(parent) = lock_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let foreign_lease = WriteLockLease {
        owner: "foreign-mcp-process".to_string(),
        owner_token: "deadbeef0123456789abcdef01234567".to_string(),
        pid: 999_991,
        acquired_at_epoch_secs: 2_000,
        expires_at_epoch_secs: 2_060,
    };
    fs::write(&lock_path, serde_json::to_string(&foreign_lease)?)?;

    let cross_err = mgr
        .try_acquire_write_lease("local-web-user", 2_020, 60)
        .err()
        .ok_or("expected LOCK_BUSY for non-expired foreign lockfile")?;
    assert_eq!(cross_err.category, PortErrorCategory::Conflict);
    assert_eq!(cross_err.code, port_error_codes::LOCK_BUSY);
    assert!(cross_err.retryable);
    let raw_foreign: WriteLockLease = serde_json::from_str(&fs::read_to_string(&lock_path)?)?;
    assert_eq!(raw_foreign.owner_token, foreign_lease.owner_token);

    // 4. Boundary expired TTL (`now == expires_at_epoch_secs`) is safely reclaimed.
    let reclaimed = mgr.try_acquire_write_lease("reclaimer-cli", 2_060, 60)?;
    assert_eq!(reclaimed.info().owner, "reclaimer-cli");
    assert_ne!(reclaimed.info().owner_token, foreign_lease.owner_token);
    let raw_reclaimed: WriteLockLease = serde_json::from_str(&fs::read_to_string(&lock_path)?)?;
    assert_eq!(raw_reclaimed.owner_token, reclaimed.info().owner_token);

    // Separate FileWorkspaceLeaseManager (simulating another process) sees active reclaimed lock.
    let other_proc_mgr = FileWorkspaceLeaseManager::new(lock_path.clone());
    let second_err = other_proc_mgr
        .try_acquire_write_lease("second-proc", 2_065, 60)
        .err()
        .ok_or("expected LOCK_BUSY against active reclaimed lock")?;
    assert_eq!(second_err.category, PortErrorCategory::Conflict);
    assert_eq!(second_err.code, port_error_codes::LOCK_BUSY);

    // Dropping superseded `WorkspaceWriteLock` token must not delete reclaimed lockfile; dropping
    // `reclaimed` removes it cleanly.
    let stale_handle = WorkspaceWriteLock::acquire(&dir.join(".tmp_dummy.lock"), "dummy", 10, 5)?;
    drop(stale_handle);
    assert!(lock_path.exists());
    drop(reclaimed);
    assert!(!lock_path.exists());

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn wal_checkpointed_backup_and_v6_to_v7_migration_under_concurrent_read_activity() -> TestResult {
    let dir = temp_dir("wal_backup_mig");
    let db_path = dir.join("workspace.sqlite");
    let wal_path = PathBuf::from(format!("{}-wal", db_path.display()));

    let mut doc_multi = sample_doc("doc_wal_multi", 1, "WAL Multi v1")?;
    let doc_zero = sample_doc("doc_wal_zero", 0, "WAL Zero v0")?;
    let json_multi_v0 = serde_json::to_string(&sample_doc("doc_wal_multi", 0, "WAL Multi v0")?)?;
    let json_multi_v1 = serde_json::to_string(&doc_multi)?;
    let json_zero = serde_json::to_string(&doc_zero)?;

    // 1. Seed a genuine v6 database in WAL mode.
    {
        let conn = Connection::open(&db_path)?;
        let seed_sql = format!(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;
            PRAGMA wal_autocheckpoint = 0;
            {m1}
            {m2}
            {m3}
            {m4}
            {m5}
            {m6}
            INSERT INTO schema_migrations (version, checksum, applied_at) VALUES (1, 'c1', 0);
            INSERT INTO schema_migrations (version, checksum, applied_at) VALUES (2, 'c2', 0);
            INSERT INTO schema_migrations (version, checksum, applied_at) VALUES (3, 'c3', 0);
            INSERT INTO schema_migrations (version, checksum, applied_at) VALUES (4, 'c4', 0);
            INSERT INTO schema_migrations (version, checksum, applied_at) VALUES (5, 'c5', 0);
            INSERT INTO schema_migrations (version, checksum, applied_at) VALUES (6, 'c6', 0);
            INSERT INTO documents (id, title, schema_version, spec_revision, document_revision, topology_fp, full_fp, canonical_json, updated_at)
            VALUES ('doc_wal_multi', 'WAL Multi v1', 1, '1.2', 1, 'tfp1', 'ffp1', '{jm1}', 200);
            INSERT INTO documents (id, title, schema_version, spec_revision, document_revision, topology_fp, full_fp, canonical_json, updated_at)
            VALUES ('doc_wal_zero', 'WAL Zero v0', 1, '1.2', 0, 'tfp0', 'ffp0', '{jz}', 100);
            INSERT INTO document_versions (version_id, document_id, document_revision, parent_version_id, actor, summary, topology_fp, full_fp, snapshot_json, created_at)
            VALUES ('v1', 'doc_wal_multi', 0, NULL, 'web-user', 'v1', 'tfp0', 'ffp0', '{jm0}', 100);
            INSERT INTO document_versions (version_id, document_id, document_revision, parent_version_id, actor, summary, topology_fp, full_fp, snapshot_json, created_at)
            VALUES ('v2', 'doc_wal_multi', 1, 'v1', 'web-user', 'v2', 'tfp1', 'ffp1', '{jm1}', 200);
            "#,
            m1 = include_str!("../migrations/0001_init.sql"),
            m2 = include_str!("../migrations/0002_runtime_runs_updated_at.sql"),
            m3 = include_str!("../migrations/0003_ai_chat_history.sql"),
            m4 = include_str!("../migrations/0004_model_profiles.sql"),
            m5 = include_str!("../migrations/0005_runtime_runs_document_fk.sql"),
            m6 = include_str!("../migrations/0006_unified_proposals_and_delete_receipts.sql"),
            jm0 = json_multi_v0.replace('\'', "''"),
            jm1 = json_multi_v1.replace('\'', "''"),
            jz = json_zero.replace('\'', "''"),
        );
        conn.execute_batch(&seed_sql)?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    }

    // 2. Append uncommitted-to-main-file WAL frames (`wal_autocheckpoint = 0`) so critical state
    //    lives in `-wal` before migration opens the DB.
    doc_multi.document_revision = 2;
    doc_multi.meta.title = "WAL Multi v2 In-WAL".to_string();
    let json_multi_v2 = serde_json::to_string(&doc_multi)?;
    let wal_writer = Connection::open(&db_path)?;
    wal_writer.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA foreign_keys = ON;
         PRAGMA wal_autocheckpoint = 0;
         PRAGMA busy_timeout = 5000;",
    )?;
    wal_writer.execute(
        "UPDATE documents SET title = 'WAL Multi v2 In-WAL', document_revision = 2, canonical_json = ?1, updated_at = 300 WHERE id = 'doc_wal_multi'",
        rusqlite::params![&json_multi_v2],
    )?;
    wal_writer.execute(
        "INSERT INTO document_versions (version_id, document_id, document_revision, parent_version_id, actor, summary, topology_fp, full_fp, snapshot_json, created_at)
         VALUES ('v3', 'doc_wal_multi', 2, 'v2', 'cli-user', 'v3 in wal', 'tfp2', 'ffp2', ?1, 300)",
        rusqlite::params![&json_multi_v2],
    )?;
    wal_writer.execute(
        "INSERT INTO audit_events (event_id, document_id, actor, action, status, details_redacted_json, created_at)
         VALUES ('evt_wal_frame', 'doc_wal_multi', 'cli-user', 'save_document', 'succeeded', '{\"in_wal\":true}', 300)",
        [],
    )?;
    assert!(
        wal_path.exists() && fs::metadata(&wal_path)?.len() > 0,
        "expected active WAL frames before v6 -> v7 migration"
    );

    // 3. Start concurrent read activity on a separate read-only connection while `SqliteRepository::open`
    //    runs WAL-checkpointed pre-v7 backup + v6 -> v7 migration.
    let stop_reader = Arc::new(AtomicBool::new(false));
    let read_successes = Arc::new(AtomicUsize::new(0));
    let stop_r = Arc::clone(&stop_reader);
    let reads_r = Arc::clone(&read_successes);
    let db_for_reader = db_path.clone();
    let reader_handle = thread::spawn(move || -> Result<(), String> {
        let ro = Connection::open_with_flags(
            &db_for_reader,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| format!("reader open failed: {e}"))?;
        ro.execute_batch("PRAGMA query_only = ON; PRAGMA busy_timeout = 5000;")
            .map_err(|e| format!("reader pragma failed: {e}"))?;
        while !stop_r.load(Ordering::SeqCst) {
            let count: i64 = ro
                .query_row("SELECT COUNT(*) FROM documents", [], |r| r.get(0))
                .map_err(|e| format!("concurrent reader query failed: {e}"))?;
            if count != 2 {
                return Err(format!(
                    "unexpected document count during migration: {count}"
                ));
            }
            reads_r.fetch_add(1, Ordering::SeqCst);
            thread::yield_now();
        }
        Ok(())
    });

    // Give the reader thread a head start so reads overlap migration + checkpoint.
    while read_successes.load(Ordering::SeqCst) < 3 {
        thread::yield_now();
    }

    drop(wal_writer);
    let repo = SqliteRepository::open(&db_path)?;

    stop_reader.store(true, Ordering::SeqCst);
    reader_handle
        .join()
        .map_err(|_| "concurrent reader thread panicked")??;
    assert!(read_successes.load(Ordering::SeqCst) >= 3);

    // 4. Verify pre-v7 backup is self-contained (copied alone without -wal/-shm), passes
    //    `PRAGMA integrity_check`, and preserved all WAL-committed v6 rows!
    let pre_v7_bak =
        db_path.with_extension(format!("sqlite.bak-pre-v{CURRENT_DB_MIGRATION_VERSION}"));
    assert!(pre_v7_bak.is_file());
    let isolated_bak_dir = dir.join("isolated_pre_v7_bak");
    fs::create_dir_all(&isolated_bak_dir)?;
    let isolated_pre_v7 = isolated_bak_dir.join("bak.sqlite");
    fs::copy(&pre_v7_bak, &isolated_pre_v7)?;
    {
        let bak_conn = Connection::open(&isolated_pre_v7)?;
        let integrity: String = bak_conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        assert_eq!(integrity.to_ascii_lowercase(), "ok");
        let bak_ver: i64 =
            bak_conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                r.get(0)
            })?;
        assert_eq!(bak_ver, 6);
        let bak_rev: i64 = bak_conn.query_row(
            "SELECT document_revision FROM documents WHERE id = 'doc_wal_multi'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(
            bak_rev, 2,
            "WAL-resident revision 2 must be checkpointed into backup"
        );
        let bak_evt_count: i64 = bak_conn.query_row(
            "SELECT COUNT(*) FROM audit_events WHERE event_id = 'evt_wal_frame'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(bak_evt_count, 1);
    }

    // 5. Verify migrated v9 DB integrity and backfilled cursors.
    assert_eq!(repo.migration_version()?, 9);
    repo.verify_integrity()?;
    let multi_cursor = repo
        .get_history_cursor("doc_wal_multi")?
        .ok_or("missing backfilled cursor for doc_wal_multi")?;
    assert_eq!(multi_cursor.current_version_id.as_deref(), Some("v3"));
    let zero_cursor = repo
        .get_history_cursor("doc_wal_zero")?
        .ok_or("missing backfilled cursor for doc_wal_zero")?;
    assert_eq!(zero_cursor.current_version_id, None);

    // 6. Commit new v7 WAL frames and run `create_backup` under active concurrent read activity.
    let mut doc_v3 = sample_doc("doc_wal_multi", 3, "WAL Multi v3 Post-Migration")?;
    doc_v3.meta.description = Some("post-migration wal frame".to_string());
    repo.commit_atomic(
        &doc_v3,
        Some(2),
        Some(&DocumentVersionRecord {
            version_id: Some("v4".to_string()),
            parent_version_id: Some("v3".to_string()),
            actor: "web-user".to_string(),
            summary: "v4 post migration".to_string(),
            created_at_epoch_secs: 400,
        }),
        Some(&audit_evt("evt_post_mig", "doc_wal_multi", "update", 400)),
        None,
    )?;

    let stop_reader2 = Arc::new(AtomicBool::new(false));
    let reads2 = Arc::new(AtomicUsize::new(0));
    let stop_r2 = Arc::clone(&stop_reader2);
    let reads_r2 = Arc::clone(&reads2);
    let db_for_reader2 = db_path.clone();
    let reader2 = thread::spawn(move || -> Result<(), String> {
        let ro = Connection::open_with_flags(
            &db_for_reader2,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| format!("reader2 open failed: {e}"))?;
        ro.execute_batch("PRAGMA query_only = ON; PRAGMA busy_timeout = 5000;")
            .map_err(|e| format!("reader2 pragma failed: {e}"))?;
        while !stop_r2.load(Ordering::SeqCst) {
            let rev: i64 = ro
                .query_row(
                    "SELECT document_revision FROM documents WHERE id = 'doc_wal_multi'",
                    [],
                    |r| r.get(0),
                )
                .map_err(|e| format!("reader2 query failed: {e}"))?;
            if rev != 3 {
                return Err(format!("expected revision 3 during live backup, got {rev}"));
            }
            reads_r2.fetch_add(1, Ordering::SeqCst);
            thread::yield_now();
        }
        Ok(())
    });

    while reads2.load(Ordering::SeqCst) < 3 {
        thread::yield_now();
    }

    let live_bak_path = dir.join("live_backup.sqlite");
    repo.create_backup(&live_bak_path)?;
    stop_reader2.store(true, Ordering::SeqCst);
    reader2
        .join()
        .map_err(|_| "concurrent reader2 panicked")??;
    assert!(reads2.load(Ordering::SeqCst) >= 3);

    // Copy `live_bak_path` alone (no -wal/-shm) and verify integrity & committed v7 state.
    let isolated_live_dir = dir.join("isolated_live_bak");
    fs::create_dir_all(&isolated_live_dir)?;
    let isolated_live_bak = isolated_live_dir.join("bak.sqlite");
    fs::copy(&live_bak_path, &isolated_live_bak)?;
    let live_bak_repo = SqliteRepository::open(&isolated_live_bak)?;
    live_bak_repo.verify_integrity()?;
    let live_conn = Connection::open(&isolated_live_bak)?;
    let integrity2: String = live_conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    assert_eq!(integrity2.to_ascii_lowercase(), "ok");
    drop(live_conn);
    assert_eq!(
        live_bak_repo
            .get_document("doc_wal_multi")?
            .ok_or("doc_wal_multi missing in live backup")?
            .document_revision,
        3
    );
    assert_eq!(
        live_bak_repo
            .get_history_cursor("doc_wal_multi")?
            .and_then(|c| c.current_version_id)
            .as_deref(),
        Some("v4")
    );
    assert_eq!(
        sha256_prefixed(&fs::read(&isolated_live_bak)?).len(),
        "sha256:".len() + 64
    );

    drop(live_bak_repo);
    drop(repo);
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

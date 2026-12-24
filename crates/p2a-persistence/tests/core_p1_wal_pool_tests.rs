//! Acceptance tests for `CORE-P1-2` (SQLite WAL reader/writer split & `VACUUM INTO` hot backup)
//! and `M-P1-4` (`WorkspaceWatermarkPort` monotonic `PRAGMA data_version` + `local_write_epoch`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use p2a_persistence::SqliteRepository;
use p2a_ports::{
    DocumentReadPort, ProposalLifecyclePort, ProposalQueryFilter, ProposalQueryPort,
    ProposalRecord, WorkspaceWatermarkPort,
};
use p2a_schema::parse_yaml;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

#[test]
fn sqlite_wal_concurrent_readers_writer_and_vacuum_into_hot_backup() -> TestResult {
    let dir = std::env::temp_dir().join(format!("p2a_core_p1_wal_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let db_path = dir.join("workspace.sqlite");
    let backup_path = dir.join("hot_backup.sqlite");

    let repo = Arc::new(SqliteRepository::open(&db_path)?);
    repo.checkpoint_wal_truncate()?;
    let mut seed_doc = parse_yaml(GOLDEN_AWS)?;
    seed_doc.meta.id = "wal_doc".to_string();
    repo.save_document(None, &seed_doc, 1_700_000_000)?;

    let stop = Arc::new(AtomicBool::new(false));
    let read_gate = Arc::new((Mutex::new(0usize), Condvar::new()));
    let mut readers = Vec::new();
    for _ in 0..4 {
        let r = Arc::clone(&repo);
        let s = Arc::clone(&stop);
        let rg = Arc::clone(&read_gate);
        readers.push(thread::spawn(move || -> Result<usize, String> {
            let mut reads = 0usize;
            while !s.load(Ordering::Relaxed) {
                let doc = r
                    .get_document("wal_doc")
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| "missing wal_doc".to_string())?;
                let _ = r.list_documents().map_err(|e| e.to_string())?;
                let _ = r
                    .query_proposals_paged(&ProposalQueryFilter::default())
                    .map_err(|e| e.to_string())?;
                assert_eq!(doc.meta.id, "wal_doc");
                reads += 1;
                if reads == 1 {
                    let (lock, cv) = &*rg;
                    if let Ok(mut g) = lock.lock() {
                        *g += 1;
                        cv.notify_all();
                    }
                }
            }
            Ok(reads)
        }));
    }
    {
        let (lock, cv) = &*read_gate;
        let mut g = lock.lock().unwrap_or_else(|p| p.into_inner());
        while *g < 4 {
            g = cv.wait(g).unwrap_or_else(|p| p.into_inner());
        }
    }

    for rev in 1..=10u64 {
        let mut updated = seed_doc.clone();
        updated.document_revision = rev;
        updated.meta.title = format!("Title v{rev}");
        repo.save_document(Some(rev - 1), &updated, 1_700_000_000 + rev)?;
        if rev == 5 {
            repo.create_backup(&backup_path)?;
        }
        thread::yield_now();
    }

    stop.store(true, Ordering::Relaxed);
    for h in readers {
        let count = h.join().map_err(|_| "reader thread panicked")??;
        assert!(count > 0);
    }

    let backup_repo = SqliteRepository::open_read_existing(&backup_path)?;
    backup_repo.verify_integrity()?;
    let backed_up = backup_repo
        .get_document("wal_doc")?
        .ok_or("missing wal_doc in backup")?;
    assert!(backed_up.document_revision >= 5);

    drop(backup_repo);
    drop(repo);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn workspace_change_watermark_detects_same_process_and_external_writes_in_o1() -> TestResult {
    let dir = std::env::temp_dir().join(format!("p2a_core_p1_wm_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let db_path = dir.join("watermark.sqlite");

    let repo = SqliteRepository::open(&db_path)?;
    let w0 = repo.workspace_change_watermark()?;
    let w1 = repo.workspace_change_watermark()?;
    assert_eq!(w0, w1, "idle watermark must stay unchanged");

    // 1. Same-process document save bumps local_write_epoch.
    let mut doc = parse_yaml(GOLDEN_AWS)?;
    doc.meta.id = "wm_doc".to_string();
    repo.save_document(None, &doc, 1_700_000_000)?;
    let w2 = repo.workspace_change_watermark()?;
    assert!(
        w2.1 > w1.1,
        "local_write_epoch must increment on save_document"
    );

    // 2. Same-process save_proposal also bumps local_write_epoch.
    repo.save_proposal(&ProposalRecord {
        run_id: "prop_wm_1".to_string(),
        target_document_id: "wm_doc".to_string(),
        document_id: Some("wm_doc".to_string()),
        is_pre_document_draft: false,
        kind: "mcp_proposal".to_string(),
        document_revision: 0,
        fingerprint: "fp".to_string(),
        engine_version: "1".to_string(),
        status: "pending_approval".to_string(),
        state_revision: 0,
        artifact: serde_json::json!({"ok": true}),
        created_at_epoch_secs: 1_700_000_001,
        expires_at_epoch_secs: Some(1_700_000_901),
        updated_at_epoch_secs: None,
    })?;
    let w3 = repo.workspace_change_watermark()?;
    assert!(
        w3.1 > w2.1,
        "local_write_epoch must increment on save_proposal"
    );

    // 3. External connection write bumps PRAGMA data_version on reader[0].
    let ext = rusqlite::Connection::open(&db_path)?;
    ext.execute(
        "UPDATE documents SET title = 'External Edit' WHERE id = 'wm_doc'",
        [],
    )?;
    drop(ext);

    let w4 = repo.workspace_change_watermark()?;
    assert!(
        w4.0 > w3.0,
        "PRAGMA data_version must increment on external commit (w3={w3:?}, w4={w4:?})"
    );
    let w5 = repo.workspace_change_watermark()?;
    assert_eq!(w4, w5, "idle ticks after external write must stabilize");

    drop(repo);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

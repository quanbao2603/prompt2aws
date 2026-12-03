//! Integration tests for `SqliteRepository` and `WorkspaceProjectStore` (`phase-5` §3 5A).

use std::path::Path;

use p2a_persistence::{
    persistence_error_codes, SqliteRepository, WorkspaceProjectStore, WorkspaceWriteLock,
    CURRENT_DB_MIGRATION_VERSION,
};
use p2a_ports::{
    AuditEventRecord, AuditLogPort, DocumentRepository, PortErrorCategory, RuntimeRunRecord,
    RuntimeRunRepository, VersionRepository,
};
use p2a_schema::layout::NodeLayoutOverride;
use p2a_schema::{fingerprint_full, fingerprint_topology, parse_yaml};

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

#[test]
fn sqlite_repo_enforces_cas_version_restore_and_audit_redaction() {
    let repo = SqliteRepository::open_in_memory()
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        repo.migration_version().ok(),
        Some(CURRENT_DB_MIGRATION_VERSION)
    );

    let mut doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let v0_full = fingerprint_full(&doc).ok().unwrap_or_default();
    let v0_topo = fingerprint_topology(&doc).ok().unwrap_or_default();

    // Create initial document (expected_revision = None) + version snapshot.
    let s0 = repo
        .save_document(None, &doc, 1_700_000_000)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(s0.document_revision, 0);
    let ver0 = repo
        .create_version(&doc, None, "cli-user", "Initial import", 1_700_000_000)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // Duplicate create with expected_revision = None must return Conflict.
    let dup = repo.save_document(None, &doc, 1_700_000_001);
    assert_eq!(
        dup.err().map(|e| e.category),
        Some(PortErrorCategory::Conflict)
    );

    // Layout pin mutation bumps revision to 1 while keeping topology_fingerprint identical.
    doc.document_revision = 1;
    doc.pages[0].layout_overrides.nodes.insert(
        "cloudfront".to_string(),
        NodeLayoutOverride {
            x: Some(320.0),
            y: Some(180.0),
            pinned: true,
            ..Default::default()
        },
    );
    let s1 = repo
        .save_document(Some(0), &doc, 1_700_000_010)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(s1.document_revision, 1);
    assert_eq!(s1.topology_fingerprint, v0_topo);
    assert_ne!(s1.full_fingerprint, v0_full);
    let _ver1 = repo
        .create_version(
            &doc,
            Some(&ver0.version_id),
            "web-user",
            "Pin cloudfront",
            1_700_000_010,
        )
        .ok()
        .unwrap_or_else(|| unreachable!());

    // Stale writer attempting expected_revision = 0 MUST receive Conflict (no last-write-wins).
    let stale = repo.save_document(Some(0), &doc, 1_700_000_015);
    assert_eq!(
        stale.err().map(|e| e.category),
        Some(PortErrorCategory::Conflict)
    );

    // Restore ver0 at expected_revision = 1 -> creates revision 2 with exact v0 topology+layout,
    // without deleting ver0 or ver1 from history!
    let (restored, ver2) = repo
        .restore_version(1, &doc.meta.id, &ver0.version_id, "web-user", 1_700_000_020)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(restored.document_revision, 2);
    assert_eq!(ver2.document_revision, 2);
    assert!(!restored.pages[0]
        .layout_overrides
        .nodes
        .contains_key("cloudfront"));
    let history = repo
        .list_versions(&doc.meta.id)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(history.len(), 3);

    // Audit log automatically redacts secrets before storing.
    let _ = repo.record_event(&AuditEventRecord {
        event_id: "evt-1".to_string(),
        document_id: Some(doc.meta.id.clone()),
        actor: "mcp-agent:claude".to_string(),
        action: "propose_patch".to_string(),
        status: "requires_approval".to_string(),
        details_redacted: serde_json::json!({
            "note": "key AKIAIOSFODNN7EXAMPLE",
            "api_key": "sk-proj-1234567890abcdef123456"
        }),
        created_at_epoch_secs: 1_700_000_030,
    });
    let events = repo
        .list_events(Some(&doc.meta.id), 10)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(events.len(), 1);
    let dumped = events[0].details_redacted.to_string();
    assert!(!dumped.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!dumped.contains("sk-proj-1234567890"));

    // Runtime runs table persists out-of-document artifacts cleanly.
    let _ = repo.save_run(&RuntimeRunRecord {
        run_id: "run-1".to_string(),
        document_id: doc.meta.id.clone(),
        kind: "simulation".to_string(),
        document_revision: 2,
        fingerprint: v0_topo,
        engine_version: "p2a-sim/1".to_string(),
        status: "succeeded".to_string(),
        artifact: serde_json::json!({ "p95_ms": 42 }),
        created_at_epoch_secs: 1_700_000_040,
        expires_at_epoch_secs: None,
    });
    let runs = repo
        .list_runs(&doc.meta.id, Some("simulation"), 10)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(runs.len(), 1);
}

#[test]
fn workspace_project_store_blocks_path_traversal_and_writes_atomically() {
    let dir = std::env::temp_dir().join("p2a_phase5_ws_store_test");
    let _ = std::fs::remove_dir_all(&dir);
    let store = WorkspaceProjectStore::new(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());

    assert!(store
        .resolve_safe_path(Path::new("../escape.yaml"))
        .is_err());
    assert!(store
        .resolve_safe_path(Path::new("a/../../escape.yaml"))
        .is_err());
    assert!(store.resolve_safe_path(Path::new("")).is_err());

    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let written = store
        .write_document(Path::new("nested/arch.p2a.yaml"), &doc)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(written.exists());
    let loaded = store
        .read_document(Path::new("nested/arch.p2a.yaml"))
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(loaded.meta.id, doc.meta.id);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn two_writer_cas_single_writer_lock_backup_and_retention_purge() {
    let dir = std::env::temp_dir().join("p2a_r4_persistence_hardening");
    let _ = std::fs::remove_dir_all(&dir);
    let db_path = dir.join("workspace.sqlite");
    let lock_path = dir.join("workspace.sqlite.write.lock");

    // 1. Single-writer lease lock blocks second writer and reclaims stale expired locks.
    {
        let _lock1 = WorkspaceWriteLock::acquire(&lock_path, "web-server", 1_000, 60)
            .ok()
            .unwrap_or_else(|| unreachable!());
        let busy = WorkspaceWriteLock::acquire(&lock_path, "mcp-server", 1_010, 60);
        assert_eq!(
            busy.err().map(|e| e.code()),
            Some(persistence_error_codes::LOCK_BUSY)
        );
        // Once past expiry (1060), stale lock is safely reclaimed.
        let _reclaimed = WorkspaceWriteLock::acquire(&lock_path, "cli", 1_100, 60)
            .ok()
            .unwrap_or_else(|| unreachable!());
    }

    // 2. Two concurrent SQLite connections (e.g. Web + MCP): exactly one succeeds, one gets Conflict.
    let writer_a = SqliteRepository::open(&db_path)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let writer_b = SqliteRepository::open(&db_path)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(writer_a.verify_integrity().is_ok());

    let mut doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let _ = writer_a
        .save_document(None, &doc, 1_700_000_000)
        .ok()
        .unwrap_or_else(|| unreachable!());

    doc.document_revision = 1;
    let res_a = writer_a.save_document(Some(0), &doc, 1_700_000_005);
    let res_b = writer_b.save_document(Some(0), &doc, 1_700_000_006);
    assert!(res_a.is_ok());
    assert_eq!(
        res_b.err().map(|e| e.category),
        Some(PortErrorCategory::Conflict)
    );

    // 3. Backup creation + retention purge of expired runtime_runs.
    let bak = dir.join("backup.sqlite");
    assert!(writer_a.create_backup(&bak).is_ok());
    assert!(bak.exists());

    let _ = writer_a.save_run(&RuntimeRunRecord {
        run_id: "run-expired".to_string(),
        document_id: doc.meta.id.clone(),
        kind: "simulation".to_string(),
        document_revision: 1,
        fingerprint: "fp".to_string(),
        engine_version: "p2a-simulation/1".to_string(),
        status: "succeeded".to_string(),
        artifact: serde_json::json!({}),
        created_at_epoch_secs: 1_000,
        expires_at_epoch_secs: Some(1_100),
    });
    let _ = writer_a.save_run(&RuntimeRunRecord {
        run_id: "run-live".to_string(),
        document_id: doc.meta.id.clone(),
        kind: "simulation".to_string(),
        document_revision: 1,
        fingerprint: "fp".to_string(),
        engine_version: "p2a-simulation/1".to_string(),
        status: "succeeded".to_string(),
        artifact: serde_json::json!({}),
        created_at_epoch_secs: 1_000,
        expires_at_epoch_secs: Some(5_000),
    });
    let purged = writer_a
        .purge_expired_runs(2_000)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(purged, 1);
    assert!(writer_a.get_run("run-expired").ok().flatten().is_none());
    assert!(writer_a.get_run("run-live").ok().flatten().is_some());

    let _ = std::fs::remove_dir_all(&dir);
}

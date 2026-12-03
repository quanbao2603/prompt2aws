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

#[test]
fn sqlite_backup_restore_idempotency_and_future_migration_rejection() {
    let dir = std::env::temp_dir().join("p2a_hardening_s2_sqlite_recovery");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let db_path = dir.join("prod.sqlite");
    let backup_path = dir.join("prod.backup.sqlite");

    // 1. Seed document + create backup.
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    {
        let repo = SqliteRepository::open(&db_path)
            .ok()
            .unwrap_or_else(|| unreachable!());
        let _ = repo
            .save_document(None, &doc, 1_700_100_000)
            .ok()
            .unwrap_or_else(|| unreachable!());
        let _ = repo
            .create_version(&doc, None, "cli-user", "v0", 1_700_100_000)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(repo.create_backup(&backup_path).is_ok());
    }

    // 2. Re-opening DB is idempotent and preserves documents & version history.
    {
        let reopened = SqliteRepository::open(&db_path)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert_eq!(
            reopened.migration_version().ok(),
            Some(CURRENT_DB_MIGRATION_VERSION)
        );
        assert!(reopened.get_document(&doc.meta.id).ok().flatten().is_some());
        assert_eq!(
            reopened
                .list_versions(&doc.meta.id)
                .ok()
                .unwrap_or_default()
                .len(),
            1
        );
    }

    // 3. Simulate fatal DB corruption -> restoring from backup recovers intact document + history.
    let _ = std::fs::write(&db_path, b"not-a-valid-sqlite-header-corrupted-bytes");
    assert!(SqliteRepository::open(&db_path).is_err());
    let _ = std::fs::copy(&backup_path, &db_path);
    {
        let recovered = SqliteRepository::open(&db_path)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(recovered.verify_integrity().is_ok());
        assert!(recovered
            .get_document(&doc.meta.id)
            .ok()
            .flatten()
            .is_some());
    }

    // 4. Future DB migration version (> CURRENT_DB_MIGRATION_VERSION) MUST be rejected cleanly.
    {
        let conn = rusqlite::Connection::open(&db_path)
            .ok()
            .unwrap_or_else(|| unreachable!());
        let _ = conn.execute(
            "INSERT INTO schema_migrations (version, checksum, applied_at) VALUES (999, 'sha256:future', 1700100001)",
            [],
        );
    }
    let future_err = SqliteRepository::open(&db_path);
    assert!(
        future_err.is_err(),
        "opening future schema DB must fail safely"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn workspace_store_blocks_windows_junction_or_symlink_escape_and_cleans_staging_files() {
    let base = std::env::temp_dir().join("p2a_hardening_s2_symlink_boundary");
    let _ = std::fs::remove_dir_all(&base);
    let ws_root = base.join("workspace");
    let outside = base.join("outside_secret");
    let _ = std::fs::create_dir_all(&ws_root);
    let _ = std::fs::create_dir_all(&outside);
    let _ = std::fs::write(outside.join("secret.txt"), "top-secret");

    let store = WorkspaceProjectStore::new(&ws_root)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // Atomic overwrite must leave zero leftover `.p2a-tmp` / `.p2a-bak` staging files.
    let target = Path::new("exports/diagram.svg");
    let p1 = store
        .write_bytes_atomic(target, b"<svg>v1</svg>")
        .ok()
        .unwrap_or_else(|| unreachable!());
    let p2 = store
        .write_bytes_atomic(target, b"<svg>v2</svg>")
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(p1, p2);
    assert_eq!(
        std::fs::read(&p2).ok().as_deref(),
        Some(&b"<svg>v2</svg>"[..])
    );
    let leftovers: Vec<_> = std::fs::read_dir(ws_root.join("exports"))
        .ok()
        .unwrap_or_else(|| unreachable!())
        .filter_map(|e| e.ok())
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n.ends_with(".p2a-tmp") || n.ends_with(".p2a-bak")
        })
        .collect();
    assert!(
        leftovers.is_empty(),
        "atomic write left staging files behind"
    );

    // Create OS-native junction (Windows) or symlink (Unix) inside workspace pointing outside.
    let escape_link = ws_root.join("escape_link");
    #[cfg(windows)]
    let link_created = std::process::Command::new("cmd")
        .args([
            "/C",
            "mklink",
            "/J",
            &escape_link.to_string_lossy(),
            &outside.to_string_lossy(),
        ])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    #[cfg(unix)]
    let link_created = std::os::unix::fs::symlink(&outside, &escape_link).is_ok();

    if link_created {
        let res = store.resolve_safe_path(Path::new("escape_link/secret.txt"));
        assert!(
            res.is_err(),
            "junction/symlink pointing outside workspace MUST be blocked"
        );
        assert_eq!(
            res.err().map(|e| e.code()),
            Some(persistence_error_codes::PATH_TRAVERSAL)
        );
    }

    // Remove junction before remove_dir_all so outside dir isn't affected.
    let _ = std::fs::remove_dir(&escape_link);
    let _ = std::fs::remove_dir_all(&base);
}

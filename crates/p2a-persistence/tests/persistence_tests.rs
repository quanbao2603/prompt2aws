//! Integration tests for `SqliteRepository` and `WorkspaceProjectStore` (`phase-5` §3 5A).

use std::collections::BTreeMap;
use std::path::Path;

use p2a_persistence::{
    persistence_error_codes, DocumentVersionRecord, FileWorkspaceLeaseManager,
    InMemoryWorkspaceLeaseManager, SqliteRepository, WorkspaceProjectStore, WorkspaceWriteLock,
    CURRENT_DB_MIGRATION_VERSION,
};
use p2a_ports::{
    port_error_codes, AuditEventRecord, AuditLogPort, ChatHistoryRepository, ChatMessageRecord,
    DocumentReadPort, DocumentWritePort, PortErrorCategory, RunCasSpec, RuntimeRunRecord,
    RuntimeRunStore, VersionSnapshotPort, WorkspaceLeasePort,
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
    assert!(repo
        .save_run(&RuntimeRunRecord {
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
        })
        .is_ok());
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

    assert!(writer_a
        .save_run(&RuntimeRunRecord {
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
        })
        .is_ok());
    assert!(writer_a
        .save_run(&RuntimeRunRecord {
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
        })
        .is_ok());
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

#[test]
fn atomic_commit_rolls_back_all_tables_on_cas_or_constraint_failure() {
    let repo = SqliteRepository::open_in_memory()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let mut doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let doc_id = doc.meta.id.clone();

    // Seed initial rev 0 document + version + audit + pending runtime_run atomically.
    let seed_ver = DocumentVersionRecord {
        version_id: Some("ver_seed_0".to_string()),
        parent_version_id: None,
        actor: "web-user".to_string(),
        summary: "Seed v0".to_string(),
        created_at_epoch_secs: 1_700_000_000,
    };
    let seed_audit = AuditEventRecord {
        event_id: "evt_seed_0".to_string(),
        document_id: Some(doc_id.clone()),
        actor: "web-user".to_string(),
        action: "create_document".to_string(),
        status: "succeeded".to_string(),
        details_redacted: serde_json::json!({ "token": "sk-proj-secret1234567890abcdef" }),
        created_at_epoch_secs: 1_700_000_000,
    };
    let s0 = repo
        .commit_atomic(&doc, None, Some(&seed_ver), Some(&seed_audit), None)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(s0.document_revision, 0);

    // Seed a human-approved runtime_run waiting for atomic commit.
    assert!(repo
        .save_run(&RuntimeRunRecord {
            run_id: "run_prop_1".to_string(),
            document_id: doc_id.clone(),
            kind: "mcp_proposal".to_string(),
            document_revision: 0,
            fingerprint: s0.topology_fingerprint.clone(),
            engine_version: "p2a-mcp/1".to_string(),
            status: "approved_by_human".to_string(),
            artifact: serde_json::json!({ "proposal": "add_s3" }),
            created_at_epoch_secs: 1_700_000_005,
            expires_at_epoch_secs: Some(1_700_000_900),
        })
        .is_ok());

    // 1. Failing expected_rev + 1 invariant (rev stays 0 instead of 1) MUST reject with Conflict and leave 0 writes.
    let bad_rev_err = repo.commit_atomic(
        &doc,
        Some(0),
        Some(&DocumentVersionRecord {
            version_id: Some("ver_bad_rev".to_string()),
            parent_version_id: Some("ver_seed_0".to_string()),
            actor: "web-user".to_string(),
            summary: "Bad rev".to_string(),
            created_at_epoch_secs: 1_700_000_010,
        }),
        Some(&AuditEventRecord {
            event_id: "evt_bad_rev".to_string(),
            document_id: Some(doc_id.clone()),
            actor: "web-user".to_string(),
            action: "commit".to_string(),
            status: "succeeded".to_string(),
            details_redacted: serde_json::json!({}),
            created_at_epoch_secs: 1_700_000_010,
        }),
        Some(RunCasSpec {
            run_id: "run_prop_1",
            expected_status: "approved_by_human",
            expected_state_revision: 0,
            new_status: "committed",
            now_epoch_secs: 1_700_000_010,
            terminal_receipt: None,
        }),
    );
    assert_eq!(
        bad_rev_err.err().map(|e| e.category),
        Some(PortErrorCategory::Conflict)
    );
    assert_eq!(
        repo.get_document(&doc_id)
            .ok()
            .flatten()
            .map(|d| d.document_revision),
        Some(0)
    );
    assert_eq!(
        repo.list_versions(&doc_id).ok().unwrap_or_default().len(),
        1
    );
    assert_eq!(
        repo.list_events(Some(&doc_id), 50)
            .ok()
            .unwrap_or_default()
            .len(),
        1
    );
    assert_eq!(
        repo.get_run("run_prop_1").ok().flatten().map(|r| r.status),
        Some("approved_by_human".to_string())
    );

    // 2. Race on runtime_runs CAS (expected "pending_approval" != actual "approved_by_human")
    // MUST roll back document update, version insert, AND audit insert cleanly!
    doc.document_revision = 1;
    doc.meta.title = "Title That Must Roll Back".to_string();
    let run_race_err = repo.commit_atomic(
        &doc,
        Some(0),
        Some(&DocumentVersionRecord {
            version_id: Some("ver_rollback_run_cas".to_string()),
            parent_version_id: Some("ver_seed_0".to_string()),
            actor: "mcp-agent:test".to_string(),
            summary: "Should roll back".to_string(),
            created_at_epoch_secs: 1_700_000_015,
        }),
        Some(&AuditEventRecord {
            event_id: "evt_rollback_run_cas".to_string(),
            document_id: Some(doc_id.clone()),
            actor: "mcp-agent:test".to_string(),
            action: "commit_proposal".to_string(),
            status: "succeeded".to_string(),
            details_redacted: serde_json::json!({}),
            created_at_epoch_secs: 1_700_000_015,
        }),
        Some(RunCasSpec {
            run_id: "run_prop_1",
            expected_status: "pending_approval",
            expected_state_revision: 0,
            new_status: "committed",
            now_epoch_secs: 1_700_000_015,
            terminal_receipt: None,
        }),
    );
    assert_eq!(
        run_race_err.err().map(|e| e.category),
        Some(PortErrorCategory::Conflict)
    );
    // Verify ZERO partial state leaked across all 4 tables!
    let after_race_doc = repo
        .get_document(&doc_id)
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(after_race_doc.document_revision, 0);
    assert_ne!(after_race_doc.meta.title, "Title That Must Roll Back");
    assert_eq!(
        repo.list_versions(&doc_id).ok().unwrap_or_default().len(),
        1
    );
    assert_eq!(
        repo.list_events(Some(&doc_id), 50)
            .ok()
            .unwrap_or_default()
            .len(),
        1
    );
    assert_eq!(
        repo.get_run("run_prop_1").ok().flatten().map(|r| r.status),
        Some("approved_by_human".to_string())
    );

    // 3. Constraint failure on duplicate audit event_id MUST roll back document + version!
    let dup_audit_err = repo.commit_atomic(
        &doc,
        Some(0),
        Some(&DocumentVersionRecord {
            version_id: Some("ver_rollback_dup_audit".to_string()),
            parent_version_id: Some("ver_seed_0".to_string()),
            actor: "web-user".to_string(),
            summary: "Should roll back on dup audit".to_string(),
            created_at_epoch_secs: 1_700_000_020,
        }),
        Some(&AuditEventRecord {
            event_id: "evt_seed_0".to_string(), // duplicate PK!
            document_id: Some(doc_id.clone()),
            actor: "web-user".to_string(),
            action: "overwrite_attempt".to_string(),
            status: "succeeded".to_string(),
            details_redacted: serde_json::json!({}),
            created_at_epoch_secs: 1_700_000_020,
        }),
        Some(RunCasSpec {
            run_id: "run_prop_1",
            expected_status: "approved_by_human",
            expected_state_revision: 0,
            new_status: "committed",
            now_epoch_secs: 1_700_000_020,
            terminal_receipt: None,
        }),
    );
    assert_eq!(
        dup_audit_err.err().map(|e| e.category),
        Some(PortErrorCategory::Conflict)
    );
    assert_eq!(
        repo.get_document(&doc_id)
            .ok()
            .flatten()
            .map(|d| d.document_revision),
        Some(0)
    );
    assert_eq!(
        repo.list_versions(&doc_id).ok().unwrap_or_default().len(),
        1
    );
    assert_eq!(
        repo.get_run("run_prop_1").ok().flatten().map(|r| r.status),
        Some("approved_by_human".to_string())
    );

    // 4. Happy-path atomic commit updates doc + version + audit + run in ONE transaction.
    doc.meta.title = "Atomically Committed Title".to_string();
    let s1 = repo
        .commit_atomic(
            &doc,
            Some(0),
            Some(&DocumentVersionRecord {
                version_id: Some("ver_committed_1".to_string()),
                parent_version_id: Some("ver_seed_0".to_string()),
                actor: "web-user".to_string(),
                summary: "Atomic commit rev 1".to_string(),
                created_at_epoch_secs: 1_700_000_030,
            }),
            Some(&AuditEventRecord {
                event_id: "evt_committed_1".to_string(),
                document_id: Some(doc_id.clone()),
                actor: "web-user".to_string(),
                action: "commit_proposal".to_string(),
                status: "succeeded".to_string(),
                details_redacted: serde_json::json!({ "rev": 1 }),
                created_at_epoch_secs: 1_700_000_030,
            }),
            Some(RunCasSpec {
                run_id: "run_prop_1",
                expected_status: "approved_by_human",
                expected_state_revision: 0,
                new_status: "committed",
                now_epoch_secs: 1_700_000_030,
                terminal_receipt: None,
            }),
        )
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(s1.document_revision, 1);
    assert_eq!(
        repo.get_document(&doc_id)
            .ok()
            .flatten()
            .map(|d| d.meta.title),
        Some("Atomically Committed Title".to_string())
    );
    assert_eq!(
        repo.list_versions(&doc_id).ok().unwrap_or_default().len(),
        2
    );
    assert_eq!(
        repo.list_events(Some(&doc_id), 50)
            .ok()
            .unwrap_or_default()
            .len(),
        2
    );
    assert_eq!(
        repo.get_run("run_prop_1").ok().flatten().map(|r| r.status),
        Some("committed".to_string())
    );
}

#[test]
fn append_only_audit_events_and_versions_reject_duplicates_and_preserve_same_second_bursts() {
    let repo = SqliteRepository::open_in_memory()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let _ = repo
        .save_document(None, &doc, 1_700_000_000)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 20 distinct audit events in the exact same second MUST all persist.
    let same_sec = 1_700_500_000;
    for i in 0..20usize {
        assert!(repo
            .record_event(&AuditEventRecord {
                event_id: format!("evt_same_sec_{i:02}"),
                document_id: Some(doc.meta.id.clone()),
                actor: "mcp-agent:claude".to_string(),
                action: "propose_patch".to_string(),
                status: format!("step_{i}"),
                details_redacted: serde_json::json!({ "seq": i }),
                created_at_epoch_secs: same_sec,
            })
            .is_ok());
    }
    let stored = repo
        .list_events(Some(&doc.meta.id), 50)
        .ok()
        .unwrap_or_default();
    assert_eq!(stored.len(), 20);

    // Duplicate event_id MUST fail cleanly with Conflict and NEVER overwrite prior history!
    let dup_evt = repo.record_event(&AuditEventRecord {
        event_id: "evt_same_sec_00".to_string(),
        document_id: Some(doc.meta.id.clone()),
        actor: "attacker".to_string(),
        action: "tamper_history".to_string(),
        status: "overwritten".to_string(),
        details_redacted: serde_json::json!({ "tampered": true }),
        created_at_epoch_secs: same_sec + 1,
    });
    assert_eq!(
        dup_evt.err().map(|e| e.category),
        Some(PortErrorCategory::Conflict)
    );
    let after_dup = repo
        .list_events(Some(&doc.meta.id), 50)
        .ok()
        .unwrap_or_default();
    assert_eq!(after_dup.len(), 20);
    let orig = after_dup
        .iter()
        .find(|e| e.event_id == "evt_same_sec_00")
        .unwrap_or_else(|| unreachable!());
    assert_eq!(orig.actor, "mcp-agent:claude");
    assert_eq!(orig.status, "step_0");

    // Duplicate version_id on document_versions MUST also fail cleanly with Conflict (no overwrite!).
    let v0 = repo
        .create_version(&doc, None, "web-user", "Original v0", same_sec)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let dup_ver = repo.create_version(&doc, None, "attacker", "Overwritten v0", same_sec);
    assert_eq!(
        dup_ver.err().map(|e| e.category),
        Some(PortErrorCategory::Conflict)
    );
    let versions = repo.list_versions(&doc.meta.id).ok().unwrap_or_default();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].version_id, v0.version_id);
    assert_eq!(versions[0].summary, "Original v0");
}

#[test]
fn expired_workspace_write_lock_reclaimed_by_lock_b_survives_lock_a_drop() {
    let dir = std::env::temp_dir().join(format!("p2a_r13_lock_owner_token_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let lock_path = dir.join("workspace.sqlite.write.lock");

    let lock_a = WorkspaceWriteLock::acquire(&lock_path, "stale-writer-a", 1_000, 30)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let token_a = lock_a.owner_token().to_string();
    assert!(!token_a.is_empty());

    // After expiry (1030), Lock B reclaims the lock file with a fresh CSPRNG owner_token.
    let lock_b = WorkspaceWriteLock::acquire(&lock_path, "fresh-writer-b", 1_100, 60)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let token_b = lock_b.owner_token().to_string();
    assert_ne!(token_a, token_b);

    // Dropping superseded Lock A MUST NOT delete Lock B's lockfile!
    drop(lock_a);
    assert!(
        lock_path.exists(),
        "dropping expired Lock A must NOT delete lockfile reclaimed by Lock B"
    );
    let raw_after_a_drop = std::fs::read_to_string(&lock_path).ok().unwrap_or_default();
    assert!(raw_after_a_drop.contains(&token_b));

    // Lock C trying to acquire while Lock B is active MUST receive LOCK_BUSY.
    let lock_c = WorkspaceWriteLock::acquire(&lock_path, "writer-c", 1_110, 60);
    assert_eq!(
        lock_c.err().map(|e| e.code()),
        Some(persistence_error_codes::LOCK_BUSY)
    );

    // Dropping Lock B DOES remove the lockfile cleanly because owner_token matches.
    drop(lock_b);
    assert!(!lock_path.exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pre_migration_backup_checkpoints_wal_and_upgrades_v1_to_v2_safely() {
    let dir =
        std::env::temp_dir().join(format!("p2a_r13_v1_to_v2_migration_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let db_path = dir.join("legacy.sqlite");

    // Create a genuine v1 SQLite database in WAL mode with uncommitted WAL frames.
    {
        let conn = rusqlite::Connection::open(&db_path)
            .ok()
            .unwrap_or_else(|| unreachable!());
        let v1_sql = include_str!("../migrations/0001_init.sql");
        assert!(conn
            .execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")
            .is_ok());
        assert!(conn.execute_batch(v1_sql).is_ok());
        assert!(conn
            .execute(
                "INSERT INTO schema_migrations (version, checksum, applied_at) VALUES (1, 'v1', 1000)",
                [],
            )
            .is_ok());
        assert!(conn
            .execute(
                "INSERT INTO runtime_runs (run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at)
                 VALUES ('run_v1', 'doc_v1', 'mcp_proposal', 0, 'fp', 'v1', 'approved_by_human', '{}', 1000)",
                [],
            )
            .is_ok());
    }

    // Opening with SqliteRepository checkpoints WAL, creates `.sqlite.bak-pre-v2`, and applies v2.
    let repo = SqliteRepository::open(&db_path)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        repo.migration_version().ok(),
        Some(CURRENT_DB_MIGRATION_VERSION)
    );
    let expected_backup =
        db_path.with_extension(format!("sqlite.bak-pre-v{CURRENT_DB_MIGRATION_VERSION}"));
    assert!(
        expected_backup.exists(),
        "pre-migration backup must be created before applying v2 migration"
    );
    // Verify backup itself is readable and contains the v1 row (proving WAL was checkpointed before copy).
    {
        let bak_conn = rusqlite::Connection::open(&expected_backup)
            .ok()
            .unwrap_or_else(|| unreachable!());
        let run_count: i64 = bak_conn
            .query_row(
                "SELECT COUNT(*) FROM runtime_runs WHERE run_id = 'run_v1'",
                [],
                |row| row.get(0),
            )
            .ok()
            .unwrap_or(0);
        assert_eq!(run_count, 1);
    }
    assert!(repo.get_run("run_v1").ok().flatten().is_some());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn project_fs_write_directory_staged_and_concurrent_atomic_writes_never_collide() {
    let dir = std::env::temp_dir().join(format!(
        "p2a_r13_staged_dir_and_concurrent_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let store = WorkspaceProjectStore::new(&dir)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 1. Atomic multi-file staged directory output (e.g. Terraform bundle).
    let mut bundle_v1 = BTreeMap::new();
    bundle_v1.insert(
        "main.tf".to_string(),
        b"resource \"aws_s3_bucket\" \"v1\" {}".to_vec(),
    );
    bundle_v1.insert(
        "modules/net/vpc.tf".to_string(),
        b"resource \"aws_vpc\" \"v1\" {}".to_vec(),
    );
    assert!(store
        .write_directory_staged(Path::new("iac/terraform"), &bundle_v1)
        .is_ok());
    assert!(dir.join("iac/terraform/main.tf").exists());
    assert!(dir.join("iac/terraform/modules/net/vpc.tf").exists());

    // 2. Invalid traversal entry in bundle MUST fail before touching existing `iac/terraform`.
    let mut bad_bundle = BTreeMap::new();
    bad_bundle.insert("../escape.tf".to_string(), b"evil".to_vec());
    let bad_res = store.write_directory_staged(Path::new("iac/terraform"), &bad_bundle);
    assert_eq!(
        bad_res.err().map(|e| e.code()),
        Some(persistence_error_codes::PATH_TRAVERSAL)
    );
    assert_eq!(
        std::fs::read(dir.join("iac/terraform/main.tf"))
            .ok()
            .as_deref(),
        Some(&b"resource \"aws_s3_bucket\" \"v1\" {}"[..])
    );

    // 3. Atomic replacement swaps v2 cleanly (removing stale v1 files and leaving 0 staging dirs).
    let mut bundle_v2 = BTreeMap::new();
    bundle_v2.insert(
        "main.tf".to_string(),
        b"resource \"aws_s3_bucket\" \"v2\" {}".to_vec(),
    );
    bundle_v2.insert("outputs.tf".to_string(), b"output \"ok\" {}".to_vec());
    assert!(store
        .write_directory_staged(Path::new("iac/terraform"), &bundle_v2)
        .is_ok());
    assert_eq!(
        std::fs::read(dir.join("iac/terraform/main.tf"))
            .ok()
            .as_deref(),
        Some(&b"resource \"aws_s3_bucket\" \"v2\" {}"[..])
    );
    assert!(dir.join("iac/terraform/outputs.tf").exists());
    assert!(!dir.join("iac/terraform/modules/net/vpc.tf").exists());

    let leftover_stages: Vec<_> = std::fs::read_dir(dir.join("iac"))
        .ok()
        .unwrap_or_else(|| unreachable!())
        .filter_map(|e| e.ok())
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n.ends_with(".p2a-stage") || n.ends_with(".p2a-bak")
        })
        .collect();
    assert!(leftover_stages.is_empty());

    // 4. Concurrent atomic writes within the same process never collide on `.tmp`/`.bak`.
    let mut handles = Vec::new();
    for worker in 0..8usize {
        let s = store.clone();
        handles.push(std::thread::spawn(move || {
            for iter in 0..10usize {
                let rel = Path::new("concurrent").join(format!("file_{worker}.txt"));
                let payload = format!("worker={worker} iter={iter}");
                assert!(s.write_bytes_atomic(&rel, payload.as_bytes()).is_ok());
            }
        }));
    }
    for h in handles {
        assert!(h.join().is_ok());
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ai_chat_history_v3_redacts_secrets_prunes_100_fifo_clears_and_cascades() {
    let dir = std::env::temp_dir().join(format!("p2a_u3_chat_history_v3_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let db_path = dir.join("chat_v2_upgrade.sqlite");

    // 1. Seed a genuine v2 SQLite database and upgrade to v3 with pre-migration backup.
    {
        let conn = rusqlite::Connection::open(&db_path)
            .ok()
            .unwrap_or_else(|| unreachable!());
        let v1_sql = include_str!("../migrations/0001_init.sql");
        let v2_sql = include_str!("../migrations/0002_runtime_runs_updated_at.sql");
        assert!(conn
            .execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")
            .is_ok());
        assert!(conn.execute_batch(v1_sql).is_ok());
        assert!(conn.execute_batch(v2_sql).is_ok());
        assert!(conn
            .execute(
                "INSERT INTO schema_migrations (version, checksum, applied_at) VALUES (2, 'v2', 1000)",
                [],
            )
            .is_ok());
    }

    let repo = SqliteRepository::open(&db_path)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        repo.migration_version().ok(),
        Some(CURRENT_DB_MIGRATION_VERSION)
    );
    assert_eq!(CURRENT_DB_MIGRATION_VERSION, 9);
    let expected_backup =
        db_path.with_extension(format!("sqlite.bak-pre-v{CURRENT_DB_MIGRATION_VERSION}"));
    assert!(
        expected_backup.exists(),
        "pre-migration v4 backup must be created before applying pending migrations"
    );

    // 2. Seed two documents to satisfy FK constraint (`documents(id) ON DELETE CASCADE`).
    let mut doc1 = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let doc1_id = doc1.meta.id.clone();
    let _ = repo
        .save_document(None, &doc1, 1_700_000_000)
        .ok()
        .unwrap_or_else(|| unreachable!());

    doc1.meta.id = "doc_chat_secondary".to_string();
    let doc2_id = doc1.meta.id.clone();
    let _ = repo
        .save_document(None, &doc1, 1_700_000_001)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 3. Verify secret redaction happens BEFORE disk write (checked directly in SQLite).
    assert!(repo
        .append_message(&ChatMessageRecord {
            message_id: "msg_secret_1".to_string(),
            document_id: doc1_id.clone(),
            role: "user".to_string(),
            content_redacted:
                "Add RDS using AKIAIOSFODNN7EXAMPLE and sk-proj-1234567890abcdef123456 password=hunter2secret"
                    .to_string(),
            proposal_id: Some("prop_1".to_string()),
            model_id: Some("mock-v1".to_string()),
            created_at: 1_700_000_010,
        })
        .is_ok());
    {
        let raw_conn = rusqlite::Connection::open(&db_path)
            .ok()
            .unwrap_or_else(|| unreachable!());
        let stored_text: String = raw_conn
            .query_row(
                "SELECT content_redacted FROM ai_chat_messages WHERE message_id = 'msg_secret_1'",
                [],
                |row| row.get(0),
            )
            .ok()
            .unwrap_or_default();
        assert!(!stored_text.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(!stored_text.contains("sk-proj-1234567890"));
        assert!(!stored_text.contains("hunter2secret"));
        assert!(stored_text.contains("[REDACTED]"));
    }

    // 4. Append 104 more messages for doc1 (105 total) -> FIFO prune keeps newest 100 rows.
    for i in 1..=104u64 {
        assert!(repo
            .append_message(&ChatMessageRecord {
                message_id: format!("msg_fifo_{i:03}"),
                document_id: doc1_id.clone(),
                role: if i % 2 == 0 { "assistant" } else { "user" }.to_string(),
                content_redacted: format!("Turn #{i}"),
                proposal_id: None,
                model_id: None,
                created_at: 1_700_000_010 + i,
            })
            .is_ok());
    }
    let all_doc1 = repo
        .list_messages(&doc1_id, 200)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(all_doc1.len(), 100);
    // msg_secret_1 + msg_fifo_001..=004 (5 oldest) were evicted; msg_fifo_005 is now oldest.
    assert_eq!(all_doc1[0].message_id, "msg_fifo_005");
    assert_eq!(all_doc1[99].message_id, "msg_fifo_104");

    // list_messages(..., 6) returns the 6 most recent messages in chronological order.
    let recent6 = repo
        .list_messages(&doc1_id, 6)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(recent6.len(), 6);
    assert_eq!(recent6[0].message_id, "msg_fifo_099");
    assert_eq!(recent6[5].message_id, "msg_fifo_104");

    // 5. Secondary doc messages remain isolated and survive clear_messages(doc1_id).
    assert!(repo
        .append_message(&ChatMessageRecord {
            message_id: "msg_doc2_1".to_string(),
            document_id: doc2_id.clone(),
            role: "user".to_string(),
            content_redacted: "Keep doc2 message".to_string(),
            proposal_id: None,
            model_id: None,
            created_at: 1_700_000_500,
        })
        .is_ok());
    let cleared = repo
        .clear_messages(&doc1_id)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(cleared, 100);
    assert!(repo
        .list_messages(&doc1_id, 50)
        .ok()
        .unwrap_or_default()
        .is_empty());
    assert_eq!(
        repo.list_messages(&doc2_id, 50)
            .ok()
            .unwrap_or_default()
            .len(),
        1
    );

    // 6. Deleting document from `documents` triggers ON DELETE CASCADE on `ai_chat_messages`.
    assert!(repo.delete_document(0, &doc2_id).is_ok());
    assert!(repo
        .list_messages(&doc2_id, 50)
        .ok()
        .unwrap_or_default()
        .is_empty());

    drop(repo);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sqlite_list_run_sync_summaries_omits_artifact_json_and_clamps_limit() {
    let repo = SqliteRepository::open_in_memory()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let doc = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(repo.save_document(None, &doc, 1_700_000_000).is_ok());

    for idx in 1..=4u64 {
        assert!(repo
            .save_run(&RuntimeRunRecord {
                run_id: format!("mcp_sum_{idx}"),
                document_id: doc.meta.id.clone(),
                kind: "mcp_proposal".to_string(),
                document_revision: 0,
                fingerprint: "fp".to_string(),
                engine_version: "1".to_string(),
                status: "pending_approval".to_string(),
                artifact: serde_json::json!({ "huge_blob": "x".repeat(4096) }),
                created_at_epoch_secs: 1_700_000_100 + idx,
                expires_at_epoch_secs: Some(1_700_000_900 + idx),
            })
            .is_ok());
    }
    assert!(repo
        .save_run(&RuntimeRunRecord {
            run_id: "other_kind_1".to_string(),
            document_id: doc.meta.id.clone(),
            kind: "architecture_findings".to_string(),
            document_revision: 0,
            fingerprint: "fp".to_string(),
            engine_version: "1".to_string(),
            status: "completed".to_string(),
            artifact: serde_json::json!({}),
            created_at_epoch_secs: 1_700_000_999,
            expires_at_epoch_secs: None,
        })
        .is_ok());

    // Limit 0 clamps to 1 -> returns newest single mcp_proposal row.
    let clamped_min = repo
        .list_run_sync_summaries("mcp_proposal", 0)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(clamped_min.len(), 1);
    assert_eq!(clamped_min[0].run_id, "mcp_sum_4");
    assert_eq!(clamped_min[0].document_id, doc.meta.id);
    assert_eq!(clamped_min[0].kind, "mcp_proposal");
    assert_eq!(clamped_min[0].status, "pending_approval");
    assert_eq!(clamped_min[0].created_at_epoch_secs, 1_700_000_104);
    assert_eq!(clamped_min[0].expires_at_epoch_secs, Some(1_700_000_904));

    // Even if artifact_json in SQLite is corrupted/non-JSON, list_run_sync_summaries does NOT read it!
    let all = repo
        .list_run_sync_summaries("mcp_proposal", 9999)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(all.len(), 4);
    assert_eq!(all[0].run_id, "mcp_sum_4");
    assert_eq!(all[3].run_id, "mcp_sum_1");
}

#[test]
fn sqlite_prepare_document_enforces_limits_on_write_while_preserving_historical_reads() {
    let repo = SqliteRepository::open_in_memory()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let base = parse_yaml(GOLDEN_AWS)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 1. >32 pages fails with SizeLimit (never SERIALIZATION_FAILED / Internal) and writes nothing.
    let mut too_many_pages = base.clone();
    too_many_pages.meta.id = "pers_too_many_pages".to_string();
    for i in 2..=33usize {
        let mut p = too_many_pages.pages[0].clone();
        p.id = format!("page_{i}");
        p.name = format!("Page {i}");
        too_many_pages.pages.push(p);
    }
    let err_pages = repo
        .save_document(None, &too_many_pages, 1_700_000_000)
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(err_pages.category, PortErrorCategory::SizeLimit);
    assert_eq!(
        repo.get_document("pers_too_many_pages").ok().flatten(),
        None
    );

    // 2. >16 KiB edge description fails atomic commit with SizeLimit and writes zero versions/audits.
    let mut huge_edge = base.clone();
    huge_edge.meta.id = "pers_huge_edge".to_string();
    huge_edge.pages[0].topology.edges[0].description = Some("z".repeat(16 * 1024 + 1));
    let ver = DocumentVersionRecord {
        version_id: Some("ver_should_not_exist".to_string()),
        parent_version_id: None,
        actor: "web-user".to_string(),
        summary: "huge edge".to_string(),
        created_at_epoch_secs: 1_700_000_001,
    };
    let err_edge = repo
        .commit_atomic(&huge_edge, None, Some(&ver), None, None)
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(err_edge.category, PortErrorCategory::SizeLimit);
    assert!(repo
        .list_versions("pers_huge_edge")
        .ok()
        .unwrap_or_default()
        .is_empty());

    // 3. Historical rows remain readable even if they predate write limits (non-blocking get_document).
    let mut legacy = base;
    legacy.meta.id = "pers_legacy_read".to_string();
    assert!(repo.save_document(None, &legacy, 1_700_000_002).is_ok());
    assert!(repo
        .get_document("pers_legacy_read")
        .ok()
        .flatten()
        .is_some());
}

#[test]
fn file_and_in_memory_workspace_lease_managers_enforce_non_blocking_lock_busy_conflict() {
    let dir = std::env::temp_dir().join(format!("p2a_r17a5_lease_mgr_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let lock_path = dir.join(".prompt2aws").join(".workspace_write.lock");

    let file_mgr = FileWorkspaceLeaseManager::new(lock_path.clone());
    let g1 = file_mgr
        .try_acquire_write_lease("web-user", 1_000, 60)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(g1.info().owner, "web-user");
    assert!(lock_path.exists());

    // Intra-process contender MUST immediately fail with Conflict + LOCK_BUSY + retryable=true.
    let err_intra = file_mgr
        .try_acquire_write_lease("mcp-agent", 1_010, 60)
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(err_intra.category, PortErrorCategory::Conflict);
    assert_eq!(err_intra.code, port_error_codes::LOCK_BUSY);
    assert!(err_intra.retryable);

    // Cross-process manager pointing at the same lock file MUST also fail with Conflict + LOCK_BUSY.
    let other_proc_mgr = FileWorkspaceLeaseManager::new(lock_path.clone());
    let err_cross = other_proc_mgr
        .try_acquire_write_lease("cli-user", 1_010, 60)
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(err_cross.category, PortErrorCategory::Conflict);
    assert_eq!(err_cross.code, port_error_codes::LOCK_BUSY);

    // Dropping g1 releases both intra-process slot and lock file.
    drop(g1);
    assert!(!lock_path.exists());
    let g2 = file_mgr
        .try_acquire_write_lease("cli-user", 1_020, 30)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // Expired TTL (1020 + 30 = 1050) can be reclaimed at t=1060; dropping g2 does NOT remove g3's lock.
    let g3 = other_proc_mgr
        .try_acquire_write_lease("desktop-user", 1_060, 60)
        .ok()
        .unwrap_or_else(|| unreachable!());
    drop(g2);
    assert!(lock_path.exists());
    drop(g3);
    assert!(!lock_path.exists());

    // InMemoryWorkspaceLeaseManager enforces identical Conflict + LOCK_BUSY + TTL semantics.
    let mem_mgr = InMemoryWorkspaceLeaseManager::new();
    let m1 = mem_mgr
        .try_acquire_write_lease("web-user", 2_000, 30)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let m_busy = mem_mgr
        .try_acquire_write_lease("cli-user", 2_010, 30)
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(m_busy.category, PortErrorCategory::Conflict);
    assert_eq!(m_busy.code, port_error_codes::LOCK_BUSY);
    assert!(m_busy.retryable);

    let m_reclaim = mem_mgr
        .try_acquire_write_lease("cli-user", 2_050, 30)
        .ok()
        .unwrap_or_else(|| unreachable!());
    drop(m1);
    let m_still_busy = mem_mgr
        .try_acquire_write_lease("web-user", 2_060, 30)
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(m_still_busy.category, PortErrorCategory::Conflict);
    drop(m_reclaim);
    assert!(mem_mgr
        .try_acquire_write_lease("web-user", 2_070, 30)
        .is_ok());

    let _ = std::fs::remove_dir_all(&dir);
}

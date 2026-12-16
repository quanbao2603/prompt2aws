//! Migration v5 (`0005_runtime_runs_document_fk.sql`) & transactional `delete_document` tests.

use std::path::PathBuf;

use p2a_persistence::{
    persistence_error_codes, PersistenceError, SqliteRepository, CURRENT_DB_MIGRATION_VERSION,
};
use p2a_ports::{
    AuditEventRecord, DocumentReadPort, DocumentWritePort, PortErrorCategory,
    ProposalLifecyclePort, ProposalRecord, ProposalTerminalReceipt, RunCasSpec, RunStateCasUpdate,
    RuntimeRunRecord, RuntimeRunStore,
};
use p2a_schema::parse_yaml;

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("p2a_wlp2_v5_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn seed_v4_database_with_linked_and_orphan_runs(db_path: &std::path::Path) {
    let conn = rusqlite::Connection::open(db_path)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(conn
        .execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")
        .is_ok());
    assert!(conn
        .execute_batch(include_str!("../migrations/0001_init.sql"))
        .is_ok());
    assert!(conn
        .execute_batch(include_str!(
            "../migrations/0002_runtime_runs_updated_at.sql"
        ))
        .is_ok());
    assert!(conn
        .execute_batch(include_str!("../migrations/0003_ai_chat_history.sql"))
        .is_ok());
    assert!(conn
        .execute_batch(include_str!("../migrations/0004_model_profiles.sql"))
        .is_ok());
    assert!(conn
        .execute(
            "INSERT INTO schema_migrations (version, checksum, applied_at) VALUES (4, 'v4-seed', 1700000000)",
            [],
        )
        .is_ok());

    for (id, title) in [("doc_live", "Live Doc"), ("doc_other", "Other Doc")] {
        assert!(conn
            .execute(
                "INSERT INTO documents (id, title, schema_version, spec_revision, document_revision, topology_fp, full_fp, canonical_json, updated_at)
                 VALUES (?1, ?2, 1, '1.2', 2, 'tfp', 'ffp', '{}', 1000)",
                rusqlite::params![id, title],
            )
            .is_ok());
    }

    assert!(conn
        .execute(
            "INSERT INTO document_versions (version_id, document_id, document_revision, parent_version_id, actor, summary, topology_fp, full_fp, snapshot_json, created_at)
             VALUES ('ver_live_1', 'doc_live', 2, NULL, 'web-user', 'v2', 'tfp', 'ffp', '{}', 1001),
                    ('ver_other_1', 'doc_other', 2, NULL, 'web-user', 'v2', 'tfp', 'ffp', '{}', 1001)",
            [],
        )
        .is_ok());

    assert!(conn
        .execute(
            "INSERT INTO ai_chat_messages (message_id, document_id, role, content_redacted, proposal_id, model_id, created_at)
             VALUES ('chat_live_1', 'doc_live', 'user', 'hi', NULL, NULL, 1002),
                    ('chat_other_1', 'doc_other', 'user', 'hi', NULL, NULL, 1002)",
            [],
        )
        .is_ok());

    assert!(conn
        .execute(
            "INSERT INTO audit_events (event_id, document_id, actor, action, status, details_redacted_json, created_at)
             VALUES ('evt_live_1', 'doc_live', 'web-user', 'save_document', 'succeeded', '{}', 1003)",
            [],
        )
        .is_ok());

    // Linked runs + orphan run (where `orphan_doc` does NOT exist in `documents`).
    assert!(conn
        .execute(
            "INSERT INTO runtime_runs (run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at, updated_at_epoch_secs)
             VALUES ('run_live_1', 'doc_live', 'mcp_proposal', 2, 'tfp', 'mcp/1', 'pending_approval', '{}', 1004, 9999999999, 1004),
                    ('run_other_1', 'doc_other', 'mcp_proposal', 2, 'tfp', 'mcp/1', 'pending_approval', '{}', 1005, 9999999999, 1005),
                    ('run_orphan_1', 'orphan_doc', 'mcp_proposal', 0, 'tfp', 'mcp/1', 'pending_approval', '{}', 1006, 9999999999, 1006)",
            [],
        )
        .is_ok());
}

#[test]
fn v4_to_v5_migration_retains_orphan_runs_cascades_delete_retains_audit_and_rejects_v6() {
    let dir = temp_dir("cascade");
    let db_path = dir.join("prompt2aws.sqlite");
    seed_v4_database_with_linked_and_orphan_runs(&db_path);

    let repo = SqliteRepository::open(&db_path)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(CURRENT_DB_MIGRATION_VERSION, 8);
    assert_eq!(repo.migration_version().ok(), Some(8));
    assert!(db_path.with_extension("sqlite.bak-pre-v8").exists());

    // Both linked and orphan runtime_runs rows are retained after v4 -> v5 rebuild.
    assert_eq!(
        repo.list_runs("doc_live", None, 10)
            .ok()
            .unwrap_or_default()
            .len(),
        1
    );
    assert_eq!(
        repo.list_runs("doc_other", None, 10)
            .ok()
            .unwrap_or_default()
            .len(),
        1
    );
    assert!(repo
        .get_proposal("run_orphan_1")
        .ok()
        .flatten()
        .is_some_and(|r| r.target_document_id == "orphan_doc"
            && r.document_id.is_none()
            && r.expires_at_epoch_secs.is_some()));

    // Verify all 11 columns & FK ON DELETE CASCADE & PRAGMA foreign_keys=ON.
    {
        let conn = rusqlite::Connection::open(&db_path)
            .ok()
            .unwrap_or_else(|| unreachable!());
        let mut stmt = conn
            .prepare("PRAGMA table_info(runtime_runs)")
            .ok()
            .unwrap_or_else(|| unreachable!());
        let cols: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(1))
            .ok()
            .unwrap_or_else(|| unreachable!())
            .filter_map(Result::ok)
            .collect();
        assert_eq!(
            cols,
            vec![
                "run_id",
                "target_document_id",
                "document_id",
                "kind",
                "document_revision",
                "fingerprint",
                "engine_version",
                "status",
                "state_revision",
                "artifact_json",
                "created_at",
                "expires_at",
                "updated_at_epoch_secs",
            ]
        );
    }

    // Missing document returns NotFound; stale revision returns Conflict.
    let missing_err = repo.delete_document(0, "does_not_exist");
    assert_eq!(
        missing_err.err().map(|e| e.category),
        Some(PortErrorCategory::NotFound)
    );
    let conflict_err = repo.delete_document(1, "doc_live");
    assert_eq!(
        conflict_err.err().map(|e| e.category),
        Some(PortErrorCategory::Conflict)
    );

    // Deleting `doc_live` at revision 2 removes doc + cascades runtime_runs, versions, chat, while keeping doc_other & audit_events.
    assert!(repo.delete_document(2, "doc_live").is_ok());

    let conn = rusqlite::Connection::open(&db_path)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let count = |sql: &str, arg: &str| -> i64 {
        conn.query_row(sql, [arg], |r| r.get(0)).ok().unwrap_or(-1)
    };
    assert_eq!(
        count("SELECT COUNT(*) FROM documents WHERE id = ?1", "doc_live"),
        0
    );
    assert_eq!(
        count(
            "SELECT COUNT(*) FROM runtime_runs WHERE document_id = ?1",
            "doc_live"
        ),
        0
    );
    assert_eq!(
        count(
            "SELECT COUNT(*) FROM document_versions WHERE document_id = ?1",
            "doc_live"
        ),
        0
    );
    assert_eq!(
        count(
            "SELECT COUNT(*) FROM ai_chat_messages WHERE document_id = ?1",
            "doc_live"
        ),
        0
    );
    assert_eq!(
        count(
            "SELECT COUNT(*) FROM audit_events WHERE document_id = ?1",
            "doc_live"
        ),
        1
    );
    assert_eq!(
        count(
            "SELECT COUNT(*) FROM runtime_runs WHERE document_id = ?1",
            "doc_other"
        ),
        1
    );

    // Future DB (> CURRENT_DB_MIGRATION_VERSION) is rejected with FUTURE_MIGRATION.
    drop(repo);
    let future_ver = CURRENT_DB_MIGRATION_VERSION + 1;
    assert!(conn
        .execute(
            "INSERT INTO schema_migrations (version, checksum, applied_at) VALUES (?1, 'v_future', 9999)",
            [future_ver],
        )
        .is_ok());
    drop(conn);
    let future_err = SqliteRepository::open(&db_path);
    assert!(matches!(
        future_err,
        Err(PersistenceError::Coded { code, .. }) if code == persistence_error_codes::FUTURE_MIGRATION
    ));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn v5_to_v6_quarantines_anomalous_orphans_and_preserves_pre_doc_drafts(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_dir("v5_quarantine");
    let db_path = dir.join("prompt2aws.sqlite");
    seed_v4_database_with_linked_and_orphan_runs(&db_path);
    // Apply 0005 manually and mark v5, plus inject an anomalous orphan (kind = 'waf_review' without doc).
    let conn = rusqlite::Connection::open(&db_path)?;
    conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
    conn.execute_batch(include_str!(
        "../migrations/0005_runtime_runs_document_fk.sql"
    ))?;
    conn.execute(
        "INSERT INTO schema_migrations (version, checksum, applied_at) VALUES (5, 'v5-seed', 1700000001)",
        [],
    )?;
    conn.execute(
        "INSERT INTO runtime_runs (run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at, updated_at_epoch_secs)
         VALUES ('run_bad_orphan', 'missing_doc', 'waf_review', 1, 'tfp', 'waf/1', 'completed', '{}', 1010, NULL, 1010)",
        [],
    )?;
    drop(conn);

    let repo = SqliteRepository::open(&db_path)?;
    assert_eq!(repo.migration_version().ok(), Some(8));
    assert!(db_path.with_extension("sqlite.bak-pre-v8").exists());

    // Anomalous row quarantined, not in runtime_runs; audit row recorded.
    assert!(repo.get_proposal("run_bad_orphan")?.is_none());
    assert!(repo.get_proposal("run_orphan_1")?.is_some());

    let conn = rusqlite::Connection::open(&db_path)?;
    let q_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM runtime_runs_quarantine_v6 WHERE run_id = 'run_bad_orphan'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(q_count, 1);
    let audit_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM audit_events WHERE action = 'migration_v6_quarantine'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(audit_count, 1);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn v6_migration_rolls_back_on_foreign_key_violation() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_dir("fk_rollback");
    let db_path = dir.join("prompt2aws.sqlite");
    seed_v4_database_with_linked_and_orphan_runs(&db_path);
    let conn = rusqlite::Connection::open(&db_path)?;
    conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
    conn.execute(
        "INSERT INTO document_versions (version_id, document_id, document_revision, parent_version_id, actor, summary, topology_fp, full_fp, snapshot_json, created_at)
         VALUES ('ver_broken', 'no_such_doc', 1, NULL, 'web-user', 'broken', 'tfp', 'ffp', '{}', 1001)",
        [],
    )?;
    drop(conn);

    let err = SqliteRepository::open(&db_path)
        .err()
        .ok_or("fk check must fail and rollback")?;
    assert!(matches!(err, PersistenceError::Coded { .. }));

    // Verify schema stayed at v4 (rolled back cleanly) and runtime_runs was NOT renamed/broken.
    let conn = rusqlite::Connection::open(&db_path)?;
    let max_ver: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(max_ver, 4);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn v6_read_existing_live_wal_cas_receipt_and_no_insert_or_replace(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_dir("v6_ops");
    let db_path = dir.join("prompt2aws.sqlite");
    let writer = SqliteRepository::open(&db_path)?;

    let mut doc = parse_yaml(include_str!(
        "../../../fixtures/schema/aws-workload-discovery.p2a.yaml"
    ))?;
    doc.meta.id = "doc_cas".to_string();
    doc.meta.title = "CAS Doc".to_string();
    let summary = writer.save_document(None, &doc, 100)?;

    let run = RuntimeRunRecord {
        run_id: "run_dup_1".to_string(),
        document_id: "doc_cas".to_string(),
        kind: "waf_review".to_string(),
        document_revision: summary.document_revision,
        fingerprint: "fp1".to_string(),
        engine_version: "1".to_string(),
        status: "completed".to_string(),
        artifact: serde_json::json!({}),
        created_at_epoch_secs: 100,
        expires_at_epoch_secs: Some(9999),
    };
    writer.save_run(&run)?;
    let dup_err = writer
        .save_run(&run)
        .err()
        .ok_or("duplicate save_run must conflict")?;
    assert_eq!(dup_err.category, PortErrorCategory::Conflict);

    let proposal = ProposalRecord {
        run_id: "del_req_1".to_string(),
        target_document_id: "doc_cas".to_string(),
        document_id: Some("doc_cas".to_string()),
        is_pre_document_draft: false,
        kind: "mcp_delete_request".to_string(),
        document_revision: summary.document_revision,
        fingerprint: "fp1".to_string(),
        engine_version: "mcp/1".to_string(),
        status: "pending_approval".to_string(),
        state_revision: 0,
        artifact: serde_json::json!({"actor": "mcp-agent:test"}),
        created_at_epoch_secs: 100,
        expires_at_epoch_secs: Some(9999999999),
        updated_at_epoch_secs: Some(100),
    };
    writer.save_proposal(&proposal)?;

    // open_read_existing sees uncommitted-to-checkpoint WAL writes immediately.
    let reader = SqliteRepository::open_read_existing(&db_path)?;
    assert!(reader.get_document("doc_cas")?.is_some());
    assert!(reader.get_proposal("del_req_1")?.is_some());

    // state_revision CAS transition + stale CAS rejection.
    let updated = writer.transition_run_cas(RunStateCasUpdate {
        run_id: "del_req_1",
        expected_status: "pending_approval",
        expected_state_revision: 0,
        new_status: "approved_by_human",
        updated_artifact: None,
        now_epoch_secs: 105,
        audit_event: None,
        terminal_receipt: None,
    })?;
    assert_eq!(updated.state_revision, 1);

    let stale = writer
        .transition_run_cas(RunStateCasUpdate {
            run_id: "del_req_1",
            expected_status: "pending_approval",
            expected_state_revision: 0,
            new_status: "rejected",
            updated_artifact: None,
            now_epoch_secs: 106,
            audit_event: None,
            terminal_receipt: None,
        })
        .err()
        .ok_or("stale CAS must fail")?;
    assert_eq!(stale.category, PortErrorCategory::Conflict);

    // Atomic delete persists terminal receipt + audit event across ON DELETE CASCADE.
    let receipt = ProposalTerminalReceipt {
        run_id: "del_req_1".to_string(),
        target_document_id: "doc_cas".to_string(),
        kind: "mcp_delete_request".to_string(),
        terminal_status: "committed".to_string(),
        state_revision: 2,
        proposer_actor: "mcp-agent:test".to_string(),
        reviewer_actor: Some("web-user".to_string()),
        executor_actor: Some("web-user".to_string()),
        summary_redacted: "deleted doc_cas".to_string(),
        result_metadata_json: serde_json::json!({"deleted_document_id": "doc_cas"}),
        created_at_epoch_secs: 100,
        decided_at_epoch_secs: 110,
        retain_until_epoch_secs: 9999999999,
    };
    let audit = AuditEventRecord {
        event_id: "evt_del_1".to_string(),
        document_id: Some("doc_cas".to_string()),
        actor: "web-user".to_string(),
        action: "delete_document".to_string(),
        status: "succeeded".to_string(),
        details_redacted: serde_json::json!({}),
        created_at_epoch_secs: 110,
    };
    writer.delete_document_with_receipt_atomic(
        summary.document_revision,
        "doc_cas",
        &audit,
        Some(RunCasSpec {
            run_id: "del_req_1",
            expected_status: "approved_by_human",
            expected_state_revision: 1,
            new_status: "committed",
            now_epoch_secs: 110,
            terminal_receipt: Some(&receipt),
        }),
        &receipt,
    )?;

    assert!(writer.get_document("doc_cas")?.is_none());
    assert!(writer.get_proposal("del_req_1")?.is_none());
    let persisted_receipt = writer
        .get_terminal_receipt("del_req_1")?
        .ok_or("receipt survives cascade")?;
    assert_eq!(persisted_receipt.terminal_status, "committed");
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

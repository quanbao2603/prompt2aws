//! Gate 2 Challenger probes for DB v6 migration, quarantine, FK preservation,
//! `state_revision` CAS concurrency races, and terminal delete receipt survival.

use std::path::PathBuf;
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use p2a_persistence::{
    persistence_error_codes, PersistenceError, SqliteRepository, CURRENT_DB_MIGRATION_VERSION,
};
use p2a_ports::{
    AuditEventRecord, DocumentRepository, PortErrorCategory, ProposalRecord,
    ProposalTerminalReceipt, RunCasSpec, RunStateCasUpdate, RuntimeRunRecord, RuntimeRunRepository,
    VersionRepository,
};
use p2a_schema::parse_yaml;

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "p2a_challenger_v6_{label}_{}_{nanos}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

#[test]
fn challenger_v4_to_v6_migrates_valid_orphans_quarantines_corrupt_without_secret_leak() {
    let dir = temp_dir("v4_quarantine");
    let db_path = dir.join("prompt2aws.sqlite");

    let conn = rusqlite::Connection::open(&db_path)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert!(conn
        .execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = OFF;")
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

    assert!(conn
        .execute(
            "INSERT INTO documents (id, title, schema_version, spec_revision, document_revision, topology_fp, full_fp, canonical_json, updated_at)
             VALUES ('doc_live', 'Live', 1, '1.2', 0, 'tfp', 'ffp', '{}', 1000)",
            [],
        )
        .is_ok());

    let secret_sentinel = "sk-proj-challengerSecretSentinel1234567890";
    // 1. Valid linked row
    // 2. Valid orphan mcp_proposal with expires_at = NULL (must coalesce to created_at + 900)
    // 3. Valid orphan long_spec_preview with expires_at set
    // 4. Corrupt orphan waf_review (non-draft kind) with secret in artifact_json
    // 5. Corrupt orphan mcp_delete_request (non-draft kind)
    // 6. Corrupt orphan mcp_proposal with whitespace document_id
    // 7. Corrupt orphan mcp_proposal with invalid artifact_json ('x')
    // 8. Corrupt linked row with negative document_revision (-1)
    let inserts = [
        "INSERT INTO runtime_runs (run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at, updated_at_epoch_secs)
         VALUES ('run_linked_ok', 'doc_live', 'mcp_proposal', 0, 'tfp', 'mcp/1', 'pending_approval', '{\"a\":1}', 1000, 9999999999, 1000)",
        "INSERT INTO runtime_runs (run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at, updated_at_epoch_secs)
         VALUES ('run_orphan_null_exp', 'draft_doc_1', 'mcp_proposal', 0, 'tfp', 'mcp/1', 'pending_approval', '{}', 2000, NULL, NULL)",
        "INSERT INTO runtime_runs (run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at, updated_at_epoch_secs)
         VALUES ('run_orphan_longspec', 'draft_doc_2', 'long_spec_preview', 0, 'tfp', 'ls/1', 'pending_approval', '{}', 2001, 5000, NULL)",
        &format!(
            "INSERT INTO runtime_runs (run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at, updated_at_epoch_secs)
             VALUES ('run_bad_waf', 'missing_doc', 'waf_review', 0, 'tfp', 'waf/1', 'completed', '{{\"secret\":\"{secret_sentinel}\"}}', 2002, NULL, 2002)"
        ),
        "INSERT INTO runtime_runs (run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at, updated_at_epoch_secs)
         VALUES ('run_bad_del', 'missing_doc', 'mcp_delete_request', 0, 'tfp', 'del/1', 'pending_approval', '{}', 2003, 9999, NULL)",
        "INSERT INTO runtime_runs (run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at, updated_at_epoch_secs)
         VALUES ('run_bad_ws_doc', '   ', 'mcp_proposal', 0, 'tfp', 'mcp/1', 'pending_approval', '{}', 2004, 9999, NULL)",
        "INSERT INTO runtime_runs (run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at, updated_at_epoch_secs)
         VALUES ('run_bad_art', 'draft_doc_3', 'mcp_proposal', 0, 'tfp', 'mcp/1', 'pending_approval', 'x', 2005, 9999, NULL)",
        "INSERT INTO runtime_runs (run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at, updated_at_epoch_secs)
         VALUES ('run_bad_linked_rev', 'doc_live', 'mcp_proposal', -1, 'tfp', 'mcp/1', 'pending_approval', '{}', 2006, 9999, NULL)",
    ];
    for sql in inserts {
        assert!(conn.execute(sql, []).is_ok(), "seed insert failed: {sql}");
    }
    drop(conn);

    let repo = SqliteRepository::open(&db_path)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(repo.migration_version().ok(), Some(7));
    assert!(db_path.with_extension("sqlite.bak-pre-v7").is_file());

    // Valid linked + 2 valid orphans migrated accurately
    let linked = repo
        .get_proposal("run_linked_ok")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(linked.document_id.as_deref(), Some("doc_live"));
    assert_eq!(linked.target_document_id, "doc_live");
    assert!(!linked.is_pre_document_draft);
    assert_eq!(linked.state_revision, 0);

    let draft1 = repo
        .get_proposal("run_orphan_null_exp")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(draft1.document_id, None);
    assert_eq!(draft1.target_document_id, "draft_doc_1");
    assert!(draft1.is_pre_document_draft);
    assert_eq!(draft1.expires_at_epoch_secs, Some(2900));

    let draft2 = repo
        .get_proposal("run_orphan_longspec")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(draft2.document_id, None);
    assert!(draft2.is_pre_document_draft);
    assert_eq!(draft2.expires_at_epoch_secs, Some(5000));

    // All 5 corrupt rows quarantined + audited, NEVER silently dropped, and secret_sentinel NOT in raw_row_json/audit
    let check_conn = rusqlite::Connection::open(&db_path)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let q_count: i64 = check_conn
        .query_row("SELECT COUNT(*) FROM runtime_runs_quarantine_v6", [], |r| {
            r.get(0)
        })
        .ok()
        .unwrap_or(-1);
    assert_eq!(q_count, 5);

    let audit_count: i64 = check_conn
        .query_row(
            "SELECT COUNT(*) FROM audit_events WHERE action = 'migration_v6_quarantine' AND status = 'warning'",
            [],
            |r| r.get(0),
        )
        .ok()
        .unwrap_or(-1);
    assert_eq!(audit_count, 5);

    let secret_leaked_in_quarantine: i64 = check_conn
        .query_row(
            "SELECT COUNT(*) FROM runtime_runs_quarantine_v6 WHERE raw_row_json LIKE ?1",
            [format!("%{secret_sentinel}%")],
            |r| r.get(0),
        )
        .ok()
        .unwrap_or(-1);
    assert_eq!(secret_leaked_in_quarantine, 0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn challenger_read_existing_missing_v5_and_future_v7_rejection() {
    let dir = temp_dir("read_existing_bounds");
    let missing_dir = dir.join("does_not_exist");
    let missing_db = missing_dir.join("prompt2aws.sqlite");

    // 1. Missing DB -> NOT_FOUND and ZERO directories/files created
    let err_missing = SqliteRepository::open_read_existing(&missing_db)
        .err()
        .unwrap_or_else(|| unreachable!());
    assert!(
        matches!(err_missing, PersistenceError::Coded { code, .. } if code == persistence_error_codes::NOT_FOUND)
    );
    assert!(!missing_dir.exists());

    // 2. v5 DB -> MIGRATION_REQUIRED and no backup/mutation
    let v5_db = dir.join("v5.sqlite");
    {
        let conn = rusqlite::Connection::open(&v5_db)
            .ok()
            .unwrap_or_else(|| unreachable!());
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
            .execute_batch(include_str!(
                "../migrations/0005_runtime_runs_document_fk.sql"
            ))
            .is_ok());
        assert!(conn
            .execute(
                "INSERT INTO schema_migrations (version, checksum, applied_at) VALUES (5, 'v5', 100)",
                [],
            )
            .is_ok());
    }
    let err_v5 = SqliteRepository::open_read_existing(&v5_db)
        .err()
        .unwrap_or_else(|| unreachable!());
    assert!(
        matches!(err_v5, PersistenceError::Coded { code, .. } if code == persistence_error_codes::MIGRATION_REQUIRED)
    );
    assert!(!v5_db
        .with_extension(format!("sqlite.bak-pre-v{CURRENT_DB_MIGRATION_VERSION}"))
        .exists());
    assert_eq!(
        SqliteRepository::probe_schema_version_read_only(&v5_db).ok(),
        Some(5)
    );

    // 3. Future DB (> CURRENT_DB_MIGRATION_VERSION) -> both open_read_existing and open reject with FUTURE_MIGRATION
    let v7_db = dir.join("v_future.sqlite");
    let repo = SqliteRepository::open(&v7_db)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(
        repo.migration_version().ok(),
        Some(CURRENT_DB_MIGRATION_VERSION)
    );
    drop(repo);
    let future_ver = CURRENT_DB_MIGRATION_VERSION + 1;
    SqliteRepository::seed_sql_batch_for_test(
        &v7_db,
        &format!(
            "INSERT INTO schema_migrations (version, checksum, applied_at) VALUES ({future_ver}, 'v_future', 999);"
        ),
    )
    .ok()
    .unwrap_or_else(|| unreachable!());

    let ro_future = SqliteRepository::open_read_existing(&v7_db)
        .err()
        .unwrap_or_else(|| unreachable!());
    assert!(
        matches!(ro_future, PersistenceError::Coded { code, .. } if code == persistence_error_codes::FUTURE_MIGRATION)
    );
    let rw_future = SqliteRepository::open(&v7_db)
        .err()
        .unwrap_or_else(|| unreachable!());
    assert!(
        matches!(rw_future, PersistenceError::Coded { code, .. } if code == persistence_error_codes::FUTURE_MIGRATION)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn challenger_pragma_foreign_keys_stays_on_after_failed_rolled_back_writes() {
    let dir = temp_dir("fk_persists");
    let db_path = dir.join("prompt2aws.sqlite");
    let repo = SqliteRepository::open(&db_path)
        .ok()
        .unwrap_or_else(|| unreachable!());

    let mut doc = parse_yaml(include_str!(
        "../../../fixtures/schema/aws-workload-discovery.p2a.yaml"
    ))
    .ok()
    .unwrap_or_else(|| unreachable!());
    doc.meta.id = "doc_fk".to_string();
    let sum = repo
        .save_document(None, &doc, 100)
        .ok()
        .unwrap_or_else(|| unreachable!());

    // 1. Failed save_proposal targeting nonexistent document (FK violation)
    let fk_fail = repo.save_proposal(&ProposalRecord {
        run_id: "bad_fk_prop".to_string(),
        target_document_id: "no_such_doc".to_string(),
        document_id: Some("no_such_doc".to_string()),
        is_pre_document_draft: false,
        kind: "mcp_proposal".to_string(),
        document_revision: 0,
        fingerprint: "fp".to_string(),
        engine_version: "1".to_string(),
        status: "pending_approval".to_string(),
        state_revision: 0,
        artifact: serde_json::json!({}),
        created_at_epoch_secs: 100,
        expires_at_epoch_secs: Some(9999),
        updated_at_epoch_secs: None,
    });
    assert!(fk_fail.is_err());

    // 2. Failed commit_document_change_with_cas_v6 (stale expected_rev -> rollback)
    let mut doc_v1 = doc.clone();
    doc_v1.document_revision = 2;
    let cas_fail = repo.commit_document_change_with_cas_v6(&doc_v1, Some(99), None, None, None);
    assert_eq!(
        cas_fail.err().map(|e| e.category),
        Some(PortErrorCategory::Conflict)
    );

    // 3. Failed transition_run_cas (missing run -> rollback)
    let tr_fail = repo.transition_run_cas(RunStateCasUpdate {
        run_id: "missing_run",
        expected_status: "pending_approval",
        expected_state_revision: 0,
        new_status: "rejected",
        updated_artifact: None,
        now_epoch_secs: 101,
        audit_event: None,
        terminal_receipt: None,
    });
    assert_eq!(
        tr_fail.err().map(|e| e.category),
        Some(PortErrorCategory::NotFound)
    );

    // 4. FK enforcement MUST still be active after all rolled-back writes!
    // Inserting a non-draft `waf_review` run for a missing document must still fail FK/CHECK!
    let orphan_waf_err = repo.save_run(&RuntimeRunRecord {
        run_id: "orphan_waf_after_rollback".to_string(),
        document_id: "still_missing_doc".to_string(),
        kind: "waf_review".to_string(),
        document_revision: 0,
        fingerprint: "fp".to_string(),
        engine_version: "1".to_string(),
        status: "completed".to_string(),
        artifact: serde_json::json!({}),
        created_at_epoch_secs: 102,
        expires_at_epoch_secs: None,
    });
    assert!(
        orphan_waf_err.is_err(),
        "FK/CHECK must reject non-draft orphan after rolled-back writes"
    );

    // Verify valid document at rev 0 is still intact
    assert_eq!(
        repo.get_document("doc_fk")
            .ok()
            .flatten()
            .map(|d| d.document_revision),
        Some(sum.document_revision)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn challenger_state_revision_cas_concurrent_race_and_delete_receipt_survival() {
    let dir = temp_dir("cas_race_receipt");
    let db_path = dir.join("prompt2aws.sqlite");
    let repo = Arc::new(
        SqliteRepository::open(&db_path)
            .ok()
            .unwrap_or_else(|| unreachable!()),
    );

    let mut doc = parse_yaml(include_str!(
        "../../../fixtures/schema/aws-workload-discovery.p2a.yaml"
    ))
    .ok()
    .unwrap_or_else(|| unreachable!());
    doc.meta.id = "doc_race".to_string();
    let _ = repo
        .save_document(None, &doc, 100)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let _ = repo.create_version(&doc, None, "cli-user", "init", 100);

    // Save two proposals on doc_race: one for CAS race, one for delete cascade
    repo.save_proposal(&ProposalRecord {
        run_id: "prop_race_1".to_string(),
        target_document_id: "doc_race".to_string(),
        document_id: Some("doc_race".to_string()),
        is_pre_document_draft: false,
        kind: "mcp_proposal".to_string(),
        document_revision: 0,
        fingerprint: "tfp".to_string(),
        engine_version: "1".to_string(),
        status: "pending_approval".to_string(),
        state_revision: 0,
        artifact: serde_json::json!({"actor": "mcp-agent:racer"}),
        created_at_epoch_secs: 101,
        expires_at_epoch_secs: Some(9_999_999_999),
        updated_at_epoch_secs: None,
    })
    .ok()
    .unwrap_or_else(|| unreachable!());

    // 4 threads race to transition prop_race_1 at state_revision = 0 -> EXACTLY 1 wins!
    let barrier = Arc::new(Barrier::new(4));
    let mut handles = Vec::new();
    for idx in 0..4usize {
        let r = Arc::clone(&repo);
        let b = Arc::clone(&barrier);
        handles.push(thread::spawn(move || {
            b.wait();
            r.transition_run_cas(RunStateCasUpdate {
                run_id: "prop_race_1",
                expected_status: "pending_approval",
                expected_state_revision: 0,
                new_status: "approved_by_human",
                updated_artifact: None,
                now_epoch_secs: 102 + idx as u64,
                audit_event: None,
                terminal_receipt: None,
            })
        }));
    }
    let mut wins = 0usize;
    let mut conflicts = 0usize;
    for h in handles {
        match h.join().unwrap_or_else(|_| unreachable!()) {
            Ok(rec) => {
                assert_eq!(rec.state_revision, 1);
                wins += 1;
            }
            Err(err) => {
                assert_eq!(err.category, PortErrorCategory::Conflict);
                conflicts += 1;
            }
        }
    }
    assert_eq!(wins, 1, "exactly one thread must win state_revision CAS");
    assert_eq!(conflicts, 3);

    // Now test delete receipt survival across ON DELETE CASCADE + retention window
    repo.save_proposal(&ProposalRecord {
        run_id: "prop_del_race".to_string(),
        target_document_id: "doc_race".to_string(),
        document_id: Some("doc_race".to_string()),
        is_pre_document_draft: false,
        kind: "mcp_delete_request".to_string(),
        document_revision: 0,
        fingerprint: "tfp".to_string(),
        engine_version: "1".to_string(),
        status: "pending_approval".to_string(),
        state_revision: 0,
        artifact: serde_json::json!({"actor": "mcp-agent:racer"}),
        created_at_epoch_secs: 105,
        expires_at_epoch_secs: Some(9_999_999_999),
        updated_at_epoch_secs: None,
    })
    .ok()
    .unwrap_or_else(|| unreachable!());

    let receipt = ProposalTerminalReceipt {
        run_id: "prop_del_race".to_string(),
        target_document_id: "doc_race".to_string(),
        kind: "mcp_delete_request".to_string(),
        terminal_status: "deleted".to_string(),
        state_revision: 1,
        proposer_actor: "mcp-agent:racer".to_string(),
        reviewer_actor: Some("cli-user".to_string()),
        executor_actor: Some("cli-user".to_string()),
        summary_redacted: "deleted doc_race".to_string(),
        result_metadata_json: serde_json::json!({"document_id": "doc_race", "deleted_revision": 0}),
        created_at_epoch_secs: 105,
        decided_at_epoch_secs: 110,
        retain_until_epoch_secs: 110 + 7 * 86_400,
    };
    let audit = AuditEventRecord {
        event_id: "evt_del_race".to_string(),
        document_id: Some("doc_race".to_string()),
        actor: "cli-user".to_string(),
        action: "delete_document".to_string(),
        status: "succeeded".to_string(),
        details_redacted: serde_json::json!({"proposal_id": "prop_del_race"}),
        created_at_epoch_secs: 110,
    };

    repo.delete_document_with_receipt_atomic(
        0,
        "doc_race",
        &audit,
        Some(RunCasSpec {
            run_id: "prop_del_race",
            expected_status: "pending_approval",
            expected_state_revision: 0,
            new_status: "committed",
            now_epoch_secs: 110,
            terminal_receipt: Some(&receipt),
        }),
        &receipt,
    )
    .ok()
    .unwrap_or_else(|| unreachable!());

    // Document, versions, AND BOTH runtime_runs cascaded away; receipt + audit survived!
    assert!(repo.get_document("doc_race").ok().flatten().is_none());
    assert!(repo
        .list_versions("doc_race")
        .ok()
        .unwrap_or_default()
        .is_empty());
    assert!(repo.get_proposal("prop_race_1").ok().flatten().is_none());
    assert!(repo.get_proposal("prop_del_race").ok().flatten().is_none());
    let survived = repo
        .get_terminal_receipt("prop_del_race")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(survived.terminal_status, "deleted");
    assert!(survived.retain_until_epoch_secs >= 110 + 7 * 86_400);

    // Explicit retention purge BEFORE 7 days keeps receipt; AFTER 7 days deletes it
    let purged_early = repo
        .purge_expired_with_retention(110 + 86_400, 86_400)
        .ok()
        .unwrap_or(99);
    assert_eq!(purged_early, 0);
    assert!(repo
        .get_terminal_receipt("prop_del_race")
        .ok()
        .flatten()
        .is_some());

    let purged_late = repo
        .purge_expired_with_retention(110 + 8 * 86_400, 86_400)
        .ok()
        .unwrap_or(0);
    assert!(purged_late >= 1);
    assert!(repo
        .get_terminal_receipt("prop_del_race")
        .ok()
        .flatten()
        .is_none());

    let _ = std::fs::remove_dir_all(&dir);
}

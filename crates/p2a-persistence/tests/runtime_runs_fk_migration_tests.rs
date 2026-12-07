//! Migration v5 (`0005_runtime_runs_document_fk.sql`) & transactional `delete_document` tests.

use std::path::PathBuf;

use p2a_persistence::{
    persistence_error_codes, PersistenceError, SqliteRepository, CURRENT_DB_MIGRATION_VERSION,
};
use p2a_ports::{DocumentRepository, PortErrorCategory, RuntimeRunRepository};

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
    assert_eq!(CURRENT_DB_MIGRATION_VERSION, 5);
    assert_eq!(repo.migration_version().ok(), Some(5));
    assert!(db_path.with_extension("sqlite.bak-pre-v5").exists());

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
        .get_run("run_orphan_1")
        .ok()
        .flatten()
        .is_some_and(|r| r.document_id == "orphan_doc"));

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
                "document_id",
                "kind",
                "document_revision",
                "fingerprint",
                "engine_version",
                "status",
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

    // Future v6 DB is rejected with FUTURE_MIGRATION.
    drop(repo);
    assert!(conn
        .execute(
            "INSERT INTO schema_migrations (version, checksum, applied_at) VALUES (6, 'v6', 9999)",
            [],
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

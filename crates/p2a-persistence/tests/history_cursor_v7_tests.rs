//! Persistence and migration v6 -> v7 tests for `document_history_cursor` (`F-R17-06`).

use std::path::PathBuf;

use p2a_persistence::{SqliteRepository, CURRENT_DB_MIGRATION_VERSION};
use p2a_ports::{
    AuditEventRecord, DocumentHistoryCursor, DocumentRepository, DocumentVersionRecord,
    PortErrorCategory, VersionRepository, MAX_REDO_STACK,
};
use p2a_schema::{canonicalize_document, parse_yaml};

const GOLDEN_AWS: &str = include_str!("../../../fixtures/schema/aws-workload-discovery.p2a.yaml");

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("p2a_v7_hist_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

#[test]
fn migration_v6_to_v7_backfills_multi_version_and_zero_version_documents_safely() {
    let dir = temp_dir("mig_v6_v7");
    let db_path = dir.join("prompt2aws.sqlite");

    // Seed a realistic v6 database containing:
    //  1. `doc_multi` with 3 versions (v1, v2, v3)
    //  2. `doc_zero` with 0 rows in `document_versions` (must backfill current_version_id = NULL)
    let base = canonicalize_document(
        &parse_yaml(GOLDEN_AWS)
            .ok()
            .unwrap_or_else(|| unreachable!()),
    );
    let mut doc_zero = base.clone();
    doc_zero.meta.id = "doc_zero".to_string();
    doc_zero.meta.title = "Zero Version Doc".to_string();
    let json_base = serde_json::to_string(&base)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let json_zero = serde_json::to_string(&doc_zero)
        .ok()
        .unwrap_or_else(|| unreachable!());

    let seed_sql = format!(
        r#"
        PRAGMA foreign_keys = ON;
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
        VALUES ('doc_multi', 'Multi', 1, '1.2', 2, 'tfp', 'ffp', '{jb}', 300);
        INSERT INTO documents (id, title, schema_version, spec_revision, document_revision, topology_fp, full_fp, canonical_json, updated_at)
        VALUES ('doc_zero', 'Zero', 1, '1.2', 0, 'tfp0', 'ffp0', '{jz}', 100);
        INSERT INTO document_versions (version_id, document_id, document_revision, parent_version_id, actor, summary, topology_fp, full_fp, snapshot_json, created_at)
        VALUES ('v1', 'doc_multi', 0, NULL, 'web-user', 'v1', 'tfp', 'ffp', '{jb}', 100);
        INSERT INTO document_versions (version_id, document_id, document_revision, parent_version_id, actor, summary, topology_fp, full_fp, snapshot_json, created_at)
        VALUES ('v2', 'doc_multi', 1, 'v1', 'web-user', 'v2', 'tfp', 'ffp', '{jb}', 200);
        INSERT INTO document_versions (version_id, document_id, document_revision, parent_version_id, actor, summary, topology_fp, full_fp, snapshot_json, created_at)
        VALUES ('v3', 'doc_multi', 2, 'v2', 'web-user', 'v3', 'tfp', 'ffp', '{jb}', 300);
        "#,
        m1 = include_str!("../migrations/0001_init.sql"),
        m2 = include_str!("../migrations/0002_runtime_runs_updated_at.sql"),
        m3 = include_str!("../migrations/0003_ai_chat_history.sql"),
        m4 = include_str!("../migrations/0004_model_profiles.sql"),
        m5 = include_str!("../migrations/0005_runtime_runs_document_fk.sql"),
        m6 = include_str!("../migrations/0006_unified_proposals_and_delete_receipts.sql"),
        jb = json_base.replace('\'', "''"),
        jz = json_zero.replace('\'', "''"),
    );
    assert!(SqliteRepository::seed_sql_batch_for_test(&db_path, &seed_sql).is_ok());

    let repo = SqliteRepository::open(&db_path)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(CURRENT_DB_MIGRATION_VERSION, 7);
    assert_eq!(repo.migration_version().ok(), Some(7));
    assert!(db_path.with_extension("sqlite.bak-pre-v7").is_file());

    let multi_cursor = repo
        .get_history_cursor("doc_multi")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(multi_cursor.current_version_id.as_deref(), Some("v3"));
    assert!(multi_cursor.redo_stack.is_empty());

    let zero_cursor = repo
        .get_history_cursor("doc_zero")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(zero_cursor.current_version_id, None);
    assert!(zero_cursor.redo_stack.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn history_cursor_clamps_redo_stack_at_max_and_enforces_cas() {
    let repo = SqliteRepository::open_in_memory()
        .ok()
        .unwrap_or_else(|| unreachable!());
    let mut doc = canonicalize_document(
        &parse_yaml(GOLDEN_AWS)
            .ok()
            .unwrap_or_else(|| unreachable!()),
    );
    doc.meta.id = "doc_cursor_cap".to_string();

    assert!(repo
        .commit_document_change_atomic(
            &doc,
            None,
            Some(&DocumentVersionRecord {
                version_id: Some("ver_0".to_string()),
                parent_version_id: None,
                actor: "web-user".to_string(),
                summary: "init".to_string(),
                created_at_epoch_secs: 100,
            }),
            None,
            None,
        )
        .is_ok());

    doc.document_revision = 1;
    let oversized_redo: Vec<String> = (0..130).map(|i| format!("ver_{i}")).collect();
    let next_cursor = DocumentHistoryCursor {
        document_id: "doc_cursor_cap".to_string(),
        current_version_id: Some("ver_0".to_string()),
        redo_stack: oversized_redo,
    };
    let audit = AuditEventRecord {
        event_id: "evt_cap_1".to_string(),
        document_id: Some("doc_cursor_cap".to_string()),
        actor: "web-user".to_string(),
        action: "undo_document".to_string(),
        status: "succeeded".to_string(),
        details_redacted: serde_json::json!({}),
        created_at_epoch_secs: 101,
    };

    // Stale CAS fails without updating cursor.
    let stale_err = repo
        .apply_history_cursor_transition_atomic(&doc, 99, &next_cursor, &audit, 101)
        .err()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(stale_err.category, PortErrorCategory::Conflict);

    // Valid CAS updates doc + clamps redo_stack to MAX_REDO_STACK (100).
    assert!(repo
        .apply_history_cursor_transition_atomic(&doc, 0, &next_cursor, &audit, 101)
        .is_ok());
    let stored = repo
        .get_history_cursor("doc_cursor_cap")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(stored.redo_stack.len(), MAX_REDO_STACK);
    assert_eq!(stored.redo_stack[0], "ver_0");
    assert_eq!(stored.redo_stack[MAX_REDO_STACK - 1], "ver_99");

    // Deleting document cascades to document_history_cursor.
    assert!(repo.delete_document(1, "doc_cursor_cap").is_ok());
    assert_eq!(
        repo.get_history_cursor("doc_cursor_cap").ok().flatten(),
        None
    );
}

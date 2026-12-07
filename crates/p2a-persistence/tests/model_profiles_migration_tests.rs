//! Migration v4 (`model_profiles`) tests: v3->v4 backup, rollback, future version,
//! zero secret columns in SQLite, and `ModelProfileMetadataRepository` CRUD (`WL-2`).

use std::path::PathBuf;

use p2a_persistence::{
    persistence_error_codes, PersistenceError, SqliteRepository, CURRENT_DB_MIGRATION_VERSION,
};
use p2a_ports::{ModelProfileMetadataRecord, ModelProfileMetadataRepository};

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("p2a_wl2_mig_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn seed_v3_database(db_path: &std::path::Path) {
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
        .execute(
            "INSERT INTO schema_migrations (version, checksum, applied_at) VALUES (3, 'v3-seed', 1700000000)",
            [],
        )
        .is_ok());
    assert!(conn
        .execute(
            "INSERT INTO documents (id, title, schema_version, spec_revision, document_revision, topology_fp, full_fp, canonical_json, updated_at)
             VALUES ('v3_doc', 'V3 Doc', 1, '1.2', 0, 'fp1', 'fp2', '{}', 1000)",
            [],
        )
        .is_ok());
}

#[test]
fn migration_v3_to_v4_creates_backup_zero_secret_columns_and_rejects_future_version() {
    let dir = temp_dir("v3_to_v4");
    let db_path = dir.join("prompt2aws.sqlite");
    seed_v3_database(&db_path);

    let repo = SqliteRepository::open(&db_path)
        .ok()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(CURRENT_DB_MIGRATION_VERSION, 6);
    assert_eq!(
        repo.migration_version().ok(),
        Some(CURRENT_DB_MIGRATION_VERSION)
    );

    let backup_path =
        db_path.with_extension(format!("sqlite.bak-pre-v{CURRENT_DB_MIGRATION_VERSION}"));
    assert!(
        backup_path.exists(),
        "must write .sqlite.bak-pre-v{CURRENT_DB_MIGRATION_VERSION} backup"
    );

    // Verify backup contains the v3 seeded document & lacks model_profiles table
    {
        let bak = rusqlite::Connection::open(&backup_path)
            .ok()
            .unwrap_or_else(|| unreachable!());
        let doc_count: i64 = bak
            .query_row(
                "SELECT COUNT(*) FROM documents WHERE id = 'v3_doc'",
                [],
                |r| r.get(0),
            )
            .ok()
            .unwrap_or(0);
        assert_eq!(doc_count, 1);
        let has_mp: bool = bak
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='model_profiles')",
                [],
                |r| r.get(0),
            )
            .ok()
            .unwrap_or(true);
        assert!(!has_mp);
    }

    // Verify PRAGMA table_info(model_profiles) has exact 8 columns and ZERO secret columns
    {
        let conn = rusqlite::Connection::open(&db_path)
            .ok()
            .unwrap_or_else(|| unreachable!());
        let mut stmt = conn
            .prepare("PRAGMA table_info(model_profiles)")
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
                "id",
                "provider_preset",
                "protocol",
                "model_id",
                "base_url",
                "sort_order",
                "created_at_ms",
                "updated_at_ms"
            ]
        );
        for col in &cols {
            let lower = col.to_ascii_lowercase();
            assert!(!lower.contains("api_key"));
            assert!(!lower.contains("secret"));
            assert!(!lower.contains("token"));
        }
    }

    // Verify CRUD + sort ordering + created_at preservation on update
    let r1 = ModelProfileMetadataRecord {
        id: "prof_b".to_string(),
        provider_preset: "OpenRouter".to_string(),
        protocol: "openai_compatible".to_string(),
        model_id: "anthropic/claude-3.7-sonnet".to_string(),
        base_url: Some("https://openrouter.ai/api/v1/chat/completions".to_string()),
        sort_order: 2,
        created_at_ms: 1000,
        updated_at_ms: 1000,
    };
    let r2 = ModelProfileMetadataRecord {
        id: "prof_a".to_string(),
        provider_preset: "OpenAI".to_string(),
        protocol: "openai".to_string(),
        model_id: "gpt-4o".to_string(),
        base_url: None,
        sort_order: 1,
        created_at_ms: 1500,
        updated_at_ms: 1500,
    };
    assert!(repo.upsert_metadata(&r1).is_ok());
    assert!(repo.upsert_metadata(&r2).is_ok());

    let listed = repo.list_metadata().ok().unwrap_or_default();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].id, "prof_a");
    assert_eq!(listed[1].id, "prof_b");

    // Update prof_a preserves original created_at_ms (1500)
    let r2_updated = ModelProfileMetadataRecord {
        model_id: "gpt-4.1".to_string(),
        created_at_ms: 9999,
        updated_at_ms: 2500,
        ..r2
    };
    assert!(repo.upsert_metadata(&r2_updated).is_ok());
    let fetched = repo
        .get_metadata("prof_a")
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!());
    assert_eq!(fetched.model_id, "gpt-4.1");
    assert_eq!(fetched.created_at_ms, 1500);
    assert_eq!(fetched.updated_at_ms, 2500);

    assert_eq!(repo.delete_metadata("prof_a").ok(), Some(true));
    assert_eq!(repo.delete_metadata("prof_a").ok(), Some(false));

    drop(repo);

    // Future migration version > CURRENT_DB_MIGRATION_VERSION MUST be rejected with FUTURE_MIGRATION
    {
        let conn = rusqlite::Connection::open(&db_path)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(conn
            .execute(
                "INSERT INTO schema_migrations (version, checksum, applied_at) VALUES (?1, 'future', 9999)",
                rusqlite::params![CURRENT_DB_MIGRATION_VERSION + 1],
            )
            .is_ok());
    }
    let future_err = SqliteRepository::open(&db_path);
    assert!(matches!(
        future_err,
        Err(PersistenceError::Coded { code, .. }) if code == persistence_error_codes::FUTURE_MIGRATION
    ));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn migration_v3_to_v4_rolls_back_when_v4_target_table_conflicts() {
    let dir = temp_dir("v4_rollback");
    let db_path = dir.join("conflict.sqlite");
    seed_v3_database(&db_path);
    // Inject a view named `model_profiles` so `CREATE TABLE IF NOT EXISTS model_profiles` or schema fails?
    // Wait: SQLite `CREATE TABLE IF NOT EXISTS` fails if a VIEW named `model_profiles` already exists?
    // Actually in SQLite `CREATE TABLE IF NOT EXISTS` is a no-op if a table/view exists; instead verify
    // corrupted schema_migrations / read-only or trigger rollback on conflicting table insert, or
    // verify an aborted migration leaves version=3 intact. Let's test `schema_migrations` conflict:
    // create a trigger on schema_migrations that raises ABORT on version = 4!
    {
        let conn = rusqlite::Connection::open(&db_path)
            .ok()
            .unwrap_or_else(|| unreachable!());
        assert!(conn
            .execute_batch(
                "CREATE TRIGGER block_v4_mig BEFORE INSERT ON schema_migrations
                 WHEN NEW.version = 4
                 BEGIN
                     SELECT RAISE(ABORT, 'simulated v4 migration failure');
                 END;"
            )
            .is_ok());
    }

    let err = SqliteRepository::open(&db_path);
    assert!(err.is_err(), "simulated v4 failure must fail open()");

    // Verify rollback: `model_profiles` table was NOT committed and max version remains 3
    let conn = rusqlite::Connection::open(&db_path)
        .ok()
        .unwrap_or_else(|| unreachable!());
    let ver: i64 = conn
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
            r.get(0)
        })
        .ok()
        .unwrap_or(0);
    assert_eq!(ver, 3);
    let has_mp: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='model_profiles')",
            [],
            |r| r.get(0),
        )
        .ok()
        .unwrap_or(true);
    assert!(
        !has_mp,
        "failed v4 migration must roll back model_profiles table"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

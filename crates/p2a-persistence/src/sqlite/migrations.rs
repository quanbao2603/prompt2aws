//! SQLite pragma setup and forward-only schema migrations with pre-migration backup.

use std::path::Path;

use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};

use crate::error::{persistence_error_codes, PersistenceError};

pub const CURRENT_DB_MIGRATION_VERSION: i64 = 9;
const MIGRATION_0001_SQL: &str = include_str!("../../migrations/0001_init.sql");
const MIGRATION_0002_SQL: &str = include_str!("../../migrations/0002_runtime_runs_updated_at.sql");
const MIGRATION_0003_SQL: &str = include_str!("../../migrations/0003_ai_chat_history.sql");
const MIGRATION_0004_SQL: &str = include_str!("../../migrations/0004_model_profiles.sql");
const MIGRATION_0005_SQL: &str = include_str!("../../migrations/0005_runtime_runs_document_fk.sql");
const MIGRATION_0006_SQL: &str =
    include_str!("../../migrations/0006_unified_proposals_and_delete_receipts.sql");
const MIGRATION_0007_SQL: &str = include_str!("../../migrations/0007_document_history_cursor.sql");
const MIGRATION_0008_SQL: &str =
    include_str!("../../migrations/0008_model_profile_reasoning_controls.sql");
const MIGRATION_0009_SQL: &str = include_str!("../../migrations/0009_pricing_quote_cache.sql");

pub(super) fn configure_pragmas(conn: &Connection) -> Result<(), PersistenceError> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA foreign_keys = ON;
         PRAGMA synchronous = NORMAL;
         PRAGMA busy_timeout = 5000;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -16000;",
    )?;
    Ok(())
}

pub(super) fn run_migrations(
    conn: &Connection,
    existing_file: Option<&Path>,
) -> Result<(), PersistenceError> {
    let has_table: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='schema_migrations')",
        [],
        |row| row.get(0),
    )?;

    let current_ver: i64 = if has_table {
        conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?
    } else {
        0
    };

    if current_ver > CURRENT_DB_MIGRATION_VERSION {
        return Err(PersistenceError::coded(
            persistence_error_codes::FUTURE_MIGRATION,
            format!(
                "database migration version {current_ver} is newer than supported version {CURRENT_DB_MIGRATION_VERSION}; upgrade prompt2aws"
            ),
        ));
    }

    if current_ver < CURRENT_DB_MIGRATION_VERSION {
        if let Some(path) = existing_file {
            backup_before_migration(conn, path)?;
        }
        apply_pending_migrations(conn, current_ver)?;
    }

    Ok(())
}

fn backup_before_migration(conn: &Connection, path: &Path) -> Result<(), PersistenceError> {
    let backup = path.with_extension(format!("sqlite.bak-pre-v{CURRENT_DB_MIGRATION_VERSION}"));
    super::backup::vacuum_into_atomic(conn, &backup).map_err(|err| {
        PersistenceError::coded(
            persistence_error_codes::IO_FAILED,
            format!(
                "failed creating pre-migration SQLite backup '{}': {err}",
                backup.display()
            ),
        )
    })
}

fn apply_pending_migrations(conn: &Connection, current_ver: i64) -> Result<(), PersistenceError> {
    let checksum_v1 = hex::encode(Sha256::digest(MIGRATION_0001_SQL.as_bytes()));
    let checksum_v2 = hex::encode(Sha256::digest(MIGRATION_0002_SQL.as_bytes()));
    let checksum_v3 = hex::encode(Sha256::digest(MIGRATION_0003_SQL.as_bytes()));
    let checksum_v4 = hex::encode(Sha256::digest(MIGRATION_0004_SQL.as_bytes()));
    let checksum_v5 = hex::encode(Sha256::digest(MIGRATION_0005_SQL.as_bytes()));
    let checksum_v6 = hex::encode(Sha256::digest(MIGRATION_0006_SQL.as_bytes()));
    let checksum_v7 = hex::encode(Sha256::digest(MIGRATION_0007_SQL.as_bytes()));
    let checksum_v8 = hex::encode(Sha256::digest(MIGRATION_0008_SQL.as_bytes()));
    let checksum_v9 = hex::encode(Sha256::digest(MIGRATION_0009_SQL.as_bytes()));

    // SQLite ignores `PRAGMA foreign_keys = OFF` inside a transaction; toggle it before BEGIN IMMEDIATE
    // when rebuilding `runtime_runs` in v5/v6, then verify `PRAGMA foreign_key_check` BEFORE COMMIT.
    let disable_fk = current_ver < 6;
    if disable_fk {
        conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
    }
    if let Err(err) = conn.execute_batch("BEGIN IMMEDIATE;") {
        if disable_fk {
            let _ = conn.execute_batch("PRAGMA foreign_keys = ON;");
        }
        return Err(err.into());
    }

    let apply_res = (|| -> Result<(), PersistenceError> {
        if current_ver < 1 {
            conn.execute_batch(MIGRATION_0001_SQL)?;
            conn.execute(
                "INSERT OR IGNORE INTO schema_migrations (version, checksum, applied_at) VALUES (?1, ?2, ?3)",
                params![1i64, checksum_v1, 0i64],
            )?;
        }
        if current_ver < 2 {
            let has_updated_at = table_has_column(conn, "runtime_runs", "updated_at_epoch_secs")?;
            if !has_updated_at {
                conn.execute_batch(MIGRATION_0002_SQL)?;
            }
            conn.execute(
                "INSERT OR IGNORE INTO schema_migrations (version, checksum, applied_at) VALUES (?1, ?2, ?3)",
                params![2i64, checksum_v2, 0i64],
            )?;
        }
        if current_ver < 3 {
            conn.execute_batch(MIGRATION_0003_SQL)?;
            conn.execute(
                "INSERT OR IGNORE INTO schema_migrations (version, checksum, applied_at) VALUES (?1, ?2, ?3)",
                params![3i64, checksum_v3, 0i64],
            )?;
        }
        if current_ver < 4 {
            conn.execute_batch(MIGRATION_0004_SQL)?;
            conn.execute(
                "INSERT OR IGNORE INTO schema_migrations (version, checksum, applied_at) VALUES (?1, ?2, ?3)",
                params![4i64, checksum_v4, 0i64],
            )?;
        }
        if current_ver < 5 {
            conn.execute_batch(MIGRATION_0005_SQL)?;
            conn.execute(
                "INSERT OR IGNORE INTO schema_migrations (version, checksum, applied_at) VALUES (?1, ?2, ?3)",
                params![5i64, checksum_v5, 0i64],
            )?;
        }
        if current_ver < 6 {
            conn.execute_batch(MIGRATION_0006_SQL)?;
            conn.execute(
                "INSERT OR IGNORE INTO schema_migrations (version, checksum, applied_at) VALUES (?1, ?2, ?3)",
                params![6i64, checksum_v6, 0i64],
            )?;
            verify_foreign_keys_before_commit(conn)?;
        }
        if current_ver < 7 {
            conn.execute_batch(MIGRATION_0007_SQL)?;
            conn.execute(
                "INSERT OR IGNORE INTO schema_migrations (version, checksum, applied_at) VALUES (?1, ?2, ?3)",
                params![7i64, checksum_v7, 0i64],
            )?;
            verify_foreign_keys_before_commit(conn)?;
        }
        if current_ver < 8 {
            let has_reasoning = table_has_column(conn, "model_profiles", "reasoning_effort")?;
            let has_max_tokens = table_has_column(conn, "model_profiles", "max_output_tokens")?;
            if !has_reasoning && !has_max_tokens {
                conn.execute_batch(MIGRATION_0008_SQL)?;
            } else {
                if !has_reasoning {
                    conn.execute_batch(
                        "ALTER TABLE model_profiles ADD COLUMN reasoning_effort TEXT NULL;",
                    )?;
                }
                if !has_max_tokens {
                    conn.execute_batch(
                        "ALTER TABLE model_profiles ADD COLUMN max_output_tokens INTEGER NULL;",
                    )?;
                }
            }
            conn.execute(
                "INSERT OR IGNORE INTO schema_migrations (version, checksum, applied_at) VALUES (?1, ?2, ?3)",
                params![8i64, checksum_v8, 0i64],
            )?;
        }
        if current_ver < 9 {
            conn.execute_batch(MIGRATION_0009_SQL)?;
            conn.execute(
                "INSERT OR IGNORE INTO schema_migrations (version, checksum, applied_at) VALUES (?1, ?2, ?3)",
                params![9i64, checksum_v9, 0i64],
            )?;
            verify_foreign_keys_before_commit(conn)?;
        }
        Ok(())
    })();
    let tx_res = match apply_res {
        Ok(()) => conn
            .execute_batch("COMMIT;")
            .map_err(PersistenceError::from),
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK;");
            Err(err)
        }
    };
    if disable_fk {
        if tx_res.is_ok() {
            conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        } else {
            let _ = conn.execute_batch("PRAGMA foreign_keys = ON;");
        }
    }
    tx_res
}

fn verify_foreign_keys_before_commit(conn: &Connection) -> Result<(), PersistenceError> {
    let mut stmt = conn.prepare("PRAGMA foreign_key_check;")?;
    let mut rows = stmt.query([])?;
    let mut violations = Vec::new();
    while let Some(row) = rows.next()? {
        let table: String = row.get(0)?;
        let rowid: i64 = row.get(1)?;
        let parent: String = row.get(2)?;
        let fkid: i64 = row.get(3)?;
        violations.push(format!("{table}[rowid={rowid}] -> {parent} (fkid={fkid})"));
    }
    if !violations.is_empty() {
        return Err(PersistenceError::coded(
            persistence_error_codes::MIGRATION_FAILED,
            format!(
                "foreign key check failed during migration v{CURRENT_DB_MIGRATION_VERSION}: {}",
                violations.join("; ")
            ),
        ));
    }
    Ok(())
}

fn table_has_column(
    conn: &Connection,
    table_name: &str,
    column_name: &str,
) -> Result<bool, PersistenceError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table_name})"))?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    for col in rows {
        if col? == column_name {
            return Ok(true);
        }
    }
    Ok(false)
}

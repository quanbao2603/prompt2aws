//! `RuntimeRunRepository` implementation and transactional run-status CAS helper.

use p2a_ports::{PortError, RuntimeRunRecord, RuntimeRunRepository, RuntimeRunSyncSummary};
use p2a_security::Redactor;
use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{persistence_error_codes, PersistenceError};

use super::SqliteRepository;

pub(super) fn apply_run_status_cas(
    conn: &Connection,
    run_id: &str,
    expected_status: &str,
    new_status: &str,
    run_updated_at: u64,
) -> Result<(), PersistenceError> {
    let changed = conn.execute(
        "UPDATE runtime_runs SET status = ?1, updated_at_epoch_secs = ?2 WHERE run_id = ?3 AND status = ?4",
        params![new_status, run_updated_at as i64, run_id, expected_status],
    )?;
    if changed != 1 {
        return Err(PersistenceError::coded(
            persistence_error_codes::CONFLICT,
            format!(
                "runtime_runs CAS conflict on run '{run_id}': expected status '{expected_status}' (updated {changed} row(s))"
            ),
        ));
    }
    Ok(())
}

impl RuntimeRunRepository for SqliteRepository {
    fn save_run(&self, run: &RuntimeRunRecord) -> Result<(), PortError> {
        let redactor = Redactor::new();
        let mut artifact = run.artifact.clone();
        redactor.redact_json_value(&mut artifact);
        let artifact_json = serde_json::to_string(&artifact).map_err(|err| {
            PortError::from(PersistenceError::coded(
                persistence_error_codes::SERIALIZATION_FAILED,
                err.to_string(),
            ))
        })?;
        let guard = self.lock_conn().map_err(PortError::from)?;
        // `long_spec_preview` runs stage a multi-page draft before the target document row exists
        // in `documents` (committed later via `commit_long_spec_preview`). Keep FK enforcement ON
        // for all other run kinds and unconditionally restore `PRAGMA foreign_keys = ON` afterwards.
        let allow_pre_doc_draft = run.kind == "long_spec_preview"
            && !guard
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM documents WHERE id = ?1)",
                    params![&run.document_id],
                    |row| row.get::<_, bool>(0),
                )
                .unwrap_or(false);
        if allow_pre_doc_draft {
            guard
                .execute_batch("PRAGMA foreign_keys = OFF;")
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?;
        }
        let exec_res = guard.execute(
            "INSERT OR REPLACE INTO runtime_runs
             (run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                &run.run_id,
                &run.document_id,
                &run.kind,
                run.document_revision as i64,
                &run.fingerprint,
                &run.engine_version,
                &run.status,
                &artifact_json,
                run.created_at_epoch_secs as i64,
                run.expires_at_epoch_secs.map(|v| v as i64),
            ],
        );
        if allow_pre_doc_draft {
            let _ = guard.execute_batch("PRAGMA foreign_keys = ON;");
        }
        exec_res
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;
        Ok(())
    }

    fn get_run(&self, run_id: &str) -> Result<Option<RuntimeRunRecord>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        let row = guard
            .query_row(
                "SELECT run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at
                 FROM runtime_runs WHERE run_id = ?1",
                params![run_id],
                map_run_row,
            )
            .optional()
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;
        Ok(row)
    }

    fn list_runs(
        &self,
        document_id: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RuntimeRunRecord>, PortError> {
        let capped = limit.clamp(1, 200) as i64;
        let guard = self.lock_conn().map_err(PortError::from)?;
        let mut out = Vec::new();
        if let Some(k) = kind {
            let mut stmt = guard
                .prepare(
                    "SELECT run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at
                     FROM runtime_runs WHERE document_id = ?1 AND kind = ?2
                     ORDER BY created_at DESC LIMIT ?3",
                )
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?;
            let rows = stmt
                .query_map(params![document_id, k, capped], map_run_row)
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?;
            for r in rows {
                out.push(r.map_err(PersistenceError::from).map_err(PortError::from)?);
            }
        } else {
            let mut stmt = guard
                .prepare(
                    "SELECT run_id, document_id, kind, document_revision, fingerprint, engine_version, status, artifact_json, created_at, expires_at
                     FROM runtime_runs WHERE document_id = ?1
                     ORDER BY created_at DESC LIMIT ?2",
                )
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?;
            let rows = stmt
                .query_map(params![document_id, capped], map_run_row)
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?;
            for r in rows {
                out.push(r.map_err(PersistenceError::from).map_err(PortError::from)?);
            }
        }
        Ok(out)
    }

    fn purge_expired_runs(&self, now_epoch_secs: u64) -> Result<usize, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        let deleted = guard
            .execute(
                "DELETE FROM runtime_runs WHERE expires_at IS NOT NULL AND expires_at <= ?1",
                params![now_epoch_secs as i64],
            )
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;
        Ok(deleted)
    }

    fn list_run_sync_summaries(
        &self,
        kind: &str,
        limit: usize,
    ) -> Result<Vec<RuntimeRunSyncSummary>, PortError> {
        let capped = limit.clamp(1, 2000) as i64;
        let guard = self.lock_conn().map_err(PortError::from)?;
        let mut stmt = guard
            .prepare(
                "SELECT run_id, document_id, kind, status, created_at, expires_at
                 FROM runtime_runs WHERE kind = ?1
                 ORDER BY created_at DESC LIMIT ?2",
            )
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;
        let rows = stmt
            .query_map(params![kind, capped], |row| {
                Ok(RuntimeRunSyncSummary {
                    run_id: row.get(0)?,
                    document_id: row.get(1)?,
                    kind: row.get(2)?,
                    status: row.get(3)?,
                    created_at_epoch_secs: u64::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
                    expires_at_epoch_secs: row
                        .get::<_, Option<i64>>(5)?
                        .and_then(|v| u64::try_from(v).ok()),
                })
            })
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(PersistenceError::from).map_err(PortError::from)?);
        }
        Ok(out)
    }
}

fn map_run_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RuntimeRunRecord> {
    let raw: String = row.get(7)?;
    let artifact = serde_json::from_str(&raw).unwrap_or(serde_json::Value::Null);
    Ok(RuntimeRunRecord {
        run_id: row.get(0)?,
        document_id: row.get(1)?,
        kind: row.get(2)?,
        document_revision: u64::try_from(row.get::<_, i64>(3)?).unwrap_or(0),
        fingerprint: row.get(4)?,
        engine_version: row.get(5)?,
        status: row.get(6)?,
        artifact,
        created_at_epoch_secs: u64::try_from(row.get::<_, i64>(8)?).unwrap_or(0),
        expires_at_epoch_secs: row
            .get::<_, Option<i64>>(9)?
            .and_then(|v| u64::try_from(v).ok()),
    })
}

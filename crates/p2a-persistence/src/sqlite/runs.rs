//! `RuntimeRunRepository` implementation (DB v6: `PRAGMA foreign_keys = ON`, `state_revision` CAS,
//! strict `INSERT INTO`, and durable `proposal_terminal_receipts` per `ADR-013`).

use p2a_ports::{
    AuditEventRecord, PortError, ProposalQueryFilter, ProposalRecord, ProposalSyncSummary,
    ProposalTerminalReceipt, RunStateCasUpdate, RuntimeRunRecord, RuntimeRunRepository,
    RuntimeRunSyncSummary,
};
use p2a_security::Redactor;
use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{persistence_error_codes, PersistenceError};

use super::audit::{insert_audit_row, prepare_redacted_audit_row};
use super::runs_queries::{
    query_proposals_paged_impl, query_terminal_receipt_impl, sync_summaries_paged_impl,
};
use super::SqliteRepository;

pub(super) fn apply_run_status_cas_v6(
    conn: &Connection,
    run_id: &str,
    target_document_id: &str,
    expected_status: &str,
    expected_state_revision: u64,
    new_status: &str,
    run_updated_at: u64,
) -> Result<(), PersistenceError> {
    let changed = conn.execute(
        "UPDATE runtime_runs
         SET status = ?1,
             state_revision = state_revision + 1,
             document_id = ?2,
             updated_at_epoch_secs = ?3
         WHERE run_id = ?4
           AND target_document_id = ?2
           AND status = ?5
           AND state_revision = ?6",
        params![
            new_status,
            target_document_id,
            run_updated_at as i64,
            run_id,
            expected_status,
            expected_state_revision as i64,
        ],
    )?;
    if changed != 1 {
        return Err(PersistenceError::coded(
            persistence_error_codes::CONFLICT,
            format!(
                "runtime_runs CAS conflict on run '{run_id}': expected status '{expected_status}' at state_revision {expected_state_revision} (updated {changed} row(s))"
            ),
        ));
    }
    Ok(())
}

pub(super) fn apply_run_delete_cas_v6(
    conn: &Connection,
    run_id: &str,
    target_document_id: &str,
    expected_status: &str,
    expected_state_revision: u64,
    new_status: &str,
    run_updated_at: u64,
) -> Result<(), PersistenceError> {
    let changed = conn.execute(
        "UPDATE runtime_runs
         SET status = ?1,
             state_revision = state_revision + 1,
             updated_at_epoch_secs = ?2
         WHERE run_id = ?3
           AND target_document_id = ?4
           AND status = ?5
           AND state_revision = ?6",
        params![
            new_status,
            run_updated_at as i64,
            run_id,
            target_document_id,
            expected_status,
            expected_state_revision as i64,
        ],
    )?;
    if changed != 1 {
        return Err(PersistenceError::coded(
            persistence_error_codes::CONFLICT,
            format!(
                "runtime_runs delete CAS conflict on run '{run_id}': expected status '{expected_status}' at state_revision {expected_state_revision}"
            ),
        ));
    }
    Ok(())
}

pub(super) fn insert_terminal_receipt_row(
    conn: &Connection,
    receipt: &ProposalTerminalReceipt,
) -> Result<(), PersistenceError> {
    let redactor = Redactor::new();
    let (safe_summary, _) = redactor.redact_text(&receipt.summary_redacted);
    let mut safe_meta = receipt.result_metadata_json.clone();
    redactor.redact_json_value(&mut safe_meta);
    let meta_json = serde_json::to_string(&safe_meta).map_err(|err| {
        PersistenceError::coded(
            persistence_error_codes::SERIALIZATION_FAILED,
            err.to_string(),
        )
    })?;
    let min_retain = receipt
        .retain_until_epoch_secs
        .max(receipt.decided_at_epoch_secs.saturating_add(7 * 86_400));
    conn.execute(
        "INSERT INTO proposal_terminal_receipts (
            run_id, target_document_id, kind, terminal_status, state_revision,
            proposer_actor, reviewer_actor, executor_actor, summary_redacted,
            result_metadata_json, created_at, decided_at, retain_until
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            &receipt.run_id,
            &receipt.target_document_id,
            &receipt.kind,
            &receipt.terminal_status,
            receipt.state_revision as i64,
            &receipt.proposer_actor,
            receipt.reviewer_actor.as_deref(),
            receipt.executor_actor.as_deref(),
            &safe_summary,
            &meta_json,
            receipt.created_at_epoch_secs as i64,
            receipt.decided_at_epoch_secs as i64,
            min_retain as i64,
        ],
    )?;
    Ok(())
}

pub(super) fn redact_artifact_json(val: &serde_json::Value) -> Result<String, PersistenceError> {
    let redactor = Redactor::new();
    let mut artifact = val.clone();
    redactor.redact_json_value(&mut artifact);
    serde_json::to_string(&artifact).map_err(|err| {
        PersistenceError::coded(
            persistence_error_codes::SERIALIZATION_FAILED,
            err.to_string(),
        )
    })
}

impl RuntimeRunRepository for SqliteRepository {
    fn save_run(&self, run: &RuntimeRunRecord) -> Result<(), PortError> {
        let artifact_json = redact_artifact_json(&run.artifact).map_err(PortError::from)?;
        let guard = self.lock_conn().map_err(PortError::from)?;
        let doc_exists: bool = guard
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM documents WHERE id = ?1)",
                params![&run.document_id],
                |row| row.get(0),
            )
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;
        let linked_doc_id = doc_exists.then_some(run.document_id.as_str());

        guard
            .execute(
                "INSERT INTO runtime_runs (
                    run_id, target_document_id, document_id, kind, document_revision,
                    fingerprint, engine_version, status, state_revision, artifact_json,
                    created_at, expires_at, updated_at_epoch_secs
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9, ?10, ?11, NULL)",
                params![
                    &run.run_id,
                    &run.document_id,
                    linked_doc_id,
                    &run.kind,
                    run.document_revision as i64,
                    &run.fingerprint,
                    &run.engine_version,
                    &run.status,
                    &artifact_json,
                    run.created_at_epoch_secs as i64,
                    run.expires_at_epoch_secs.map(|v| v as i64),
                ],
            )
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;
        Ok(())
    }

    fn get_run(&self, run_id: &str) -> Result<Option<RuntimeRunRecord>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        let row = guard
            .query_row(
                "SELECT run_id, target_document_id, kind, document_revision, fingerprint,
                        engine_version, status, artifact_json, created_at, expires_at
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
                    "SELECT run_id, target_document_id, kind, document_revision, fingerprint,
                            engine_version, status, artifact_json, created_at, expires_at
                     FROM runtime_runs WHERE target_document_id = ?1 AND kind = ?2
                     ORDER BY created_at DESC, run_id ASC LIMIT ?3",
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
                    "SELECT run_id, target_document_id, kind, document_revision, fingerprint,
                            engine_version, status, artifact_json, created_at, expires_at
                     FROM runtime_runs WHERE target_document_id = ?1
                     ORDER BY created_at DESC, run_id ASC LIMIT ?2",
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
                "DELETE FROM runtime_runs
                 WHERE expires_at IS NOT NULL
                   AND expires_at <= ?1
                   AND (
                       kind NOT IN ('mcp_proposal', 'long_spec_preview', 'mcp_restore_request', 'mcp_delete_request', 'drift_sync_proposal')
                       OR status IN ('pending_approval', 'approved_by_human', 'expired')
                   )",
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
                "SELECT run_id, target_document_id, kind, status, created_at, expires_at
                 FROM runtime_runs WHERE kind = ?1
                 ORDER BY created_at DESC, run_id ASC LIMIT ?2",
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

    fn save_proposal(&self, record: &ProposalRecord) -> Result<(), PortError> {
        let artifact_json = redact_artifact_json(&record.artifact).map_err(PortError::from)?;
        let linked_doc_id = if record.is_pre_document_draft {
            None
        } else {
            Some(
                record
                    .document_id
                    .as_deref()
                    .unwrap_or(&record.target_document_id),
            )
        };
        let guard = self.lock_conn().map_err(PortError::from)?;
        guard
            .execute(
                "INSERT INTO runtime_runs (
                    run_id, target_document_id, document_id, kind, document_revision,
                    fingerprint, engine_version, status, state_revision, artifact_json,
                    created_at, expires_at, updated_at_epoch_secs
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    &record.run_id,
                    &record.target_document_id,
                    linked_doc_id,
                    &record.kind,
                    record.document_revision as i64,
                    &record.fingerprint,
                    &record.engine_version,
                    &record.status,
                    record.state_revision as i64,
                    &artifact_json,
                    record.created_at_epoch_secs as i64,
                    record.expires_at_epoch_secs.map(|v| v as i64),
                    record.updated_at_epoch_secs.map(|v| v as i64),
                ],
            )
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;
        Ok(())
    }

    fn get_proposal(&self, run_id: &str) -> Result<Option<ProposalRecord>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        query_proposal_by_id(&guard, run_id).map_err(PortError::from)
    }

    fn transition_run_cas(
        &self,
        update: RunStateCasUpdate<'_>,
    ) -> Result<ProposalRecord, PortError> {
        let artifact_json = match update.updated_artifact {
            Some(val) => Some(redact_artifact_json(val).map_err(PortError::from)?),
            None => None,
        };
        let prepared_audit = match update.audit_event {
            Some(ev) => Some(prepare_redacted_audit_row(ev).map_err(PortError::from)?),
            None => None,
        };
        self.with_immediate_tx(|conn| {
            let changed = conn.execute(
                "UPDATE runtime_runs
                 SET status = ?1,
                     state_revision = state_revision + 1,
                     updated_at_epoch_secs = ?2,
                     artifact_json = COALESCE(?3, artifact_json)
                 WHERE run_id = ?4 AND status = ?5 AND state_revision = ?6",
                params![
                    update.new_status,
                    update.now_epoch_secs as i64,
                    artifact_json.as_deref(),
                    update.run_id,
                    update.expected_status,
                    update.expected_state_revision as i64,
                ],
            )?;
            if changed != 1 {
                let existing: Option<(String, i64)> = conn
                    .query_row(
                        "SELECT status, state_revision FROM runtime_runs WHERE run_id = ?1",
                        params![update.run_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                return match existing {
                    None => Err(PersistenceError::coded(
                        persistence_error_codes::NOT_FOUND,
                        format!("proposal '{}' not found", update.run_id),
                    )),
                    Some((actual_status, actual_rev)) => Err(PersistenceError::coded(
                        persistence_error_codes::CONFLICT,
                        format!(
                            "proposal CAS conflict on '{}': expected status '{}' at state_revision {}, found '{}' at state_revision {}",
                            update.run_id,
                            update.expected_status,
                            update.expected_state_revision,
                            actual_status,
                            actual_rev
                        ),
                    )),
                };
            }
            if let Some(ref ev) = prepared_audit {
                insert_audit_row(conn, ev)?;
            }
            if let Some(receipt) = update.terminal_receipt {
                insert_terminal_receipt_row(conn, receipt)?;
            }
            query_proposal_by_id(conn, update.run_id)?.ok_or_else(|| {
                PersistenceError::coded(
                    persistence_error_codes::NOT_FOUND,
                    format!("proposal '{}' vanished after CAS update", update.run_id),
                )
            })
        })
    }

    fn query_proposals_paged(
        &self,
        filter: &ProposalQueryFilter,
    ) -> Result<(Vec<ProposalRecord>, Option<String>), PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        query_proposals_paged_impl(&guard, filter)
    }

    fn list_proposal_sync_summaries_paged(
        &self,
        kinds: &[&str],
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<(Vec<ProposalSyncSummary>, Option<String>), PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        sync_summaries_paged_impl(&guard, kinds, cursor, limit)
    }

    fn get_terminal_receipt(
        &self,
        run_id: &str,
    ) -> Result<Option<ProposalTerminalReceipt>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        query_terminal_receipt_impl(&guard, run_id).map_err(PortError::from)
    }

    fn purge_expired_with_retention(
        &self,
        now_epoch_secs: u64,
        retention_secs: u64,
    ) -> Result<usize, PortError> {
        let cutoff = now_epoch_secs.saturating_sub(retention_secs);
        self.with_immediate_tx(|conn| {
            let expired_runs = conn.execute(
                "DELETE FROM runtime_runs
                 WHERE expires_at IS NOT NULL
                   AND expires_at <= ?1
                   AND status IN ('pending_approval', 'approved_by_human', 'expired')",
                params![now_epoch_secs as i64],
            )?;
            let old_terminal_runs = conn.execute(
                "DELETE FROM runtime_runs
                 WHERE status IN ('committed', 'applied', 'rejected')
                   AND COALESCE(updated_at_epoch_secs, created_at) <= ?1",
                params![cutoff as i64],
            )?;
            let expired_receipts = conn.execute(
                "DELETE FROM proposal_terminal_receipts WHERE retain_until <= ?1",
                params![now_epoch_secs as i64],
            )?;
            Ok(expired_runs + old_terminal_runs + expired_receipts)
        })
    }
}

pub(super) fn query_proposal_by_id(
    conn: &Connection,
    run_id: &str,
) -> Result<Option<ProposalRecord>, PersistenceError> {
    Ok(conn
        .query_row(
            "SELECT run_id, target_document_id, document_id, kind, document_revision,
                    fingerprint, engine_version, status, state_revision, artifact_json,
                    created_at, expires_at, updated_at_epoch_secs, 0 AS is_receipt_row
             FROM runtime_runs WHERE run_id = ?1",
            params![run_id],
            map_proposal_row,
        )
        .optional()?)
}

pub(super) fn map_proposal_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProposalRecord> {
    let doc_id: Option<String> = row.get(2)?;
    let raw: String = row.get(9)?;
    let artifact = serde_json::from_str(&raw).unwrap_or(serde_json::Value::Null);
    let is_receipt_row = row.get::<_, i64>(13).unwrap_or(0) != 0;
    Ok(ProposalRecord {
        run_id: row.get(0)?,
        target_document_id: row.get(1)?,
        is_pre_document_draft: doc_id.is_none() && !is_receipt_row,
        document_id: doc_id,
        kind: row.get(3)?,
        document_revision: u64::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
        fingerprint: row.get(5)?,
        engine_version: row.get(6)?,
        status: row.get(7)?,
        state_revision: u64::try_from(row.get::<_, i64>(8)?).unwrap_or(0),
        artifact,
        created_at_epoch_secs: u64::try_from(row.get::<_, i64>(10)?).unwrap_or(0),
        expires_at_epoch_secs: row
            .get::<_, Option<i64>>(11)?
            .and_then(|v| u64::try_from(v).ok()),
        updated_at_epoch_secs: row
            .get::<_, Option<i64>>(12)?
            .and_then(|v| u64::try_from(v).ok()),
    })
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

#[allow(dead_code)]
fn _assert_audit_record_used(_: &AuditEventRecord) {}

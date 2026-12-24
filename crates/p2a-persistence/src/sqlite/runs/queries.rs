//! SQL queries and CAS state transitions for `runtime_runs` and `proposal_terminal_receipts`.

use p2a_ports::{
    ProposalRecord, ProposalTerminalReceipt, RunStateCasUpdate, RuntimeRunRecord,
    RuntimeRunSyncSummary,
};
use p2a_security::Redactor;
use rusqlite::{params, params_from_iter, types::Value as SqlValue, Connection, OptionalExtension};

use crate::error::{persistence_error_codes, PersistenceError};
use crate::sqlite::audit::{insert_audit_row, PreparedAuditRow};

use super::mapping::{map_proposal_row, map_run_row, map_run_sync_summary_row};

pub(super) fn push_in_placeholders(
    sql: &mut String,
    bind_vals: &mut Vec<SqlValue>,
    values: &[String],
) {
    sql.push('(');
    for (i, item) in values.iter().enumerate() {
        if i > 0 {
            sql.push(',');
        }
        sql.push('?');
        bind_vals.push(SqlValue::Text(item.clone()));
    }
    sql.push(')');
}

pub(in crate::sqlite) fn apply_run_status_cas_v6(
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

pub(in crate::sqlite) fn apply_run_delete_cas_v6(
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

pub(in crate::sqlite) fn insert_terminal_receipt_row(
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
            receipt.retain_until_epoch_secs as i64,
        ],
    )?;
    Ok(())
}

pub(in crate::sqlite) fn query_proposal_by_id(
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

pub(super) fn save_run_impl(
    conn: &Connection,
    run: &RuntimeRunRecord,
    artifact_json: &str,
) -> Result<(), PersistenceError> {
    let doc_exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM documents WHERE id = ?1)",
        params![&run.document_id],
        |row| row.get(0),
    )?;
    let linked_doc_id = doc_exists.then_some(run.document_id.as_str());

    conn.execute(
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
            artifact_json,
            run.created_at_epoch_secs as i64,
            run.expires_at_epoch_secs.map(|v| v as i64),
        ],
    )?;
    Ok(())
}

pub(super) fn get_run_impl(
    conn: &Connection,
    run_id: &str,
) -> Result<Option<RuntimeRunRecord>, PersistenceError> {
    Ok(conn
        .query_row(
            "SELECT run_id, target_document_id, kind, document_revision, fingerprint,
                    engine_version, status, artifact_json, created_at, expires_at
             FROM runtime_runs WHERE run_id = ?1",
            params![run_id],
            map_run_row,
        )
        .optional()?)
}

pub(super) fn list_runs_impl(
    conn: &Connection,
    document_id: &str,
    kind: Option<&str>,
    limit: usize,
) -> Result<Vec<RuntimeRunRecord>, PersistenceError> {
    let capped = limit.clamp(1, 200) as i64;
    let mut out = Vec::new();
    if let Some(k) = kind {
        let mut stmt = conn.prepare(
            "SELECT run_id, target_document_id, kind, document_revision, fingerprint,
                    engine_version, status, artifact_json, created_at, expires_at
             FROM runtime_runs WHERE target_document_id = ?1 AND kind = ?2
             ORDER BY created_at DESC, run_id ASC LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![document_id, k, capped], map_run_row)?;
        for r in rows {
            out.push(r?);
        }
    } else {
        let mut stmt = conn.prepare(
            "SELECT run_id, target_document_id, kind, document_revision, fingerprint,
                    engine_version, status, artifact_json, created_at, expires_at
             FROM runtime_runs WHERE target_document_id = ?1
             ORDER BY created_at DESC, run_id ASC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![document_id, capped], map_run_row)?;
        for r in rows {
            out.push(r?);
        }
    }
    Ok(out)
}

pub(super) fn purge_expired_runs_impl(
    conn: &Connection,
    now_epoch_secs: u64,
    protected_proposal_kinds: &[String],
    purgeable_active_statuses: &[String],
) -> Result<usize, PersistenceError> {
    let mut sql = String::from(
        "DELETE FROM runtime_runs
         WHERE expires_at IS NOT NULL
           AND expires_at <= ?",
    );
    let mut bind_vals: Vec<SqlValue> = vec![SqlValue::Integer(now_epoch_secs as i64)];

    if !protected_proposal_kinds.is_empty() {
        sql.push_str(" AND (kind NOT IN ");
        push_in_placeholders(&mut sql, &mut bind_vals, protected_proposal_kinds);
        if !purgeable_active_statuses.is_empty() {
            sql.push_str(" OR status IN ");
            push_in_placeholders(&mut sql, &mut bind_vals, purgeable_active_statuses);
        }
        sql.push(')');
    }

    let deleted = conn.execute(&sql, params_from_iter(bind_vals))?;
    Ok(deleted)
}

pub(super) fn list_run_sync_summaries_impl(
    conn: &Connection,
    kind: &str,
    limit: usize,
) -> Result<Vec<RuntimeRunSyncSummary>, PersistenceError> {
    let capped = limit.clamp(1, 2000) as i64;
    let mut stmt = conn.prepare(
        "SELECT run_id, target_document_id, kind, status, created_at, expires_at
         FROM runtime_runs WHERE kind = ?1
         ORDER BY created_at DESC, run_id ASC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![kind, capped], map_run_sync_summary_row)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub(super) fn save_proposal_impl(
    conn: &Connection,
    record: &ProposalRecord,
    artifact_json: &str,
) -> Result<(), PersistenceError> {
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
    conn.execute(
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
            artifact_json,
            record.created_at_epoch_secs as i64,
            record.expires_at_epoch_secs.map(|v| v as i64),
            record.updated_at_epoch_secs.map(|v| v as i64),
        ],
    )?;
    Ok(())
}

pub(super) fn transition_run_cas_tx(
    conn: &Connection,
    update: RunStateCasUpdate<'_>,
    artifact_json: Option<&str>,
    prepared_audit: Option<&PreparedAuditRow>,
) -> Result<ProposalRecord, PersistenceError> {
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
            artifact_json,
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
    if let Some(ev) = prepared_audit {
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
}

pub(super) fn purge_expired_with_retention_tx(
    conn: &Connection,
    now_epoch_secs: u64,
    retention_secs: u64,
    active_statuses: &[String],
    terminal_statuses: &[String],
) -> Result<usize, PersistenceError> {
    let cutoff = now_epoch_secs.saturating_sub(retention_secs);

    let expired_runs = if active_statuses.is_empty() {
        0
    } else {
        let mut sql = String::from(
            "DELETE FROM runtime_runs
             WHERE expires_at IS NOT NULL
               AND expires_at <= ?
               AND status IN ",
        );
        let mut bind_vals: Vec<SqlValue> = vec![SqlValue::Integer(now_epoch_secs as i64)];
        push_in_placeholders(&mut sql, &mut bind_vals, active_statuses);
        conn.execute(&sql, params_from_iter(bind_vals))?
    };

    let old_terminal_runs = if terminal_statuses.is_empty() {
        0
    } else {
        let mut sql = String::from("DELETE FROM runtime_runs WHERE status IN ");
        let mut bind_vals: Vec<SqlValue> = Vec::new();
        push_in_placeholders(&mut sql, &mut bind_vals, terminal_statuses);
        sql.push_str(" AND COALESCE(updated_at_epoch_secs, created_at) <= ?");
        bind_vals.push(SqlValue::Integer(cutoff as i64));
        conn.execute(&sql, params_from_iter(bind_vals))?
    };

    let expired_receipts = conn.execute(
        "DELETE FROM proposal_terminal_receipts WHERE retain_until <= ?1",
        params![now_epoch_secs as i64],
    )?;
    Ok(expired_runs + old_terminal_runs + expired_receipts)
}

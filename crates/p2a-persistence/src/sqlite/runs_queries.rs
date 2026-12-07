//! Keyset-paged proposal queries, sync summaries, and terminal receipt lookups (`ADR-013`).

use p2a_ports::{
    PortError, ProposalQueryFilter, ProposalRecord, ProposalSyncSummary, ProposalTerminalReceipt,
};
use rusqlite::{params, params_from_iter, types::Value as SqlValue, Connection, OptionalExtension};

use crate::error::PersistenceError;

use super::runs::map_proposal_row;

pub(super) fn encode_cursor(created_at: u64, run_id: &str) -> String {
    format!("{created_at}:{}", hex::encode(run_id.as_bytes()))
}

pub(super) fn decode_cursor(cursor: &str) -> Result<(u64, String), PortError> {
    let Some((ts_str, id_hex)) = cursor.split_once(':') else {
        return Err(PortError::invalid_input(
            "INVALID_CURSOR: malformed pagination cursor",
        ));
    };
    let ts = ts_str
        .parse::<u64>()
        .map_err(|_| PortError::invalid_input("INVALID_CURSOR: invalid cursor timestamp"))?;
    let bytes = hex::decode(id_hex)
        .map_err(|_| PortError::invalid_input("INVALID_CURSOR: invalid cursor token"))?;
    let run_id = String::from_utf8(bytes)
        .map_err(|_| PortError::invalid_input("INVALID_CURSOR: non-UTF8 cursor identifier"))?;
    if run_id.is_empty() {
        return Err(PortError::invalid_input(
            "INVALID_CURSOR: empty cursor identifier",
        ));
    }
    Ok((ts, run_id))
}

pub(super) fn query_proposals_paged_impl(
    conn: &Connection,
    filter: &ProposalQueryFilter,
) -> Result<(Vec<ProposalRecord>, Option<String>), PortError> {
    if filter.kinds.as_ref().is_some_and(Vec::is_empty)
        || filter.statuses.as_ref().is_some_and(Vec::is_empty)
    {
        return Ok((Vec::new(), None));
    }
    let limit = filter.limit.clamp(1, 200);
    let mut sql = String::new();
    if filter.include_terminal && filter.include_receipts {
        sql.push_str(
            "WITH unified AS (
                SELECT run_id, target_document_id, document_id, kind, document_revision,
                       fingerprint, engine_version, status, state_revision, artifact_json,
                       created_at, expires_at, updated_at_epoch_secs, 0 AS is_receipt_row
                FROM runtime_runs
                UNION ALL
                SELECT r.run_id, r.target_document_id, NULL AS document_id, r.kind, 0 AS document_revision,
                       '' AS fingerprint, 'terminal-receipt/1' AS engine_version, r.terminal_status AS status,
                       r.state_revision,
                       json_object(
                           'receipt', json('true'),
                           'proposer_actor', r.proposer_actor,
                           'reviewer_actor', r.reviewer_actor,
                           'executor_actor', r.executor_actor,
                           'summary_redacted', r.summary_redacted,
                           'result_metadata', json(r.result_metadata_json)
                       ) AS artifact_json,
                       r.created_at, NULL AS expires_at, r.decided_at AS updated_at_epoch_secs,
                       1 AS is_receipt_row
                FROM proposal_terminal_receipts r
                WHERE NOT EXISTS (SELECT 1 FROM runtime_runs rr WHERE rr.run_id = r.run_id)
            )
            SELECT run_id, target_document_id, document_id, kind, document_revision,
                   fingerprint, engine_version, status, state_revision, artifact_json,
                   created_at, expires_at, updated_at_epoch_secs, is_receipt_row
            FROM unified WHERE 1=1",
        );
    } else {
        sql.push_str(
            "SELECT run_id, target_document_id, document_id, kind, document_revision,
                    fingerprint, engine_version, status, state_revision, artifact_json,
                    created_at, expires_at, updated_at_epoch_secs, 0 AS is_receipt_row
             FROM runtime_runs WHERE 1=1",
        );
    }

    let mut bind_vals: Vec<SqlValue> = Vec::new();
    if let Some(ref doc_id) = filter.document_id {
        sql.push_str(" AND target_document_id = ?");
        bind_vals.push(SqlValue::Text(doc_id.clone()));
    }
    if let Some(ref kinds) = filter.kinds {
        sql.push_str(" AND kind IN (");
        for (i, k) in kinds.iter().enumerate() {
            if i > 0 {
                sql.push(',');
            }
            sql.push('?');
            bind_vals.push(SqlValue::Text(k.clone()));
        }
        sql.push(')');
    }
    if let Some(ref statuses) = filter.statuses {
        sql.push_str(" AND status IN (");
        for (i, s) in statuses.iter().enumerate() {
            if i > 0 {
                sql.push(',');
            }
            sql.push('?');
            bind_vals.push(SqlValue::Text(s.clone()));
        }
        sql.push(')');
    } else if !filter.include_terminal {
        sql.push_str(" AND status IN ('pending_approval', 'approved_by_human', 'expired')");
    }

    if let Some(ref raw_cursor) = filter.cursor {
        let (ts, id) = decode_cursor(raw_cursor)?;
        sql.push_str(" AND (created_at < ? OR (created_at = ? AND run_id > ?))");
        bind_vals.push(SqlValue::Integer(ts as i64));
        bind_vals.push(SqlValue::Integer(ts as i64));
        bind_vals.push(SqlValue::Text(id));
    }

    sql.push_str(" ORDER BY created_at DESC, run_id ASC LIMIT ?");
    bind_vals.push(SqlValue::Integer((limit + 1) as i64));

    let mut stmt = conn
        .prepare(&sql)
        .map_err(PersistenceError::from)
        .map_err(PortError::from)?;
    let rows = stmt
        .query_map(params_from_iter(bind_vals), map_proposal_row)
        .map_err(PersistenceError::from)
        .map_err(PortError::from)?;

    let mut items = Vec::new();
    for r in rows {
        items.push(r.map_err(PersistenceError::from).map_err(PortError::from)?);
    }
    let next_cursor = if items.len() > limit {
        items.pop();
        items
            .last()
            .map(|last| encode_cursor(last.created_at_epoch_secs, &last.run_id))
    } else {
        None
    };
    Ok((items, next_cursor))
}

pub(super) fn sync_summaries_paged_impl(
    conn: &Connection,
    kinds: &[&str],
    cursor: Option<&str>,
    limit: usize,
) -> Result<(Vec<ProposalSyncSummary>, Option<String>), PortError> {
    if kinds.is_empty() {
        return Ok((Vec::new(), None));
    }
    let capped = limit.clamp(1, 500);
    let mut sql = String::from(
        "SELECT run_id, target_document_id, document_id IS NULL, kind, status, state_revision, created_at, expires_at
         FROM runtime_runs WHERE kind IN (",
    );
    let mut bind_vals: Vec<SqlValue> = Vec::new();
    for (i, k) in kinds.iter().enumerate() {
        if i > 0 {
            sql.push(',');
        }
        sql.push('?');
        bind_vals.push(SqlValue::Text((*k).to_string()));
    }
    sql.push(')');
    if let Some(raw_cursor) = cursor {
        let (ts, id) = decode_cursor(raw_cursor)?;
        sql.push_str(" AND (created_at < ? OR (created_at = ? AND run_id > ?))");
        bind_vals.push(SqlValue::Integer(ts as i64));
        bind_vals.push(SqlValue::Integer(ts as i64));
        bind_vals.push(SqlValue::Text(id));
    }
    sql.push_str(" ORDER BY created_at DESC, run_id ASC LIMIT ?");
    bind_vals.push(SqlValue::Integer((capped + 1) as i64));

    let mut stmt = conn
        .prepare(&sql)
        .map_err(PersistenceError::from)
        .map_err(PortError::from)?;
    let rows = stmt
        .query_map(params_from_iter(bind_vals), |row| {
            Ok(ProposalSyncSummary {
                run_id: row.get(0)?,
                target_document_id: row.get(1)?,
                is_pre_document_draft: row.get(2)?,
                kind: row.get(3)?,
                status: row.get(4)?,
                state_revision: u64::try_from(row.get::<_, i64>(5)?).unwrap_or(0),
                created_at_epoch_secs: u64::try_from(row.get::<_, i64>(6)?).unwrap_or(0),
                expires_at_epoch_secs: row
                    .get::<_, Option<i64>>(7)?
                    .and_then(|v| u64::try_from(v).ok()),
            })
        })
        .map_err(PersistenceError::from)
        .map_err(PortError::from)?;

    let mut items = Vec::new();
    for r in rows {
        items.push(r.map_err(PersistenceError::from).map_err(PortError::from)?);
    }
    let next_cursor = if items.len() > capped {
        items.pop();
        items
            .last()
            .map(|last| encode_cursor(last.created_at_epoch_secs, &last.run_id))
    } else {
        None
    };
    Ok((items, next_cursor))
}

pub(super) fn query_terminal_receipt_impl(
    conn: &Connection,
    run_id: &str,
) -> Result<Option<ProposalTerminalReceipt>, PersistenceError> {
    Ok(conn
        .query_row(
            "SELECT run_id, target_document_id, kind, terminal_status, state_revision,
                    proposer_actor, reviewer_actor, executor_actor, summary_redacted,
                    result_metadata_json, created_at, decided_at, retain_until
             FROM proposal_terminal_receipts WHERE run_id = ?1",
            params![run_id],
            |row| {
                let raw_meta: String = row.get(9)?;
                let meta = serde_json::from_str(&raw_meta).unwrap_or(serde_json::Value::Null);
                Ok(ProposalTerminalReceipt {
                    run_id: row.get(0)?,
                    target_document_id: row.get(1)?,
                    kind: row.get(2)?,
                    terminal_status: row.get(3)?,
                    state_revision: u64::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
                    proposer_actor: row.get(5)?,
                    reviewer_actor: row.get(6)?,
                    executor_actor: row.get(7)?,
                    summary_redacted: row.get(8)?,
                    result_metadata_json: meta,
                    created_at_epoch_secs: u64::try_from(row.get::<_, i64>(10)?).unwrap_or(0),
                    decided_at_epoch_secs: u64::try_from(row.get::<_, i64>(11)?).unwrap_or(0),
                    retain_until_epoch_secs: u64::try_from(row.get::<_, i64>(12)?).unwrap_or(0),
                })
            },
        )
        .optional()?)
}

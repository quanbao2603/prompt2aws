//! Artifact JSON redaction and SQLite row mappers for `runtime_runs` / proposals.

use p2a_ports::{ProposalRecord, RuntimeRunRecord, RuntimeRunSyncSummary};
use p2a_security::Redactor;

use crate::error::{persistence_error_codes, PersistenceError};

pub(in crate::sqlite) fn redact_artifact_json(
    val: &serde_json::Value,
) -> Result<String, PersistenceError> {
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

pub(in crate::sqlite) fn map_proposal_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<ProposalRecord> {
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

pub(in crate::sqlite) fn map_run_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<RuntimeRunRecord> {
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

pub(in crate::sqlite) fn map_run_sync_summary_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<RuntimeRunSyncSummary> {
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
}

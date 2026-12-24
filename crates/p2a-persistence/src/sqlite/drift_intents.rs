//! `DriftIntentRepository` SQLite implementation for durable `drift_sync` recovery (`ADR-013`).

use p2a_ports::{
    AuditEventRecord, DriftIntentRepository, DriftSyncIntentRecord, PortError, RunCasSpec,
};
use p2a_security::Redactor;
use rusqlite::{params, OptionalExtension};

use crate::error::{persistence_error_codes, PersistenceError};

use super::audit::{insert_audit_row, prepare_redacted_audit_row};
use super::runs::{apply_run_delete_cas_v6, insert_terminal_receipt_row};
use super::SqliteDbHandle;

/// Narrow SQLite repository implementing [`DriftIntentRepository`].
#[derive(Debug, Clone)]
pub struct SqliteDriftIntentRepo {
    db: SqliteDbHandle,
}

impl SqliteDriftIntentRepo {
    pub fn new(db: SqliteDbHandle) -> Self {
        Self { db }
    }
}

impl DriftIntentRepository for SqliteDriftIntentRepo {
    fn save_drift_intent(&self, intent: &DriftSyncIntentRecord) -> Result<(), PortError> {
        let mut safe_manifest = intent.bundle_manifest_json.clone();
        Redactor::new().redact_json_value(&mut safe_manifest);
        let manifest_json = serde_json::to_string(&safe_manifest).map_err(|err| {
            PortError::from(PersistenceError::coded(
                persistence_error_codes::SERIALIZATION_FAILED,
                err.to_string(),
            ))
        })?;
        self.db.with_immediate_tx(|conn| {
            conn.execute(
                "INSERT INTO drift_sync_intents (
                    intent_id, proposal_id, document_id, direction, target_rel_path,
                    expected_state_revision, bundle_manifest_json, intent_state,
                    created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    &intent.intent_id,
                    &intent.proposal_id,
                    &intent.document_id,
                    &intent.direction,
                    &intent.target_rel_path,
                    intent.expected_state_revision as i64,
                    &manifest_json,
                    &intent.intent_state,
                    intent.created_at_epoch_secs as i64,
                    intent.updated_at_epoch_secs as i64,
                ],
            )?;
            Ok(())
        })
    }

    fn update_drift_intent_state(
        &self,
        intent_id: &str,
        expected_state: &str,
        new_state: &str,
        updated_at_epoch_secs: u64,
    ) -> Result<(), PortError> {
        self.db.with_immediate_tx(|conn| {
            let changed = conn.execute(
                "UPDATE drift_sync_intents
                 SET intent_state = ?1, updated_at = ?2
                 WHERE intent_id = ?3 AND intent_state = ?4",
                params![
                    new_state,
                    updated_at_epoch_secs as i64,
                    intent_id,
                    expected_state
                ],
            )?;
            if changed != 1 {
                return Err(PersistenceError::coded(
                    persistence_error_codes::CONFLICT,
                    format!(
                        "drift_sync_intents CAS conflict on '{intent_id}': expected state '{expected_state}'"
                    ),
                ));
            }
            Ok(())
        })
    }

    fn list_pending_drift_intents(
        &self,
        limit: usize,
    ) -> Result<Vec<DriftSyncIntentRecord>, PortError> {
        let capped = limit.clamp(1, 200) as i64;
        self.db.with_read_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT intent_id, proposal_id, document_id, direction, target_rel_path,
                        expected_state_revision, bundle_manifest_json, intent_state,
                        created_at, updated_at
                 FROM drift_sync_intents
                 WHERE intent_state IN ('pending_fs', 'fs_promoted', 'recovery_required')
                 ORDER BY updated_at ASC, intent_id ASC
                 LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![capped], map_intent_row)?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok::<_, PersistenceError>(out)
        })
    }

    fn get_drift_intent(
        &self,
        intent_id: &str,
    ) -> Result<Option<DriftSyncIntentRecord>, PortError> {
        self.db.with_read_conn(|conn| {
            conn.query_row(
                "SELECT intent_id, proposal_id, document_id, direction, target_rel_path,
                        expected_state_revision, bundle_manifest_json, intent_state,
                        created_at, updated_at
                 FROM drift_sync_intents WHERE intent_id = ?1",
                params![intent_id],
                map_intent_row,
            )
            .optional()
            .map_err(PersistenceError::from)
        })
    }

    fn complete_drift_intent_with_run_cas(
        &self,
        intent_id: &str,
        expected_intent_state: &str,
        run_cas: RunCasSpec<'_>,
        audit_event: &AuditEventRecord,
    ) -> Result<(), PortError> {
        let prepared_audit = prepare_redacted_audit_row(audit_event).map_err(PortError::from)?;
        let target_doc_id = audit_event.document_id.as_deref().unwrap_or_default();
        self.db.with_immediate_tx(|conn| {
            apply_run_delete_cas_v6(
                conn,
                run_cas.run_id,
                target_doc_id,
                run_cas.expected_status,
                run_cas.expected_state_revision,
                run_cas.new_status,
                run_cas.now_epoch_secs,
            )?;
            if let Some(receipt) = run_cas.terminal_receipt {
                insert_terminal_receipt_row(conn, receipt)?;
            }
            insert_audit_row(conn, &prepared_audit)?;
            let changed = conn.execute(
                "UPDATE drift_sync_intents
                 SET intent_state = 'completed', updated_at = ?1
                 WHERE intent_id = ?2 AND intent_state = ?3",
                params![
                    run_cas.now_epoch_secs as i64,
                    intent_id,
                    expected_intent_state
                ],
            )?;
            if changed != 1 {
                return Err(PersistenceError::coded(
                    persistence_error_codes::CONFLICT,
                    format!(
                        "drift_sync_intents CAS conflict completing '{intent_id}': expected '{expected_intent_state}'"
                    ),
                ));
            }
            Ok(())
        })
    }
}

fn map_intent_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<DriftSyncIntentRecord> {
    let raw_manifest: String = row.get(6)?;
    let bundle_manifest_json =
        serde_json::from_str(&raw_manifest).unwrap_or(serde_json::Value::Null);
    Ok(DriftSyncIntentRecord {
        intent_id: row.get(0)?,
        proposal_id: row.get(1)?,
        document_id: row.get(2)?,
        direction: row.get(3)?,
        target_rel_path: row.get(4)?,
        expected_state_revision: u64::try_from(row.get::<_, i64>(5)?).unwrap_or(0),
        bundle_manifest_json,
        intent_state: row.get(7)?,
        created_at_epoch_secs: u64::try_from(row.get::<_, i64>(8)?).unwrap_or(0),
        updated_at_epoch_secs: u64::try_from(row.get::<_, i64>(9)?).unwrap_or(0),
    })
}

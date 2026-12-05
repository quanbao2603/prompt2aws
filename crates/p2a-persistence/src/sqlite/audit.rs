//! `AuditLogPort` implementation with mandatory secret redaction before persistence.

use p2a_ports::{AuditEventRecord, AuditLogPort, PortError};
use p2a_security::Redactor;
use rusqlite::{params, Connection};

use crate::error::{persistence_error_codes, PersistenceError};

use super::SqliteRepository;

pub(super) struct PreparedAuditRow {
    pub event_id: String,
    pub document_id: Option<String>,
    pub actor: String,
    pub safe_action: String,
    pub safe_status: String,
    pub details_json: String,
    pub created_at_epoch_secs: u64,
}

pub(super) fn prepare_redacted_audit_row(
    event: &AuditEventRecord,
) -> Result<PreparedAuditRow, PersistenceError> {
    let redactor = Redactor::new();
    let mut details = event.details_redacted.clone();
    redactor.redact_json_value(&mut details);
    let details_json = serde_json::to_string(&details).map_err(|err| {
        PersistenceError::coded(
            persistence_error_codes::SERIALIZATION_FAILED,
            err.to_string(),
        )
    })?;
    let (safe_action, _) = redactor.redact_text(&event.action);
    let (safe_status, _) = redactor.redact_text(&event.status);
    Ok(PreparedAuditRow {
        event_id: event.event_id.clone(),
        document_id: event.document_id.clone(),
        actor: event.actor.clone(),
        safe_action,
        safe_status,
        details_json,
        created_at_epoch_secs: event.created_at_epoch_secs,
    })
}

pub(super) fn insert_audit_row(
    conn: &Connection,
    prepared: &PreparedAuditRow,
) -> Result<(), PersistenceError> {
    conn.execute(
        "INSERT INTO audit_events
         (event_id, document_id, actor, action, status, details_redacted_json, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            &prepared.event_id,
            prepared.document_id.as_deref(),
            &prepared.actor,
            &prepared.safe_action,
            &prepared.safe_status,
            &prepared.details_json,
            prepared.created_at_epoch_secs as i64,
        ],
    )?;
    Ok(())
}

impl AuditLogPort for SqliteRepository {
    fn record_event(&self, event: &AuditEventRecord) -> Result<(), PortError> {
        let prepared = prepare_redacted_audit_row(event).map_err(PortError::from)?;
        let guard = self.lock_conn().map_err(PortError::from)?;
        insert_audit_row(&guard, &prepared).map_err(PortError::from)
    }

    fn list_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, PortError> {
        let capped = limit.clamp(1, 500) as i64;
        let guard = self.lock_conn().map_err(PortError::from)?;
        let mut out = Vec::new();

        if let Some(doc_id) = document_id {
            let mut stmt = guard
                .prepare(
                    "SELECT event_id, document_id, actor, action, status, details_redacted_json, created_at
                     FROM audit_events WHERE document_id = ?1
                     ORDER BY created_at DESC, event_id DESC LIMIT ?2",
                )
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?;
            let rows = stmt
                .query_map(params![doc_id, capped], map_audit_row)
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?;
            for r in rows {
                out.push(r.map_err(PersistenceError::from).map_err(PortError::from)?);
            }
        } else {
            let mut stmt = guard
                .prepare(
                    "SELECT event_id, document_id, actor, action, status, details_redacted_json, created_at
                     FROM audit_events ORDER BY created_at DESC, event_id DESC LIMIT ?1",
                )
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?;
            let rows = stmt
                .query_map(params![capped], map_audit_row)
                .map_err(PersistenceError::from)
                .map_err(PortError::from)?;
            for r in rows {
                out.push(r.map_err(PersistenceError::from).map_err(PortError::from)?);
            }
        }
        Ok(out)
    }
}

fn map_audit_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AuditEventRecord> {
    let details_raw: String = row.get(5)?;
    let details_redacted = serde_json::from_str(&details_raw).unwrap_or(serde_json::Value::Null);
    Ok(AuditEventRecord {
        event_id: row.get(0)?,
        document_id: row.get(1)?,
        actor: row.get(2)?,
        action: row.get(3)?,
        status: row.get(4)?,
        details_redacted,
        created_at_epoch_secs: u64::try_from(row.get::<_, i64>(6)?).unwrap_or(0),
    })
}

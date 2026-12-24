//! `AuditLogPort` implementation with mandatory secret redaction before persistence.

use p2a_ports::{AuditEventRecord, AuditLogPort, PortError};
use p2a_security::Redactor;
use rusqlite::{params, Connection};

use crate::error::{persistence_error_codes, PersistenceError};

use super::SqliteDbHandle;

/// Narrow SQLite repository implementing [`AuditLogPort`].
#[derive(Debug, Clone)]
pub struct SqliteAuditRepo {
    db: SqliteDbHandle,
}

impl SqliteAuditRepo {
    pub fn new(db: SqliteDbHandle) -> Self {
        Self { db }
    }
}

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

impl AuditLogPort for SqliteAuditRepo {
    fn record_event(&self, event: &AuditEventRecord) -> Result<(), PortError> {
        let prepared = prepare_redacted_audit_row(event).map_err(PortError::from)?;
        self.db
            .with_write_conn(|conn| insert_audit_row(conn, &prepared))
    }

    fn list_events(
        &self,
        document_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<AuditEventRecord>, PortError> {
        let capped = limit.clamp(1, 500) as i64;
        self.db.with_read_conn(|conn| {
            let mut out = Vec::new();
            if let Some(doc_id) = document_id {
                let mut stmt = conn.prepare(
                    "SELECT event_id, document_id, actor, action, status, details_redacted_json, created_at
                     FROM audit_events WHERE document_id = ?1
                     ORDER BY created_at DESC, event_id DESC LIMIT ?2",
                )?;
                let rows = stmt.query_map(params![doc_id, capped], map_audit_row)?;
                for r in rows {
                    out.push(r?);
                }
            } else {
                let mut stmt = conn.prepare(
                    "SELECT event_id, document_id, actor, action, status, details_redacted_json, created_at
                     FROM audit_events ORDER BY created_at DESC, event_id DESC LIMIT ?1",
                )?;
                let rows = stmt.query_map(params![capped], map_audit_row)?;
                for r in rows {
                    out.push(r?);
                }
            }
            Ok::<_, PersistenceError>(out)
        })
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

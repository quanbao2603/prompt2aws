//! Shared row preparation, optimistic-concurrency CAS, and history-cursor persistence helpers.

use p2a_ports::{
    AuditEventRecord, DocumentHistoryCursor, DocumentSummary, DocumentVersionRecord, PortError,
    MAX_REDO_STACK,
};
use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{persistence_error_codes, PersistenceError};

use super::super::PreparedDocument;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MissingRevisionPolicy {
    Conflict,
    NotFound,
}

/// Shared optimistic-concurrency check on `documents.document_revision` used across
/// document writes, deletes, cursor transitions, and version restores.
pub(super) fn verify_revision_cas(
    conn: &Connection,
    doc_id: &str,
    expected_rev: Option<u64>,
    missing_policy: MissingRevisionPolicy,
    operation: &str,
) -> Result<(), PersistenceError> {
    let existing_rev: Option<i64> = conn
        .query_row(
            "SELECT document_revision FROM documents WHERE id = ?1",
            params![doc_id],
            |row| row.get(0),
        )
        .optional()?;

    match (expected_rev, existing_rev) {
        (None, Some(cur)) => Err(PersistenceError::coded(
            persistence_error_codes::CONFLICT,
            format!("document '{doc_id}' already exists at revision {cur}"),
        )),
        (Some(expected), None) => match missing_policy {
            MissingRevisionPolicy::NotFound => Err(PersistenceError::coded(
                persistence_error_codes::NOT_FOUND,
                format!("document '{doc_id}' not found"),
            )),
            MissingRevisionPolicy::Conflict => Err(PersistenceError::coded(
                persistence_error_codes::CONFLICT,
                format!("document '{doc_id}' does not exist (expected revision {expected})"),
            )),
        },
        (Some(expected), Some(actual)) if actual as u64 != expected => Err(PersistenceError::coded(
            persistence_error_codes::CONFLICT,
            format!(
                "optimistic concurrency conflict {operation} '{doc_id}': expected revision {expected}, actual {actual}"
            ),
        )),
        _ => Ok(()),
    }
}

pub(super) fn delete_document_row_cas(
    conn: &Connection,
    doc_id: &str,
    expected_revision: u64,
) -> Result<(), PersistenceError> {
    let affected = conn.execute(
        "DELETE FROM documents WHERE id = ?1 AND document_revision = ?2",
        params![doc_id, expected_revision as i64],
    )?;
    if affected == 0 {
        return Err(PersistenceError::coded(
            persistence_error_codes::CONFLICT,
            format!("document '{doc_id}' revision changed concurrently during delete"),
        ));
    }
    Ok(())
}

pub(super) fn validate_revision_increment(
    doc_id: &str,
    new_rev: u64,
    expected_rev: Option<u64>,
) -> Result<(), PortError> {
    if let Some(exp) = expected_rev {
        if exp.checked_add(1) != Some(new_rev) {
            return Err(PortError::conflict(format!(
                "document '{doc_id}' revision {new_rev} must equal expected_rev + 1 ({})",
                exp.saturating_add(1)
            )));
        }
    }
    Ok(())
}

pub(super) fn resolve_commit_timestamp(
    version_snapshot: Option<&DocumentVersionRecord>,
    audit_event: Option<&AuditEventRecord>,
    run_cas: Option<(&str, &str, &str, u64)>,
) -> u64 {
    version_snapshot
        .map(|v| v.created_at_epoch_secs)
        .or_else(|| audit_event.map(|e| e.created_at_epoch_secs))
        .or_else(|| run_cas.map(|(_, _, _, ts)| ts))
        .unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
        })
}

pub(super) fn upsert_document_row(
    conn: &Connection,
    prepared: &PreparedDocument,
    updated_at_epoch_secs: u64,
) -> Result<(), PersistenceError> {
    conn.execute(
        "INSERT INTO documents (id, title, schema_version, spec_revision, document_revision, topology_fp, full_fp, canonical_json, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(id) DO UPDATE SET
           title = excluded.title,
           schema_version = excluded.schema_version,
           spec_revision = excluded.spec_revision,
           document_revision = excluded.document_revision,
           topology_fp = excluded.topology_fp,
           full_fp = excluded.full_fp,
           canonical_json = excluded.canonical_json,
           updated_at = excluded.updated_at",
        params![
            &prepared.canonical.meta.id,
            &prepared.canonical.meta.title,
            i64::from(prepared.canonical.schema_version),
            &prepared.canonical.spec_revision,
            prepared.canonical.document_revision as i64,
            &prepared.topo_fp,
            &prepared.full_fp,
            &prepared.json,
            updated_at_epoch_secs as i64,
        ],
    )?;
    Ok(())
}

pub(super) fn build_document_summary(
    prepared: PreparedDocument,
    updated_at_epoch_secs: u64,
) -> DocumentSummary {
    DocumentSummary {
        id: prepared.canonical.meta.id,
        title: prepared.canonical.meta.title,
        schema_version: prepared.canonical.schema_version,
        spec_revision: prepared.canonical.spec_revision,
        document_revision: prepared.canonical.document_revision,
        topology_fingerprint: prepared.topo_fp,
        full_fingerprint: prepared.full_fp,
        updated_at_epoch_secs,
    }
}

pub(super) fn map_document_summary_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<DocumentSummary> {
    Ok(DocumentSummary {
        id: row.get(0)?,
        title: row.get(1)?,
        schema_version: u32::try_from(row.get::<_, i64>(2)?).unwrap_or(1),
        spec_revision: row.get(3)?,
        document_revision: u64::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
        topology_fingerprint: row.get(5)?,
        full_fingerprint: row.get(6)?,
        updated_at_epoch_secs: u64::try_from(row.get::<_, i64>(7)?).unwrap_or(0),
    })
}

pub(super) fn ensure_history_cursor_row(
    conn: &Connection,
    document_id: &str,
    updated_at: u64,
) -> Result<(), PersistenceError> {
    conn.execute(
        "INSERT OR IGNORE INTO document_history_cursor
         (document_id, current_version_id, redo_stack_json, updated_at)
         VALUES (?1, NULL, '[]', ?2)",
        params![document_id, updated_at as i64],
    )?;
    Ok(())
}

pub(super) fn upsert_history_cursor_row(
    conn: &Connection,
    cursor: &DocumentHistoryCursor,
    updated_at: u64,
) -> Result<(), PersistenceError> {
    let mut clamped = cursor.clone();
    clamped.clamp_redo_stack();
    let redo_json = serde_json::to_string(&clamped.redo_stack).map_err(|err| {
        PersistenceError::coded(
            persistence_error_codes::SERIALIZATION_FAILED,
            format!("failed serializing redo_stack_json: {err}"),
        )
    })?;
    conn.execute(
        "INSERT INTO document_history_cursor
         (document_id, current_version_id, redo_stack_json, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(document_id) DO UPDATE SET
           current_version_id = excluded.current_version_id,
           redo_stack_json = excluded.redo_stack_json,
           updated_at = excluded.updated_at",
        params![
            &clamped.document_id,
            clamped.current_version_id.as_deref(),
            &redo_json,
            updated_at as i64,
        ],
    )?;
    Ok(())
}

pub(super) fn read_history_cursor_row(
    conn: &Connection,
    document_id: &str,
) -> Result<Option<DocumentHistoryCursor>, PersistenceError> {
    let row: Option<(String, Option<String>, String)> = conn
        .query_row(
            "SELECT document_id, current_version_id, redo_stack_json
             FROM document_history_cursor WHERE document_id = ?1",
            params![document_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    match row {
        Some((doc_id, current_version_id, redo_json)) => {
            let mut redo_stack: Vec<String> = serde_json::from_str(&redo_json).map_err(|err| {
                PersistenceError::coded(
                    persistence_error_codes::SERIALIZATION_FAILED,
                    format!("failed parsing redo_stack_json for '{doc_id}': {err}"),
                )
            })?;
            if redo_stack.len() > MAX_REDO_STACK {
                redo_stack.truncate(MAX_REDO_STACK);
            }
            Ok(Some(DocumentHistoryCursor {
                document_id: doc_id,
                current_version_id,
                redo_stack,
            }))
        }
        None => Ok(None),
    }
}

pub(super) struct VersionInsertMeta<'a> {
    pub(super) version_id: &'a str,
    pub(super) parent_version_id: Option<&'a str>,
    pub(super) actor: &'a str,
    pub(super) summary: &'a str,
    pub(super) created_at_epoch_secs: u64,
}

pub(super) fn version_id_hash(doc_id: &str, rev: u64, full_fp: &str, created_at: u64) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(doc_id.as_bytes());
    h.update(b"|");
    h.update(rev.to_string().as_bytes());
    h.update(b"|");
    h.update(full_fp.as_bytes());
    h.update(b"|");
    h.update(created_at.to_string().as_bytes());
    let hex_str = hex::encode(h.finalize());
    let short: String = hex_str.chars().take(16).collect();
    format!("ver_{rev}_{short}")
}

pub(super) fn insert_version_record_row(
    conn: &Connection,
    prepared: &PreparedDocument,
    ver: &DocumentVersionRecord,
) -> Result<String, PersistenceError> {
    let version_id = ver.version_id.clone().unwrap_or_else(|| {
        version_id_hash(
            &prepared.canonical.meta.id,
            prepared.canonical.document_revision,
            &prepared.full_fp,
            ver.created_at_epoch_secs,
        )
    });
    let meta = VersionInsertMeta {
        version_id: &version_id,
        parent_version_id: ver.parent_version_id.as_deref(),
        actor: &ver.actor,
        summary: &ver.summary,
        created_at_epoch_secs: ver.created_at_epoch_secs,
    };
    insert_version_row(conn, prepared, &meta)?;
    Ok(version_id)
}

pub(super) fn insert_version_row(
    conn: &Connection,
    prepared: &PreparedDocument,
    meta: &VersionInsertMeta<'_>,
) -> Result<(), PersistenceError> {
    conn.execute(
        "INSERT INTO document_versions
         (version_id, document_id, document_revision, parent_version_id, actor, summary, topology_fp, full_fp, snapshot_json, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            meta.version_id,
            &prepared.canonical.meta.id,
            prepared.canonical.document_revision as i64,
            meta.parent_version_id,
            meta.actor,
            meta.summary,
            &prepared.topo_fp,
            &prepared.full_fp,
            &prepared.json,
            meta.created_at_epoch_secs as i64,
        ],
    )?;
    Ok(())
}

//! `VersionRepository` implementation and immutable snapshot/restore helpers.

use p2a_ports::{
    DocumentHistoryCursor, DocumentVersionRecord, DocumentVersionSnapshot, DocumentVersionSummary,
    PortError, VersionRepository,
};
use p2a_schema::{parse_json, parse_json_with_report, ArchitectureDocument};
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

use crate::error::{persistence_error_codes, PersistenceError};

use super::history_cursor::{read_history_cursor_row, upsert_history_cursor_row};
use super::{prepare_document, PreparedDocument, SqliteRepository};

struct VersionInsertMeta<'a> {
    version_id: &'a str,
    parent_version_id: Option<&'a str>,
    actor: &'a str,
    summary: &'a str,
    created_at_epoch_secs: u64,
}

pub(super) fn version_id_hash(doc_id: &str, rev: u64, full_fp: &str, created_at: u64) -> String {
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

fn insert_version_row(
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

impl VersionRepository for SqliteRepository {
    fn create_version(
        &self,
        doc: &ArchitectureDocument,
        parent_version_id: Option<&str>,
        actor: &str,
        summary: &str,
        created_at_epoch_secs: u64,
    ) -> Result<DocumentVersionSummary, PortError> {
        let prepared = prepare_document(doc).map_err(PortError::from)?;
        let version_id = version_id_hash(
            &prepared.canonical.meta.id,
            prepared.canonical.document_revision,
            &prepared.full_fp,
            created_at_epoch_secs,
        );
        self.with_immediate_tx(|conn| {
            let meta = VersionInsertMeta {
                version_id: &version_id,
                parent_version_id,
                actor,
                summary,
                created_at_epoch_secs,
            };
            insert_version_row(conn, &prepared, &meta)?;
            upsert_history_cursor_row(
                conn,
                &DocumentHistoryCursor {
                    document_id: prepared.canonical.meta.id.clone(),
                    current_version_id: Some(version_id.clone()),
                    redo_stack: Vec::new(),
                },
                created_at_epoch_secs,
            )?;

            Ok(DocumentVersionSummary {
                version_id,
                document_id: prepared.canonical.meta.id,
                document_revision: prepared.canonical.document_revision,
                parent_version_id: parent_version_id.map(str::to_string),
                actor: actor.to_string(),
                summary: summary.to_string(),
                topology_fingerprint: prepared.topo_fp,
                full_fingerprint: prepared.full_fp,
                created_at_epoch_secs,
            })
        })
    }

    fn list_versions(&self, document_id: &str) -> Result<Vec<DocumentVersionSummary>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        let mut stmt = guard
            .prepare(
                "SELECT version_id, document_id, document_revision, parent_version_id, actor, summary, topology_fp, full_fp, created_at
                 FROM document_versions WHERE document_id = ?1
                 ORDER BY document_revision DESC, created_at DESC, version_id DESC",
            )
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;

        let rows = stmt
            .query_map(params![document_id], map_version_summary_row)
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(PersistenceError::from).map_err(PortError::from)?);
        }
        Ok(out)
    }

    fn get_version_snapshot(
        &self,
        document_id: &str,
        version_id: &str,
    ) -> Result<Option<DocumentVersionSnapshot>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        let row: Option<(DocumentVersionSummary, String)> = guard
            .query_row(
                "SELECT version_id, document_id, document_revision, parent_version_id, actor, summary, topology_fp, full_fp, created_at, snapshot_json
                 FROM document_versions WHERE document_id = ?1 AND version_id = ?2",
                params![document_id, version_id],
                |row| Ok((map_version_summary_row(row)?, row.get::<_, String>(9)?)),
            )
            .optional()
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;

        match row {
            Some((meta, json)) => {
                let (document, _report) = parse_json_with_report(&json).map_err(|err| {
                    PortError::not_supported(format!("VERSION_SNAPSHOT_UNSUPPORTED: {err}"))
                })?;
                Ok(Some(DocumentVersionSnapshot { meta, document }))
            }
            None => Ok(None),
        }
    }

    fn get_history_cursor(
        &self,
        document_id: &str,
    ) -> Result<Option<DocumentHistoryCursor>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        read_history_cursor_row(&guard, document_id).map_err(PortError::from)
    }

    fn restore_version(
        &self,
        expected_revision: u64,
        document_id: &str,
        version_id: &str,
        actor: &str,
        now_epoch_secs: u64,
    ) -> Result<(ArchitectureDocument, DocumentVersionSummary), PortError> {
        // Atomic single-transaction restore (Refactor R4): reads snapshot, verifies CAS
        // on `expected_revision`, updates `documents`, and appends the new head version
        // in one `BEGIN IMMEDIATE ... COMMIT` transaction so crashes leave zero half-state.
        self.with_immediate_tx(|conn| {
            let json = load_version_snapshot_json(conn, document_id, version_id)?;
            verify_restore_document_cas(conn, document_id, expected_revision)?;
            let prior_parent = read_history_cursor_row(conn, document_id)?
                .and_then(|c| c.current_version_id)
                .or_else(|| Some(version_id.to_string()));
            let mut restored = parse_json(&json).map_err(|err| {
                PersistenceError::coded(
                    persistence_error_codes::SERIALIZATION_FAILED,
                    err.to_string(),
                )
            })?;
            restored.document_revision = expected_revision.saturating_add(1);
            let prepared = prepare_document(&restored)?;

            update_restored_document_row(conn, &prepared, expected_revision, now_epoch_secs)?;

            let new_version_id = version_id_hash(
                &prepared.canonical.meta.id,
                prepared.canonical.document_revision,
                &prepared.full_fp,
                now_epoch_secs,
            );
            let summary_text = format!("Restored snapshot '{version_id}'");
            let meta = VersionInsertMeta {
                version_id: &new_version_id,
                parent_version_id: prior_parent.as_deref(),
                actor,
                summary: &summary_text,
                created_at_epoch_secs: now_epoch_secs,
            };
            insert_version_row(conn, &prepared, &meta)?;
            upsert_history_cursor_row(
                conn,
                &DocumentHistoryCursor {
                    document_id: prepared.canonical.meta.id.clone(),
                    current_version_id: Some(new_version_id.clone()),
                    redo_stack: Vec::new(),
                },
                now_epoch_secs,
            )?;

            let ver_summary = DocumentVersionSummary {
                version_id: new_version_id,
                document_id: prepared.canonical.meta.id.clone(),
                document_revision: prepared.canonical.document_revision,
                parent_version_id: prior_parent,
                actor: actor.to_string(),
                summary: summary_text,
                topology_fingerprint: prepared.topo_fp,
                full_fingerprint: prepared.full_fp,
                created_at_epoch_secs: now_epoch_secs,
            };
            Ok((prepared.canonical, ver_summary))
        })
    }
}

fn load_version_snapshot_json(
    conn: &Connection,
    document_id: &str,
    version_id: &str,
) -> Result<String, PersistenceError> {
    let snap_json: Option<String> = conn
        .query_row(
            "SELECT snapshot_json FROM document_versions WHERE document_id = ?1 AND version_id = ?2",
            params![document_id, version_id],
            |row| row.get(0),
        )
        .optional()?;
    snap_json.ok_or_else(|| {
        PersistenceError::coded(
            persistence_error_codes::NOT_FOUND,
            format!("version '{version_id}' not found for document '{document_id}'"),
        )
    })
}

fn verify_restore_document_cas(
    conn: &Connection,
    document_id: &str,
    expected_revision: u64,
) -> Result<(), PersistenceError> {
    let existing_rev: Option<i64> = conn
        .query_row(
            "SELECT document_revision FROM documents WHERE id = ?1",
            params![document_id],
            |row| row.get(0),
        )
        .optional()?;
    match existing_rev {
        Some(actual) if actual as u64 == expected_revision => Ok(()),
        Some(actual) => Err(PersistenceError::coded(
            persistence_error_codes::CONFLICT,
            format!(
                "restore CAS conflict on '{document_id}': expected revision {expected_revision}, actual {actual}"
            ),
        )),
        None => Err(PersistenceError::coded(
            persistence_error_codes::NOT_FOUND,
            format!("document '{document_id}' not found"),
        )),
    }
}

fn update_restored_document_row(
    conn: &Connection,
    prepared: &PreparedDocument,
    expected_revision: u64,
    now_epoch_secs: u64,
) -> Result<(), PersistenceError> {
    conn.execute(
        "UPDATE documents SET
           title = ?2,
           schema_version = ?3,
           spec_revision = ?4,
           document_revision = ?5,
           topology_fp = ?6,
           full_fp = ?7,
           canonical_json = ?8,
           updated_at = ?9
         WHERE id = ?1 AND document_revision = ?10",
        params![
            &prepared.canonical.meta.id,
            &prepared.canonical.meta.title,
            i64::from(prepared.canonical.schema_version),
            &prepared.canonical.spec_revision,
            prepared.canonical.document_revision as i64,
            &prepared.topo_fp,
            &prepared.full_fp,
            &prepared.json,
            now_epoch_secs as i64,
            expected_revision as i64,
        ],
    )?;
    Ok(())
}

fn map_version_summary_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<DocumentVersionSummary> {
    Ok(DocumentVersionSummary {
        version_id: row.get(0)?,
        document_id: row.get(1)?,
        document_revision: u64::try_from(row.get::<_, i64>(2)?).unwrap_or(0),
        parent_version_id: row.get(3)?,
        actor: row.get(4)?,
        summary: row.get(5)?,
        topology_fingerprint: row.get(6)?,
        full_fingerprint: row.get(7)?,
        created_at_epoch_secs: u64::try_from(row.get::<_, i64>(8)?).unwrap_or(0),
    })
}

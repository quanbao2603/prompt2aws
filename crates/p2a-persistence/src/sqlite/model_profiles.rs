//! `ModelProfileMetadataRepository` SQLite implementation (`WL-2`, zero secret columns).

use p2a_ports::{ModelProfileMetadataRecord, ModelProfileMetadataRepository, PortError};
use rusqlite::{params, OptionalExtension};

use crate::error::PersistenceError;

use super::SqliteRepository;

impl ModelProfileMetadataRepository for SqliteRepository {
    fn list_metadata(&self) -> Result<Vec<ModelProfileMetadataRecord>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        let mut stmt = guard
            .prepare(
                "SELECT id, provider_preset, protocol, model_id, base_url, sort_order, created_at_ms, updated_at_ms
                 FROM model_profiles
                 ORDER BY sort_order ASC, created_at_ms ASC, id ASC",
            )
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;
        let rows = stmt
            .query_map([], map_model_profile_row)
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(
                row.map_err(PersistenceError::from)
                    .map_err(PortError::from)?,
            );
        }
        Ok(out)
    }

    fn get_metadata(&self, id: &str) -> Result<Option<ModelProfileMetadataRecord>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        guard
            .query_row(
                "SELECT id, provider_preset, protocol, model_id, base_url, sort_order, created_at_ms, updated_at_ms
                 FROM model_profiles
                 WHERE id = ?1",
                params![id],
                map_model_profile_row,
            )
            .optional()
            .map_err(PersistenceError::from)
            .map_err(PortError::from)
    }

    fn upsert_metadata(&self, record: &ModelProfileMetadataRecord) -> Result<(), PortError> {
        self.with_immediate_tx(|conn| {
            conn.execute(
                "INSERT INTO model_profiles
                 (id, provider_preset, protocol, model_id, base_url, sort_order, created_at_ms, updated_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(id) DO UPDATE SET
                     provider_preset = excluded.provider_preset,
                     protocol = excluded.protocol,
                     model_id = excluded.model_id,
                     base_url = excluded.base_url,
                     sort_order = excluded.sort_order,
                     updated_at_ms = excluded.updated_at_ms",
                params![
                    &record.id,
                    &record.provider_preset,
                    &record.protocol,
                    &record.model_id,
                    record.base_url.as_deref(),
                    record.sort_order,
                    i64::try_from(record.created_at_ms).unwrap_or(i64::MAX),
                    i64::try_from(record.updated_at_ms).unwrap_or(i64::MAX),
                ],
            )?;
            Ok(())
        })
    }

    fn delete_metadata(&self, id: &str) -> Result<bool, PortError> {
        self.with_immediate_tx(|conn| {
            let deleted = conn.execute("DELETE FROM model_profiles WHERE id = ?1", params![id])?;
            Ok(deleted > 0)
        })
    }
}

fn map_model_profile_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ModelProfileMetadataRecord> {
    Ok(ModelProfileMetadataRecord {
        id: row.get(0)?,
        provider_preset: row.get(1)?,
        protocol: row.get(2)?,
        model_id: row.get(3)?,
        base_url: row.get(4)?,
        sort_order: row.get(5)?,
        created_at_ms: u64::try_from(row.get::<_, i64>(6)?).unwrap_or(0),
        updated_at_ms: u64::try_from(row.get::<_, i64>(7)?).unwrap_or(0),
    })
}

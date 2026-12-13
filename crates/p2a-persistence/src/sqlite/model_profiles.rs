//! `ModelProfileMetadataRepository` SQLite implementation (`WL-2`, zero secret columns).

use p2a_ports::{
    ModelProfileMetadataRecord, ModelProfileMetadataRepository, PortError, ReasoningEffort,
};
use rusqlite::{params, OptionalExtension};

use crate::error::PersistenceError;

use super::SqliteRepository;

impl ModelProfileMetadataRepository for SqliteRepository {
    fn list_metadata(&self) -> Result<Vec<ModelProfileMetadataRecord>, PortError> {
        let guard = self.lock_conn().map_err(PortError::from)?;
        let mut stmt = guard
            .prepare(
                "SELECT id, provider_preset, protocol, model_id, base_url, reasoning_effort, max_output_tokens, sort_order, created_at_ms, updated_at_ms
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
                "SELECT id, provider_preset, protocol, model_id, base_url, reasoning_effort, max_output_tokens, sort_order, created_at_ms, updated_at_ms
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
        let effort = record
            .reasoning_effort
            .filter(|e| *e != ReasoningEffort::Auto)
            .map(|e| e.as_str());
        let max_tokens = record.max_output_tokens.map(i64::from);
        self.with_immediate_tx(|conn| {
            conn.execute(
                "INSERT INTO model_profiles
                 (id, provider_preset, protocol, model_id, base_url, reasoning_effort, max_output_tokens, sort_order, created_at_ms, updated_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(id) DO UPDATE SET
                     provider_preset = excluded.provider_preset,
                     protocol = excluded.protocol,
                     model_id = excluded.model_id,
                     base_url = excluded.base_url,
                     reasoning_effort = excluded.reasoning_effort,
                     max_output_tokens = excluded.max_output_tokens,
                     sort_order = excluded.sort_order,
                     updated_at_ms = excluded.updated_at_ms",
                params![
                    &record.id,
                    &record.provider_preset,
                    &record.protocol,
                    &record.model_id,
                    record.base_url.as_deref(),
                    effort,
                    max_tokens,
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
    let raw_effort: Option<String> = row.get(5)?;
    let reasoning_effort = raw_effort
        .as_deref()
        .and_then(ReasoningEffort::parse)
        .filter(|e| *e != ReasoningEffort::Auto);
    let raw_max_tokens: Option<i64> = row.get(6)?;
    let max_output_tokens = raw_max_tokens
        .and_then(|v| u32::try_from(v).ok())
        .filter(|v| *v > 0);
    Ok(ModelProfileMetadataRecord {
        id: row.get(0)?,
        provider_preset: row.get(1)?,
        protocol: row.get(2)?,
        model_id: row.get(3)?,
        base_url: row.get(4)?,
        reasoning_effort,
        max_output_tokens,
        sort_order: row.get(7)?,
        created_at_ms: u64::try_from(row.get::<_, i64>(8)?).unwrap_or(0),
        updated_at_ms: u64::try_from(row.get::<_, i64>(9)?).unwrap_or(0),
    })
}

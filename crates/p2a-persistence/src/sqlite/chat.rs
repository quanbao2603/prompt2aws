//! `ChatHistoryRepository` implementation with mandatory secret redaction and 100-row FIFO pruning.

use p2a_ports::{ChatHistoryRepository, ChatMessageRecord, PortError};
use p2a_security::Redactor;
use rusqlite::params;

use crate::error::PersistenceError;

use super::SqliteRepository;

const MAX_CHAT_MESSAGES_PER_DOCUMENT: i64 = 100;

impl ChatHistoryRepository for SqliteRepository {
    fn append_message(&self, msg: &ChatMessageRecord) -> Result<(), PortError> {
        let (safe_content, _) = Redactor::new().redact_text(&msg.content_redacted);
        let safe_role = normalize_role(&msg.role);
        self.with_immediate_tx(|conn| {
            conn.execute(
                "INSERT INTO ai_chat_messages
                 (message_id, document_id, role, content_redacted, proposal_id, model_id, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    &msg.message_id,
                    &msg.document_id,
                    safe_role,
                    &safe_content,
                    msg.proposal_id.as_deref(),
                    msg.model_id.as_deref(),
                    msg.created_at as i64,
                ],
            )?;
            conn.execute(
                "DELETE FROM ai_chat_messages
                 WHERE document_id = ?1
                   AND rowid NOT IN (
                       SELECT rowid FROM ai_chat_messages
                       WHERE document_id = ?1
                       ORDER BY created_at DESC, rowid DESC
                       LIMIT ?2
                   )",
                params![&msg.document_id, MAX_CHAT_MESSAGES_PER_DOCUMENT],
            )?;
            Ok(())
        })
    }

    fn list_messages(
        &self,
        document_id: &str,
        limit: usize,
    ) -> Result<Vec<ChatMessageRecord>, PortError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let capped = limit.clamp(1, 500) as i64;
        let guard = self.lock_conn().map_err(PortError::from)?;
        let mut stmt = guard
            .prepare(
                "SELECT message_id, document_id, role, content_redacted, proposal_id, model_id, created_at
                 FROM (
                     SELECT message_id, document_id, role, content_redacted, proposal_id, model_id, created_at, rowid AS _rid
                     FROM ai_chat_messages
                     WHERE document_id = ?1
                     ORDER BY created_at DESC, rowid DESC
                     LIMIT ?2
                 )
                 ORDER BY created_at ASC, _rid ASC",
            )
            .map_err(PersistenceError::from)
            .map_err(PortError::from)?;
        let rows = stmt
            .query_map(params![document_id, capped], map_chat_row)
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

    fn clear_messages(&self, document_id: &str) -> Result<usize, PortError> {
        self.with_immediate_tx(|conn| {
            let deleted = conn.execute(
                "DELETE FROM ai_chat_messages WHERE document_id = ?1",
                params![document_id],
            )?;
            Ok(deleted)
        })
    }
}

fn normalize_role(role: &str) -> &'static str {
    match role.trim().to_ascii_lowercase().as_str() {
        "assistant" => "assistant",
        "system" => "system",
        _ => "user",
    }
}

fn map_chat_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ChatMessageRecord> {
    Ok(ChatMessageRecord {
        message_id: row.get(0)?,
        document_id: row.get(1)?,
        role: row.get(2)?,
        content_redacted: row.get(3)?,
        proposal_id: row.get(4)?,
        model_id: row.get(5)?,
        created_at: u64::try_from(row.get::<_, i64>(6)?).unwrap_or(0),
    })
}

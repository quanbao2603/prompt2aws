-- prompt2aws local-first SQLite schema migration v7 (F-R17-06)
-- Adds persistent logical undo/redo cursor per document.
-- current_version_id is nullable (TEXT NULL) so 0-version documents backfill safely.

CREATE TABLE IF NOT EXISTS document_history_cursor (
    document_id TEXT PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,
    current_version_id TEXT NULL,
    redo_stack_json TEXT NOT NULL DEFAULT '[]',
    updated_at INTEGER NOT NULL
);

INSERT OR IGNORE INTO document_history_cursor (
    document_id,
    current_version_id,
    redo_stack_json,
    updated_at
)
SELECT
    d.id,
    (
        SELECT v.version_id
        FROM document_versions v
        WHERE v.document_id = d.id
        ORDER BY v.document_revision DESC, v.created_at DESC, v.version_id DESC
        LIMIT 1
    ),
    '[]',
    d.updated_at
FROM documents d;

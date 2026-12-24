-- prompt2aws local-first SQLite schema migration v3
-- Adds persistent redacted per-document AI chat history with FIFO pruning support.

CREATE TABLE IF NOT EXISTS ai_chat_messages (
    message_id TEXT PRIMARY KEY,
    document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    role TEXT NOT NULL,
    content_redacted TEXT NOT NULL,
    proposal_id TEXT,
    model_id TEXT,
    created_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_ai_chat_messages_doc_time
    ON ai_chat_messages(document_id, created_at ASC);

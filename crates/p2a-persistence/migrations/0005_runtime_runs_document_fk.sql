-- prompt2aws local-first SQLite schema migration v5
-- Rebuilds runtime_runs with FOREIGN KEY(document_id) REFERENCES documents(id) ON DELETE CASCADE.
-- PRAGMA foreign_keys = OFF is executed by migrations.rs before BEGIN IMMEDIATE so orphan rows migrate cleanly.

CREATE TABLE IF NOT EXISTS runtime_runs_new (
    run_id TEXT PRIMARY KEY,
    document_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    document_revision INTEGER NOT NULL,
    fingerprint TEXT NOT NULL,
    engine_version TEXT NOT NULL,
    status TEXT NOT NULL,
    artifact_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER,
    updated_at_epoch_secs INTEGER,
    FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE CASCADE
);

INSERT INTO runtime_runs_new (
    run_id,
    document_id,
    kind,
    document_revision,
    fingerprint,
    engine_version,
    status,
    artifact_json,
    created_at,
    expires_at,
    updated_at_epoch_secs
)
SELECT
    run_id,
    document_id,
    kind,
    document_revision,
    fingerprint,
    engine_version,
    status,
    artifact_json,
    created_at,
    expires_at,
    updated_at_epoch_secs
FROM runtime_runs;

DROP TABLE runtime_runs;

ALTER TABLE runtime_runs_new RENAME TO runtime_runs;

CREATE INDEX IF NOT EXISTS idx_runtime_runs_doc_kind
    ON runtime_runs(document_id, kind, created_at DESC);

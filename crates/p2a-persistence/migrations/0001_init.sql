-- prompt2aws local-first SQLite schema migration v1
-- WAL mode and foreign_keys=ON are enforced at connection open time.

CREATE TABLE IF NOT EXISTS schema_migrations (
    version INTEGER PRIMARY KEY,
    checksum TEXT NOT NULL,
    applied_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS documents (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    schema_version INTEGER NOT NULL,
    spec_revision TEXT NOT NULL,
    document_revision INTEGER NOT NULL,
    topology_fp TEXT NOT NULL,
    full_fp TEXT NOT NULL,
    canonical_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS document_versions (
    version_id TEXT PRIMARY KEY,
    document_id TEXT NOT NULL,
    document_revision INTEGER NOT NULL,
    parent_version_id TEXT,
    actor TEXT NOT NULL,
    summary TEXT NOT NULL,
    topology_fp TEXT NOT NULL,
    full_fp TEXT NOT NULL,
    snapshot_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    FOREIGN KEY (document_id) REFERENCES documents(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_document_versions_doc_rev
    ON document_versions(document_id, document_revision DESC, created_at DESC);

CREATE TABLE IF NOT EXISTS audit_events (
    event_id TEXT PRIMARY KEY,
    document_id TEXT,
    actor TEXT NOT NULL,
    action TEXT NOT NULL,
    status TEXT NOT NULL,
    details_redacted_json TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_audit_events_doc_time
    ON audit_events(document_id, created_at DESC);

CREATE TABLE IF NOT EXISTS runtime_runs (
    run_id TEXT PRIMARY KEY,
    document_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    document_revision INTEGER NOT NULL,
    fingerprint TEXT NOT NULL,
    engine_version TEXT NOT NULL,
    status TEXT NOT NULL,
    artifact_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER
);

CREATE INDEX IF NOT EXISTS idx_runtime_runs_doc_kind
    ON runtime_runs(document_id, kind, created_at DESC);

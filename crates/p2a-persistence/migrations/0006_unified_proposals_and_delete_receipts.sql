-- prompt2aws local-first SQLite schema migration v6 (ADR-013)
-- Rebuilds runtime_runs with:
--   - target_document_id NOT NULL (intended target document ID)
--   - nullable document_id REFERENCES documents(id) ON DELETE CASCADE (NULL only for bounded pre-doc drafts)
--   - state_revision CAS counter
-- Quarantine table + audit diagnostics preserve anomalous legacy orphan rows without silent deletion.
-- Adds proposal_terminal_receipts (survives ON DELETE CASCADE) and drift_sync_intents (durable multi-file sync).

CREATE TABLE IF NOT EXISTS runtime_runs_v6 (
    run_id TEXT PRIMARY KEY,
    target_document_id TEXT NOT NULL CHECK(length(trim(target_document_id)) > 0),
    document_id TEXT NULL REFERENCES documents(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK(length(trim(kind)) > 0),
    document_revision INTEGER NOT NULL CHECK(document_revision >= 0),
    fingerprint TEXT NOT NULL,
    engine_version TEXT NOT NULL,
    status TEXT NOT NULL CHECK(length(trim(status)) > 0),
    state_revision INTEGER NOT NULL DEFAULT 0 CHECK(state_revision >= 0),
    artifact_json TEXT NOT NULL CHECK(length(trim(artifact_json)) >= 2),
    created_at INTEGER NOT NULL,
    expires_at INTEGER,
    updated_at_epoch_secs INTEGER,
    CHECK(document_id IS NULL OR document_id = target_document_id),
    CHECK(
        document_id IS NOT NULL
        OR (kind IN ('mcp_proposal', 'long_spec_preview') AND expires_at IS NOT NULL)
    )
);

CREATE TABLE IF NOT EXISTS runtime_runs_quarantine_v6 (
    run_id TEXT PRIMARY KEY,
    target_document_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    status TEXT NOT NULL,
    reason TEXT NOT NULL,
    raw_row_json TEXT NOT NULL,
    quarantined_at INTEGER NOT NULL
);

-- 1. Migrate linked rows whose document exists in documents.
INSERT INTO runtime_runs_v6 (
    run_id,
    target_document_id,
    document_id,
    kind,
    document_revision,
    fingerprint,
    engine_version,
    status,
    state_revision,
    artifact_json,
    created_at,
    expires_at,
    updated_at_epoch_secs
)
SELECT
    run_id,
    document_id,
    document_id,
    kind,
    document_revision,
    fingerprint,
    engine_version,
    status,
    0,
    artifact_json,
    created_at,
    expires_at,
    updated_at_epoch_secs
FROM runtime_runs
WHERE EXISTS (SELECT 1 FROM documents d WHERE d.id = runtime_runs.document_id)
  AND length(trim(document_id)) > 0
  AND length(trim(kind)) > 0
  AND length(trim(status)) > 0
  AND document_revision >= 0
  AND length(trim(artifact_json)) >= 2;

-- 2. Migrate valid orphan pre-document drafts (mcp_proposal / long_spec_preview).
INSERT INTO runtime_runs_v6 (
    run_id,
    target_document_id,
    document_id,
    kind,
    document_revision,
    fingerprint,
    engine_version,
    status,
    state_revision,
    artifact_json,
    created_at,
    expires_at,
    updated_at_epoch_secs
)
SELECT
    run_id,
    document_id,
    NULL,
    kind,
    document_revision,
    fingerprint,
    engine_version,
    status,
    0,
    artifact_json,
    created_at,
    COALESCE(expires_at, created_at + 900),
    updated_at_epoch_secs
FROM runtime_runs
WHERE NOT EXISTS (SELECT 1 FROM documents d WHERE d.id = runtime_runs.document_id)
  AND kind IN ('mcp_proposal', 'long_spec_preview')
  AND length(trim(document_id)) > 0
  AND length(trim(status)) > 0
  AND document_revision >= 0
  AND length(trim(artifact_json)) >= 2;

-- 3. Quarantine any remaining anomalous rows (NEVER silently drop) and record diagnostic audit event.
INSERT INTO runtime_runs_quarantine_v6 (
    run_id,
    target_document_id,
    kind,
    status,
    reason,
    raw_row_json,
    quarantined_at
)
SELECT
    run_id,
    document_id,
    kind,
    status,
    CASE
        WHEN EXISTS (SELECT 1 FROM documents d WHERE d.id = runtime_runs.document_id)
            THEN 'invalid_linked_row_constraints'
        WHEN kind NOT IN ('mcp_proposal', 'long_spec_preview')
            THEN 'orphan_non_draft_kind'
        ELSE 'orphan_invalid_row_constraints'
    END,
    json_object(
        'run_id', run_id,
        'document_id', document_id,
        'kind', kind,
        'document_revision', document_revision,
        'fingerprint', fingerprint,
        'engine_version', engine_version,
        'status', status,
        'created_at', created_at,
        'expires_at', expires_at,
        'updated_at_epoch_secs', updated_at_epoch_secs
    ),
    CAST(strftime('%s', 'now') AS INTEGER)
FROM runtime_runs
WHERE NOT EXISTS (SELECT 1 FROM runtime_runs_v6 v WHERE v.run_id = runtime_runs.run_id);

INSERT INTO audit_events (
    event_id,
    document_id,
    actor,
    action,
    status,
    details_redacted_json,
    created_at
)
SELECT
    'mig_v6_quarantine_' || q.run_id,
    NULL,
    'system',
    'migration_v6_quarantine',
    'warning',
    json_object(
        'run_id', q.run_id,
        'target_document_id', q.target_document_id,
        'kind', q.kind,
        'status', q.status,
        'reason', q.reason
    ),
    q.quarantined_at
FROM runtime_runs_quarantine_v6 q
WHERE NOT EXISTS (
    SELECT 1 FROM audit_events a WHERE a.event_id = ('mig_v6_quarantine_' || q.run_id)
);

DROP TABLE runtime_runs;

ALTER TABLE runtime_runs_v6 RENAME TO runtime_runs;

CREATE INDEX IF NOT EXISTS idx_runtime_runs_target_kind
    ON runtime_runs(target_document_id, kind, created_at DESC);

CREATE INDEX IF NOT EXISTS idx_runtime_runs_doc_kind
    ON runtime_runs(document_id, kind, created_at DESC);

CREATE INDEX IF NOT EXISTS idx_runtime_runs_status_created
    ON runtime_runs(status, created_at DESC, run_id ASC);

CREATE TABLE IF NOT EXISTS proposal_terminal_receipts (
    run_id TEXT PRIMARY KEY,
    target_document_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    terminal_status TEXT NOT NULL CHECK(terminal_status IN ('committed', 'applied', 'rejected', 'expired', 'deleted')),
    state_revision INTEGER NOT NULL,
    proposer_actor TEXT NOT NULL,
    reviewer_actor TEXT,
    executor_actor TEXT,
    summary_redacted TEXT NOT NULL,
    result_metadata_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    decided_at INTEGER NOT NULL,
    retain_until INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_terminal_receipts_doc
    ON proposal_terminal_receipts(target_document_id, decided_at DESC);

CREATE INDEX IF NOT EXISTS idx_terminal_receipts_retain
    ON proposal_terminal_receipts(retain_until);

CREATE TABLE IF NOT EXISTS drift_sync_intents (
    intent_id TEXT PRIMARY KEY,
    proposal_id TEXT NOT NULL,
    document_id TEXT NOT NULL,
    direction TEXT NOT NULL,
    target_rel_path TEXT NOT NULL,
    expected_state_revision INTEGER NOT NULL,
    bundle_manifest_json TEXT NOT NULL,
    intent_state TEXT NOT NULL CHECK(intent_state IN ('pending_fs', 'fs_promoted', 'completed', 'rolled_back', 'recovery_required')),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_drift_intents_state
    ON drift_sync_intents(intent_state, updated_at DESC);

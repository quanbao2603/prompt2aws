-- Persistent non-secret custom AI model profile metadata (Wave WL-2).
-- Secrets are NEVER stored in SQLite; they live strictly in OS Keyring or RAM SecretStore.
CREATE TABLE IF NOT EXISTS model_profiles (
    id TEXT PRIMARY KEY,
    provider_preset TEXT NOT NULL,
    protocol TEXT NOT NULL,
    model_id TEXT NOT NULL,
    base_url TEXT NULL,
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

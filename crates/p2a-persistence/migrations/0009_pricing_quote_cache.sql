-- prompt2aws local-first SQLite schema migration v9 (Wave P2)
-- Adds persistent AWS Price List API quote cache with 24h TTL (service_code, region, filter_hash).

CREATE TABLE IF NOT EXISTS pricing_quote_cache (
    service_code TEXT NOT NULL,
    region TEXT NOT NULL,
    filter_hash TEXT NOT NULL,
    quote_json TEXT NOT NULL,
    fetched_at_epoch_secs INTEGER NOT NULL,
    expires_at_epoch_secs INTEGER NOT NULL,
    PRIMARY KEY (service_code, region, filter_hash)
);

CREATE INDEX IF NOT EXISTS idx_pricing_quote_cache_expires
    ON pricing_quote_cache(expires_at_epoch_secs);

//! `PricingQuoteCachePort` SQLite v9 implementation (`pricing_quote_cache`, Wave P2).

use p2a_ports::{
    port_error_codes, PortError, PortErrorCategory, PriceQuote, PricingQuoteCachePort,
};
use rusqlite::{params, OptionalExtension};

use crate::error::{persistence_error_codes, PersistenceError};

use super::SqliteDbHandle;

/// Narrow SQLite repository caching live AWS Price List API quotes with TTL expiry.
#[derive(Debug, Clone)]
pub struct SqlitePricingQuoteCacheRepo {
    db: SqliteDbHandle,
}

impl SqlitePricingQuoteCacheRepo {
    pub fn new(db: SqliteDbHandle) -> Self {
        Self { db }
    }
}

impl PricingQuoteCachePort for SqlitePricingQuoteCacheRepo {
    fn get_cached_quote(
        &self,
        service_code: &str,
        region: &str,
        filter_hash: &str,
        now_epoch_secs: u64,
    ) -> Result<Option<PriceQuote>, PortError> {
        let now_i64 = i64::try_from(now_epoch_secs).unwrap_or(i64::MAX);
        let row: Option<(String, i64)> = self
            .db
            .with_read_conn(|conn| {
                conn.query_row(
                    "SELECT quote_json, expires_at_epoch_secs
                     FROM pricing_quote_cache
                     WHERE service_code = ?1 AND region = ?2 AND filter_hash = ?3",
                    params![service_code, region, filter_hash],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(PersistenceError::from)
            })
            .map_err(|e| {
                PortError::new(
                    port_error_codes::INTERNAL,
                    PortErrorCategory::Internal,
                    format!("pricing_quote_cache read failed: {}", e.message),
                    false,
                )
            })?;

        let Some((quote_json, expires_at)) = row else {
            return Ok(None);
        };
        if expires_at <= now_i64 {
            return Ok(None);
        }
        let quote: PriceQuote = serde_json::from_str(&quote_json).map_err(|e| {
            PortError::new(
                port_error_codes::INVALID_RESPONSE,
                PortErrorCategory::InvalidResponse,
                format!("pricing_quote_cache corrupted JSON: {e}"),
                false,
            )
        })?;
        Ok(Some(quote))
    }

    fn put_cached_quote(
        &self,
        service_code: &str,
        region: &str,
        filter_hash: &str,
        quote: &PriceQuote,
        fetched_at_epoch_secs: u64,
        ttl_secs: u64,
    ) -> Result<(), PortError> {
        let quote_json = serde_json::to_string(quote).map_err(|e| {
            PortError::new(
                port_error_codes::INTERNAL,
                PortErrorCategory::Internal,
                format!("failed to serialize PriceQuote: {e}"),
                false,
            )
        })?;
        let fetched_i64 = i64::try_from(fetched_at_epoch_secs).unwrap_or(i64::MAX);
        let expires_i64 = fetched_i64.saturating_add(i64::try_from(ttl_secs).unwrap_or(i64::MAX));
        self.db
            .with_write_conn(|conn| {
                conn.execute(
                    "INSERT INTO pricing_quote_cache
                        (service_code, region, filter_hash, quote_json, fetched_at_epoch_secs, expires_at_epoch_secs)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(service_code, region, filter_hash) DO UPDATE SET
                        quote_json = excluded.quote_json,
                        fetched_at_epoch_secs = excluded.fetched_at_epoch_secs,
                        expires_at_epoch_secs = excluded.expires_at_epoch_secs",
                    params![
                        service_code,
                        region,
                        filter_hash,
                        quote_json,
                        fetched_i64,
                        expires_i64
                    ],
                )
                .map_err(|e| PersistenceError::coded(persistence_error_codes::IO_FAILED, e.to_string()))?;
                Ok(())
            })
            .map_err(|e| {
                PortError::new(
                    port_error_codes::INTERNAL,
                    PortErrorCategory::Internal,
                    format!("pricing_quote_cache write failed: {}", e.message),
                    false,
                )
            })
    }
}

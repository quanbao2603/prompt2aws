//! Official AWS Public Bulk Price List sync adapter (`pricing.us-east-1.amazonaws.com`).
//!
//! Wave P1: purely read-only public HTTPS feed (zero AWS credentials required) synced into
//! `~/.prompt2aws/pricing/aws-pricing.generated.json` with SHA-256 integrity verification.

mod acquisition;
mod adapter;
mod csv_parser;
mod parser;
mod rfc4180_reader;
mod sku_scoring;
mod snapshot_hash;
mod snapshot_store;
pub use snapshot_hash::compute_bulk_snapshot_hash;
pub use snapshot_store::{
    load_verified as load_verified_snapshot, write_atomic as write_snapshot_atomic,
};

pub use acquisition::{
    fetch_csv_rate, is_fallback_error, CsvRateResult, MAX_BULK_CSV_STREAM_BYTES,
};
pub use adapter::{
    default_pricing_cache_dir, OfficialAwsBulkPricingSyncAdapter, AWS_PRICING_CSV_INDEX_URL,
    AWS_PRICING_INDEX_URL, AWS_PRICING_SNAPSHOT_FILENAME, MAX_BULK_INDEX_BYTES,
    MAX_BULK_OFFER_BYTES,
};
pub use csv_parser::{
    csv_offer_candidates, find_header, parse_preamble_meta, parse_scored_rate_row, read_records,
    CsvColMap, CsvRecord,
};

pub use parser::{parse_offer_index_publication_date, parse_offer_rates, BulkOfferExtract};

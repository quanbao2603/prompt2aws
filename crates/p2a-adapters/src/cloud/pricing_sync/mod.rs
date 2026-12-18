//! Official AWS Public Bulk Price List sync adapter (`pricing.us-east-1.amazonaws.com`).
//!
//! Wave P1: purely read-only public HTTPS feed (zero AWS credentials required) synced into
//! `~/.prompt2aws/pricing/aws-pricing.generated.json` with SHA-256 integrity verification.

mod adapter;
mod parser;

pub use adapter::{
    compute_bulk_snapshot_hash, default_pricing_cache_dir, OfficialAwsBulkPricingSyncAdapter,
    AWS_PRICING_INDEX_URL, AWS_PRICING_SNAPSHOT_FILENAME, MAX_BULK_INDEX_BYTES,
    MAX_BULK_OFFER_BYTES,
};
pub use parser::{parse_offer_index_publication_date, parse_offer_rates, BulkOfferExtract};

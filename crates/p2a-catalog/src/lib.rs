//! Pure-Rust AWS icon catalog parser, curated rule resolver, and fallback registry.
//!
//! Contains zero HTTP, filesystem, or OS clock dependencies so it remains portable
//! across native CLI, server, MCP, and WebAssembly targets.

pub mod acronym;
pub mod archive;
pub mod error;
pub mod registry;
pub mod rules;
pub mod svg_clean;

pub use acronym::service_acronym;
pub use archive::{
    compute_catalog_content_hash, discover_archive_url_from_html, parse_aws_icon_zip,
    sha256_prefixed, validate_archive_entry_path, ArchiveSyncOptions, SyncedCatalogOutput,
    AWS_ICONS_PAGE_URL, DEFAULT_MAX_ARCHIVE_ENTRIES, DEFAULT_MAX_SINGLE_SVG_BYTES,
    DEFAULT_MAX_TOTAL_SVG_BYTES, GENERATED_CATALOG_SCHEMA_VERSION,
};
pub use error::{catalog_error_codes, CatalogError};
pub use registry::{
    parse_curated_rules_yaml, parse_generated_catalog_json, verify_catalog_content_hash,
    CatalogAssetMode, CatalogOrigin, CatalogRegistry, EMBEDDED_BASELINE_CATALOG_JSON,
    EMBEDDED_CURATED_RULES_YAML,
};
pub use rules::{
    compute_rule_coverage, fallback_rule_for_category, FallbackRule, ResolvedRule,
    RuleCoverageReport,
};
pub use svg_clean::clean_category_svg;

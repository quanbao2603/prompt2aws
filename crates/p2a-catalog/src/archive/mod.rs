//! Pure in-memory AWS Architecture Icons archive discovery, safe ZIP extraction, and catalog builder.

pub mod builder;
#[cfg(feature = "archive")]
pub(crate) mod category_name;
pub mod discovery;
pub mod extract;
#[cfg(feature = "archive")]
pub(crate) mod model;

use std::collections::BTreeMap;

use p2a_schema::catalog::GeneratedCatalog;

pub use builder::compute_catalog_content_hash;
pub use discovery::{discover_aws_icon_archive_url, release_date_from_url};
#[cfg(feature = "archive")]
pub use extract::parse_aws_icon_zip;
pub use extract::validate_archive_entry_path;

pub const OFFICIAL_AWS_ICONS_PAGE_URL: &str = "https://aws.amazon.com/architecture/icons/";
pub const GENERATED_CATALOG_SCHEMA_VERSION: u32 = 2;

/// Security and resource bounds for in-memory ZIP archive extraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveParseOptions {
    pub max_entries: usize,
    pub max_single_svg_bytes: u64,
    pub max_total_svg_bytes: u64,
}

impl Default for ArchiveParseOptions {
    fn default() -> Self {
        Self {
            max_entries: 20_000,
            max_single_svg_bytes: 2 * 1024 * 1024,
            max_total_svg_bytes: 128 * 1024 * 1024,
        }
    }
}

/// Optional provenance metadata supplied by the caller (pure crate never touches wall clock).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArchiveProvenance {
    pub page_url: Option<String>,
    pub archive_url: Option<String>,
    pub retrieved_at: Option<String>,
}

/// Output of parsing an official AWS Architecture Icons ZIP archive in memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncedCatalogOutput {
    pub catalog: GeneratedCatalog,
    /// Relative normalized forward-slash asset paths -> canonical SVG bytes.
    pub assets: BTreeMap<String, Vec<u8>>,
}

//! Pure AWS icon catalog parser, deterministic hash verifier, curated rules, and registry.
//!
//! Zero HTTP, filesystem, environment, or wall-clock dependencies — pure Hexagonal core.

pub mod acronym;
pub mod archive;
mod descriptor_assets;
mod descriptor_index;
mod descriptor_lookup;
pub mod descriptors;
pub mod error;
pub mod registry;
pub mod resolver;
pub mod rules;
pub mod search;
pub mod svg_clean;
mod text_match;
mod text_norm;

/// Embedded baseline metadata snapshot (metadata-only; full SVG assets come from local cache or sync).
pub const EMBEDDED_CATALOG_JSON: &str = include_str!("../data/catalog.generated.sample.json");

/// Embedded human-curated AWS scope/capability rules.
pub const EMBEDDED_CURATED_RULES_YAML: &str = include_str!("../data/rules.curated.yaml");

pub use acronym::{display_name, service_acronym, slugify};
#[cfg(feature = "archive")]
pub use archive::parse_aws_icon_zip;
pub use archive::{
    compute_catalog_content_hash, discover_aws_icon_archive_url, release_date_from_url,
    validate_archive_entry_path, ArchiveParseOptions, ArchiveProvenance, SyncedCatalogOutput,
    GENERATED_CATALOG_SCHEMA_VERSION, OFFICIAL_AWS_ICONS_PAGE_URL,
};
pub use descriptors::{
    embedded_descriptor_document, parse_service_descriptors_yaml, AwsServiceDescriptor,
    ClassifierRules, CloudPlacementHint, CloudResourceMapping, ContainerGroupKind,
    ContainerGroupSpec, FallbackIconRole, ServiceDescriptorDocument, ServiceRole,
    SimulationProfileDefaults, EMBEDDED_SERVICE_DESCRIPTORS_YAML,
    SUPPORTED_DESCRIPTOR_SCHEMA_VERSION,
};
pub use error::{catalog_error_codes, CatalogError};
pub use p2a_schema::catalog::CatalogServiceMetadata;
pub use registry::{
    levenshtein_distance, CatalogAssetMode, CatalogRegistry, SUPPORTED_CATALOG_SCHEMA_VERSION,
    SUPPORTED_RULES_SCHEMA_VERSION,
};
pub use rules::{compute_uncovered_services, FallbackRule, ResolvedRule, RuleCoverageStatus};
pub use svg_clean::clean_category_svg;
pub use text_match::is_non_aws_external_tool;

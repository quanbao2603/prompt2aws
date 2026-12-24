use std::collections::BTreeMap;
use std::sync::OnceLock;

use p2a_schema::catalog::{
    CatalogCounts, CatalogIconEntry, CatalogServiceMetadata, CuratedRulesDocument,
    CuratedServiceRule, GeneratedCatalog,
};
use sha2::Digest;

use crate::acronym::display_name;
use crate::descriptor_index::DescriptorIndex;
use crate::descriptors::embedded_descriptor_document;
use crate::error::{catalog_error_codes, CatalogError};
use crate::rules::{compute_uncovered_services, FallbackRule, ResolvedRule, RuleCoverageStatus};

pub use crate::search::levenshtein_distance;

pub const SUPPORTED_CATALOG_SCHEMA_VERSION: u32 = 2;
pub const SUPPORTED_RULES_SCHEMA_VERSION: u32 = 1;

/// Explicitly reports whether the loaded catalog includes real SVG assets or metadata only.
/// Offline rendering must not be claimed when running in `MetadataOnly` mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogAssetMode {
    MetadataOnly,
    WithAssets,
}

impl CatalogAssetMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::MetadataOnly => "metadata-only",
            Self::WithAssets => "with-assets",
        }
    }

    pub fn supports_offline_rendering(&self) -> bool {
        matches!(self, Self::WithAssets)
    }
}

/// In-memory lookup registry combining generated catalog metadata and human-curated AWS rules.
#[derive(Debug, Clone)]
pub struct CatalogRegistry {
    pub(crate) catalog: GeneratedCatalog,
    pub(crate) rules: CuratedRulesDocument,
    asset_mode: CatalogAssetMode,
    by_id: BTreeMap<String, usize>,
    pub(crate) by_slug: BTreeMap<String, Vec<usize>>,
    pub(crate) by_aka: BTreeMap<String, Vec<usize>>,
    pub(crate) descriptors: DescriptorIndex,
}

impl CatalogRegistry {
    /// Parses `catalog.generated.json` bytes/str and validates schema version + unique IDs.
    pub fn parse_generated_catalog_json(input: &str) -> Result<GeneratedCatalog, CatalogError> {
        let catalog: GeneratedCatalog =
            serde_json::from_str(input).map_err(|err| CatalogError::Parse {
                code: catalog_error_codes::PARSE_CATALOG_JSON,
                message: err.to_string(),
            })?;
        validate_generated_catalog(&catalog)?;
        Ok(catalog)
    }

    /// Parses `rules.curated.yaml` str and validates schema version.
    pub fn parse_curated_rules_yaml(input: &str) -> Result<CuratedRulesDocument, CatalogError> {
        let options = serde_saphyr::options! {
            duplicate_keys: serde_saphyr::DuplicateKeyPolicy::Error,
            strict_booleans: true,
        };
        let rules: CuratedRulesDocument = serde_saphyr::from_str_with_options(input, options)
            .map_err(|err| CatalogError::Parse {
                code: catalog_error_codes::PARSE_RULES_YAML,
                message: err.to_string(),
            })?;
        if rules.schema_version != SUPPORTED_RULES_SCHEMA_VERSION {
            return Err(CatalogError::UnsupportedSchemaVersion {
                code: catalog_error_codes::SCHEMA_VERSION_UNSUPPORTED,
                found: rules.schema_version,
            });
        }
        Ok(rules)
    }

    /// Builds a registry from validated `GeneratedCatalog` + `CuratedRulesDocument`.
    pub fn from_parts(
        catalog: GeneratedCatalog,
        rules: CuratedRulesDocument,
        asset_mode: CatalogAssetMode,
    ) -> Result<Self, CatalogError> {
        validate_generated_catalog(&catalog)?;
        if rules.schema_version != SUPPORTED_RULES_SCHEMA_VERSION {
            return Err(CatalogError::UnsupportedSchemaVersion {
                code: catalog_error_codes::SCHEMA_VERSION_UNSUPPORTED,
                found: rules.schema_version,
            });
        }

        let mut by_id = BTreeMap::new();
        let mut by_slug: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let mut by_aka: BTreeMap<String, Vec<usize>> = BTreeMap::new();

        for (idx, icon) in catalog.icons.iter().enumerate() {
            by_id.insert(icon.id.clone(), idx);
            by_slug
                .entry(icon.slug.to_ascii_lowercase())
                .or_default()
                .push(idx);
            if let Some(aka) = &icon.aka {
                by_aka
                    .entry(aka.to_ascii_lowercase())
                    .or_default()
                    .push(idx);
            }
        }

        Ok(Self {
            catalog,
            rules,
            asset_mode,
            by_id,
            by_slug,
            by_aka,
            descriptors: DescriptorIndex::from_embedded_or_empty(),
        })
    }

    /// Loads the embedded default snapshot (`MetadataOnly` capability — no bundled SVGs).
    pub fn from_embedded() -> Result<Self, CatalogError> {
        let catalog = Self::parse_generated_catalog_json(crate::EMBEDDED_CATALOG_JSON)?;
        let computed = crate::compute_catalog_content_hash(&catalog, &BTreeMap::new())?;
        if catalog.content_hash != computed {
            return Err(CatalogError::HashMismatch {
                code: catalog_error_codes::HASH_MISMATCH,
                expected: catalog.content_hash,
                computed,
            });
        }
        let rules = Self::parse_curated_rules_yaml(crate::EMBEDDED_CURATED_RULES_YAML)?;
        let desc_doc = embedded_descriptor_document()?;
        let mut reg = Self::from_parts(catalog, rules, CatalogAssetMode::MetadataOnly)?;
        reg.descriptors = DescriptorIndex::from_document(desc_doc);
        Ok(reg)
    }

    /// Returns a process-cached embedded baseline [`CatalogRegistry`] shared across pure-core crates.
    pub fn embedded_baseline() -> Result<&'static CatalogRegistry, CatalogError> {
        static BASELINE_CATALOG: OnceLock<Result<CatalogRegistry, CatalogError>> = OnceLock::new();
        match BASELINE_CATALOG.get_or_init(Self::from_embedded) {
            Ok(reg) => Ok(reg),
            Err(err) => Err(err.clone()),
        }
    }

    pub fn catalog(&self) -> &GeneratedCatalog {
        &self.catalog
    }

    pub fn rules(&self) -> &CuratedRulesDocument {
        &self.rules
    }

    pub fn schema_version(&self) -> u32 {
        self.catalog.schema_version
    }

    pub fn release_date(&self) -> Option<&str> {
        self.catalog.source.release_date.as_deref()
    }

    pub fn content_hash(&self) -> &str {
        &self.catalog.content_hash
    }

    pub fn counts_snapshot(&self) -> CatalogCounts {
        self.catalog.counts.clone()
    }

    pub fn total_icons(&self) -> usize {
        self.catalog.icons.len()
    }

    pub fn curated_services_count(&self) -> usize {
        self.rules.services.len()
    }

    pub fn ruleset_hash_hex(&self) -> String {
        let rules_bytes = serde_json::to_vec(&self.rules).unwrap_or_default();
        hex::encode(sha2::Sha256::digest(&rules_bytes))
    }

    pub fn find_icon_by_slug_contains(&self, slug_hint: &str) -> Option<&CatalogIconEntry> {
        let hint = slug_hint.to_ascii_lowercase();
        self.catalog
            .icons
            .iter()
            .find(|i| i.slug.to_ascii_lowercase().contains(&hint))
    }

    pub fn asset_mode(&self) -> CatalogAssetMode {
        self.asset_mode
    }

    /// Exact lookup by canonical `CatalogIconEntry.id`.
    pub fn get(&self, entry_id: &str) -> Option<&CatalogIconEntry> {
        let idx = *self.by_id.get(entry_id)?;
        self.catalog.icons.get(idx)
    }

    /// Resolves the curated rule for `entry_id`, or returns a safe `FallbackRule` if uncurated.
    pub fn rule_for(&self, entry_id: &str) -> ResolvedRule<'_> {
        if let Some(rule) = self.rules.services.get(entry_id) {
            return ResolvedRule::Curated(rule);
        }
        // If a resource entry doesn't have its own rule, inherit from its parent service if curated.
        if let Some(entry) = self.get(entry_id) {
            if let Some(service_id) = &entry.service_entry_id {
                if let Some(service_rule) = self.rules.services.get(service_id) {
                    return ResolvedRule::Curated(service_rule);
                }
            }
            return ResolvedRule::Fallback(FallbackRule::for_category(entry.category.as_deref()));
        }
        ResolvedRule::Fallback(FallbackRule::for_category(None))
    }

    /// Returns the curated rule for `entry_id` (including resource-to-service inheritance), if any.
    pub fn curated_rule(&self, entry_id: &str) -> Option<&CuratedServiceRule> {
        match self.rule_for(entry_id) {
            ResolvedRule::Curated(rule) => Some(rule),
            ResolvedRule::Fallback(_) => None,
        }
    }

    /// Returns curated semantic tags for `entry_id`, or an empty slice if uncurated.
    pub fn semantic_tags_for(&self, entry_id: &str) -> &[String] {
        self.curated_rule(entry_id)
            .map_or(&[], |rule| rule.semantic_tags.as_slice())
    }

    /// Returns `true` if `entry_id` carries `tag` (ASCII case-insensitive) in its curated metadata.
    pub fn has_semantic_tag(&self, entry_id: &str, tag: &str) -> bool {
        self.semantic_tags_for(entry_id)
            .iter()
            .any(|t| t.eq_ignore_ascii_case(tag))
    }

    /// Returns the crisp 1-line curated description for `entry_id`, if available.
    pub fn service_description(&self, entry_id: &str) -> Option<&str> {
        self.curated_rule(entry_id)
            .and_then(|rule| rule.description.as_deref())
    }

    /// Returns the concise curated UI short label for `entry_id`, if available.
    pub fn short_label(&self, entry_id: &str) -> Option<&str> {
        self.curated_rule(entry_id)
            .and_then(|rule| rule.short_label.as_deref())
    }

    /// Builds a canonical `CatalogServiceMetadata` view for `entry_id` from catalog + curated rules.
    pub fn service_metadata(&self, entry_id: &str) -> Option<CatalogServiceMetadata> {
        if let Some(icon) = self.get(entry_id) {
            let resolved = self.rule_for(entry_id);
            let curated = match &resolved {
                ResolvedRule::Curated(rule) => Some(*rule),
                ResolvedRule::Fallback(_) => None,
            };
            return Some(CatalogServiceMetadata {
                entry_id: icon.id.clone(),
                slug: icon.slug.clone(),
                name: icon.name.clone(),
                scope: resolved.scope(),
                short_label: curated.and_then(|r| r.short_label.clone()),
                description: curated.and_then(|r| r.description.clone()),
                semantic_tags: curated.map(|r| r.semantic_tags.clone()).unwrap_or_default(),
            });
        }
        let rule = self.rules.services.get(entry_id)?;
        let slug = entry_id.rsplit(':').next().unwrap_or(entry_id).to_string();
        let name = rule
            .short_label
            .clone()
            .unwrap_or_else(|| display_name(&slug));
        Some(CatalogServiceMetadata {
            entry_id: entry_id.to_string(),
            slug,
            name,
            scope: rule.scope,
            short_label: rule.short_label.clone(),
            description: rule.description.clone(),
            semantic_tags: rule.semantic_tags.clone(),
        })
    }

    /// Returns deterministic metadata views for all curated services and key resources.
    pub fn all_service_metadata(&self) -> Vec<CatalogServiceMetadata> {
        self.rules
            .services
            .keys()
            .filter_map(|id| self.service_metadata(id))
            .collect()
    }

    pub fn uncovered_service_ids(&self) -> Vec<String> {
        compute_uncovered_services(&self.catalog, &self.rules)
    }

    pub fn coverage_status(&self) -> RuleCoverageStatus {
        if self.uncovered_service_ids().is_empty() {
            RuleCoverageStatus::Full
        } else {
            RuleCoverageStatus::PartialRuleCoverage
        }
    }
}

fn validate_generated_catalog(catalog: &GeneratedCatalog) -> Result<(), CatalogError> {
    if catalog.schema_version != SUPPORTED_CATALOG_SCHEMA_VERSION {
        return Err(CatalogError::UnsupportedSchemaVersion {
            code: catalog_error_codes::SCHEMA_VERSION_UNSUPPORTED,
            found: catalog.schema_version,
        });
    }
    let mut seen = std::collections::HashSet::new();
    for icon in &catalog.icons {
        if !seen.insert(icon.id.as_str()) {
            return Err(CatalogError::DuplicateEntryId {
                code: catalog_error_codes::DUPLICATE_ENTRY_ID,
                entry_id: icon.id.clone(),
            });
        }
    }
    Ok(())
}

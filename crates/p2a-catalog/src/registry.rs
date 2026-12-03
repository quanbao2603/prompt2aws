use std::collections::BTreeMap;

use p2a_schema::catalog::{CatalogIconEntry, CuratedRulesDocument, GeneratedCatalog};

use crate::error::{catalog_error_codes, CatalogError};
use crate::rules::{compute_uncovered_services, FallbackRule, ResolvedRule, RuleCoverageStatus};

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
    catalog: GeneratedCatalog,
    rules: CuratedRulesDocument,
    asset_mode: CatalogAssetMode,
    by_id: BTreeMap<String, usize>,
    by_slug: BTreeMap<String, Vec<usize>>,
    by_aka: BTreeMap<String, Vec<usize>>,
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
        let rules: CuratedRulesDocument =
            serde_yaml_ng::from_str(input).map_err(|err| CatalogError::Parse {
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
        })
    }

    /// Loads the embedded default snapshot (`MetadataOnly` capability — no bundled SVGs).
    pub fn from_embedded() -> Result<Self, CatalogError> {
        let catalog = Self::parse_generated_catalog_json(crate::EMBEDDED_CATALOG_JSON)?;
        let rules = Self::parse_curated_rules_yaml(crate::EMBEDDED_CURATED_RULES_YAML)?;
        Self::from_parts(catalog, rules, CatalogAssetMode::MetadataOnly)
    }

    pub fn catalog(&self) -> &GeneratedCatalog {
        &self.catalog
    }

    pub fn rules(&self) -> &CuratedRulesDocument {
        &self.rules
    }

    pub fn asset_mode(&self) -> CatalogAssetMode {
        self.asset_mode
    }

    /// Exact lookup by canonical `CatalogIconEntry.id`.
    pub fn get(&self, entry_id: &str) -> Option<&CatalogIconEntry> {
        let idx = *self.by_id.get(entry_id)?;
        self.catalog.icons.get(idx)
    }

    /// Convenience lookup by `entry_id`, curated alias, AWS acronym (`s3`, `ec2`), or slug.
    pub fn resolve_alias(&self, query: &str) -> Option<&CatalogIconEntry> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(entry) = self.get(trimmed) {
            return Some(entry);
        }
        let lower = trimmed.to_ascii_lowercase();
        if let Some(mapped_id) = self.rules.aliases.get(&lower) {
            if let Some(entry) = self.get(mapped_id) {
                return Some(entry);
            }
        }
        if let Some(indices) = self.by_aka.get(&lower) {
            if let Some(&idx) = indices.first() {
                return self.catalog.icons.get(idx);
            }
        }
        if let Some(indices) = self.by_slug.get(&lower) {
            if let Some(&idx) = indices.first() {
                return self.catalog.icons.get(idx);
            }
        }
        None
    }

    /// Lists catalog entries deterministically for empty-query browsing (prioritizes curated
    /// AWS services first, followed by services, groups, resources, and categories).
    pub fn browse(&self, limit: usize) -> Vec<&CatalogIconEntry> {
        if limit == 0 {
            return Vec::new();
        }
        let mut ranked: Vec<(u8, &CatalogIconEntry)> = self
            .catalog
            .icons
            .iter()
            .map(|icon| {
                let is_curated = self.rules.services.contains_key(&icon.id);
                let rank = if is_curated {
                    0
                } else {
                    match icon.kind {
                        p2a_schema::model::CatalogEntryKind::Service => 1,
                        p2a_schema::model::CatalogEntryKind::Group => 2,
                        p2a_schema::model::CatalogEntryKind::Resource => 3,
                        p2a_schema::model::CatalogEntryKind::Category => 4,
                    }
                };
                (rank, icon)
            })
            .collect();
        ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
        ranked.into_iter().take(limit).map(|(_, e)| e).collect()
    }

    /// Substring search across canonical IDs, names, slugs, acronyms, curated aliases, and categories.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&CatalogIconEntry> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() || limit == 0 {
            return Vec::new();
        }

        // Exact alias/aka/id hits rank first.
        let mut results: Vec<(u8, &CatalogIconEntry)> = Vec::new();
        let exact_alias_target = self.rules.aliases.get(&q).map(String::as_str);

        for icon in &self.catalog.icons {
            let id_l = icon.id.to_ascii_lowercase();
            let slug_l = icon.slug.to_ascii_lowercase();
            let name_l = icon.name.to_ascii_lowercase();
            let aka_l = icon.aka.as_deref().map(str::to_ascii_lowercase);
            let cat_l = icon.category.as_deref().map(str::to_ascii_lowercase);

            let rank = if id_l == q
                || exact_alias_target == Some(icon.id.as_str())
                || aka_l.as_deref() == Some(q.as_str())
                || slug_l == q
            {
                Some(0)
            } else if slug_l.contains(&q) || name_l.contains(&q) {
                Some(1)
            } else if id_l.contains(&q)
                || cat_l.as_deref().is_some_and(|c| c.contains(&q))
                || aka_l.as_deref().is_some_and(|a| a.contains(&q))
            {
                Some(2)
            } else {
                None
            };

            if let Some(r) = rank {
                results.push((r, icon));
            }
        }

        results.sort_by(|(ra, a), (rb, b)| (ra, &a.id).cmp(&(rb, &b.id)));
        results.into_iter().take(limit).map(|(_, e)| e).collect()
    }

    /// Suggests closest valid `entry_id` values for typo recovery (AI self-healing / CLI hints).
    pub fn suggest_similar(&self, invalid_input: &str, limit: usize) -> Vec<String> {
        let needle = invalid_input.trim().to_ascii_lowercase();
        if needle.is_empty() || limit == 0 {
            return Vec::new();
        }

        let needle_tail = needle.rsplit(':').next().unwrap_or(&needle);
        let mut scored: Vec<(usize, &str)> = Vec::new();

        for icon in &self.catalog.icons {
            let id_dist = levenshtein_distance(&needle, &icon.id.to_ascii_lowercase());
            let slug_dist = levenshtein_distance(needle_tail, &icon.slug.to_ascii_lowercase());
            let dist = id_dist.min(slug_dist);
            if dist <= 4 {
                scored.push((dist, icon.id.as_str()));
            }
        }

        scored.sort_by(|(da, a), (db, b)| (da, a).cmp(&(db, b)));
        scored
            .into_iter()
            .take(limit)
            .map(|(_, id)| id.to_string())
            .collect()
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

/// Pure iterative Levenshtein distance over Unicode scalar values.
pub fn levenshtein_distance(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let m = a_chars.len();
    let n = b_chars.len();
    if m == 0 {
        return n;
    }
    if n == 0 {
        return m;
    }

    let mut prev: Vec<usize> = (0..=n).collect();
    let mut curr = vec![0usize; n + 1];

    for (i, &ac) in a_chars.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &bc) in b_chars.iter().enumerate() {
            let cost = usize::from(ac != bc);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }

    prev[n]
}

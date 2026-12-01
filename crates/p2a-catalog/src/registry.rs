use std::collections::{BTreeMap, HashMap};

use p2a_schema::catalog::{CatalogIconEntry, CuratedRulesDocument, GeneratedCatalog};
use serde::{Deserialize, Serialize};

use crate::archive::compute_catalog_content_hash;
use crate::error::{catalog_error_codes, CatalogError};
use crate::rules::{
    compute_rule_coverage, fallback_rule_for_category, ResolvedRule, RuleCoverageReport,
};

/// Embedded compile-time metadata baseline snapshot (metadata-only until synced with full SVG pack).
pub const EMBEDDED_BASELINE_CATALOG_JSON: &str =
    include_str!("../data/catalog.generated.baseline.json");

/// Embedded human-curated AWS rules baseline.
pub const EMBEDDED_CURATED_RULES_YAML: &str = include_str!("../data/rules.curated.yaml");

/// Explicitly declares whether SVG asset bytes are present alongside catalog metadata.
/// Prevents claiming offline SVG rendering when only metadata is bundled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogAssetMode {
    MetadataOnly,
    FullSvgPack,
}

/// Origin from which a `CatalogRegistry` was loaded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogOrigin {
    Embedded,
    LocalCache,
    ExplicitDir,
    InMemoryArchive,
}

/// Pure in-memory catalog & curated rule registry.
/// Zero filesystem, network, or OS clock dependencies.
#[derive(Debug, Clone)]
pub struct CatalogRegistry {
    catalog: GeneratedCatalog,
    rules: CuratedRulesDocument,
    asset_mode: CatalogAssetMode,
    origin: CatalogOrigin,
    by_id: HashMap<String, usize>,
    alias_to_id: HashMap<String, String>,
}

impl CatalogRegistry {
    /// Loads the embedded baseline metadata snapshot and curated rules (100% offline, metadata-only).
    pub fn load_embedded_baseline() -> Result<Self, CatalogError> {
        let catalog = parse_generated_catalog_json(EMBEDDED_BASELINE_CATALOG_JSON)?;
        let rules = parse_curated_rules_yaml(EMBEDDED_CURATED_RULES_YAML)?;
        Self::from_parts(
            catalog,
            rules,
            CatalogAssetMode::MetadataOnly,
            CatalogOrigin::Embedded,
        )
    }

    /// Constructs a validated registry from already-parsed generated catalog and curated rules.
    pub fn from_parts(
        catalog: GeneratedCatalog,
        rules: CuratedRulesDocument,
        asset_mode: CatalogAssetMode,
        origin: CatalogOrigin,
    ) -> Result<Self, CatalogError> {
        let mut by_id = HashMap::with_capacity(catalog.icons.len());
        let mut alias_to_id = HashMap::new();

        for (idx, icon) in catalog.icons.iter().enumerate() {
            if by_id.insert(icon.id.clone(), idx).is_some() {
                return Err(CatalogError::DuplicateEntryId {
                    code: catalog_error_codes::DUPLICATE_ENTRY_ID,
                    entry_id: icon.id.clone(),
                });
            }

            alias_to_id.insert(icon.id.to_ascii_lowercase(), icon.id.clone());
            alias_to_id
                .entry(icon.slug.to_ascii_lowercase())
                .or_insert_with(|| icon.id.clone());
            if let Some(aka) = &icon.aka {
                alias_to_id
                    .entry(aka.to_ascii_lowercase())
                    .or_insert_with(|| icon.id.clone());
            }
        }

        // Curated aliases have highest lookup priority over generic slug/aka collisions.
        for (alias, target_id) in &rules.aliases {
            if by_id.contains_key(target_id) {
                alias_to_id.insert(alias.to_ascii_lowercase(), target_id.clone());
            }
        }

        Ok(Self {
            catalog,
            rules,
            asset_mode,
            origin,
            by_id,
            alias_to_id,
        })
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

    pub fn origin(&self) -> &CatalogOrigin {
        &self.origin
    }

    pub fn rule_coverage(&self) -> RuleCoverageReport {
        compute_rule_coverage(&self.catalog, &self.rules)
    }

    /// Exact stable ID lookup (`service:<category>:<slug>`, `resource:<category>:<slug>`, `group:<slug>`).
    pub fn get(&self, entry_id: &str) -> Option<&CatalogIconEntry> {
        let idx = *self.by_id.get(entry_id)?;
        self.catalog.icons.get(idx)
    }

    /// Case-insensitive lookup by `entry_id`, curated alias, official acronym (`s3`, `ec2`), or `slug`.
    pub fn resolve_alias(&self, query: &str) -> Option<&CatalogIconEntry> {
        let key = query.trim().to_ascii_lowercase();
        let entry_id = self.alias_to_id.get(&key)?;
        self.get(entry_id)
    }

    /// Substring search across `id`, `name`, `slug`, `aka`, and `category`.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&CatalogIconEntry> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() || limit == 0 {
            return Vec::new();
        }

        let mut scored: Vec<(u8, &CatalogIconEntry)> = Vec::new();

        // Check direct curated alias match first.
        let alias_target = self.alias_to_id.get(&q).map(String::as_str);

        for icon in &self.catalog.icons {
            let rank = if alias_target == Some(icon.id.as_str())
                || icon.id.eq_ignore_ascii_case(&q)
                || icon.slug.eq_ignore_ascii_case(&q)
                || icon
                    .aka
                    .as_deref()
                    .is_some_and(|a| a.eq_ignore_ascii_case(&q))
            {
                0
            } else if icon.slug.to_ascii_lowercase().contains(&q)
                || icon.name.to_ascii_lowercase().contains(&q)
            {
                1
            } else if icon.id.to_ascii_lowercase().contains(&q)
                || icon
                    .category
                    .as_deref()
                    .is_some_and(|c| c.to_ascii_lowercase().contains(&q))
            {
                2
            } else {
                continue;
            };
            scored.push((rank, icon));
        }

        scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
        scored.into_iter().take(limit).map(|(_, e)| e).collect()
    }

    /// Suggests closest valid catalog `entry_id`s using Levenshtein edit distance.
    pub fn suggest_similar(&self, invalid_input: &str, limit: usize) -> Vec<String> {
        let needle = invalid_input.trim().to_ascii_lowercase();
        if needle.is_empty() || limit == 0 {
            return Vec::new();
        }

        // If the user/AI passed a known short alias or slug instead of full entry_id, suggest that first.
        if let Some(exact) = self.resolve_alias(&needle) {
            return vec![exact.id.clone()];
        }

        let mut candidates: Vec<(usize, String)> = Vec::new();
        for icon in &self.catalog.icons {
            let id_dist = levenshtein(&needle, &icon.id.to_ascii_lowercase());
            let slug_dist = levenshtein(&needle, &icon.slug.to_ascii_lowercase());
            let best_dist = id_dist.min(slug_dist);
            let max_allowed = if needle.len() > 12 { 5 } else { 3 };
            if best_dist <= max_allowed {
                candidates.push((best_dist, icon.id.clone()));
            }
        }

        candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        candidates
            .into_iter()
            .take(limit)
            .map(|(_, id)| id)
            .collect()
    }

    /// Resolves the curated AWS rule for `entry_id`, or returns a conservative `Fallback` rule
    /// if the icon exists in catalog metadata without curated rules yet.
    pub fn rule_for(&self, entry_id: &str) -> Option<ResolvedRule<'_>> {
        let icon = self.get(entry_id)?;
        if let Some(rule) = self.rules.services.get(entry_id) {
            Some(ResolvedRule::Curated(rule))
        } else {
            Some(ResolvedRule::Fallback(fallback_rule_for_category(
                icon.category.as_deref(),
                icon.kind,
            )))
        }
    }
}

/// Parses `catalog.generated.json` strictly into `GeneratedCatalog`.
pub fn parse_generated_catalog_json(raw: &str) -> Result<GeneratedCatalog, CatalogError> {
    serde_json::from_str(raw).map_err(|err| CatalogError::ParseCatalog {
        code: catalog_error_codes::PARSE_CATALOG_FAILED,
        message: err.to_string(),
    })
}

/// Parses `rules.curated.yaml` strictly into `CuratedRulesDocument`.
pub fn parse_curated_rules_yaml(raw: &str) -> Result<CuratedRulesDocument, CatalogError> {
    serde_yaml_ng::from_str(raw).map_err(|err| CatalogError::ParseRules {
        code: catalog_error_codes::PARSE_RULES_FAILED,
        message: err.to_string(),
    })
}

/// Verifies that a catalog's `content_hash` matches the recomputed hash over metadata + asset bytes.
pub fn verify_catalog_content_hash(
    catalog: &GeneratedCatalog,
    assets: &BTreeMap<String, Vec<u8>>,
) -> Result<(), CatalogError> {
    let actual = compute_catalog_content_hash(catalog, assets)?;
    if actual != catalog.content_hash {
        return Err(CatalogError::ContentHashMismatch {
            code: catalog_error_codes::CONTENT_HASH_MISMATCH,
            expected: catalog.content_hash.clone(),
            actual,
        });
    }
    Ok(())
}

fn levenshtein(a: &str, b: &str) -> usize {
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

    for i in 1..=m {
        curr[0] = i;
        for j in 1..=n {
            let cost = usize::from(a_chars[i - 1] != b_chars[j - 1]);
            curr[j] = (prev[j] + 1).min(curr[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }

    prev[n]
}

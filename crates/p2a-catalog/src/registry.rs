use std::cmp::Reverse;
use std::collections::BTreeMap;

use p2a_schema::catalog::{CatalogIconEntry, CuratedRulesDocument, GeneratedCatalog};
use p2a_schema::model::CatalogEntryKind;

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
    ///
    /// If a curated alias maps to a canonical ID whose category differs from the active catalog
    /// (for example `security-identity` vs official synced `security-identity-compliance`), this
    /// falls back cleanly to looking up the tail slug after the last `:` in `by_slug`.
    pub fn resolve_alias(&self, query: &str) -> Option<&CatalogIconEntry> {
        self.resolve_alias_with_pref(query, None, false)
    }

    fn resolve_alias_with_pref(
        &self,
        query: &str,
        expected_kind: Option<CatalogEntryKind>,
        prefer_resource: bool,
    ) -> Option<&CatalogIconEntry> {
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
            if let Some(tail) = mapped_id.rsplit(':').next() {
                let tail_lower = tail.to_ascii_lowercase();
                if let Some(indices) = self.by_slug.get(&tail_lower) {
                    let alias_kind = kind_from_entry_id_prefix(mapped_id).or(expected_kind);
                    if let Some(entry) =
                        self.pick_from_indices(indices, alias_kind, prefer_resource)
                    {
                        return Some(entry);
                    }
                }
            }
        }
        if let Some(indices) = self.by_aka.get(&lower) {
            if let Some(entry) = self.pick_from_indices(indices, expected_kind, prefer_resource) {
                return Some(entry);
            }
        }
        if let Some(indices) = self.by_slug.get(&lower) {
            if let Some(entry) = self.pick_from_indices(indices, expected_kind, prefer_resource) {
                return Some(entry);
            }
        }
        None
    }

    fn pick_from_indices(
        &self,
        indices: &[usize],
        expected_kind: Option<CatalogEntryKind>,
        prefer_resource: bool,
    ) -> Option<&CatalogIconEntry> {
        let mut best: Option<(u8, u8, &CatalogIconEntry)> = None;
        for &idx in indices {
            let Some(entry) = self.catalog.icons.get(idx) else {
                continue;
            };
            let exact_kind_rank = match expected_kind {
                Some(kind) if entry.kind == kind => 0u8,
                Some(_) => 1u8,
                None => 0u8,
            };
            let k_rank = kind_rank(entry.kind, prefer_resource);
            let candidate = (exact_kind_rank, k_rank, entry);
            let is_better = match best {
                None => true,
                Some((be, bk, bent)) => {
                    (exact_kind_rank, k_rank, entry.id.as_str()) < (be, bk, bent.id.as_str())
                }
            };
            if is_better {
                best = Some(candidate);
            }
        }
        best.map(|(_, _, entry)| entry)
    }

    fn resolve_slug_variants(
        &self,
        raw: &str,
        expected_kind: Option<CatalogEntryKind>,
        prefer_resource: bool,
    ) -> Option<&CatalogIconEntry> {
        let norm = normalize_slug(raw);
        if norm.is_empty() {
            return None;
        }
        let mut variants: Vec<String> = Vec::with_capacity(6);
        variants.push(norm.clone());
        if let Some(stripped) = norm.strip_prefix("aws-") {
            if !stripped.is_empty() {
                variants.push(stripped.to_string());
                variants.push(format!("amazon-{stripped}"));
            }
        } else if let Some(stripped) = norm.strip_prefix("amazon-") {
            if !stripped.is_empty() {
                variants.push(stripped.to_string());
                variants.push(format!("aws-{stripped}"));
            }
        } else {
            variants.push(format!("aws-{norm}"));
            variants.push(format!("amazon-{norm}"));
        }

        for variant in &variants {
            if let Some(entry) =
                self.resolve_alias_with_pref(variant, expected_kind, prefer_resource)
            {
                return Some(entry);
            }
            if let Some(indices) = self.by_slug.get(variant) {
                if let Some(entry) = self.pick_from_indices(indices, expected_kind, prefer_resource)
                {
                    return Some(entry);
                }
            }
        }
        None
    }

    /// Pure, deterministic smart catalog resolver for AI-generated or human-authored nodes.
    ///
    /// Delegates to [`Self::resolve_smart_with_subtitle`] with `subtitle = None`.
    pub fn resolve_smart(
        &self,
        entry_id: Option<&str>,
        slug: Option<&str>,
        label: &str,
    ) -> Option<&CatalogIconEntry> {
        self.resolve_smart_with_subtitle(entry_id, slug, label, None)
    }

    /// Pure, deterministic smart catalog resolver that also inspects an optional `subtitle`.
    ///
    /// Matching cascade:
    /// 0) Explicit resource disambiguation: if normalized `label` or `subtitle` explicitly mentions
    ///    `"container image"` or `"ecr image"`, resolve FIRST to the `Container image` resource
    ///    icon (`resource:containers:amazon-elastic-container-registry-image`) before falling back
    ///    to `entry_id` (prevents ECR service icon from shadowing the Container image resource).
    /// a) Exact `entry_id` lookup.
    /// b) `resolve_alias` on `entry_id`, `entry_id`'s tail after last `:`, and `slug`.
    /// c) Prefix-normalized slug variants (`aws-`/`amazon-` stripped/added, `_`/space->`-`, `&`->`and`).
    /// d) Normalized `label` matching against aliases, exact icon names, and longest whole-phrase
    ///    containment across icon names, full names, acronyms, slugs, and curated alias keys.
    /// e) Deterministic tie-breaking: prefer `Service` unless query/label/subtitle explicitly asks
    ///    for a resource/actor (`users`, `user`, `client`, `container image`, `nat gateway`,
    ///    `internet gateway`, `vpc endpoint`, `alb`, `nlb`), then longer match length, then
    ///    lexicographically smaller `icon.id`.
    pub fn resolve_smart_with_subtitle(
        &self,
        entry_id: Option<&str>,
        slug: Option<&str>,
        label: &str,
        subtitle: Option<&str>,
    ) -> Option<&CatalogIconEntry> {
        // (0) Explicit Container image resource disambiguation before exact `entry_id` fallback.
        if is_container_image_hint(label, subtitle) {
            if let Some(entry) = self.resolve_container_image_resource() {
                return Some(entry);
            }
        }

        let prefer_resource = is_explicit_resource_query(entry_id, slug, label, subtitle);
        let expected_kind = entry_id.and_then(kind_from_entry_id_prefix);

        // (a) Exact entry_id lookup.
        if let Some(eid) = entry_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(entry) = self.get(eid) {
                return Some(entry);
            }
        }

        // (b) Alias / aka / slug lookup on entry_id, entry_id tail, and slug.
        let eid_tail = entry_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|eid| eid.rsplit(':').next())
            .filter(|s| !s.is_empty());

        if let Some(eid) = entry_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(entry) = self.resolve_alias_with_pref(eid, expected_kind, prefer_resource) {
                return Some(entry);
            }
        }
        if let Some(tail) = eid_tail {
            if let Some(entry) = self.resolve_alias_with_pref(tail, expected_kind, prefer_resource)
            {
                return Some(entry);
            }
        }
        if let Some(sl) = slug.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(entry) = self.resolve_alias_with_pref(sl, expected_kind, prefer_resource) {
                return Some(entry);
            }
        }

        // (c) Prefix-normalized slug variants on entry_id tail and slug.
        if let Some(tail) = eid_tail {
            if let Some(entry) = self.resolve_slug_variants(tail, expected_kind, prefer_resource) {
                return Some(entry);
            }
        }
        if let Some(sl) = slug.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(entry) = self.resolve_slug_variants(sl, expected_kind, prefer_resource) {
                return Some(entry);
            }
        }

        // (d) Normalized label matching (with subtitle fallback if label does not match).
        if let Some(entry) = self.resolve_by_normalized_text(label, prefer_resource) {
            return Some(entry);
        }
        if let Some(sub) = subtitle {
            if let Some(entry) = self.resolve_by_normalized_text(sub, prefer_resource) {
                return Some(entry);
            }
        }
        None
    }

    fn resolve_container_image_resource(&self) -> Option<&CatalogIconEntry> {
        if let Some(entry) = self.get("resource:containers:amazon-elastic-container-registry-image")
        {
            return Some(entry);
        }
        if let Some(entry) =
            self.resolve_alias_with_pref("container-image", Some(CatalogEntryKind::Resource), true)
        {
            return Some(entry);
        }

        let mut best: Option<&CatalogIconEntry> = None;
        for icon in &self.catalog.icons {
            if icon.kind != CatalogEntryKind::Resource {
                continue;
            }
            let slug_lower = icon.slug.to_ascii_lowercase();
            let category_lower = icon
                .category
                .as_deref()
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            let matches = slug_lower.contains("container-registry-image")
                || slug_lower.contains("container-image")
                || (slug_lower == "image"
                    && (category_lower == "containers" || category_lower == "general-icons"));
            if matches {
                let is_better = match best {
                    None => true,
                    Some(prev) => icon.id.as_str() < prev.id.as_str(),
                };
                if is_better {
                    best = Some(icon);
                }
            }
        }
        best
    }

    fn resolve_by_normalized_text(
        &self,
        text: &str,
        prefer_resource: bool,
    ) -> Option<&CatalogIconEntry> {
        let norm_label = normalize_words(text);
        if norm_label.is_empty() {
            return None;
        }
        let norm_slug = norm_label.replace(' ', "-");
        if let Some(entry) = self.resolve_alias_with_pref(&norm_slug, None, prefer_resource) {
            return Some(entry);
        }
        if let Some(entry) = self.resolve_slug_variants(&norm_slug, None, prefer_resource) {
            return Some(entry);
        }

        // Exact normalized icon.name or icon.full_name match.
        let mut exact_best: Option<(u8, &CatalogIconEntry)> = None;
        for icon in &self.catalog.icons {
            let name_norm = normalize_words(&icon.name);
            let full_norm = icon.full_name.as_deref().map(normalize_words);
            if name_norm == norm_label || full_norm.as_deref() == Some(norm_label.as_str()) {
                let k_rank = kind_rank(icon.kind, prefer_resource);
                let is_better = match exact_best {
                    None => true,
                    Some((bk, bent)) => (k_rank, icon.id.as_str()) < (bk, bent.id.as_str()),
                };
                if is_better {
                    exact_best = Some((k_rank, icon));
                }
            }
        }
        if let Some((_, entry)) = exact_best {
            return Some(entry);
        }

        // Longest whole-phrase match across catalog icons and curated alias keys.
        let mut best: Option<(u8, Reverse<usize>, &CatalogIconEntry)> = None;
        for icon in &self.catalog.icons {
            let mut max_len = 0usize;

            let name_norm = normalize_words(&icon.name);
            if !name_norm.is_empty() && contains_whole_phrase(&norm_label, &name_norm) {
                max_len = max_len.max(name_norm.len());
            }

            if let Some(full) = icon.full_name.as_deref() {
                let full_norm = normalize_words(full);
                if !full_norm.is_empty() && contains_whole_phrase(&norm_label, &full_norm) {
                    max_len = max_len.max(full_norm.len());
                } else if let Some(singular) = singular_multi_word(&full_norm) {
                    if contains_whole_phrase(&norm_label, singular) {
                        max_len = max_len.max(singular.len());
                    }
                }
            }

            if let Some(aka) = icon.aka.as_deref() {
                let aka_norm = normalize_words(aka);
                if aka_norm.len() >= 2 && contains_whole_phrase(&norm_label, &aka_norm) {
                    max_len = max_len.max(aka_norm.len());
                }
            }

            let slug_words = normalize_words(&icon.slug);
            if !slug_words.is_empty() && contains_whole_phrase(&norm_label, &slug_words) {
                max_len = max_len.max(slug_words.len());
            }
            let stripped_slug = icon
                .slug
                .strip_prefix("aws-")
                .or_else(|| icon.slug.strip_prefix("amazon-"));
            if let Some(stripped) = stripped_slug {
                let stripped_words = normalize_words(stripped);
                if stripped_words.len() >= 2 && contains_whole_phrase(&norm_label, &stripped_words)
                {
                    max_len = max_len.max(stripped_words.len());
                } else if let Some(singular) = singular_multi_word(&stripped_words) {
                    if contains_whole_phrase(&norm_label, singular) {
                        max_len = max_len.max(singular.len());
                    }
                }
            }

            if max_len > 0 {
                let k_rank = kind_rank(icon.kind, prefer_resource);
                let cand = (k_rank, Reverse(max_len), icon);
                let is_better = match best {
                    None => true,
                    Some((bk, br, bent)) => {
                        (k_rank, Reverse(max_len), icon.id.as_str()) < (bk, br, bent.id.as_str())
                    }
                };
                if is_better {
                    best = Some(cand);
                }
            }
        }

        for alias_key in self.rules.aliases.keys() {
            let alias_words = normalize_words(alias_key);
            if alias_words.len() >= 2 && contains_whole_phrase(&norm_label, &alias_words) {
                if let Some(entry) = self.resolve_alias_with_pref(alias_key, None, prefer_resource)
                {
                    let k_rank = kind_rank(entry.kind, prefer_resource);
                    let cand = (k_rank, Reverse(alias_words.len()), entry);
                    let is_better = match best {
                        None => true,
                        Some((bk, br, bent)) => {
                            (k_rank, Reverse(alias_words.len()), entry.id.as_str())
                                < (bk, br, bent.id.as_str())
                        }
                    };
                    if is_better {
                        best = Some(cand);
                    }
                }
            }
        }

        best.map(|(_, _, entry)| entry)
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

fn kind_from_entry_id_prefix(entry_id: &str) -> Option<CatalogEntryKind> {
    let prefix = entry_id.trim().split(':').next()?;
    match prefix.to_ascii_lowercase().as_str() {
        "service" => Some(CatalogEntryKind::Service),
        "resource" => Some(CatalogEntryKind::Resource),
        "group" => Some(CatalogEntryKind::Group),
        "category" => Some(CatalogEntryKind::Category),
        _ => None,
    }
}

fn kind_rank(kind: CatalogEntryKind, prefer_resource: bool) -> u8 {
    if prefer_resource {
        match kind {
            CatalogEntryKind::Resource => 0,
            CatalogEntryKind::Service => 1,
            CatalogEntryKind::Group => 2,
            CatalogEntryKind::Category => 3,
        }
    } else {
        match kind {
            CatalogEntryKind::Service => 0,
            CatalogEntryKind::Resource => 1,
            CatalogEntryKind::Group => 2,
            CatalogEntryKind::Category => 3,
        }
    }
}

fn is_container_image_hint(label: &str, subtitle: Option<&str>) -> bool {
    for raw in [Some(label), subtitle].into_iter().flatten() {
        let words = normalize_words(raw);
        if contains_whole_phrase(&words, "container image")
            || contains_whole_phrase(&words, "ecr image")
        {
            return true;
        }
    }
    false
}

fn is_explicit_resource_query(
    entry_id: Option<&str>,
    slug: Option<&str>,
    label: &str,
    subtitle: Option<&str>,
) -> bool {
    if entry_id
        .map(str::trim)
        .is_some_and(|eid| eid.to_ascii_lowercase().starts_with("resource:"))
    {
        return true;
    }

    const EXPLICIT_RESOURCE_PHRASES: &[&str] = &[
        "users",
        "user",
        "client",
        "clients",
        "container image",
        "ecr image",
        "nat gateway",
        "internet gateway",
        "vpc endpoint",
        "vpc endpoints",
        "alb",
        "nlb",
        "application load balancer",
        "network load balancer",
    ];

    for raw in [entry_id, slug, Some(label), subtitle]
        .into_iter()
        .flatten()
    {
        let words = normalize_words(raw);
        if words.is_empty() {
            continue;
        }
        for phrase in EXPLICIT_RESOURCE_PHRASES {
            if contains_whole_phrase(&words, phrase) {
                return true;
            }
        }
    }
    false
}

fn normalize_words(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in input.chars() {
        if ch == '&' {
            if !prev_space {
                out.push(' ');
            }
            out.push_str("and");
            out.push(' ');
            prev_space = true;
        } else if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn normalize_slug(input: &str) -> String {
    normalize_words(input).replace(' ', "-")
}

fn contains_whole_phrase(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let nlen = needle.len();
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let left_ok = abs == 0 || bytes[abs - 1] == b' ';
        let right_ok = abs + nlen == bytes.len() || bytes[abs + nlen] == b' ';
        if left_ok && right_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn singular_multi_word(words: &str) -> Option<&str> {
    if words.contains(' ') && words.len() >= 5 {
        words.strip_suffix('s')
    } else {
        None
    }
}

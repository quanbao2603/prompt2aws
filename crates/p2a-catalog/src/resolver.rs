use std::cmp::Reverse;

use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::model::CatalogEntryKind;

use crate::registry::CatalogRegistry;
use crate::text_match::{
    contains_whole_phrase, is_container_image_hint, is_explicit_resource_query,
    kind_from_entry_id_prefix, kind_rank, longest_icon_phrase_match, normalize_slug,
    normalize_words, update_best_phrase,
};

impl CatalogRegistry {
    /// Convenience lookup by `entry_id`, curated alias, AWS acronym (`s3`, `ec2`), or slug.
    ///
    /// If a curated alias maps to a canonical ID whose category differs from the active catalog
    /// (for example `security-identity` vs official synced `security-identity-compliance`), this
    /// falls back cleanly to looking up the tail slug after the last `:` in `by_slug`.
    pub fn resolve_alias(&self, query: &str) -> Option<&CatalogIconEntry> {
        self.resolve_alias_with_pref(query, None, false)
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
        let rules = self.classifier_rules();
        if is_container_image_hint(rules, label, subtitle) {
            if let Some(entry) = self.resolve_container_image_resource() {
                return Some(entry);
            }
        }

        let prefer_resource = is_explicit_resource_query(rules, entry_id, slug, label, subtitle);
        let expected_kind = entry_id.and_then(kind_from_entry_id_prefix);

        let clean_eid = entry_id.map(str::trim).filter(|s| !s.is_empty());
        let clean_slug = slug.map(str::trim).filter(|s| !s.is_empty());
        if clean_eid.is_none() && clean_slug.is_none() && self.is_non_aws_external_tool(label) {
            return None;
        }
        let eid_tail = clean_eid
            .and_then(|eid| eid.rsplit(':').next())
            .filter(|s| !s.is_empty());

        if let Some(eid) = clean_eid {
            if let Some(entry) = self.get(eid) {
                return Some(entry);
            }
        }

        for candidate in [clean_eid, eid_tail, clean_slug].into_iter().flatten() {
            if let Some(entry) =
                self.resolve_alias_with_pref(candidate, expected_kind, prefer_resource)
            {
                return Some(entry);
            }
        }

        for candidate in [eid_tail, clean_slug].into_iter().flatten() {
            if let Some(entry) =
                self.resolve_slug_variants(candidate, expected_kind, prefer_resource)
            {
                return Some(entry);
            }
        }

        if self.is_non_aws_external_tool(label) {
            return None;
        }
        if let Some(entry) = self.resolve_by_normalized_text(label, prefer_resource) {
            return Some(entry);
        }
        subtitle.and_then(|sub| self.resolve_by_normalized_text(sub, prefer_resource))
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

    fn resolve_container_image_resource(&self) -> Option<&CatalogIconEntry> {
        let cfg = &self.classifier_rules().container_image;
        if !cfg.target_entry_id.is_empty() {
            if let Some(entry) = self.get(&cfg.target_entry_id) {
                return Some(entry);
            }
        }
        if !cfg.alias_query.is_empty() {
            if let Some(entry) = self.resolve_alias_with_pref(
                &cfg.alias_query,
                Some(CatalogEntryKind::Resource),
                true,
            ) {
                return Some(entry);
            }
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
            let matches_slug = cfg
                .slug_substrings
                .iter()
                .any(|sub| slug_lower.contains(sub.as_str()));
            let matches_fallback = !cfg.fallback_slug.is_empty()
                && slug_lower == cfg.fallback_slug
                && cfg
                    .fallback_categories
                    .iter()
                    .any(|cat| cat == &category_lower);
            if (matches_slug || matches_fallback)
                && best.is_none_or(|prev| icon.id.as_str() < prev.id.as_str())
            {
                best = Some(icon);
            }
        }
        best
    }

    fn resolve_by_normalized_text(
        &self,
        text: &str,
        prefer_resource: bool,
    ) -> Option<&CatalogIconEntry> {
        if self.is_non_aws_external_tool(text) {
            return None;
        }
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
        if let Some(entry) = self.find_exact_name_match(&norm_label, prefer_resource) {
            return Some(entry);
        }
        self.find_longest_phrase_match(&norm_label, prefer_resource)
    }

    fn find_exact_name_match(
        &self,
        norm_label: &str,
        prefer_resource: bool,
    ) -> Option<&CatalogIconEntry> {
        let mut exact_best: Option<(u8, &CatalogIconEntry)> = None;
        for icon in &self.catalog.icons {
            let name_norm = normalize_words(&icon.name);
            let full_norm = icon.full_name.as_deref().map(normalize_words);
            if name_norm == norm_label || full_norm.as_deref() == Some(norm_label) {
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
        exact_best.map(|(_, entry)| entry)
    }

    fn find_longest_phrase_match(
        &self,
        norm_label: &str,
        prefer_resource: bool,
    ) -> Option<&CatalogIconEntry> {
        let mut best: Option<(u8, Reverse<usize>, &CatalogIconEntry)> = None;
        for icon in &self.catalog.icons {
            let max_len = longest_icon_phrase_match(icon, norm_label);
            if max_len > 0 {
                let k_rank = kind_rank(icon.kind, prefer_resource);
                update_best_phrase(&mut best, (k_rank, Reverse(max_len), icon));
            }
        }

        for alias_key in self.rules.aliases.keys() {
            let alias_words = normalize_words(alias_key);
            if alias_words.len() >= 2 && contains_whole_phrase(norm_label, &alias_words) {
                if let Some(entry) = self.resolve_alias_with_pref(alias_key, None, prefer_resource)
                {
                    let k_rank = kind_rank(entry.kind, prefer_resource);
                    update_best_phrase(&mut best, (k_rank, Reverse(alias_words.len()), entry));
                }
            }
        }

        best.map(|(_, _, entry)| entry)
    }
}

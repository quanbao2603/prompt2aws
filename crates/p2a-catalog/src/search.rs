use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::model::CatalogEntryKind;

use crate::registry::CatalogRegistry;

impl CatalogRegistry {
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
                        CatalogEntryKind::Service => 1,
                        CatalogEntryKind::Group => 2,
                        CatalogEntryKind::Resource => 3,
                        CatalogEntryKind::Category => 4,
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

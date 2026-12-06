//! Minimal context & `CatalogHint` selector (`AGENTS.md` §7.1).

use std::collections::BTreeSet;

use p2a_catalog::{CatalogRegistry, ResolvedRule};
use p2a_schema::{AiSelection, ArchitectureDocument, CatalogHint};

use crate::long_spec::{analyze_spec, select_section_spread_hints};

#[path = "context_seeds.rs"]
mod context_seeds;

use context_seeds::VISION_CORE_CATALOG_SEEDS;

pub const DEFAULT_MAX_CATALOG_HINTS: usize = 24;
pub const LONG_PROMPT_MATCHER_THRESHOLD_CHARS: usize = 400;

/// Selects a compact, deterministic set of `CatalogHint`s relevant to the user prompt,
/// active selection, and current page topology (never dumps the full catalog or raw SVG).
pub fn select_catalog_hints(
    registry: &CatalogRegistry,
    prompt: &str,
    doc: &ArchitectureDocument,
    page_id: &str,
    selection: &AiSelection,
    max_hints: usize,
) -> Vec<CatalogHint> {
    select_catalog_hints_for_request(registry, prompt, doc, page_id, selection, max_hints, false)
}

/// Request-aware variant of `select_catalog_hints`.
///
/// When `has_images == true`, allows up to 96 hints and seeds a comprehensive set of 70+
/// common AWS architecture services, actors, and resources so Vision diagram reconstructions
/// have canonical `entry_id`s available even when the text prompt is short (e.g. "Reconstruct this").
pub fn select_catalog_hints_for_request(
    registry: &CatalogRegistry,
    prompt: &str,
    doc: &ArchitectureDocument,
    page_id: &str,
    selection: &AiSelection,
    max_hints: usize,
    has_images: bool,
) -> Vec<CatalogHint> {
    let limit = max_hints.clamp(1, 128);
    let mut picked_ids: BTreeSet<String> = BTreeSet::new();
    let mut hints: Vec<CatalogHint> = Vec::new();

    let mut push_entry = |entry_id: &str| -> bool {
        if hints.len() >= limit || !picked_ids.insert(entry_id.to_string()) {
            return hints.len() >= limit;
        }
        if let Some(entry) = registry.get(entry_id) {
            let scope = match registry.rule_for(entry_id) {
                ResolvedRule::Curated(rule) => Some(format!("{:?}", rule.scope)),
                ResolvedRule::Fallback(fb) => Some(format!("{:?}", fb.inferred_scope)),
            };
            let aliases = entry.aka.iter().cloned().collect();
            hints.push(CatalogHint {
                entry_id: entry.id.clone(),
                name: entry.name.clone(),
                slug: entry.slug.clone(),
                aliases,
                scope,
            });
        }
        hints.len() >= limit
    };

    // 1. Prioritize entries referenced by selected nodes or current page topology.
    if let Some(page) = doc.pages.iter().find(|p| p.id == page_id) {
        let sel_nodes: BTreeSet<&str> = selection.node_ids.iter().map(String::as_str).collect();
        for node in &page.topology.nodes {
            if sel_nodes.contains(node.id.as_str()) {
                if let Some(cref) = node.catalog_ref.as_ref() {
                    if push_entry(&cref.entry_id) {
                        return hints;
                    }
                }
            }
        }
        for node in &page.topology.nodes {
            if let Some(cref) = node.catalog_ref.as_ref() {
                if push_entry(&cref.entry_id) {
                    return hints;
                }
            }
        }
    }

    // 2. Tokenize prompt into keywords and match catalog search (deterministic).
    // Prompts > 400 chars use bilingual VI/EN 1..4-gram matching & round-robin section spread.
    let mut full = false;
    if prompt.chars().count() > LONG_PROMPT_MATCHER_THRESHOLD_CHARS {
        if let Ok(analysis) = analyze_spec(prompt) {
            full = select_section_spread_hints(
                registry,
                prompt,
                &analysis.sections,
                limit,
                &mut push_entry,
            );
        } else {
            for q in crate::long_spec::match_bilingual_aws_services(prompt) {
                for hit in registry.search(&q, 2) {
                    if push_entry(&hit.id) {
                        return hints;
                    }
                }
            }
        }
    } else {
        let tokens = extract_keywords(prompt);
        for token in &tokens {
            for hit in registry.search(token, 4) {
                if push_entry(&hit.id) {
                    return hints;
                }
            }
        }
    }
    if full {
        return hints;
    }

    // 3. Seed core AWS building blocks (richer 40+ set when Vision images are attached).
    if has_images {
        for seed in VISION_CORE_CATALOG_SEEDS {
            let entry = registry
                .resolve_smart(None, Some(seed), seed)
                .or_else(|| registry.search(seed, 1).into_iter().next());
            if let Some(hit) = entry {
                if push_entry(&hit.id) {
                    return hints;
                }
            }
        }
    } else {
        for core_query in [
            "vpc",
            "lambda",
            "s3",
            "rds",
            "api gateway",
            "cloudfront",
            "ecs",
            "dynamodb",
            "sqs",
        ] {
            if let Some(first) = registry.search(core_query, 1).into_iter().next() {
                if push_entry(&first.id) {
                    return hints;
                }
            }
        }
    }

    hints
}

fn extract_keywords(prompt: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for raw in prompt.split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_') {
        let tok = raw.trim().to_ascii_lowercase();
        if tok.len() >= 2 && seen.insert(tok.clone()) {
            out.push(tok);
        }
    }
    out
}

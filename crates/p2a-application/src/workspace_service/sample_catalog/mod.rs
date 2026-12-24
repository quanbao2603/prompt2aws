//! Pure-core canonical sample template catalog metadata for UI gallery (`GET /api/v1/samples`).
//!
//! Extracts real titles, concise subtitles, categories, difficulty levels (1..=3), exact node/edge
//! counts, and up to 4 primary AWS service icons directly from the parsed canonical YAML templates.
//! Zero OS, network, DB, or runtime dependencies.

mod gallery_metadata;
mod service_labels;

use serde::Serialize;

use self::gallery_metadata::gallery_meta;
use self::service_labels::{live_slug_renames, short_service_label};
use crate::sample_templates::CANONICAL_SAMPLE_KEYS;
use crate::workspace_service::sample_service::SampleDocumentService;

/// A single primary AWS service icon preview for a template card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SampleIconSummary {
    pub slug: String,
    pub label: String,
    pub asset: String,
}

/// Full catalog entry for one pre-built AWS template shown in the Templates gallery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SampleTemplateCatalogEntry {
    pub id: &'static str,
    pub title: String,
    pub subtitle: String,
    pub category: &'static str,
    pub level: u8,
    pub node_count: usize,
    pub edge_count: usize,
    pub primary_icons: Vec<SampleIconSummary>,
}

const MAX_PRIMARY_ICONS: usize = 4;

/// Resolves the live catalog asset path for an icon when available, falling back to the embedded template path.
fn resolve_asset_path(
    catalog: Option<&p2a_catalog::CatalogRegistry>,
    entry_id: Option<&str>,
    slug: &str,
    fallback_asset: &str,
) -> String {
    if let Some(reg) = catalog {
        if let Some(id) = entry_id {
            if let Some(entry) = reg.get(id).filter(|e| !e.asset.is_empty()) {
                return entry.asset.clone();
            }
        }
        if let Some(entry) = reg.resolve_alias(slug).filter(|e| !e.asset.is_empty()) {
            return entry.asset.clone();
        }
        for alt in live_slug_renames(slug) {
            if let Some(entry) = reg.resolve_alias(alt).filter(|e| !e.asset.is_empty()) {
                return entry.asset.clone();
            }
        }
    }
    fallback_asset.to_string()
}

/// Builds the complete 50-entry AWS template catalog directly from canonical embedded templates.
pub fn list_sample_template_catalog() -> Vec<SampleTemplateCatalogEntry> {
    list_sample_template_catalog_with_catalog(None)
}

/// Builds the 50-entry AWS template catalog, optionally normalizing icon asset paths against the live `CatalogRegistry`.
pub fn list_sample_template_catalog_with_catalog(
    catalog: Option<&p2a_catalog::CatalogRegistry>,
) -> Vec<SampleTemplateCatalogEntry> {
    let mut out = Vec::with_capacity(CANONICAL_SAMPLE_KEYS.len().saturating_sub(1));
    for key in CANONICAL_SAMPLE_KEYS {
        if *key == "blank" {
            continue;
        }
        let Ok((spec, doc)) = SampleDocumentService::parse_sample(key) else {
            continue;
        };
        let m = gallery_meta(spec.key);
        let page = doc.pages.first();
        let node_count = page.map(|p| p.topology.nodes.len()).unwrap_or(0);
        let edge_count = page.map(|p| p.topology.edges.len()).unwrap_or(0);
        let mut primary_icons: Vec<SampleIconSummary> = Vec::with_capacity(MAX_PRIMARY_ICONS);
        if let Some(p) = page {
            for node in &p.topology.nodes {
                if primary_icons.len() >= MAX_PRIMARY_ICONS {
                    break;
                }
                if matches!(node.kind, p2a_schema::NodeKind::Actor) {
                    continue;
                }
                let Some(cref) = node.catalog_ref.as_ref() else {
                    continue;
                };
                let Some(raw_asset) = cref.asset.as_ref().filter(|a| !a.is_empty()) else {
                    continue;
                };
                if raw_asset.contains("general-icons/") {
                    continue;
                }
                let entry_id = if cref.entry_id.is_empty() {
                    None
                } else {
                    Some(cref.entry_id.as_str())
                };
                let asset = resolve_asset_path(catalog, entry_id, &cref.slug, raw_asset);
                if primary_icons.iter().any(|ic| ic.asset == asset) {
                    continue;
                }
                primary_icons.push(SampleIconSummary {
                    slug: cref.slug.clone(),
                    label: short_service_label(&cref.slug).to_string(),
                    asset,
                });
            }
        }
        out.push(SampleTemplateCatalogEntry {
            id: spec.key,
            title: m.title_override.unwrap_or(&doc.meta.title).to_string(),
            subtitle: m
                .subtitle_override
                .map(str::to_string)
                .or_else(|| doc.meta.description.clone())
                .unwrap_or_default(),
            category: m.category,
            level: m.level,
            node_count,
            edge_count,
            primary_icons,
        });
    }
    out
}

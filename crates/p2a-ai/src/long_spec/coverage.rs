//! Stage-3 pure deterministic Requirements Coverage Auditor (`B7-1`).
//!
//! Matches each `SpecRequirement` (`REQ-01..REQ-N`) strictly against **validated** topology
//! nodes/edges in `ArchitectureDocument` (never treating prompt text or unknown services as covered).

use std::collections::BTreeSet;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{ArchitectureDocument, ArchitecturePage, Node, ValidationReport};
use p2a_security_core::Redactor;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::long_spec::blueprint::{
    ArchitectureBlueprint, LongSpecProvenance, RequirementPriority, SpecRequirement,
};
use crate::long_spec::phrase_matcher::{fold_vietnamese_accents, tokenize_unicode_words};

pub const COVERAGE_POLICY_VERSION: &str = "p2a-coverage/1";
pub const DEFAULT_COVERAGE_THRESHOLD_PCT: u8 = 85;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageItemStatus {
    Exact,
    Partial,
    Missing,
    Ambiguous,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpecCoverageItem {
    pub requirement_id: String,
    pub title: String,
    pub priority: RequirementPriority,
    pub status: CoverageItemStatus,
    pub covered_by_node_ids: Vec<String>,
    pub covered_by_edge_ids: Vec<String>,
    pub missing_services: Vec<String>,
    pub source_section_indices: Vec<usize>,
    pub confidence: f32,
    pub evidence_summary: String,
    pub requires_human_review: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpecCoverageReport {
    pub policy_version: String,
    pub total_requirements: usize,
    pub exact_count: usize,
    pub partial_count: usize,
    pub missing_count: usize,
    pub ambiguous_count: usize,
    pub unsupported_count: usize,
    pub coverage_pct: f32,
    pub threshold_pct: u8,
    pub passes_threshold: bool,
    pub hard_requirements_satisfied: bool,
    pub items: Vec<SpecCoverageItem>,
    pub source_digest: String,
    pub catalog_content_hash: String,
    pub ruleset_hash: String,
}

/// Audits `blueprint.requirements` against the validated `doc` topology and `registry`.
/// Unknown or unresolvable catalog services NEVER count toward `Exact` coverage.
pub fn audit_requirements_coverage(
    blueprint: &ArchitectureBlueprint,
    doc: &ArchitectureDocument,
    _validation: &ValidationReport,
    registry: &CatalogRegistry,
    source_digest: &str,
    threshold_pct: u8,
) -> SpecCoverageReport {
    let redactor = Redactor::new();
    let unknown_set: BTreeSet<String> = blueprint
        .unknown_services
        .iter()
        .map(|s| fold_vietnamese_accents(s).to_ascii_lowercase())
        .collect();

    let mut items = Vec::with_capacity(blueprint.requirements.len());
    let (
        mut exact_count,
        mut partial_count,
        mut missing_count,
        mut ambiguous_count,
        mut unsupported_count,
    ) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut hard_requirements_satisfied = true;

    for req in &blueprint.requirements {
        let item = audit_single_requirement(req, doc, registry, &unknown_set, &redactor);
        if req.priority == RequirementPriority::Hard && item.status != CoverageItemStatus::Exact {
            hard_requirements_satisfied = false;
        }
        match item.status {
            CoverageItemStatus::Exact => exact_count += 1,
            CoverageItemStatus::Partial => partial_count += 1,
            CoverageItemStatus::Missing => missing_count += 1,
            CoverageItemStatus::Ambiguous => ambiguous_count += 1,
            CoverageItemStatus::Unsupported => unsupported_count += 1,
        }
        items.push(item);
    }

    let total = items.len();
    let coverage_pct = if total == 0 {
        0.0
    } else {
        let weighted = (exact_count as f32) + 0.5 * (partial_count as f32);
        ((weighted / (total as f32)) * 1000.0).round() / 10.0
    };
    let eff_threshold = threshold_pct.clamp(1, 100);
    let passes_threshold =
        total > 0 && coverage_pct >= f32::from(eff_threshold) && hard_requirements_satisfied;

    let rules_bytes = serde_json::to_vec(registry.rules()).unwrap_or_default();
    let ruleset_hash = hex::encode(Sha256::digest(&rules_bytes));

    SpecCoverageReport {
        policy_version: COVERAGE_POLICY_VERSION.to_string(),
        total_requirements: total,
        exact_count,
        partial_count,
        missing_count,
        ambiguous_count,
        unsupported_count,
        coverage_pct,
        threshold_pct: eff_threshold,
        passes_threshold,
        hard_requirements_satisfied,
        items,
        source_digest: source_digest.to_string(),
        catalog_content_hash: registry.catalog().content_hash.clone(),
        ruleset_hash,
    }
}

fn audit_single_requirement(
    req: &SpecRequirement,
    doc: &ArchitectureDocument,
    registry: &CatalogRegistry,
    unknown_set: &BTreeSet<String>,
    redactor: &Redactor,
) -> SpecCoverageItem {
    let source_section_indices: Vec<usize> = req.section_hint.into_iter().collect();
    let mut covered_nodes = BTreeSet::new();
    let mut covered_edges = BTreeSet::new();
    let mut missing_services = Vec::new();
    let mut matched_expected = 0usize;
    let mut unsupported_expected = 0usize;

    let ordered_pages: Vec<&ArchitecturePage> = doc
        .pages
        .iter()
        .filter(|p| p.id == req.target_page_id)
        .chain(doc.pages.iter().filter(|p| p.id != req.target_page_id))
        .collect();

    if req.expected_services.is_empty() {
        let title_tokens: BTreeSet<String> =
            tokenize_unicode_words(&req.title).into_iter().collect();
        for page in &ordered_pages {
            for node in &page.topology.nodes {
                if node.catalog_ref.is_some() && node_matches_tokens(node, &title_tokens) {
                    covered_nodes.insert(node.id.clone());
                }
            }
        }
        collect_touching_edges(&ordered_pages, &covered_nodes, &mut covered_edges);
        let (status, confidence, summary) = if covered_nodes.is_empty() {
            (
                CoverageItemStatus::Missing,
                0.0,
                format!(
                    "No validated node matched requirement '{}' on '{}'",
                    req.id, req.target_page_id
                ),
            )
        } else {
            (
                CoverageItemStatus::Ambiguous,
                0.55,
                format!(
                    "Keyword heuristic matched {} node(s) without explicit expected_services",
                    covered_nodes.len()
                ),
            )
        };
        let (clean_summary, _) = redactor.redact_text(&summary);
        return SpecCoverageItem {
            requirement_id: req.id.clone(),
            title: req.title.clone(),
            priority: req.priority,
            status,
            covered_by_node_ids: covered_nodes.into_iter().collect(),
            covered_by_edge_ids: covered_edges.into_iter().collect(),
            missing_services,
            source_section_indices,
            confidence,
            evidence_summary: clean_summary,
            requires_human_review: true,
        };
    }

    for svc in &req.expected_services {
        let norm_svc = fold_vietnamese_accents(svc).to_ascii_lowercase();
        let resolved_entry = if unknown_set.contains(&norm_svc) {
            None
        } else {
            registry
                .resolve_smart(None, Some(svc), svc)
                .or_else(|| registry.search(&norm_svc, 1).into_iter().next())
        };

        let Some(catalog_entry) = resolved_entry else {
            unsupported_expected += 1;
            missing_services.push(svc.clone());
            continue;
        };

        let mut found_for_svc = false;
        for page in &ordered_pages {
            for node in &page.topology.nodes {
                let Some(cref) = node.catalog_ref.as_ref() else {
                    continue;
                };
                if registry.get(&cref.entry_id).is_none() {
                    continue;
                }
                if cref.entry_id == catalog_entry.id
                    || cref.slug.eq_ignore_ascii_case(&catalog_entry.slug)
                {
                    covered_nodes.insert(node.id.clone());
                    found_for_svc = true;
                }
            }
        }
        if found_for_svc {
            matched_expected += 1;
        } else {
            missing_services.push(svc.clone());
        }
    }

    collect_touching_edges(&ordered_pages, &covered_nodes, &mut covered_edges);

    let total_expected = req.expected_services.len();
    let (status, confidence, review, summary) = if matched_expected == total_expected
        && unsupported_expected == 0
    {
        (
                CoverageItemStatus::Exact,
                1.0,
                false,
                format!(
                    "All {total_expected} expected catalog service(s) validated on topology ({} node(s))",
                    covered_nodes.len()
                ),
            )
    } else if matched_expected > 0 {
        (
            CoverageItemStatus::Partial,
            (matched_expected as f32) / (total_expected as f32),
            true,
            format!(
                "Matched {matched_expected}/{total_expected} service(s); missing/unsupported: [{}]",
                missing_services.join(", ")
            ),
        )
    } else if unsupported_expected > 0 {
        (
            CoverageItemStatus::Unsupported,
            0.0,
            true,
            format!(
                "Unsupported/unknown service(s) not in catalog: [{}]",
                missing_services.join(", ")
            ),
        )
    } else {
        (
            CoverageItemStatus::Missing,
            0.0,
            true,
            format!(
                "Missing validated nodes for expected services: [{}]",
                missing_services.join(", ")
            ),
        )
    };

    let (clean_summary, _) = redactor.redact_text(&summary);
    SpecCoverageItem {
        requirement_id: req.id.clone(),
        title: req.title.clone(),
        priority: req.priority,
        status,
        covered_by_node_ids: covered_nodes.into_iter().collect(),
        covered_by_edge_ids: covered_edges.into_iter().collect(),
        missing_services,
        source_section_indices,
        confidence,
        evidence_summary: clean_summary,
        requires_human_review: review,
    }
}

fn node_matches_tokens(node: &Node, tokens: &BTreeSet<String>) -> bool {
    let mut node_toks = tokenize_unicode_words(&node.label);
    if let Some(ref sub) = node.subtitle {
        node_toks.extend(tokenize_unicode_words(sub));
    }
    if let Some(ref cref) = node.catalog_ref {
        node_toks.extend(tokenize_unicode_words(&cref.slug));
    }
    node_toks.iter().any(|t| tokens.contains(t))
}

fn collect_touching_edges(
    pages: &[&ArchitecturePage],
    covered_nodes: &BTreeSet<String>,
    covered_edges: &mut BTreeSet<String>,
) {
    if covered_nodes.is_empty() {
        return;
    }
    for page in pages {
        for edge in &page.topology.edges {
            if covered_nodes.contains(&edge.from) || covered_nodes.contains(&edge.to) {
                covered_edges.insert(edge.id.clone());
            }
        }
    }
}

pub struct LongSpecSynthesisRequest<'a> {
    pub provider: &'a dyn p2a_ports::AiProviderPort,
    pub registry: &'a p2a_catalog::CatalogRegistry,
    pub document_id: &'a str,
    pub document_title: &'a str,
    pub user_prompt: &'a str,
    pub request_id: &'a str,
    pub config: &'a crate::healer::SemanticHealConfig,
    pub max_pages: usize,
    pub max_requirements: usize,
    pub coverage_threshold_pct: u8,
    pub cancel: &'a dyn p2a_ports::CancellationCheck,
    pub progress: &'a dyn crate::progress::AiProgressSink,
}

impl std::fmt::Debug for LongSpecSynthesisRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LongSpecSynthesisRequest")
            .field("provider", &self.provider.provider_id())
            .field("document_id", &self.document_id)
            .field("request_id", &self.request_id)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct LongSpecSynthesisResult {
    pub document: ArchitectureDocument,
    pub validation: ValidationReport,
    pub blueprint: ArchitectureBlueprint,
    pub coverage_report: SpecCoverageReport,
    pub provenance: LongSpecProvenance,
    pub normalization_report: Option<crate::healer::NormalizationReport>,
    pub warnings: Vec<String>,
}

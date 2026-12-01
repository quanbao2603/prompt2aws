use p2a_schema::catalog::{
    CapabilityMatrix, CuratedRulesDocument, CuratedServiceRule, GeneratedCatalog,
};
use p2a_schema::{AwsScope, CatalogEntryKind};
use serde::{Deserialize, Serialize};

/// Fallback rule synthesized when an official catalog entry exists in `catalog.generated.json`
/// but has not yet been annotated in `rules.curated.yaml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FallbackRule {
    pub inferred_scope: AwsScope,
    pub capabilities: CapabilityMatrix,
}

/// Result of resolving AWS semantic rules for a catalog `entry_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedRule<'a> {
    Curated(&'a CuratedServiceRule),
    Fallback(FallbackRule),
}

impl<'a> ResolvedRule<'a> {
    pub fn is_fallback(&self) -> bool {
        matches!(self, Self::Fallback(_))
    }

    pub fn scope(&self) -> AwsScope {
        match self {
            Self::Curated(rule) => rule.scope,
            Self::Fallback(fb) => fb.inferred_scope,
        }
    }

    pub fn capabilities(&self) -> &CapabilityMatrix {
        match self {
            Self::Curated(rule) => &rule.capabilities,
            Self::Fallback(fb) => &fb.capabilities,
        }
    }
}

/// Summary of how completely `rules.curated.yaml` covers the active `catalog.generated.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleCoverageReport {
    pub total_services: usize,
    pub covered_services: usize,
    pub uncovered_service_ids: Vec<String>,
    pub partial_rule_coverage: bool,
}

/// Computes which service entries in `catalog` do not yet have curated rules.
pub fn compute_rule_coverage(
    catalog: &GeneratedCatalog,
    rules: &CuratedRulesDocument,
) -> RuleCoverageReport {
    let mut total_services = 0usize;
    let mut covered_services = 0usize;
    let mut uncovered = Vec::new();

    for entry in &catalog.icons {
        if entry.kind != CatalogEntryKind::Service {
            continue;
        }
        total_services += 1;
        if rules.services.contains_key(&entry.id) {
            covered_services += 1;
        } else {
            uncovered.push(entry.id.clone());
        }
    }

    uncovered.sort();
    let partial_rule_coverage = !uncovered.is_empty();

    RuleCoverageReport {
        total_services,
        covered_services,
        uncovered_service_ids: uncovered,
        partial_rule_coverage,
    }
}

/// Synthesizes a conservative fallback rule so newly released AWS services can render
/// immediately while validators emit `VALIDATOR_UNKNOWN_CURATED_RULE`.
pub fn fallback_rule_for_category(category: Option<&str>, kind: CatalogEntryKind) -> FallbackRule {
    let inferred_scope = match (kind, category) {
        (CatalogEntryKind::Resource, Some("general-icons")) => AwsScope::External,
        _ => AwsScope::Regional,
    };

    FallbackRule {
        inferred_scope,
        capabilities: CapabilityMatrix {
            can_discover: false,
            can_render: true,
            can_deploy: false,
            can_destroy: false,
            can_read_logs: false,
            can_price: false,
            supports_local: false,
            requires_approval: true,
        },
    }
}

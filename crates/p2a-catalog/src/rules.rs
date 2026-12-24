use p2a_schema::catalog::{
    CapabilityMatrix, CuratedRulesDocument, CuratedServiceRule, GeneratedCatalog,
};
use p2a_schema::{AwsScope, CatalogEntryKind};

/// Rule resolution outcome distinguishing human-curated rules from fallback rules.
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

/// Safe fallback rule for newly released AWS catalog entries that have not yet been curated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FallbackRule {
    pub inferred_scope: AwsScope,
    pub capabilities: CapabilityMatrix,
    pub reason: String,
}

impl FallbackRule {
    pub fn for_category(category: Option<&str>) -> Self {
        let inferred_scope = match category {
            Some("general-icons") => AwsScope::External,
            _ => AwsScope::Regional,
        };
        Self {
            inferred_scope,
            capabilities: CapabilityMatrix {
                can_render: true,
                requires_approval: true,
                ..CapabilityMatrix::default()
            },
            reason: "no curated rule found; using fallback capability".to_string(),
        }
    }
}

/// Indicates whether all service entries in the loaded catalog have matching curated rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleCoverageStatus {
    Full,
    PartialRuleCoverage,
}

/// Lists all `service:*` entries present in `catalog` that do not have a rule in `rules`.
pub fn compute_uncovered_services(
    catalog: &GeneratedCatalog,
    rules: &CuratedRulesDocument,
) -> Vec<String> {
    let mut uncovered: Vec<String> = catalog
        .icons
        .iter()
        .filter(|icon| icon.kind == CatalogEntryKind::Service)
        .filter(|icon| !rules.services.contains_key(&icon.id))
        .map(|icon| icon.id.clone())
        .collect();
    uncovered.sort();
    uncovered
}

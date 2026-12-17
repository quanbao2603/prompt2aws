//! Open/Closed AWS Well-Architected + Security/Cost Guardrail rule engine.

pub(crate) mod authority;
pub(crate) mod az_classifier;
pub(crate) mod catalog_classifiers;
pub mod cost;
mod cost_bedrock;
pub mod helpers;
pub mod operational_excellence;
mod ops_bedrock;
pub mod performance;
mod post_process;
pub mod registry;
mod topology_evidence;

pub(crate) use topology_evidence::{has_direct_kms_edge, has_direct_waf_traffic_edge};
pub mod reliability;
pub mod security;
pub mod sustainability;

use std::collections::BTreeMap;
use std::sync::OnceLock;

use p2a_catalog::CatalogRegistry;
use p2a_schema::{ArchitectureDocument, Container, Edge, Node};

use crate::autofix::{AutoFixContext, AutoFixPlan};
use crate::error::WellArchitectedError;
use crate::model::{
    ArchitectureFinding, ArchitectureReviewReport, FindingSeverity, FindingStatus, ReviewOptions,
    RuleDefinition, WellArchitectedPillar,
};

pub use helpers::make_finding_id;
pub use registry::RuleRegistry;

pub const ENGINE_VERSION: &str = "p2a-well-architected/1";
pub const RULESET_VERSION: &str = "aws-wa-guardrails/1.2";

/// Alias for `WellArchitectedPillar` exposed on the `WellArchitectedRule` trait.
pub type Pillar = WellArchitectedPillar;

/// Alias for `ArchitectureFinding` exposed on the `WellArchitectedRule` trait.
pub type ReviewFinding = ArchitectureFinding;

static BASELINE_CATALOG: OnceLock<Result<CatalogRegistry, String>> = OnceLock::new();

/// Returns a cached baseline embedded [`CatalogRegistry`] for legacy callers without an explicit registry.
pub(crate) fn baseline_catalog() -> Result<&'static CatalogRegistry, WellArchitectedError> {
    match BASELINE_CATALOG
        .get_or_init(|| CatalogRegistry::from_embedded().map_err(|e| format!("{}: {e}", e.code())))
    {
        Ok(reg) => Ok(reg),
        Err(reason) => Err(WellArchitectedError::RuleEvaluationFailed {
            rule_id: "catalog-init".to_string(),
            reason: reason.clone(),
        }),
    }
}

/// Eligibility context passed to [`WellArchitectedRule::can_autofix`].
#[derive(Debug)]
pub struct AutoFixEligibilityContext<'a> {
    pub doc: &'a ArchitectureDocument,
    pub finding: &'a ArchitectureFinding,
    pub target_node: Option<&'a Node>,
    pub catalog: &'a CatalogRegistry,
}

/// Immutable pre-indexed evaluation context shared across all rules during a review pass.
#[derive(Debug)]
pub struct RuleEvalContext<'a> {
    pub canonical: &'a ArchitectureDocument,
    pub options: &'a ReviewOptions,
    pub topology_fingerprint: &'a str,
    pub catalog: &'a CatalogRegistry,
    pub all_nodes: Vec<(&'a str, &'a Node)>,
    pub all_containers: Vec<(&'a str, &'a Container)>,
    pub container_maps: BTreeMap<&'a str, BTreeMap<&'a str, &'a Container>>,
}

impl<'a> RuleEvalContext<'a> {
    /// Builds a [`RuleEvalContext`] backed by an explicit [`CatalogRegistry`] (`S3-1`).
    pub fn with_catalog(
        canonical: &'a ArchitectureDocument,
        options: &'a ReviewOptions,
        topology_fingerprint: &'a str,
        catalog: &'a CatalogRegistry,
    ) -> Self {
        let mut all_nodes = Vec::new();
        let mut all_containers = Vec::new();
        let mut container_maps = BTreeMap::new();
        for page in &canonical.pages {
            let mut cmap = BTreeMap::new();
            for c in &page.topology.containers {
                cmap.insert(c.id.as_str(), c);
                all_containers.push((page.id.as_str(), c));
            }
            container_maps.insert(page.id.as_str(), cmap);
            for n in &page.topology.nodes {
                all_nodes.push((page.id.as_str(), n));
            }
        }
        Self {
            canonical,
            options,
            topology_fingerprint,
            catalog,
            all_nodes,
            all_containers,
            container_maps,
        }
    }

    /// Backwards-compatible builder using the baseline embedded [`CatalogRegistry`].
    pub fn try_new(
        canonical: &'a ArchitectureDocument,
        options: &'a ReviewOptions,
        topology_fingerprint: &'a str,
    ) -> Result<Self, WellArchitectedError> {
        let catalog = baseline_catalog()?;
        Ok(Self::with_catalog(
            canonical,
            options,
            topology_fingerprint,
            catalog,
        ))
    }

    /// Returns nodes belonging to `page_id`, or an empty slice if `page_id` is absent.
    pub fn nodes_on_page(&self, page_id: &str) -> &[Node] {
        self.canonical
            .pages
            .iter()
            .find(|p| p.id == page_id)
            .map(|p| p.topology.nodes.as_slice())
            .unwrap_or(&[])
    }

    /// Returns edges belonging to `page_id`, or an empty slice if `page_id` is absent.
    pub fn edges_on_page(&self, page_id: &str) -> &[Edge] {
        self.canonical
            .pages
            .iter()
            .find(|p| p.id == page_id)
            .map(|p| p.topology.edges.as_slice())
            .unwrap_or(&[])
    }
}

/// Extensible Open/Closed trait for AWS Well-Architected & Security/Cost guardrail rules.
///
/// Implementing a new rule requires only defining a struct implementing `id`, `pillar`, and
/// `evaluate` (optionally overriding `definition` and `is_applicable`) and registering it on
/// [`RuleRegistry`].
pub trait WellArchitectedRule: Send + Sync {
    fn id(&self) -> &'static str;
    fn pillar(&self) -> Pillar;
    fn evaluate(&self, ctx: &RuleEvalContext<'_>, out: &mut Vec<ReviewFinding>);

    /// The default severity to display when the finding's evaluated severity is Unknown.
    fn default_severity(&self) -> FindingSeverity {
        FindingSeverity::Medium
    }

    /// The verified AWS authority descriptor for this rule, if one is registered.
    fn authority(&self) -> Option<crate::model::AwsAuthorityRef> {
        crate::rules::authority::builtin_rule_authority(self.id())
    }

    /// Metadata entry returned by [`RuleRegistry::catalog`] and included in [`ruleset_hash`].
    fn definition(&self) -> RuleDefinition {
        RuleDefinition {
            rule_id: self.id().to_string(),
            version: "1.0".to_string(),
            pillar: self.pillar(),
            default_severity: FindingSeverity::Medium,
            title: self.id().to_string(),
            description: String::new(),
            guardrail: false,
            authority: None,
        }
    }

    /// Whether the rule matched applicable resources even when zero findings were emitted.
    ///
    /// Used when `ReviewOptions::include_not_applicable` is enabled so passing resource checks
    /// are not misclassified as `NotApplicable`.
    fn is_applicable(&self, _ctx: &RuleEvalContext<'_>) -> bool {
        false
    }

    /// Whether this rule provides a deterministic Auto-Fix handler (`S3-3`).
    fn supports_autofix(&self) -> bool {
        false
    }

    /// Whether `ctx.finding` has enough verified evidence for non-fabricating Auto-Fix.
    fn can_autofix(&self, ctx: &AutoFixEligibilityContext<'_>) -> bool {
        self.supports_autofix()
            && matches!(
                ctx.finding.status,
                FindingStatus::Open | FindingStatus::Unknown
            )
    }

    /// Produces a previewable [`AutoFixPlan`] (`TopologyPatch` with `requires_approval = true`).
    fn autofix(
        &self,
        _ctx: &AutoFixContext<'_>,
    ) -> Option<Result<AutoFixPlan, WellArchitectedError>> {
        None
    }
}

/// Returns the deterministic, versioned catalog of all 38 built-in AWS Well-Architected & Guardrail rules.
pub fn builtin_rule_catalog() -> Vec<RuleDefinition> {
    RuleRegistry::default_aws_rules().catalog()
}

/// Deterministic SHA-256 hash of the built-in rule catalog for artifact provenance.
pub fn ruleset_hash() -> String {
    RuleRegistry::default_aws_rules().ruleset_hash()
}

/// Evaluates all 38 default AWS Well-Architected & Guardrails rules using an injected [`CatalogRegistry`].
pub fn evaluate_document_with_catalog(
    doc: &ArchitectureDocument,
    options: &ReviewOptions,
    catalog: &CatalogRegistry,
) -> Result<ArchitectureReviewReport, WellArchitectedError> {
    RuleRegistry::default_aws_rules().evaluate_with_catalog(doc, options, catalog)
}

/// Evaluates all 38 default AWS Well-Architected & Guardrails rules deterministically on a canonical document.
pub fn evaluate_document(
    doc: &ArchitectureDocument,
    options: &ReviewOptions,
) -> Result<ArchitectureReviewReport, WellArchitectedError> {
    RuleRegistry::default_aws_rules().evaluate(doc, options)
}

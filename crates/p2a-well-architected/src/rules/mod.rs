//! Open/Closed AWS Well-Architected + Security/Cost Guardrail rule engine.

pub(crate) mod az_classifier;
pub(crate) mod classifiers;
pub mod cost;
pub mod helpers;
pub mod operational_excellence;
pub mod performance;
pub mod registry;
pub mod reliability;
pub mod security;
pub mod sustainability;

use std::collections::BTreeMap;

use p2a_schema::{ArchitectureDocument, Container, Edge, Node};

use crate::error::WellArchitectedError;
use crate::model::{
    ArchitectureFinding, ArchitectureReviewReport, FindingSeverity, ReviewOptions, RuleDefinition,
    WellArchitectedPillar,
};

pub use helpers::make_finding_id;
pub use registry::RuleRegistry;

pub const ENGINE_VERSION: &str = "p2a-well-architected/1";
pub const RULESET_VERSION: &str = "aws-wa-guardrails/1.2";

/// Alias for `WellArchitectedPillar` exposed on the `WellArchitectedRule` trait.
pub type Pillar = WellArchitectedPillar;

/// Alias for `ArchitectureFinding` exposed on the `WellArchitectedRule` trait.
pub type ReviewFinding = ArchitectureFinding;

/// Immutable pre-indexed evaluation context shared across all rules during a review pass.
#[derive(Debug)]
pub struct RuleEvalContext<'a> {
    pub canonical: &'a ArchitectureDocument,
    pub options: &'a ReviewOptions,
    pub topology_fingerprint: &'a str,
    pub all_nodes: Vec<(&'a str, &'a Node)>,
    pub all_containers: Vec<(&'a str, &'a Container)>,
    pub container_maps: BTreeMap<&'a str, BTreeMap<&'a str, &'a Container>>,
}

impl<'a> RuleEvalContext<'a> {
    pub fn new(
        canonical: &'a ArchitectureDocument,
        options: &'a ReviewOptions,
        topology_fingerprint: &'a str,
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
            all_nodes,
            all_containers,
            container_maps,
        }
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
        }
    }

    /// Whether the rule matched applicable resources even when zero findings were emitted.
    ///
    /// Used when `ReviewOptions::include_not_applicable` is enabled so passing resource checks
    /// are not misclassified as `NotApplicable`.
    fn is_applicable(&self, _ctx: &RuleEvalContext<'_>) -> bool {
        false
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

/// Evaluates all 38 default AWS Well-Architected & Guardrails rules deterministically on a canonical document.
pub fn evaluate_document(
    doc: &ArchitectureDocument,
    options: &ReviewOptions,
) -> Result<ArchitectureReviewReport, WellArchitectedError> {
    RuleRegistry::default_aws_rules().evaluate(doc, options)
}

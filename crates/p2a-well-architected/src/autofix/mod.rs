//! Pure, deterministic 1-click Auto-Fix proposal engine (`TopologyPatch` preview, never auto-committed).
//!
//! Architectural invariants:
//! - 100% pure core Rust (zero OS, network, clock, filesystem, or Tokio dependencies).
//! - Open/Closed dispatch through [`WellArchitectedRule::autofix`] and [`RuleRegistry::propose_autofix_with_catalog`].
//! - Never mutates `ArchitectureDocument`; emits preview `TopologyPatch` with `requires_approval = true`.
//! - Every `UpdateNode` operation clones and merges existing `node.metadata` so unrelated keys are preserved.

pub(crate) mod edge_fixes;
pub(crate) mod genai_container_fixes;
pub(crate) mod iam_ssm_fixes;
pub(crate) mod ops_fixes;
pub(crate) mod reliability_fixes;
pub(crate) mod security_fixes;
pub(crate) mod serverless_fixes;

use std::collections::BTreeSet;

use p2a_catalog::CatalogRegistry;
use p2a_schema::patch::{
    NodeChanges, PatchActor, PatchSource, TopologyOperation, TopologyPatch, CURRENT_PATCH_VERSION,
};
use p2a_schema::{is_valid_stable_id, ArchitectureDocument, ArchitecturePage, Node};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::WellArchitectedError;
use crate::model::{ArchitectureFinding, ReviewOptions};
use crate::rules::RuleRegistry;

/// Previewable remediation proposal for a single Well-Architected finding (requires user approval).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AutoFixPlan {
    pub finding_id: String,
    pub rule_id: String,
    pub patch: TopologyPatch,
    pub summary: String,
    pub rationale: String,
    pub requires_approval: bool,
}

/// Returns `true` if `rule_id` has a deterministic 1-click Auto-Fix generator in the default registry.
pub fn is_autofix_supported(rule_id: &str) -> bool {
    RuleRegistry::default_aws_rules().is_autofix_supported(rule_id)
}

/// Proposes a deterministic `AutoFixPlan` (`TopologyPatch`) for `finding_id` without mutating `doc`.
pub fn propose_finding_autofix(
    doc: &ArchitectureDocument,
    finding_id: &str,
    options: &ReviewOptions,
) -> Result<AutoFixPlan, WellArchitectedError> {
    RuleRegistry::default_aws_rules().propose_autofix(doc, finding_id, options)
}

/// Proposes a deterministic `AutoFixPlan` using an explicit [`CatalogRegistry`] (`S3-1` + `S3-3`).
pub fn propose_finding_autofix_with_catalog(
    doc: &ArchitectureDocument,
    finding_id: &str,
    options: &ReviewOptions,
    catalog: &CatalogRegistry,
) -> Result<AutoFixPlan, WellArchitectedError> {
    RuleRegistry::default_aws_rules()
        .propose_autofix_with_catalog(doc, finding_id, options, catalog)
}

/// Evaluation context passed to [`WellArchitectedRule::autofix`].
#[derive(Debug)]
pub struct AutoFixContext<'a> {
    pub doc: &'a ArchitectureDocument,
    pub finding: &'a ArchitectureFinding,
    pub topo_fp: &'a str,
    pub catalog: &'a CatalogRegistry,
}

impl<'a> AutoFixContext<'a> {
    /// Resolves the primary page & node referenced by `finding.affected_ids[0]`.
    pub fn target_node(&self) -> Result<(&'a ArchitecturePage, &'a Node), WellArchitectedError> {
        let target_id = self.finding.affected_ids.first().ok_or_else(|| {
            WellArchitectedError::InvalidInput {
                reason: format!(
                    "finding '{}' has no affected element ID",
                    self.finding.finding_id
                ),
            }
        })?;
        for page in &self.doc.pages {
            if let Some(node) = page.topology.nodes.iter().find(|n| &n.id == target_id) {
                return Ok((page, node));
            }
        }
        Err(WellArchitectedError::InvalidInput {
            reason: format!(
                "target node '{target_id}' for finding '{}' was not found",
                self.finding.finding_id
            ),
        })
    }

    /// Builds an approval-gated [`AutoFixPlan`] wrapping `operations` for `page_id`.
    pub fn build_plan(
        &self,
        page_id: &str,
        summary: String,
        rationale: String,
        operations: Vec<TopologyOperation>,
    ) -> AutoFixPlan {
        AutoFixPlan {
            finding_id: self.finding.finding_id.clone(),
            rule_id: self.finding.rule_id.clone(),
            patch: TopologyPatch {
                patch_kind: "topology".to_string(),
                patch_version: CURRENT_PATCH_VERSION,
                document_revision: Some(self.doc.document_revision),
                target_page_id: page_id.to_string(),
                base_topology_fingerprint: self.topo_fp.to_string(),
                base_full_fingerprint: None,
                summary: summary.clone(),
                source: PatchSource {
                    actor: PatchActor::User,
                    provider: Some("p2a-well-architected".to_string()),
                    request_id: format!("autofix:{}", self.finding.finding_id),
                },
                operations,
            },
            summary,
            rationale,
            requires_approval: true,
        }
    }
}

/// Clones `node.metadata`, merges `updates` into it, and returns an `UpdateNode` operation
/// so unrelated metadata keys are never dropped by `apply_update_node`.
pub fn merge_node_metadata_op(node: &Node, updates: &[(&str, Value)]) -> TopologyOperation {
    let mut merged = node.metadata.clone();
    for (key, value) in updates {
        merged.insert((*key).to_string(), value.clone());
    }
    TopologyOperation::UpdateNode {
        id: node.id.clone(),
        changes: NodeChanges {
            metadata: Some(merged),
            ..Default::default()
        },
    }
}

pub(crate) fn collect_page_entity_ids(page: &ArchitecturePage) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for c in &page.topology.containers {
        ids.insert(c.id.clone());
    }
    for n in &page.topology.nodes {
        ids.insert(n.id.clone());
    }
    for e in &page.topology.edges {
        ids.insert(e.id.clone());
    }
    for a in &page.topology.annotations {
        ids.insert(a.id.clone());
    }
    ids
}

pub(crate) fn next_unique_id(base: &str, existing: &mut BTreeSet<String>) -> String {
    let normalized = if base
        .as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_alphabetic())
    {
        base.to_string()
    } else {
        format!("id_{base}")
    };

    if !existing.contains(&normalized) && is_valid_stable_id(&normalized) {
        existing.insert(normalized.clone());
        return normalized;
    }

    let mut suffix = 2usize;
    loop {
        let tail = format!("_{suffix}");
        let max_prefix = 64usize.saturating_sub(tail.len());
        let prefix: String = normalized.chars().take(max_prefix).collect();
        let candidate = format!("{prefix}{tail}");
        if !existing.contains(&candidate) && is_valid_stable_id(&candidate) {
            existing.insert(candidate.clone());
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

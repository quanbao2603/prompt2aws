//! Pure, deterministic 1-click Auto-Fix proposal engine (`TopologyPatch` preview, never auto-committed).
//!
//! Architectural invariants:
//! - 100% pure core Rust (zero OS, network, clock, filesystem, or Tokio dependencies).
//! - Never mutates `ArchitectureDocument`; emits preview `TopologyPatch` with `requires_approval = true`.
//! - Every `UpdateNode` operation clones and merges existing `node.metadata` so unrelated keys are preserved.

mod edge_fixes;
mod genai_container_fixes;
mod iam_ssm_fixes;
mod ops_fixes;
mod reliability_fixes;
mod security_fixes;
mod serverless_fixes;

use std::collections::BTreeSet;

use p2a_schema::patch::{
    NodeChanges, PatchActor, PatchSource, TopologyOperation, TopologyPatch, CURRENT_PATCH_VERSION,
};
use p2a_schema::{
    canonicalize_document, is_valid_stable_id, ArchitectureDocument, ArchitecturePage, Node,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::WellArchitectedError;
use crate::model::{ArchitectureFinding, FindingStatus, ReviewOptions};
use crate::rules::evaluate_document;

const SUPPORTED_AUTOFIX_RULES: [&str; 18] = [
    "SEC-PUBLIC-DATABASE-001",
    "REL-MULTI-AZ-MISSING-001",
    "REL-BACKUP-MISSING-001",
    "SEC-S3-PUBLIC-001",
    "SEC-ENCRYPTION-MISSING-001",
    "SEC-TLS-MISSING-001",
    "REL-SINGLE-INSTANCE-001",
    "OPS-AUDIT-LOGGING-MISSING-001",
    "REL-LAMBDA-FAILURE-001",
    "REL-EVENTBRIDGE-DELIVERY-001",
    "OPS-LOG-RETENTION-001",
    "SEC-SSM-SECURESTRING-KMS-001",
    "SEC-IAM-WILDCARD-001",
    "SEC-BEDROCK-GUARDRAILS-001",
    "OPS-BEDROCK-LOGGING-001",
    "REL-APIGW-THROTTLING-001",
    "SEC-CLOUDFRONT-OAC-001",
    "SEC-CLOUDFRONT-WAF-001",
];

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

/// Returns `true` if `rule_id` has a deterministic 1-click Auto-Fix generator.
pub fn is_autofix_supported(rule_id: &str) -> bool {
    SUPPORTED_AUTOFIX_RULES.contains(&rule_id)
}

/// Returns `true` if `finding` is eligible for non-fabricating Auto-Fix given `doc`'s evidence.
pub(crate) fn is_finding_autofix_available(
    doc: &ArchitectureDocument,
    finding: &ArchitectureFinding,
) -> bool {
    if !matches!(finding.status, FindingStatus::Open | FindingStatus::Unknown) {
        return false;
    }
    if !is_autofix_supported(&finding.rule_id) {
        return false;
    }
    let find_node = || -> Option<&Node> {
        let target_id = finding.affected_ids.first()?;
        doc.pages
            .iter()
            .flat_map(|p| p.topology.nodes.iter())
            .find(|n| &n.id == target_id)
    };
    match finding.rule_id.as_str() {
        "REL-LAMBDA-FAILURE-001" => {
            find_node().is_some_and(|n| serverless_fixes::can_fix_lambda_failure(doc, finding, n))
        }
        "REL-EVENTBRIDGE-DELIVERY-001" => find_node()
            .is_some_and(|n| serverless_fixes::can_fix_eventbridge_delivery(doc, finding, n)),
        "OPS-LOG-RETENTION-001" => {
            find_node().is_some_and(|n| ops_fixes::can_fix_log_retention(doc, finding, n))
        }
        "SEC-SSM-SECURESTRING-KMS-001" => {
            find_node().is_some_and(|n| iam_ssm_fixes::can_fix_ssm_securestring(doc, finding, n))
        }
        "SEC-IAM-WILDCARD-001" => {
            find_node().is_some_and(|n| iam_ssm_fixes::can_fix_iam_wildcard(finding, n))
        }
        "SEC-BEDROCK-GUARDRAILS-001" => find_node()
            .is_some_and(|n| genai_container_fixes::can_fix_bedrock_guardrails(doc, finding, n)),
        "OPS-BEDROCK-LOGGING-001" => find_node()
            .is_some_and(|n| genai_container_fixes::can_fix_bedrock_logging(doc, finding, n)),
        "REL-APIGW-THROTTLING-001" => {
            find_node().is_some_and(|n| edge_fixes::can_fix_apigw_throttling(doc, finding, n))
        }
        "SEC-CLOUDFRONT-OAC-001" => {
            find_node().is_some_and(|n| edge_fixes::can_fix_cloudfront_oac(doc, finding, n))
        }
        "SEC-CLOUDFRONT-WAF-001" => {
            find_node().is_some_and(|n| edge_fixes::can_fix_cloudfront_waf(doc, finding, n))
        }
        _ => true,
    }
}

/// Proposes a deterministic `AutoFixPlan` (`TopologyPatch`) for `finding_id` without mutating `doc`.
pub fn propose_finding_autofix(
    doc: &ArchitectureDocument,
    finding_id: &str,
    options: &ReviewOptions,
) -> Result<AutoFixPlan, WellArchitectedError> {
    if finding_id.trim().is_empty() {
        return Err(WellArchitectedError::InvalidInput {
            reason: "finding_id must not be empty".to_string(),
        });
    }

    let report = evaluate_document(doc, options)?;
    let finding = report
        .findings
        .iter()
        .find(|f| f.finding_id == finding_id)
        .ok_or_else(|| WellArchitectedError::InvalidInput {
            reason: format!("finding '{finding_id}' not found in architecture review"),
        })?;

    if !is_autofix_supported(&finding.rule_id) {
        return Err(WellArchitectedError::InvalidInput {
            reason: format!(
                "rule '{}' does not support deterministic autofix",
                finding.rule_id
            ),
        });
    }

    if !matches!(finding.status, FindingStatus::Open | FindingStatus::Unknown) {
        return Err(WellArchitectedError::InvalidInput {
            reason: format!(
                "finding '{finding_id}' has status '{}' and is not eligible for autofix",
                finding.status.as_str()
            ),
        });
    }

    let canonical = canonicalize_document(doc);
    let ctx = AutoFixContext {
        doc: &canonical,
        finding,
        topo_fp: &report.topology_fingerprint,
    };

    match finding.rule_id.as_str() {
        "SEC-PUBLIC-DATABASE-001" => security_fixes::fix_public_database(&ctx),
        "SEC-S3-PUBLIC-001" => security_fixes::fix_s3_public_access(&ctx),
        "SEC-ENCRYPTION-MISSING-001" => security_fixes::fix_encryption_at_rest(&ctx),
        "SEC-TLS-MISSING-001" => security_fixes::fix_tls_in_transit(&ctx),
        "SEC-SSM-SECURESTRING-KMS-001" => iam_ssm_fixes::fix_ssm_securestring_kms(&ctx),
        "SEC-IAM-WILDCARD-001" => iam_ssm_fixes::fix_iam_wildcard(&ctx),
        "REL-MULTI-AZ-MISSING-001" => reliability_fixes::fix_multi_az_database(&ctx),
        "REL-BACKUP-MISSING-001" => reliability_fixes::fix_database_backup_retention(&ctx),
        "REL-SINGLE-INSTANCE-001" => reliability_fixes::fix_single_instance_compute(&ctx),
        "REL-LAMBDA-FAILURE-001" => serverless_fixes::fix_lambda_failure_handling(&ctx),
        "REL-EVENTBRIDGE-DELIVERY-001" => serverless_fixes::fix_eventbridge_delivery_failure(&ctx),
        "OPS-AUDIT-LOGGING-MISSING-001" => ops_fixes::fix_audit_logging_missing(&ctx),
        "OPS-LOG-RETENTION-001" => ops_fixes::fix_log_retention(&ctx),
        "SEC-BEDROCK-GUARDRAILS-001" => genai_container_fixes::fix_bedrock_guardrails(&ctx),
        "OPS-BEDROCK-LOGGING-001" => genai_container_fixes::fix_bedrock_logging(&ctx),
        "REL-APIGW-THROTTLING-001" => edge_fixes::fix_apigw_throttling(&ctx),
        "SEC-CLOUDFRONT-OAC-001" => edge_fixes::fix_cloudfront_oac(&ctx),
        "SEC-CLOUDFRONT-WAF-001" => edge_fixes::fix_cloudfront_waf(&ctx),
        other => Err(WellArchitectedError::InvalidInput {
            reason: format!("rule '{other}' does not support deterministic autofix"),
        }),
    }
}

pub(crate) struct AutoFixContext<'a> {
    pub(crate) doc: &'a ArchitectureDocument,
    pub(crate) finding: &'a ArchitectureFinding,
    pub(crate) topo_fp: &'a str,
}

impl<'a> AutoFixContext<'a> {
    pub(crate) fn target_node(
        &self,
    ) -> Result<(&'a ArchitecturePage, &'a Node), WellArchitectedError> {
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

    pub(crate) fn build_plan(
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
pub(crate) fn merge_node_metadata_op(node: &Node, updates: &[(&str, Value)]) -> TopologyOperation {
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

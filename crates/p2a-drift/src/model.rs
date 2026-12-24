//! Domain types for normalized SourceGraphs, drift reports, and bi-directional sync proposals (§3.5, §6).

use std::collections::BTreeMap;

use p2a_iac::HclValidationReport;
use p2a_schema::patch::TopologyPatch;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ArchitectureSourceKind {
    Diagram,
    TerraformSource,
    TerraformState,
    TerraformPlan,
    CdkCloudFormation,
    CloudFormationTemplate,
    AwsAccount,
    MiniStack,
}

impl ArchitectureSourceKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Diagram => "diagram",
            Self::TerraformSource => "terraform_source",
            Self::TerraformState => "terraform_state",
            Self::TerraformPlan => "terraform_plan",
            Self::CdkCloudFormation => "cdk_cloudformation",
            Self::CloudFormationTemplate => "cloudformation_template",
            Self::AwsAccount => "aws_account",
            Self::MiniStack => "ministack",
        }
    }
}

/// Source-of-truth conflict policy (§6 C5; default is `ManualApprovalMerge`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SourceOfTruthPolicy {
    DiagramFirst,
    TerraformFirst,
    CloudAccountFirst,
    #[default]
    ManualApprovalMerge,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SourceProvenance {
    pub source_kind: ArchitectureSourceKind,
    pub source_id: String,
    pub source_fingerprint: String,
    pub observed_at: String,
    pub catalog_hash: Option<String>,
    pub provider: String,
    pub account: Option<String>,
    pub region: Option<String>,
    pub confidence: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NormalizedResource {
    pub identity_key: String,
    pub identity_basis: String,
    pub element_id: String,
    pub is_container: bool,
    pub resource_type: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_identity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terraform_address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfn_logical_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cdk_construct_path: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NormalizedRelation {
    pub from_identity: String,
    pub to_identity: String,
    pub relation: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SourceGraph {
    pub source_kind: ArchitectureSourceKind,
    pub source_id: String,
    pub observed_at: String,
    pub resources: Vec<NormalizedResource>,
    pub relations: Vec<NormalizedRelation>,
    pub provenance: SourceProvenance,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum DriftKind {
    AddedInSource,
    RemovedFromSource,
    ChangedInSource,
    ChangedInDiagram,
    Conflict,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FieldDiff {
    pub field: String,
    pub diagram_value: Option<String>,
    pub source_value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DriftItem {
    pub identity_key: String,
    pub element_id: String,
    pub resource_type: String,
    pub kind: DriftKind,
    pub severity: String,
    pub stale_candidate: bool,
    pub field_diffs: Vec<FieldDiff>,
    pub recommended_action: String,
    pub requires_approval: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DriftMatchSuggestion {
    pub source_identity_key: String,
    pub source_element_id: String,
    pub source_resource_type: String,
    pub source_label: String,
    pub diagram_element_id: String,
    pub diagram_identity_key: String,
    pub diagram_resource_type: String,
    pub diagram_label: String,
    pub is_container: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_terraform_address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_arn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_cfn_logical_id: Option<String>,
    pub confidence: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DriftReport {
    pub report_id: String,
    pub policy: SourceOfTruthPolicy,
    pub diagram_id: String,
    pub diagram_revision: u64,
    pub diagram_topology_fingerprint: String,
    pub source_kind: ArchitectureSourceKind,
    pub source_id: String,
    pub source_fingerprint: String,
    pub items: Vec<DriftItem>,
    pub stale_candidates: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggested_matches: Vec<DriftMatchSuggestion>,
    pub in_sync_count: usize,
    pub requires_approval: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum IacPatchOperation {
    AddResource {
        terraform_address: String,
        resource_type: String,
        element_id: String,
        hcl_block: String,
    },
    UpdateResourceProperty {
        terraform_address: String,
        element_id: String,
        changed_fields: Vec<FieldDiff>,
    },
    MarkResourceRemovedCandidate {
        terraform_address: String,
        element_id: String,
        note: String,
    },
}

/// Approval-gated Diagram -> IaC AST patch proposal (§6 C7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DiagramToIacProposal {
    pub proposal_id: String,
    pub document_id: String,
    pub document_revision: u64,
    pub base_topology_fingerprint: String,
    pub target_topology_fingerprint: String,
    pub presentation_only_skipped: bool,
    pub operations: Vec<IacPatchOperation>,
    pub proposed_hcl_preview: String,
    pub validation: Option<HclValidationReport>,
    pub requires_approval: bool,
}

/// Approval-gated IaC/AWS -> Diagram semantic topology patch proposal (§6 C8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SourceToDiagramProposal {
    pub proposal_id: String,
    pub document_id: String,
    pub document_revision: u64,
    pub base_topology_fingerprint: String,
    pub source_kind: ArchitectureSourceKind,
    pub source_id: String,
    pub topology_patch: TopologyPatch,
    pub stale_candidates_preserved: Vec<String>,
    pub layout_pins_preserved: bool,
    pub requires_approval: bool,
}

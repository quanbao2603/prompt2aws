//! Typed DTOs, request/outcome envelopes, and run kind constants for the 5-kind proposal workflow (`ADR-013`).

use p2a_ai::NormalizationReport;
use p2a_layout::LayoutResult;
use p2a_ports::{ApprovalActor, ApprovalToken, DocumentSummary, DocumentVersionSummary};
use p2a_schema::{ArchitectureDocument, ValidationReport};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Discriminated metadata for `preview_kind = "restore_snapshot"`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreSnapshotPreviewInfo {
    pub version_id: String,
    pub target_version_revision: u64,
    pub live_revision: u64,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub snapshot_summary: Value,
}

/// Discriminated metadata for `preview_kind = "delete_impact"` (never fabricates `proposed_document`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteImpactPreviewInfo {
    pub document_id: String,
    pub document_title: String,
    pub expected_revision: u64,
    pub page_count: usize,
    pub node_count: usize,
    pub container_count: usize,
    pub edge_count: usize,
}

/// Discriminated metadata for `preview_kind = "drift_sync"`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriftSyncPreviewInfo {
    pub direction: String,
    pub source_rel_path: String,
    pub source_kind: String,
    pub source_fingerprint: String,
    pub target_rel_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hcl_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topology_patch_summary: Option<String>,
}

/// Inbox summary item for `/api/v1/documents/{id}/mcp-proposals` and `/api/v1/mcp-proposals`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpProposalInboxItem {
    pub schema_version: u32,
    pub proposal_id: String,
    pub document_id: String,
    pub base_revision: u64,
    pub fingerprint: String,
    pub actor: Option<String>,
    pub status: String,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: Option<u64>,
    pub diff: Value,
    #[serde(default)]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_subtype: Option<String>,
    #[serde(default)]
    pub state_revision: u64,
    #[serde(default)]
    pub is_pre_document_draft: bool,
    #[serde(default)]
    pub preview_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_redacted: Option<String>,
}

/// Discriminated visual/impact preview bundle for all 5 proposal kinds (`SPEC.md §4.2`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpProposalPreviewBundle {
    pub proposal_id: String,
    pub document_id: String,
    pub base_revision: u64,
    pub fingerprint: String,
    pub actor: Option<String>,
    pub status: String,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: Option<u64>,
    pub diff: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_document: Option<ArchitectureDocument>,
    pub page_layouts: Vec<LayoutResult>,
    pub validation: ValidationReport,
    #[serde(default)]
    pub preview_kind: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_subtype: Option<String>,
    #[serde(default)]
    pub state_revision: u64,
    #[serde(default)]
    pub is_pre_document_draft: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore_info: Option<RestoreSnapshotPreviewInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delete_impact: Option<DeleteImpactPreviewInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drift_info: Option<DriftSyncPreviewInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normalization_report: Option<NormalizationReport>,
}

pub const MCP_PROPOSAL_RUN_KIND: &str = "mcp_proposal";
pub const MCP_RESTORE_REQUEST_RUN_KIND: &str = "mcp_restore_request";
pub const MCP_DELETE_REQUEST_RUN_KIND: &str = "mcp_delete_request";

pub const ALL_PROPOSAL_KINDS: [&str; 5] = [
    MCP_PROPOSAL_RUN_KIND,
    crate::ai_service::LONG_SPEC_PREVIEW_RUN_KIND,
    MCP_RESTORE_REQUEST_RUN_KIND,
    MCP_DELETE_REQUEST_RUN_KIND,
    crate::runtime_runs::drift_sync::DRIFT_SYNC_PROPOSAL_RUN_KIND,
];

/// Subtypes for `kind = "mcp_proposal"` (`SPEC.md §3.2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalSubtype {
    TopologyPatch,
    AiEdit,
    Autofix,
    ImportIac,
    ImportCfn,
    ImportDrawio,
    ImportMermaid,
    DiscoveryPreview,
    GeneratePreview,
}

impl ProposalSubtype {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::TopologyPatch => "topology_patch",
            Self::AiEdit => "ai_edit",
            Self::Autofix => "autofix",
            Self::ImportIac => "import_iac",
            Self::ImportCfn => "import_cfn",
            Self::ImportDrawio => "import_drawio",
            Self::ImportMermaid => "import_mermaid",
            Self::DiscoveryPreview => "discovery_preview",
            Self::GeneratePreview => "generate_preview",
        }
    }

    pub const fn is_pre_doc_creation_allowed(&self) -> bool {
        matches!(
            self,
            Self::GeneratePreview
                | Self::ImportIac
                | Self::ImportCfn
                | Self::ImportDrawio
                | Self::ImportMermaid
                | Self::DiscoveryPreview
        )
    }

    pub const fn target_action(&self, is_overwrite: bool) -> &'static str {
        if is_overwrite
            && matches!(
                self,
                Self::ImportIac
                    | Self::ImportCfn
                    | Self::ImportDrawio
                    | Self::ImportMermaid
                    | Self::DiscoveryPreview
            )
        {
            "import_overwrite"
        } else {
            "commit_ai_proposal"
        }
    }
}

/// Action requested by a human reviewer on a pending proposal.
#[derive(Debug, Clone)]
pub enum McpProposalDecision {
    Reject,
    /// Human marks the proposal approved (`status = "approved_by_human"`) so MCP/CLI may commit it.
    MarkApproved {
        nonce: String,
    },
    /// Human approves AND commits/executes immediately.
    ApproveAndCommit {
        approval_token: Option<Box<ApprovalToken>>,
        fallback_nonce: Option<String>,
    },
}

/// Request DTO for document-scoped proposal decisions (`ProposalDecisionService::decide_mcp_proposal`).
#[derive(Debug, Clone)]
pub struct DecideMcpProposalRequest {
    pub document_id: String,
    pub proposal_id: String,
    pub decision: McpProposalDecision,
    pub reviewer_actor: ApprovalActor,
    pub expected_document_revision: Option<u64>,
    pub now_epoch_secs: u64,
}

/// Workspace-level CAS decision request across all 5 proposal kinds (`ADR-013`).
#[derive(Debug, Clone)]
pub struct DecideProposalCasRequest {
    pub proposal_id: String,
    pub document_id: Option<String>,
    pub decision: McpProposalDecision,
    pub reviewer_actor: ApprovalActor,
    pub expected_document_revision: Option<u64>,
    pub expected_state_revision: Option<u64>,
    pub now_epoch_secs: u64,
}

/// Request DTO for `ProposalDispatchService::commit_human_approved_proposal` (MCP agent commit path).
#[derive(Debug, Clone)]
pub struct CommitHumanApprovedProposalRequest {
    pub document_id: String,
    pub proposal_id: String,
    pub expected_document_revision: u64,
    pub actor: ApprovalActor,
    pub approval_token_id: Option<String>,
    pub now_epoch_secs: u64,
}

/// Outcome of `ProposalDecisionService::decide_mcp_proposal` / `decide_proposal_cas`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum McpProposalDecisionOutcome {
    Rejected {
        proposal_id: String,
    },
    MarkedApproved {
        proposal_id: String,
        approval_token_id: String,
    },
    Committed(Box<McpProposalCommittedOutcome>),
    Applied(Box<McpProposalAppliedOutcome>),
}

/// Outcome of committing a document-producing proposal (`mcp_proposal`, `long_spec_preview`,
/// `mcp_restore_request`, or `drift_sync_proposal` `iac_to_diagram`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpProposalCommittedOutcome {
    pub proposal_id: String,
    pub document: ArchitectureDocument,
    pub summary: DocumentSummary,
    pub version: DocumentVersionSummary,
    pub approval_token_id: String,
}

/// Outcome of executing a non-document or delete proposal (`mcp_delete_request` or
/// `drift_sync_proposal` `diagram_to_iac`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpProposalAppliedOutcome {
    pub proposal_id: String,
    pub kind: String,
    pub status: String,
    pub document_id: String,
    pub document_revision: u64,
    pub written_rel_paths: Vec<String>,
    pub summary: String,
}

/// Request DTO to persist a typed `mcp_proposal` envelope (`MCP-4/5`).
#[derive(Debug, Clone)]
pub struct CreateTypedMcpProposalRequest {
    pub proposal_id: String,
    pub document_id: String,
    pub subtype: ProposalSubtype,
    pub is_pre_document_draft: bool,
    pub base_document_revision: u64,
    pub base_topology_fingerprint: String,
    pub proposer_actor: ApprovalActor,
    pub proposed_document: ArchitectureDocument,
    pub diff: Value,
    pub approval_binding: Option<ApprovalToken>,
    pub engine_version: String,
    pub created_at_epoch_secs: u64,
    pub ttl_secs: u64,
}

/// Request DTO to persist an `mcp_restore_request` proposal (`MCP-3` / `ADR-013`).
#[derive(Debug, Clone)]
pub struct CreateRestoreRequestProposal {
    pub proposal_id: String,
    pub document_id: String,
    pub version_id: String,
    pub expected_revision: u64,
    pub proposer_actor: ApprovalActor,
    pub approval_binding: Option<ApprovalToken>,
    pub created_at_epoch_secs: u64,
    pub ttl_secs: u64,
}

/// Request DTO to persist an `mcp_delete_request` proposal (`MCP-3` / `ADR-013`).
#[derive(Debug, Clone)]
pub struct CreateDeleteRequestProposal {
    pub proposal_id: String,
    pub document_id: String,
    pub expected_revision: u64,
    pub proposer_actor: ApprovalActor,
    pub approval_binding: Option<ApprovalToken>,
    pub created_at_epoch_secs: u64,
    pub ttl_secs: u64,
}

/// Whitelisted inspection summary DTO across all 5 proposal kinds and terminal receipts
/// (NEVER carries `approval_binding`, `token_id`, `nonce`, `signature`, or raw prompts).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProposalInspectionSummary {
    pub proposal_id: String,
    pub target_document_id: String,
    pub is_pre_document_draft: bool,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_subtype: Option<String>,
    pub status: String,
    pub persisted_status: String,
    pub state_revision: u64,
    pub base_revision: u64,
    pub fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposer_actor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer_actor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executor_actor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_redacted: Option<String>,
    pub created_at_epoch_secs: u64,
    pub expires_at_epoch_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at_epoch_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub diff: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_metadata: Option<Value>,
}

/// Request DTO for `ProposalDispatchService::create_signed_diagram_to_iac_proposal`.
#[derive(Debug, Clone)]
pub struct CreateSignedDiagramToIacProposalRequest<'a> {
    pub proposal_id: String,
    pub document_id: &'a str,
    pub document_revision: u64,
    pub topology_fingerprint: &'a str,
    pub actor: &'a ApprovalActor,
    pub source_rel_path: &'a str,
    pub source_kind: &'a str,
    pub source_fingerprint: &'a str,
    pub proposed_hcl_preview: &'a str,
    pub now_epoch_secs: u64,
    pub ttl_secs: u64,
}

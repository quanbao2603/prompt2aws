//! Pure DTOs, 5-kind typed proposal envelopes, and Edit Gate helpers (`ADR-013`).

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, DocumentSummary,
    DocumentVersionSummary, ProposalRecord, ProposalTerminalReceipt, RuntimeRunRecord,
    RuntimeRunRepository,
};
use p2a_schema::{fingerprint_topology, ArchitectureDocument};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::catalog_service::CatalogService;
use crate::workspace_service::WorkspaceDocumentService;
use crate::ApplicationError;

pub const MCP_PROPOSAL_RUN_KIND: &str = "mcp_proposal";
pub const MCP_RESTORE_REQUEST_RUN_KIND: &str = "mcp_restore_request";
pub const MCP_DELETE_REQUEST_RUN_KIND: &str = "mcp_delete_request";

pub const ALL_PROPOSAL_KINDS: [&str; 5] = [
    MCP_PROPOSAL_RUN_KIND,
    crate::ai_service::LONG_SPEC_PREVIEW_RUN_KIND,
    MCP_RESTORE_REQUEST_RUN_KIND,
    MCP_DELETE_REQUEST_RUN_KIND,
    crate::drift_sync::DRIFT_SYNC_PROPOSAL_RUN_KIND,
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
                | Self::DiscoveryPreview
        )
    }

    pub const fn target_action(&self, is_overwrite: bool) -> &'static str {
        if is_overwrite
            && matches!(
                self,
                Self::ImportIac | Self::ImportCfn | Self::ImportDrawio | Self::DiscoveryPreview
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

/// Request DTO for `RuntimeRunService::decide_mcp_proposal` (backward-compatible).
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

/// Request DTO for `RuntimeRunService::commit_human_approved_proposal` (MCP agent commit path).
#[derive(Debug, Clone)]
pub struct CommitHumanApprovedProposalRequest {
    pub document_id: String,
    pub proposal_id: String,
    pub expected_document_revision: u64,
    pub actor: ApprovalActor,
    pub approval_token_id: Option<String>,
    pub now_epoch_secs: u64,
}

/// Outcome of `RuntimeRunService::decide_mcp_proposal` / `decide_proposal_cas`.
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

pub(crate) fn ensure_human_reviewer(reviewer: &ApprovalActor) -> Result<(), ApplicationError> {
    if matches!(
        reviewer,
        ApprovalActor::McpAgent { .. } | ApprovalActor::AiAssistant
    ) {
        return Err(ApplicationError::ApprovalRejected {
            reason: format!(
                "actor '{}' cannot act as a human reviewer",
                reviewer.audit_label()
            ),
        });
    }
    Ok(())
}

pub(crate) fn is_terminal_status(status: &str) -> bool {
    matches!(status, "committed" | "applied" | "rejected" | "deleted")
}

pub(crate) fn compute_effective_status(
    status: &str,
    expires_at_epoch_secs: Option<u64>,
    now_epoch_secs: u64,
) -> String {
    if is_terminal_status(status) {
        return status.to_string();
    }
    if status == "expired" || expires_at_epoch_secs.is_some_and(|exp| now_epoch_secs >= exp) {
        "expired".to_string()
    } else {
        status.to_string()
    }
}

pub(crate) fn extract_actor_label_from_artifact(artifact: &Value) -> Option<String> {
    if let Some(s) = artifact.get("proposer_actor").and_then(|v| v.as_str()) {
        return Some(s.to_string());
    }
    let raw = artifact
        .get("approval_binding")
        .and_then(|t| t.get("actor"))
        .or_else(|| artifact.get("actor"))?;
    if let Ok(actor) = serde_json::from_value::<ApprovalActor>(raw.clone()) {
        return Some(actor.audit_label());
    }
    raw.as_str().map(str::to_string)
}

pub(crate) fn extract_patch_summary(artifact: &Value, fallback: &str) -> String {
    artifact
        .get("diff")
        .and_then(|d| d.get("patch_summary"))
        .and_then(|s| s.as_str())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            artifact
                .get("preview")
                .and_then(|p| p.get("diff"))
                .and_then(|d| d.get("patch_summary"))
                .and_then(|s| s.as_str())
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or(fallback)
        .to_string()
}

pub(crate) fn extract_diff_flags(artifact: &Value) -> (bool, usize) {
    let diff = artifact
        .get("diff")
        .or_else(|| artifact.get("preview").and_then(|p| p.get("diff")));
    let has_destructive = diff
        .and_then(|d| d.get("has_destructive_deletes"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let affected = diff
        .and_then(|d| d.get("affected_elements"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    (has_destructive, affected)
}

pub(crate) fn load_proposal_for_decision(
    runs: &dyn RuntimeRunRepository,
    proposal_id: &str,
    document_id: Option<&str>,
) -> Result<ProposalRecord, ApplicationError> {
    let record = match runs.get_proposal(proposal_id) {
        Ok(Some(rec)) => rec,
        Ok(None) => {
            return Err(ApplicationError::NotFound {
                code: "PROPOSAL_NOT_FOUND",
                message: format!("proposal '{proposal_id}' not found"),
            });
        }
        Err(_) => {
            // Fallback for legacy in-memory mock repositories implementing only `get_run`.
            let Some(legacy) = runs.get_run(proposal_id)? else {
                return Err(ApplicationError::NotFound {
                    code: "PROPOSAL_NOT_FOUND",
                    message: format!("proposal '{proposal_id}' not found"),
                });
            };
            legacy_run_to_proposal(legacy)
        }
    };
    if let Some(doc_id) = document_id {
        if record.target_document_id != doc_id {
            return Err(ApplicationError::NotFound {
                code: "PROPOSAL_NOT_FOUND",
                message: "proposal does not match document".to_string(),
            });
        }
    }
    Ok(record)
}

pub(crate) fn legacy_run_to_proposal(run: RuntimeRunRecord) -> ProposalRecord {
    ProposalRecord {
        run_id: run.run_id,
        target_document_id: run.document_id.clone(),
        document_id: Some(run.document_id),
        is_pre_document_draft: false,
        kind: run.kind,
        document_revision: run.document_revision,
        fingerprint: run.fingerprint,
        engine_version: run.engine_version,
        status: run.status,
        state_revision: 0,
        artifact: run.artifact,
        created_at_epoch_secs: run.created_at_epoch_secs,
        expires_at_epoch_secs: run.expires_at_epoch_secs,
        updated_at_epoch_secs: None,
    }
}

pub(crate) fn load_and_check_edit_gate(
    ws: &WorkspaceDocumentService<'_>,
    document_id: &str,
    run: &ProposalRecord,
    expected_revision: Option<u64>,
) -> Result<(ArchitectureDocument, String), ApplicationError> {
    let Some(live_doc) = ws.open_document(document_id)? else {
        return Err(ApplicationError::NotFound {
            code: "DOC_NOT_FOUND",
            message: format!("document '{document_id}' not found"),
        });
    };
    let live_fp = fingerprint_topology(&live_doc)?;
    if let Some(exp_rev) = expected_revision {
        if live_doc.document_revision != exp_rev {
            return Err(ApplicationError::EditGateConflict {
                expected_revision: exp_rev,
                actual_revision: live_doc.document_revision,
                expected_fingerprint: run.fingerprint.clone(),
                actual_fingerprint: live_fp,
            });
        }
    }
    if live_doc.document_revision != run.document_revision || live_fp != run.fingerprint {
        return Err(ApplicationError::EditGateConflict {
            expected_revision: run.document_revision,
            actual_revision: live_doc.document_revision,
            expected_fingerprint: run.fingerprint.clone(),
            actual_fingerprint: live_fp,
        });
    }
    Ok((live_doc, live_fp))
}

pub(crate) fn extract_and_validate_proposed_doc(
    catalog: &CatalogService,
    run: &ProposalRecord,
) -> Result<ArchitectureDocument, ApplicationError> {
    let proposed_val = run
        .artifact
        .get("proposed_doc")
        .cloned()
        .or_else(|| {
            run.artifact
                .get("preview")
                .and_then(|p| p.get("proposed_document"))
                .cloned()
        })
        .ok_or_else(|| ApplicationError::InvalidInput {
            code: "CORRUPT_PROPOSAL",
            message: "missing proposed_doc in persisted proposal".to_string(),
        })?;
    let next_doc: ArchitectureDocument =
        serde_json::from_value(proposed_val).map_err(|e| ApplicationError::InvalidInput {
            code: "CORRUPT_PROPOSAL",
            message: e.to_string(),
        })?;
    let snap = catalog.snapshot();
    let validation =
        ArchitectureValidator::new(&snap).validate(&next_doc, ValidatorOptions::default());
    if validation.has_errors() {
        return Err(ApplicationError::ValidationBlocked { report: validation });
    }
    Ok(next_doc)
}

pub(crate) struct DecisionMeta<'a> {
    pub document_id: &'a str,
    pub proposal_id: &'a str,
    pub reviewer_actor: &'a ApprovalActor,
    pub now_epoch_secs: u64,
}

pub(crate) struct DecisionTokenContext<'a> {
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub supplied: Option<ApprovalToken>,
    pub fallback_nonce: Option<String>,
    pub run: &'a ProposalRecord,
    pub proposal_id: &'a str,
    pub action: ApprovalAction,
    pub reviewer_actor: &'a ApprovalActor,
    pub document_id: &'a str,
    pub revision: u64,
    pub live_fp: &'a str,
    pub now_epoch_secs: u64,
}

pub(crate) fn resolve_decision_token(
    ctx: DecisionTokenContext<'_>,
) -> Result<ApprovalToken, ApplicationError> {
    if let Some(tok) = ctx.supplied {
        return Ok(tok);
    }
    if let Some(raw_tok) = ctx.run.artifact.get("approval_binding").cloned() {
        return serde_json::from_value::<ApprovalToken>(raw_tok).map_err(|e| {
            ApplicationError::ApprovalRejected {
                reason: format!("invalid approval token in persisted proposal: {e}"),
            }
        });
    }
    let nonce = ctx
        .fallback_nonce
        .ok_or_else(|| ApplicationError::ApprovalRejected {
            reason: "explicit approval token is required before committing MCP proposal"
                .to_string(),
        })?;
    let ttl = ctx
        .run
        .expires_at_epoch_secs
        .map(|exp| exp.saturating_sub(ctx.now_epoch_secs).clamp(60, 86_400))
        .unwrap_or(300);
    WorkspaceDocumentService::issue_signed_action_token(
        ctx.proposal_id,
        ctx.action,
        ctx.reviewer_actor.clone(),
        ctx.document_id,
        ctx.revision,
        ctx.live_fp,
        ctx.now_epoch_secs,
        ttl,
        nonce,
        ctx.verifier,
    )
}

pub(crate) fn build_terminal_receipt(
    run: &ProposalRecord,
    terminal_status: &str,
    reviewer: Option<&ApprovalActor>,
    executor: Option<&ApprovalActor>,
    summary_redacted: String,
    result_metadata_json: Value,
    decided_at_epoch_secs: u64,
) -> ProposalTerminalReceipt {
    ProposalTerminalReceipt {
        run_id: run.run_id.clone(),
        target_document_id: run.target_document_id.clone(),
        kind: run.kind.clone(),
        terminal_status: terminal_status.to_string(),
        state_revision: run.state_revision.saturating_add(1),
        proposer_actor: extract_actor_label_from_artifact(&run.artifact)
            .unwrap_or_else(|| "unknown".to_string()),
        reviewer_actor: reviewer.map(ApprovalActor::audit_label),
        executor_actor: executor.map(ApprovalActor::audit_label),
        summary_redacted,
        result_metadata_json,
        created_at_epoch_secs: run.created_at_epoch_secs,
        decided_at_epoch_secs,
        retain_until_epoch_secs: decided_at_epoch_secs.saturating_add(7 * 86_400),
    }
}

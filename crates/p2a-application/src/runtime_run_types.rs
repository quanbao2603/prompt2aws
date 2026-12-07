//! Pure DTOs and artifact helpers for `RuntimeRunService` (`P0-2`, `P0-3`, `P1-3`).

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, DocumentSummary,
    DocumentVersionSummary, RuntimeRunRecord, RuntimeRunRepository,
};
use p2a_schema::{fingerprint_topology, ArchitectureDocument};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};

use crate::catalog_service::CatalogService;
use crate::workspace_service::WorkspaceDocumentService;
use crate::ApplicationError;

pub const MCP_PROPOSAL_RUN_KIND: &str = "mcp_proposal";

/// Action requested by a human reviewer on a pending MCP proposal.
#[derive(Debug, Clone)]
pub enum McpProposalDecision {
    Reject,
    /// Human marks the proposal approved (`status = "approved_by_human"`) so MCP may commit it.
    MarkApproved {
        nonce: String,
    },
    /// Human approves AND commits immediately (e.g., from Local Web Canvas).
    ApproveAndCommit {
        approval_token: Option<Box<ApprovalToken>>,
        fallback_nonce: Option<String>,
    },
}

/// Request DTO for `RuntimeRunService::decide_mcp_proposal`.
#[derive(Debug, Clone)]
pub struct DecideMcpProposalRequest {
    pub document_id: String,
    pub proposal_id: String,
    pub decision: McpProposalDecision,
    pub reviewer_actor: ApprovalActor,
    pub expected_document_revision: Option<u64>,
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

/// Outcome of `RuntimeRunService::decide_mcp_proposal`.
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
}

/// Outcome of committing an already human-approved MCP proposal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpProposalCommittedOutcome {
    pub proposal_id: String,
    pub document: ArchitectureDocument,
    pub summary: DocumentSummary,
    pub version: DocumentVersionSummary,
    pub approval_token_id: String,
}

pub(crate) fn extract_patch_summary(run: &RuntimeRunRecord, fallback: &str) -> String {
    run.artifact
        .get("diff")
        .and_then(|d| d.get("patch_summary"))
        .and_then(|s| s.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(fallback)
        .to_string()
}

pub(crate) fn extract_diff_flags(run: &RuntimeRunRecord) -> (bool, usize) {
    let has_destructive = run
        .artifact
        .get("diff")
        .and_then(|d| d.get("has_destructive_deletes"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let affected = run
        .artifact
        .get("diff")
        .and_then(|d| d.get("affected_elements"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    (has_destructive, affected)
}

pub(crate) fn load_mcp_proposal_run(
    runs: &dyn RuntimeRunRepository,
    proposal_id: &str,
    document_id: &str,
) -> Result<RuntimeRunRecord, ApplicationError> {
    let Some(run) = runs.get_run(proposal_id)? else {
        return Err(ApplicationError::NotFound {
            code: "PROPOSAL_NOT_FOUND",
            message: format!("MCP proposal '{proposal_id}' not found"),
        });
    };
    if run.kind != MCP_PROPOSAL_RUN_KIND || run.document_id != document_id {
        return Err(ApplicationError::NotFound {
            code: "PROPOSAL_NOT_FOUND",
            message: "MCP proposal does not match document".to_string(),
        });
    }
    Ok(run)
}

pub(crate) fn load_and_check_edit_gate(
    ws: &WorkspaceDocumentService<'_>,
    document_id: &str,
    run: &RuntimeRunRecord,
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
    run: &RuntimeRunRecord,
) -> Result<ArchitectureDocument, ApplicationError> {
    let proposed_val = run.artifact.get("proposed_doc").cloned().ok_or_else(|| {
        ApplicationError::InvalidInput {
            code: "CORRUPT_PROPOSAL",
            message: "missing proposed_doc in persisted MCP proposal".to_string(),
        }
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

pub(crate) struct ApproveCommitCtx<'a> {
    pub ws: &'a WorkspaceDocumentService<'a>,
    pub run: &'a RuntimeRunRecord,
    pub meta: &'a DecisionMeta<'a>,
    pub live_doc: &'a ArchitectureDocument,
    pub live_fp: &'a str,
}

pub(crate) struct DecisionTokenContext<'a> {
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub supplied: Option<ApprovalToken>,
    pub fallback_nonce: Option<String>,
    pub run: &'a RuntimeRunRecord,
    pub proposal_id: &'a str,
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
                reason: format!("invalid approval token in persisted MCP proposal: {e}"),
            }
        });
    }
    let nonce = ctx
        .fallback_nonce
        .ok_or_else(|| ApplicationError::ApprovalRejected {
            reason: "explicit approval token is required before committing MCP proposal"
                .to_string(),
        })?;
    WorkspaceDocumentService::issue_signed_action_token(
        ctx.proposal_id,
        ApprovalAction::CommitAiProposal,
        ctx.reviewer_actor.clone(),
        ctx.document_id,
        ctx.revision,
        ctx.live_fp,
        ctx.now_epoch_secs,
        300,
        nonce,
        ctx.verifier,
    )
}

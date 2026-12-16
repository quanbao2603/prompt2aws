//! Pure AI & guardrail proposal construction helpers (`autofix`, `wire_patch`, `S2-7`).

use p2a_ai::{
    extract_and_parse_wire_patch, summarize_topology_patch, SemanticHealStatus, TopologyDiffSummary,
};
use p2a_catalog::CatalogRegistry;
use p2a_ports::{AiProviderCapabilities, ApprovalDecision};
use p2a_schema::patch::{apply_topology_patch, PatchApplyOutcome};
use p2a_schema::{fingerprint_full, ArchitectureDocument, ValidationReport};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use super::types::{AiProposalPreview, ProposalProvenance};
use crate::governance_service::FindingAutoFixPreview;
use crate::ApplicationError;

/// Request DTO for preparing a validated AI wire-patch proposal from raw JSON (`MCP` / `Web`).
#[derive(Debug, Clone)]
pub struct PrepareWirePatchProposalRequest {
    pub raw_patch_json: String,
    pub base_document: ArchitectureDocument,
}

/// Outcome of validating and applying a wire `TopologyPatch` onto a candidate document (`S2-7`).
#[derive(Debug, Clone)]
pub enum WirePatchProposalOutcome {
    Conflict {
        conflict_json: serde_json::Value,
    },
    ValidationFailed {
        report: ValidationReport,
    },
    Ready {
        candidate_document: Box<ArchitectureDocument>,
        diff: Box<TopologyDiffSummary>,
        patch_summary: String,
    },
}

/// Validates wire-firewall JSON, verifies Edit Gate against `base_document`, runs full
/// domain + AWS scope validation, and produces a diff summary without mutating persistence.
pub fn prepare_wire_patch_proposal(
    catalog: &CatalogRegistry,
    req: &PrepareWirePatchProposalRequest,
) -> Result<WirePatchProposalOutcome, ApplicationError> {
    let patch = extract_and_parse_wire_patch(&req.raw_patch_json)?;
    let page = req
        .base_document
        .pages
        .iter()
        .find(|p| p.id == patch.target_page_id)
        .ok_or_else(|| ApplicationError::NotFound {
            code: "PAGE_NOT_FOUND",
            message: format!("page '{}' not found", patch.target_page_id),
        })?;
    let diff = summarize_topology_patch(page, &patch);
    let candidate = match apply_topology_patch(&req.base_document, &patch) {
        Ok(PatchApplyOutcome::Applied { document, .. }) => *document,
        Ok(PatchApplyOutcome::Conflict { conflict }) => {
            let conflict_json =
                serde_json::to_value(conflict).map_err(|e| ApplicationError::InvalidInput {
                    code: "SERIALIZE_ERROR",
                    message: e.to_string(),
                })?;
            return Ok(WirePatchProposalOutcome::Conflict { conflict_json });
        }
        Err(err) => return Err(ApplicationError::Schema(err)),
    };
    let validation =
        ArchitectureValidator::new(catalog).validate(&candidate, ValidatorOptions::default());
    if validation.has_errors() {
        return Ok(WirePatchProposalOutcome::ValidationFailed { report: validation });
    }
    Ok(WirePatchProposalOutcome::Ready {
        candidate_document: Box::new(candidate),
        diff: Box::new(diff),
        patch_summary: patch.summary,
    })
}

/// Converts a deterministic Well-Architected `FindingAutoFixPreview` into an approval-gated
/// `AiProposalPreview` envelope ready for proposal signing and persistence (`S2-7`).
pub fn build_autofix_proposal_preview(
    doc: &ArchitectureDocument,
    af_preview: &FindingAutoFixPreview,
    proposal_id: String,
    nonce: String,
    now_epoch_secs: u64,
    ttl_secs: u64,
) -> Result<AiProposalPreview, ApplicationError> {
    let page_id = af_preview.auto_fix.patch.target_page_id.clone();
    let diff = doc
        .pages
        .iter()
        .find(|p| p.id == page_id)
        .map(|page| summarize_topology_patch(page, &af_preview.auto_fix.patch));
    let base_full_fingerprint = fingerprint_full(doc)?;
    let ttl = ttl_secs.clamp(60, 86_400);
    let provenance = ProposalProvenance {
        proposal_id,
        document_id: doc.meta.id.clone(),
        page_id,
        base_document_revision: doc.document_revision,
        base_topology_fingerprint: af_preview.edit_gate_fingerprint.clone(),
        base_full_fingerprint,
        provider_id: "p2a-well-architected".to_string(),
        model_id: af_preview.auto_fix.rule_id.clone(),
        request_id: format!("autofix:{}", af_preview.auto_fix.finding_id),
        capabilities: AiProviderCapabilities {
            provider_id: "p2a-well-architected".to_string(),
            model_id: af_preview.auto_fix.rule_id.clone(),
            supports_structured_json: true,
            supports_vision: false,
            supports_tool_calls: false,
            supports_streaming: false,
            max_context_bytes: 0,
            max_output_tokens: 0,
            network_state: p2a_ports::NetworkState::LocalOnly,
            data_residency: "local".to_string(),
        },
        created_at_epoch_secs: now_epoch_secs,
        expires_at_epoch_secs: now_epoch_secs.saturating_add(ttl),
        nonce,
        prompt_redactions: 0,
    };

    Ok(AiProposalPreview {
        status: SemanticHealStatus::ReadyForApproval,
        provenance,
        rounds_used: 0,
        traces: Vec::new(),
        proposed_document: Some(af_preview.proposed_document.clone()),
        pass1_document: None,
        patch: Some(af_preview.auto_fix.patch.clone()),
        diff,
        conflicts: Vec::new(),
        validation: af_preview.after_layout.validation.clone(),
        layout_preview: af_preview.after_layout.layouts.first().cloned(),
        page_layouts: af_preview.after_layout.layouts.clone(),
        blueprint: None,
        coverage_report: None,
        long_spec_provenance: None,
        normalization_report: None,
        approval_decision: ApprovalDecision::RequiresApproval {
            reason: "Well-Architected auto-fix requires user approval".to_string(),
            summary: af_preview.auto_fix.summary.clone(),
        },
        requires_approval: true,
        last_raw_response_redacted: None,
    })
}

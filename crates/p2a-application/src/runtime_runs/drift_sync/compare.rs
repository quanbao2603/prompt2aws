//! Workspace drift comparison creating approval-gated `drift_sync_proposal` records (`ADR-013`).

use p2a_layout::LayoutResult;
use p2a_ports::{
    ApprovalAction, ApprovalActor, NeverCancelled, ProposalRecord, MAX_IAC_FILE_BYTES,
};
use p2a_schema::patch::{apply_topology_patch, PatchApplyOutcome};
use p2a_schema::{fingerprint_topology, ArchitectureDocument};

use super::apply_diagram::preview_diagram_to_iac_target_files;
use super::proposal_builder::{
    build_drift_proposal_record, infer_source_kind, normalize_page_id, scope_doc_for_page,
    DriftProposalRecordInput,
};
use super::{
    sha256_prefixed, DriftCompareDirectionalRequest, DriftComparePathOutcome,
    DriftCoordinatorConfig, DriftSyncDeps, DRIFT_SYNC_PROPOSAL_RUN_KIND,
};
use crate::ai_service::approval_tokens::{ApprovalTokenService, IssueActionTokenRequest};
use crate::governance_service::{
    parse_guardrail_policy, ArchitectureGovernanceService, CompareDiagramDiscoveredRequest,
    SourceComparisonBundle,
};
use crate::render_export::{LayoutService, RenderArchitectureRequest};
use crate::ApplicationError;

fn rebind_comparison_fingerprint(comparison: &mut SourceComparisonBundle, full_base_fp: &str) {
    comparison.drift.diagram_topology_fingerprint = full_base_fp.to_string();
    comparison
        .source_to_diagram_proposal
        .base_topology_fingerprint = full_base_fp.to_string();
    comparison
        .source_to_diagram_proposal
        .topology_patch
        .base_topology_fingerprint = full_base_fp.to_string();
}

pub(crate) fn compare_workspace_path_directional(
    deps: &DriftSyncDeps<'_>,
    dir_req: &DriftCompareDirectionalRequest,
) -> Result<DriftComparePathOutcome, ApplicationError> {
    let req = &dir_req.base;
    let doc = deps
        .doc_reads
        .get_document(&req.document_id)
        .map_err(ApplicationError::Port)?
        .ok_or_else(|| ApplicationError::NotFound {
            code: "DOC_NOT_FOUND",
            message: format!("document '{}' not found", req.document_id),
        })?;
    let content = deps
        .iac_reader
        .read_bounded_iac_file(&req.rel_path, MAX_IAC_FILE_BYTES)?;
    let resolved_kind = infer_source_kind(&req.rel_path, req.source_kind.as_deref(), &content);
    let policy = parse_guardrail_policy(req.policy.as_deref());
    let observed_at = format!("epoch:{}", req.now_epoch_secs);
    let base_fp = fingerprint_topology(&doc)?;
    let normalized_page = normalize_page_id(req.page_id.as_deref());
    let scoped_doc = scope_doc_for_page(&doc, normalized_page.as_deref())?;
    let mut comparison = ArchitectureGovernanceService::new().compare_diagram_against_iac(
        &scoped_doc,
        &resolved_kind,
        &req.rel_path,
        &content,
        policy,
        &observed_at,
    )?;
    rebind_comparison_fingerprint(&mut comparison, &base_fp);
    let source_fp = sha256_prefixed(content.as_bytes());
    let short_nonce: String = req.nonce.chars().take(16).collect();
    let proposal_id = format!("prop_drift_{short_nonce}");
    let approval_token = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: &proposal_id,
            action: ApprovalAction::DriftSyncApply,
            actor: req.actor.clone(),
            document_id: &doc.meta.id,
            expected_revision: doc.document_revision,
            topology_fingerprint: &base_fp,
            now_epoch_secs: req.now_epoch_secs,
            ttl_secs: 900,
            nonce: req.nonce.clone(),
        },
        deps.verifier,
    )?;

    let target_rel_path = dir_req
        .target_rel_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let diagram_to_iac_target_files = preview_diagram_to_iac_target_files(
        deps.catalog,
        &doc,
        &resolved_kind,
        target_rel_path.as_deref().unwrap_or(&req.rel_path),
        normalized_page.as_deref(),
    );
    let direction_str = dir_req
        .direction
        .map(|d| d.as_str().to_string())
        .unwrap_or_else(|| "both".to_string());

    deps.proposal_lifecycle.save_proposal(&ProposalRecord {
        run_id: proposal_id.clone(),
        target_document_id: doc.meta.id.clone(),
        document_id: Some(doc.meta.id.clone()),
        is_pre_document_draft: false,
        kind: DRIFT_SYNC_PROPOSAL_RUN_KIND.to_string(),
        document_revision: doc.document_revision,
        fingerprint: base_fp.clone(),
        engine_version: "p2a-drift/2".to_string(),
        status: "pending_approval".to_string(),
        state_revision: 0,
        artifact: serde_json::json!({
            "schema_version": 2,
            "proposer_actor": req.actor.audit_label(),
            "source_rel_path": req.rel_path,
            "source_kind": resolved_kind,
            "source_fingerprint": source_fp,
            "direction": direction_str,
            "target_rel_path": target_rel_path,
            "page_id": normalized_page,
            "topology_patch": comparison.source_to_diagram_proposal.topology_patch,
            "diagram_to_iac_hcl": comparison.diagram_to_iac_proposal.proposed_hcl_preview,
            "approval_binding": approval_token,
        }),
        created_at_epoch_secs: req.now_epoch_secs,
        expires_at_epoch_secs: Some(req.now_epoch_secs.saturating_add(900)),
        updated_at_epoch_secs: None,
    })?;

    Ok(DriftComparePathOutcome {
        proposal_id,
        document_id: doc.meta.id,
        document_revision: doc.document_revision,
        base_topology_fingerprint: base_fp,
        source_rel_path: req.rel_path.clone(),
        source_kind: resolved_kind,
        source_fingerprint: source_fp,
        requires_approval: true,
        approval_token,
        comparison,
        source_content: Some(content),
        diagram_to_iac_target_files,
    })
}

/// Request DTO for web/CLI pasted-IaC drift comparison & approval-gated proposal creation (`S2-7`, `w_p0_5`).
#[derive(Debug, Clone)]
pub struct WebDriftCompareRequest {
    pub document_id: String,
    pub source_kind: String,
    pub source_id: String,
    pub content: String,
    pub policy: Option<String>,
    pub actor: ApprovalActor,
    pub now_epoch_secs: u64,
    pub ttl_secs: u64,
    pub include_preview_diagram: bool,
    pub page_id: Option<String>,
}

/// Result DTO preserving the `w_p0_5` `proposal_id` + `approval_token` contract alongside optional diagram preview.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WebDriftCompareOutcome {
    pub proposal_id: String,
    pub document_id: String,
    pub document_revision: u64,
    pub base_topology_fingerprint: String,
    pub requires_approval: bool,
    pub approval_token: p2a_ports::ApprovalToken,
    pub comparison: crate::governance_service::SourceComparisonBundle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagram_to_iac_target_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_document: Option<ArchitectureDocument>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preview_layouts: Vec<LayoutResult>,
}

/// Request DTO for comparing a diagram against read-only discovered AWS/MiniStack resources.
#[derive(Debug, Clone)]
pub struct CloudDriftCompareRequest {
    pub document_id: String,
    pub source_kind: p2a_drift::ArchitectureSourceKind,
    pub source_id: String,
    pub discovered_doc: ArchitectureDocument,
    pub policy: Option<String>,
    pub actor: ApprovalActor,
    pub now_epoch_secs: u64,
    pub ttl_secs: u64,
    pub page_id: Option<String>,
}

pub(crate) fn compare_and_create_web_proposal(
    cfg: &DriftCoordinatorConfig<'_>,
    req: &WebDriftCompareRequest,
) -> Result<WebDriftCompareOutcome, ApplicationError> {
    let doc = cfg
        .doc_reads
        .get_document(&req.document_id)
        .map_err(ApplicationError::Port)?
        .ok_or_else(|| ApplicationError::NotFound {
            code: "DOC_NOT_FOUND",
            message: format!("document '{}' not found", req.document_id),
        })?;
    let policy = parse_guardrail_policy(req.policy.as_deref());
    let observed_at = format!("epoch:{}", req.now_epoch_secs);
    let base_fp = fingerprint_topology(&doc)?;
    let normalized_page = normalize_page_id(req.page_id.as_deref());
    let scoped_doc = scope_doc_for_page(&doc, normalized_page.as_deref())?;
    let mut comparison = ArchitectureGovernanceService::new().compare_diagram_against_iac(
        &scoped_doc,
        &req.source_kind,
        &req.source_id,
        &req.content,
        policy,
        &observed_at,
    )?;
    rebind_comparison_fingerprint(&mut comparison, &base_fp);

    let (preview_document, preview_layouts) = if req.include_preview_diagram {
        match apply_topology_patch(&doc, &comparison.source_to_diagram_proposal.topology_patch) {
            Ok(PatchApplyOutcome::Applied { document, .. }) => {
                let snap = cfg.catalog.snapshot();
                let rendered = LayoutService::new(&snap).render_architecture_cancellable(
                    &document,
                    &RenderArchitectureRequest::default(),
                    &NeverCancelled,
                )?;
                (Some(*document), rendered.layouts)
            }
            _ => (None, Vec::new()),
        }
    } else {
        (None, Vec::new())
    };

    let nonce = hex::encode(cfg.entropy.random_nonce_128()?);
    let short_nonce: String = nonce.chars().take(16).collect();
    let proposal_id = format!("prop_drift_{short_nonce}");
    let ttl = req.ttl_secs.clamp(60, 86_400);
    let approval_token = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: &proposal_id,
            action: ApprovalAction::DriftSyncApply,
            actor: req.actor.clone(),
            document_id: &doc.meta.id,
            expected_revision: doc.document_revision,
            topology_fingerprint: &base_fp,
            now_epoch_secs: req.now_epoch_secs,
            ttl_secs: ttl,
            nonce,
        },
        cfg.verifier,
    )?;

    let is_human = !matches!(
        req.actor,
        ApprovalActor::McpAgent { .. } | ApprovalActor::AiAssistant
    );
    let artifact = serde_json::json!({
        "schema_version": 2,
        "proposer_actor": req.actor.audit_label(),
        "source_kind": req.source_kind,
        "source_id": req.source_id,
        "direction": "both",
        "target_rel_path": serde_json::Value::Null,
        "page_id": normalized_page,
        "topology_patch": comparison.source_to_diagram_proposal.topology_patch,
        "diagram_to_iac_hcl": comparison.diagram_to_iac_proposal.proposed_hcl_preview,
        "approval_binding": approval_token,
    });
    let record = build_drift_proposal_record(DriftProposalRecordInput {
        run_id: proposal_id.clone(),
        doc: &doc,
        base_fp: base_fp.clone(),
        actor: &req.actor,
        now_epoch_secs: req.now_epoch_secs,
        ttl_secs: ttl,
        is_human,
        artifact,
    });

    cfg.proposal_lifecycle.save_proposal(&record)?;

    let diagram_to_iac_target_files = preview_diagram_to_iac_target_files(
        cfg.catalog,
        &doc,
        &req.source_kind,
        "main.tf",
        normalized_page.as_deref(),
    );

    Ok(WebDriftCompareOutcome {
        proposal_id,
        document_id: doc.meta.id,
        document_revision: doc.document_revision,
        base_topology_fingerprint: base_fp,
        requires_approval: true,
        approval_token,
        comparison,
        source_kind: Some(req.source_kind.clone()),
        source_id: Some(req.source_id.clone()),
        diagram_to_iac_target_files,
        preview_document,
        preview_layouts,
    })
}

pub(crate) fn compare_and_create_cloud_proposal(
    cfg: &DriftCoordinatorConfig<'_>,
    req: &CloudDriftCompareRequest,
) -> Result<WebDriftCompareOutcome, ApplicationError> {
    let doc = cfg
        .doc_reads
        .get_document(&req.document_id)
        .map_err(ApplicationError::Port)?
        .ok_or_else(|| ApplicationError::NotFound {
            code: "DOC_NOT_FOUND",
            message: format!("document '{}' not found", req.document_id),
        })?;
    let policy = parse_guardrail_policy(req.policy.as_deref());
    let observed_at = format!("epoch:{}", req.now_epoch_secs);
    let base_fp = fingerprint_topology(&doc)?;
    let normalized_page = normalize_page_id(req.page_id.as_deref());
    let scoped_doc = scope_doc_for_page(&doc, normalized_page.as_deref())?;
    let mut comparison = ArchitectureGovernanceService::new()
        .compare_diagram_against_discovered_doc(CompareDiagramDiscoveredRequest {
            diagram_doc: &scoped_doc,
            discovered_doc: &req.discovered_doc,
            source_kind: req.source_kind,
            source_id: &req.source_id,
            policy,
            observed_at: &observed_at,
            actor: p2a_schema::patch::PatchActor::Canvas,
        })?;
    rebind_comparison_fingerprint(&mut comparison, &base_fp);

    let nonce = hex::encode(cfg.entropy.random_nonce_128()?);
    let short_nonce: String = nonce.chars().take(16).collect();
    let proposal_id = format!("prop_drift_{short_nonce}");
    let ttl = req.ttl_secs.clamp(60, 86_400);
    let approval_token = ApprovalTokenService::issue_signed_action_token_req(
        IssueActionTokenRequest {
            proposal_id: &proposal_id,
            action: ApprovalAction::DriftSyncApply,
            actor: req.actor.clone(),
            document_id: &doc.meta.id,
            expected_revision: doc.document_revision,
            topology_fingerprint: &base_fp,
            now_epoch_secs: req.now_epoch_secs,
            ttl_secs: ttl,
            nonce,
        },
        cfg.verifier,
    )?;

    let is_human = !matches!(
        req.actor,
        ApprovalActor::McpAgent { .. } | ApprovalActor::AiAssistant
    );
    let artifact = serde_json::json!({
        "schema_version": 2,
        "proposer_actor": req.actor.audit_label(),
        "source_kind": req.source_kind.as_str(),
        "source_id": req.source_id,
        "direction": "iac_to_diagram",
        "target_rel_path": serde_json::Value::Null,
        "page_id": normalized_page,
        "topology_patch": comparison.source_to_diagram_proposal.topology_patch,
        "diagram_to_iac_hcl": comparison.diagram_to_iac_proposal.proposed_hcl_preview,
        "approval_binding": approval_token,
    });
    let record = build_drift_proposal_record(DriftProposalRecordInput {
        run_id: proposal_id.clone(),
        doc: &doc,
        base_fp: base_fp.clone(),
        actor: &req.actor,
        now_epoch_secs: req.now_epoch_secs,
        ttl_secs: ttl,
        is_human,
        artifact,
    });
    cfg.proposal_lifecycle.save_proposal(&record)?;

    Ok(WebDriftCompareOutcome {
        proposal_id,
        document_id: doc.meta.id,
        document_revision: doc.document_revision,
        base_topology_fingerprint: base_fp,
        requires_approval: true,
        approval_token,
        comparison,
        source_kind: Some(req.source_kind.as_str().to_string()),
        source_id: Some(req.source_id.clone()),
        diagram_to_iac_target_files: Vec::new(),
        preview_document: None,
        preview_layouts: Vec::new(),
    })
}

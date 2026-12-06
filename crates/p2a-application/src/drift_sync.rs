//! Workspace-bounded drift comparison & approval-gated sync apply (`WL-5` / 5C).
//!
//! Pure & 100% `wasm32-unknown-unknown` clean: interacts strictly with
//! `WorkspaceIacFilePort`, `RuntimeRunRepository`, `ApprovalTokenVerifierPort`, and `DocumentRepository`.

use std::sync::Arc;

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, AuditEventRecord,
    AuditLogPort, DocumentRepository, DocumentSummary, DocumentVersionSummary, NeverCancelled,
    PolicyPort, ProposedAction, RuntimeRunRecord, RuntimeRunRepository, VersionRepository,
    WorkspaceIacFilePort, MAX_IAC_FILE_BYTES,
};
use p2a_schema::patch::{apply_topology_patch, PatchApplyOutcome, TopologyPatch};
use p2a_schema::{canonicalize_document, fingerprint_topology, ArchitectureDocument};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::catalog_service::CatalogService;
use crate::governance_service::{
    parse_guardrail_policy, ArchitectureGovernanceService, SourceComparisonBundle,
};
use crate::iac_service::IacService;
use crate::render_export_service::{LayoutService, RenderArchitectureRequest};
use crate::runtime_run_service::RuntimeRunService;
use crate::workspace_service::{next_audit_event_id, AtomicCommitSpec, WorkspaceDocumentService};
use crate::ApplicationError;

impl RuntimeRunService {
    fn drift_deps<'a>(&'a self, iac: &'a dyn WorkspaceIacFilePort) -> DriftSyncDeps<'a> {
        DriftSyncDeps {
            runs: self.runs.as_ref(),
            docs: self.docs.as_ref(),
            versions: self.versions.as_ref(),
            audit: self.audit.as_ref(),
            policy: self.policy.as_ref(),
            verifier: self.verifier.as_ref(),
            catalog: &self.catalog,
            workspace_iac: iac,
        }
    }

    pub fn compare_drift_from_workspace_path(
        &self,
        iac: &dyn WorkspaceIacFilePort,
        req: &DriftComparePathRequest,
    ) -> Result<DriftComparePathOutcome, ApplicationError> {
        compare_workspace_path(&self.drift_deps(iac), req)
    }

    pub fn apply_drift_sync(
        &self,
        iac: &dyn WorkspaceIacFilePort,
        req: &DriftSyncApplyRequest,
    ) -> Result<DriftSyncApplyOutcome, ApplicationError> {
        apply_drift_sync(&self.drift_deps(iac), req)
    }
}

pub const DRIFT_SYNC_PROPOSAL_RUN_KIND: &str = "drift_sync_proposal";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriftSyncDirection {
    IacToDiagram,
    DiagramToIac,
}

#[derive(Debug, Clone)]
pub struct DriftComparePathRequest {
    pub document_id: String,
    pub rel_path: String,
    pub source_kind: Option<String>,
    pub policy: Option<String>,
    pub actor: ApprovalActor,
    pub nonce: String,
    pub now_epoch_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriftComparePathOutcome {
    pub proposal_id: String,
    pub document_id: String,
    pub document_revision: u64,
    pub base_topology_fingerprint: String,
    pub source_rel_path: String,
    pub source_kind: String,
    pub source_fingerprint: String,
    pub requires_approval: bool,
    pub approval_token: ApprovalToken,
    pub comparison: SourceComparisonBundle,
}

#[derive(Debug, Clone)]
pub struct DriftSyncApplyRequest {
    pub document_id: String,
    pub direction: DriftSyncDirection,
    pub proposal_id: String,
    pub expected_document_revision: u64,
    pub base_topology_fingerprint: String,
    pub approval_token: ApprovalToken,
    pub actor: ApprovalActor,
    pub request_id: String,
    pub target_rel_path: Option<String>,
    pub now_epoch_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DriftSyncApplyOutcome {
    pub proposal_id: String,
    pub direction: DriftSyncDirection,
    pub document_id: String,
    pub document_revision: u64,
    pub topology_fingerprint: String,
    pub approval_token_id: String,
    pub committed_document: Option<ArchitectureDocument>,
    pub summary: Option<DocumentSummary>,
    pub version: Option<DocumentVersionSummary>,
    pub written_rel_paths: Vec<String>,
}

pub(crate) struct DriftSyncDeps<'a> {
    pub runs: &'a dyn RuntimeRunRepository,
    pub docs: &'a dyn DocumentRepository,
    pub versions: &'a dyn VersionRepository,
    pub audit: &'a dyn AuditLogPort,
    pub policy: &'a dyn PolicyPort,
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub catalog: &'a Arc<CatalogService>,
    pub workspace_iac: &'a dyn WorkspaceIacFilePort,
}

pub(crate) fn compare_workspace_path(
    deps: &DriftSyncDeps<'_>,
    req: &DriftComparePathRequest,
) -> Result<DriftComparePathOutcome, ApplicationError> {
    let ws = WorkspaceDocumentService::new(deps.docs, deps.versions, deps.audit, deps.policy);
    let doc = ws
        .open_document(&req.document_id)?
        .ok_or_else(|| ApplicationError::NotFound {
            code: "DOC_NOT_FOUND",
            message: format!("document '{}' not found", req.document_id),
        })?;
    let content = deps
        .workspace_iac
        .read_bounded_iac_file(&req.rel_path, MAX_IAC_FILE_BYTES)?;
    let resolved_kind = infer_source_kind(&req.rel_path, req.source_kind.as_deref(), &content);
    let policy = parse_guardrail_policy(req.policy.as_deref());
    let observed_at = format!("epoch:{}", req.now_epoch_secs);
    let comparison = ArchitectureGovernanceService::new().compare_diagram_against_iac(
        &doc,
        &resolved_kind,
        &req.rel_path,
        &content,
        policy,
        &observed_at,
    )?;

    let base_fp = fingerprint_topology(&doc)?;
    let source_fp = sha256_prefixed(content.as_bytes());
    let short_nonce: String = req.nonce.chars().take(16).collect();
    let proposal_id = format!("prop_drift_{short_nonce}");
    let approval_token = WorkspaceDocumentService::issue_signed_action_token(
        &proposal_id,
        ApprovalAction::DriftSyncApply,
        req.actor.clone(),
        &doc.meta.id,
        doc.document_revision,
        &base_fp,
        req.now_epoch_secs,
        900,
        req.nonce.clone(),
        deps.verifier,
    )?;

    deps.runs.save_run(&RuntimeRunRecord {
        run_id: proposal_id.clone(),
        document_id: doc.meta.id.clone(),
        kind: DRIFT_SYNC_PROPOSAL_RUN_KIND.to_string(),
        document_revision: doc.document_revision,
        fingerprint: base_fp.clone(),
        engine_version: "p2a-drift/1".to_string(),
        status: "pending_approval".to_string(),
        artifact: serde_json::json!({
            "source_rel_path": req.rel_path,
            "source_kind": resolved_kind,
            "source_fingerprint": source_fp,
            "topology_patch": comparison.source_to_diagram_proposal.topology_patch,
            "diagram_to_iac_hcl": comparison.diagram_to_iac_proposal.proposed_hcl_preview,
        }),
        created_at_epoch_secs: req.now_epoch_secs,
        expires_at_epoch_secs: Some(req.now_epoch_secs.saturating_add(900)),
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
    })
}

pub(crate) fn apply_drift_sync(
    deps: &DriftSyncDeps<'_>,
    req: &DriftSyncApplyRequest,
) -> Result<DriftSyncApplyOutcome, ApplicationError> {
    let mut run =
        deps.runs
            .get_run(&req.proposal_id)?
            .ok_or_else(|| ApplicationError::NotFound {
                code: "PROPOSAL_NOT_FOUND",
                message: format!("drift proposal '{}' not found", req.proposal_id),
            })?;
    if run.kind != DRIFT_SYNC_PROPOSAL_RUN_KIND || run.document_id != req.document_id {
        return Err(ApplicationError::NotFound {
            code: "PROPOSAL_NOT_FOUND",
            message: format!(
                "drift proposal '{}' does not belong to document",
                req.proposal_id
            ),
        });
    }
    if run.status != "pending_approval" {
        return Err(ApplicationError::Conflict {
            code: "PROPOSAL_ALREADY_DECIDED",
            message: format!("drift proposal already finalized (status='{}')", run.status),
        });
    }
    if run
        .expires_at_epoch_secs
        .is_some_and(|exp| req.now_epoch_secs >= exp)
    {
        return Err(ApplicationError::InvalidInput {
            code: "PROPOSAL_EXPIRED",
            message: "drift proposal expired".to_string(),
        });
    }

    let ws = WorkspaceDocumentService::new(deps.docs, deps.versions, deps.audit, deps.policy);
    let live_doc =
        ws.open_document(&req.document_id)?
            .ok_or_else(|| ApplicationError::NotFound {
                code: "DOC_NOT_FOUND",
                message: format!("document '{}' not found", req.document_id),
            })?;
    let live_fp = fingerprint_topology(&live_doc)?;
    if live_doc.document_revision != req.expected_document_revision
        || live_fp != req.base_topology_fingerprint
    {
        return Err(ApplicationError::EditGateConflict {
            expected_revision: req.expected_document_revision,
            actual_revision: live_doc.document_revision,
            expected_fingerprint: req.base_topology_fingerprint.clone(),
            actual_fingerprint: live_fp,
        });
    }

    let dir_str = match req.direction {
        DriftSyncDirection::IacToDiagram => "iac_to_diagram",
        DriftSyncDirection::DiagramToIac => "diagram_to_iac",
    };
    let target_label = req
        .target_rel_path
        .as_deref()
        .or_else(|| run.artifact.get("source_rel_path").and_then(|v| v.as_str()))
        .unwrap_or(&req.document_id);
    if deps
        .policy
        .evaluate_approval(
            &req.actor,
            &ProposedAction::DriftSyncApply {
                direction: dir_str.to_string(),
                target: target_label.to_string(),
            },
        )
        .is_denied()
    {
        return Err(ApplicationError::ApprovalRejected {
            reason: "policy denied drift_sync_apply for this actor".to_string(),
        });
    }

    deps.verifier
        .verify_and_consume(
            &req.approval_token,
            &req.proposal_id,
            ApprovalAction::DriftSyncApply,
            &req.actor,
            &req.document_id,
            req.expected_document_revision,
            &req.base_topology_fingerprint,
            req.now_epoch_secs,
        )
        .map_err(|err| ApplicationError::ApprovalRejected {
            reason: err.message,
        })?;

    match req.direction {
        DriftSyncDirection::IacToDiagram => apply_iac_to_diagram(deps, &ws, &run, &live_doc, req),
        DriftSyncDirection::DiagramToIac => {
            apply_diagram_to_iac(deps, &mut run, &live_doc, &live_fp, req)
        }
    }
}

fn apply_iac_to_diagram(
    deps: &DriftSyncDeps<'_>,
    ws: &WorkspaceDocumentService<'_>,
    run: &RuntimeRunRecord,
    live_doc: &ArchitectureDocument,
    req: &DriftSyncApplyRequest,
) -> Result<DriftSyncApplyOutcome, ApplicationError> {
    let raw_patch = run.artifact.get("topology_patch").cloned().ok_or_else(|| {
        ApplicationError::InvalidInput {
            code: "CORRUPT_PROPOSAL",
            message: "missing topology_patch in drift proposal".to_string(),
        }
    })?;
    let patch: TopologyPatch =
        serde_json::from_value(raw_patch).map_err(|e| ApplicationError::InvalidInput {
            code: "CORRUPT_PROPOSAL",
            message: format!("invalid topology_patch in drift proposal: {e}"),
        })?;
    let mut next_doc = match apply_topology_patch(live_doc, &patch) {
        Ok(PatchApplyOutcome::Applied { document, .. }) => *document,
        Ok(PatchApplyOutcome::Conflict { conflict }) => {
            return Err(ApplicationError::EditGateConflict {
                expected_revision: req.expected_document_revision,
                actual_revision: live_doc.document_revision,
                expected_fingerprint: req.base_topology_fingerprint.clone(),
                actual_fingerprint: conflict.message,
            });
        }
        Err(err) => return Err(ApplicationError::Schema(err)),
    };

    let catalog_snap = deps.catalog.snapshot();
    let validation =
        ArchitectureValidator::new(&catalog_snap).validate(&next_doc, ValidatorOptions::default());
    if validation.has_errors() {
        return Err(ApplicationError::ValidationBlocked { report: validation });
    }
    next_doc.document_revision = live_doc.document_revision.saturating_add(1);
    let next_doc = canonicalize_document(&next_doc);
    LayoutService::new(&catalog_snap).render_architecture_cancellable(
        &next_doc,
        &RenderArchitectureRequest {
            page_id: Some(patch.target_page_id.clone()),
            ..Default::default()
        },
        &NeverCancelled,
    )?;

    let new_fp = fingerprint_topology(&next_doc)?;
    let (summary, version) = ws.commit_document_atomic_with_run_cas(AtomicCommitSpec {
        expected_revision: Some(live_doc.document_revision),
        document: &next_doc,
        actor: &req.actor,
        summary: &format!("Drift sync (IaC -> Diagram): {}", patch.summary),
        parent_version_id: None,
        audit_action: "drift_sync_apply",
        audit_details: serde_json::json!({
            "proposal_id": req.proposal_id,
            "direction": "iac_to_diagram",
            "request_id": req.request_id,
            "approval_token_id": req.approval_token.token_id,
            "document_revision": next_doc.document_revision,
        }),
        run_cas: Some((
            &req.proposal_id,
            "pending_approval",
            "applied",
            req.now_epoch_secs,
        )),
        now_epoch_secs: req.now_epoch_secs,
    })?;

    Ok(DriftSyncApplyOutcome {
        proposal_id: req.proposal_id.clone(),
        direction: DriftSyncDirection::IacToDiagram,
        document_id: req.document_id.clone(),
        document_revision: next_doc.document_revision,
        topology_fingerprint: new_fp,
        approval_token_id: req.approval_token.token_id.clone(),
        committed_document: Some(next_doc),
        summary: Some(summary),
        version: Some(version),
        written_rel_paths: Vec::new(),
    })
}

fn apply_diagram_to_iac(
    deps: &DriftSyncDeps<'_>,
    run: &mut RuntimeRunRecord,
    live_doc: &ArchitectureDocument,
    live_fp: &str,
    req: &DriftSyncApplyRequest,
) -> Result<DriftSyncApplyOutcome, ApplicationError> {
    let target_rel_path = req
        .target_rel_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| run.artifact.get("source_rel_path").and_then(|v| v.as_str()))
        .unwrap_or("main.tf")
        .to_string();

    let bundle = IacService::new(Arc::clone(deps.catalog), None).generate_terraform_bundle(
        live_doc,
        None,
        Default::default(),
    )?;
    let content = bundle
        .files
        .get("main.tf")
        .cloned()
        .or_else(|| bundle.files.values().next().cloned())
        .unwrap_or_default();

    deps.workspace_iac
        .write_iac_files_atomic(&[(target_rel_path.clone(), content)])?;

    run.status = "applied".to_string();
    deps.runs.save_run(run)?;

    let actor_label = req.actor.audit_label();
    deps.audit.record_event(&AuditEventRecord {
        event_id: next_audit_event_id(
            Some(&req.document_id),
            &actor_label,
            "drift_sync_apply",
            req.now_epoch_secs,
        ),
        document_id: Some(req.document_id.clone()),
        actor: actor_label,
        action: "drift_sync_apply".to_string(),
        status: "ok".to_string(),
        details_redacted: serde_json::json!({
            "proposal_id": req.proposal_id,
            "direction": "diagram_to_iac",
            "request_id": req.request_id,
            "approval_token_id": req.approval_token.token_id,
            "written_rel_paths": [&target_rel_path],
        }),
        created_at_epoch_secs: req.now_epoch_secs,
    })?;

    Ok(DriftSyncApplyOutcome {
        proposal_id: req.proposal_id.clone(),
        direction: DriftSyncDirection::DiagramToIac,
        document_id: req.document_id.clone(),
        document_revision: live_doc.document_revision,
        topology_fingerprint: live_fp.to_string(),
        approval_token_id: req.approval_token.token_id.clone(),
        committed_document: None,
        summary: None,
        version: None,
        written_rel_paths: vec![target_rel_path],
    })
}

fn infer_source_kind(rel_path: &str, explicit: Option<&str>, content: &str) -> String {
    if let Some(kind) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return kind.to_string();
    }
    let lower = rel_path.trim().to_ascii_lowercase();
    if lower.ends_with(".yaml") || lower.ends_with(".yml") {
        "cloudformation".to_string()
    } else if lower.ends_with(".json") {
        if content.contains("\"AWSTemplateFormatVersion\"") {
            "cloudformation".to_string()
        } else {
            "terraform_json".to_string()
        }
    } else {
        "terraform".to_string()
    }
}

fn sha256_prefixed(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("sha256:{}", hex::encode(h.finalize()))
}

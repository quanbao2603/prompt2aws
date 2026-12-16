//! Pure core 5-kind proposal inbox & discriminated visual preview builders (`WLP-3`, `ADR-013`).

use p2a_ai::NormalizationReport;
use p2a_layout::{layout_document, ApproxTextMeasurer, LayoutOptions, LayoutResult};
use p2a_ports::{
    CancellationCheck, DocumentReadPort, NeverCancelled, ProposalLifecyclePort,
    ProposalQueryFilter, ProposalQueryPort, ProposalRecord, VersionSnapshotPort,
};
use p2a_schema::{ArchitectureDocument, ValidationReport};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::decisions::{
    compute_effective_status, extract_actor_label_from_artifact, load_proposal_for_decision,
};
use super::kind_registry::{ProposalKindPreviewContext, ProposalKindRegistry};
use crate::catalog_service::CatalogService;
use crate::ApplicationError;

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

pub(crate) fn preview_kind_for_run_kind(kind: &str) -> &'static str {
    ProposalKindRegistry::default_registry()
        .get(kind)
        .map_or("topology_candidate", |handler| handler.preview_kind())
}

pub(crate) fn build_mcp_proposals_inbox_v6(
    proposal_queries: &dyn ProposalQueryPort,
    document_id: Option<&str>,
    now_epoch_secs: u64,
    limit: usize,
) -> Result<Vec<McpProposalInboxItem>, ApplicationError> {
    let filter = ProposalQueryFilter {
        document_id: document_id.map(str::to_string),
        kinds: Some(ProposalKindRegistry::default_registry().registered_kinds()),
        statuses: None,
        include_terminal: false,
        include_receipts: false,
        cursor: None,
        limit,
    };
    let (rows, _) = proposal_queries.query_proposals_paged(&filter)?;

    Ok(rows
        .into_iter()
        .map(|r| proposal_to_inbox_item(r, now_epoch_secs))
        .collect())
}

fn proposal_to_inbox_item(r: ProposalRecord, now_epoch_secs: u64) -> McpProposalInboxItem {
    let status = compute_effective_status(&r.status, r.expires_at_epoch_secs, now_epoch_secs);
    let actor = extract_actor_label_from_artifact(&r.artifact);
    let diff = r
        .artifact
        .get("diff")
        .cloned()
        .or_else(|| {
            r.artifact
                .get("preview")
                .and_then(|p| p.get("diff"))
                .cloned()
        })
        .unwrap_or(Value::Null);
    let proposal_subtype = r
        .artifact
        .get("proposal_subtype")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let summary_redacted = Some(
        ProposalKindRegistry::default_registry()
            .get(&r.kind)
            .map_or_else(
                || format!("Proposal {}", r.run_id),
                |h| h.default_summary(&r),
            ),
    );
    let preview_kind = preview_kind_for_run_kind(&r.kind).to_string();
    McpProposalInboxItem {
        schema_version: 1,
        proposal_id: r.run_id,
        document_id: r.target_document_id,
        base_revision: r.document_revision,
        fingerprint: r.fingerprint,
        actor,
        status,
        created_at_epoch_secs: r.created_at_epoch_secs,
        expires_at_epoch_secs: r.expires_at_epoch_secs,
        diff,
        kind: r.kind,
        proposal_subtype,
        state_revision: r.state_revision,
        is_pre_document_draft: r.is_pre_document_draft,
        preview_kind,
        summary_redacted,
    }
}

pub(crate) fn build_mcp_proposal_preview_v6(
    proposals: &dyn ProposalLifecyclePort,
    doc_reads: &dyn DocumentReadPort,
    versions: &dyn VersionSnapshotPort,
    catalog: &CatalogService,
    document_id: Option<&str>,
    proposal_id: &str,
    now_epoch_secs: u64,
) -> Result<McpProposalPreviewBundle, ApplicationError> {
    let run = load_proposal_for_decision(proposals, proposal_id, document_id)?;
    if run.status != "pending_approval"
        && run.status != "approved_by_human"
        && run.status != "expired"
    {
        return Err(ApplicationError::Conflict {
            code: "PROPOSAL_ALREADY_DECIDED",
            message: format!("proposal already decided (status='{}')", run.status),
        });
    }
    let status = compute_effective_status(&run.status, run.expires_at_epoch_secs, now_epoch_secs);
    let actor = extract_actor_label_from_artifact(&run.artifact);
    let diff = run
        .artifact
        .get("diff")
        .cloned()
        .or_else(|| {
            run.artifact
                .get("preview")
                .and_then(|p| p.get("diff"))
                .cloned()
        })
        .unwrap_or(Value::Null);
    let proposal_subtype = run
        .artifact
        .get("proposal_subtype")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let kind = run.kind.clone();
    let Some(handler) = ProposalKindRegistry::default_registry().get(&kind) else {
        return Err(ApplicationError::InvalidInput {
            code: "UNSUPPORTED_PROPOSAL_KIND",
            message: format!("unsupported proposal kind '{kind}'"),
        });
    };
    handler.build_preview(ProposalKindPreviewContext {
        run,
        status,
        actor,
        diff,
        proposal_subtype,
        doc_reads,
        versions,
        catalog,
    })
}

pub(crate) fn layout_and_validate_doc(
    catalog: &CatalogService,
    doc: &ArchitectureDocument,
) -> Result<(ValidationReport, Vec<LayoutResult>), ApplicationError> {
    let snap = catalog.snapshot();
    let validation = ArchitectureValidator::new(&snap).validate(doc, ValidatorOptions::default());
    let page_layouts = if validation.has_errors() {
        layout_document(doc, &LayoutOptions::default(), &ApproxTextMeasurer, &|| {
            NeverCancelled.is_cancelled()
        })
        .unwrap_or_default()
    } else {
        layout_document(doc, &LayoutOptions::default(), &ApproxTextMeasurer, &|| {
            NeverCancelled.is_cancelled()
        })?
    };
    Ok((validation, page_layouts))
}

pub(in crate::runtime_runs) fn build_topology_candidate_preview(
    run: ProposalRecord,
    status: String,
    actor: Option<String>,
    diff: Value,
    proposal_subtype: Option<String>,
    catalog: &CatalogService,
) -> Result<McpProposalPreviewBundle, ApplicationError> {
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
    let proposed_document: ArchitectureDocument =
        serde_json::from_value(proposed_val).map_err(|e| ApplicationError::InvalidInput {
            code: "CORRUPT_PROPOSAL",
            message: e.to_string(),
        })?;
    let normalization_report = run
        .artifact
        .get("preview")
        .and_then(|p| p.get("normalization_report"))
        .and_then(|v| serde_json::from_value::<NormalizationReport>(v.clone()).ok());
    let (validation, page_layouts) = layout_and_validate_doc(catalog, &proposed_document)?;
    Ok(McpProposalPreviewBundle {
        proposal_id: run.run_id,
        document_id: run.target_document_id,
        base_revision: run.document_revision,
        fingerprint: run.fingerprint,
        actor,
        status,
        created_at_epoch_secs: run.created_at_epoch_secs,
        expires_at_epoch_secs: run.expires_at_epoch_secs,
        diff,
        proposed_document: Some(proposed_document),
        page_layouts,
        validation,
        preview_kind: "topology_candidate".to_string(),
        kind: run.kind,
        proposal_subtype,
        state_revision: run.state_revision,
        is_pre_document_draft: run.is_pre_document_draft,
        restore_info: None,
        delete_impact: None,
        drift_info: None,
        normalization_report,
    })
}

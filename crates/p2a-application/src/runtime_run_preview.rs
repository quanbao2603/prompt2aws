//! Pure 5-kind proposal inbox & discriminated visual preview builders (`WLP-3`, `ADR-013`, WASM-clean).

use p2a_ai::NormalizationReport;
use p2a_layout::{layout_document, ApproxTextMeasurer, LayoutOptions, LayoutResult};
use p2a_ports::{
    CancellationCheck, DocumentRepository, NeverCancelled, ProposalQueryFilter, ProposalRecord,
    RuntimeRunRepository, VersionRepository,
};
use p2a_schema::{ArchitectureDocument, ValidationReport};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ai_service::LONG_SPEC_PREVIEW_RUN_KIND;
use crate::catalog_service::CatalogService;
use crate::drift_sync::DRIFT_SYNC_PROPOSAL_RUN_KIND;
use crate::runtime_run_preview_kinds::{
    build_delete_preview, build_drift_preview, build_restore_preview,
};
use crate::runtime_run_types::{
    compute_effective_status, extract_actor_label_from_artifact, extract_patch_summary,
    legacy_run_to_proposal, load_proposal_for_decision, ALL_PROPOSAL_KINDS,
    MCP_DELETE_REQUEST_RUN_KIND, MCP_PROPOSAL_RUN_KIND, MCP_RESTORE_REQUEST_RUN_KIND,
};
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
    match kind {
        MCP_RESTORE_REQUEST_RUN_KIND => "restore_snapshot",
        MCP_DELETE_REQUEST_RUN_KIND => "delete_impact",
        DRIFT_SYNC_PROPOSAL_RUN_KIND => "drift_sync",
        _ => "topology_candidate",
    }
}

pub(crate) fn build_mcp_proposals_inbox_v6(
    runs: &dyn RuntimeRunRepository,
    document_id: Option<&str>,
    now_epoch_secs: u64,
    limit: usize,
) -> Result<Vec<McpProposalInboxItem>, ApplicationError> {
    let filter = ProposalQueryFilter {
        document_id: document_id.map(str::to_string),
        kinds: Some(
            ALL_PROPOSAL_KINDS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        ),
        statuses: None,
        include_terminal: false,
        include_receipts: false,
        cursor: None,
        limit,
    };
    let rows = match runs.query_proposals_paged(&filter) {
        Ok((items, _)) => items,
        Err(_) => {
            let Some(doc_id) = document_id else {
                return Ok(Vec::new());
            };
            runs.list_runs(doc_id, Some(MCP_PROPOSAL_RUN_KIND), limit)?
                .into_iter()
                .filter(|r| {
                    r.status == "pending_approval"
                        || r.status == "approved_by_human"
                        || r.status == "expired"
                })
                .map(legacy_run_to_proposal)
                .collect()
        }
    };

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
    let summary_redacted = Some(match r.kind.as_str() {
        MCP_DELETE_REQUEST_RUN_KIND => format!(
            "Delete document '{}' (rev {})",
            r.target_document_id, r.document_revision
        ),
        MCP_RESTORE_REQUEST_RUN_KIND => {
            let vid = r
                .artifact
                .get("version_id")
                .and_then(|v| v.as_str())
                .unwrap_or("?");
            format!("Restore snapshot '{vid}'")
        }
        DRIFT_SYNC_PROPOSAL_RUN_KIND => {
            let src = r
                .artifact
                .get("source_rel_path")
                .and_then(|v| v.as_str())
                .unwrap_or("workspace");
            let dir = r
                .artifact
                .get("direction")
                .and_then(|v| v.as_str())
                .unwrap_or("both");
            format!("Drift sync ({dir}) against '{src}'")
        }
        _ => extract_patch_summary(&r.artifact, &format!("Proposal {}", r.run_id)),
    });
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
    runs: &dyn RuntimeRunRepository,
    docs: &dyn DocumentRepository,
    versions: &dyn VersionRepository,
    catalog: &CatalogService,
    document_id: Option<&str>,
    proposal_id: &str,
    now_epoch_secs: u64,
) -> Result<McpProposalPreviewBundle, ApplicationError> {
    let run = load_proposal_for_decision(runs, proposal_id, document_id)?;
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

    match run.kind.as_str() {
        MCP_RESTORE_REQUEST_RUN_KIND => {
            build_restore_preview(run, status, actor, diff, docs, versions, catalog)
        }
        MCP_DELETE_REQUEST_RUN_KIND => Ok(build_delete_preview(run, status, actor, diff)),
        DRIFT_SYNC_PROPOSAL_RUN_KIND => {
            build_drift_preview(run, status, actor, diff, docs, catalog)
        }
        MCP_PROPOSAL_RUN_KIND | LONG_SPEC_PREVIEW_RUN_KIND => {
            build_topology_candidate_preview(run, status, actor, diff, proposal_subtype, catalog)
        }
        other => Err(ApplicationError::InvalidInput {
            code: "UNSUPPORTED_PROPOSAL_KIND",
            message: format!("unsupported proposal kind '{other}'"),
        }),
    }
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

fn build_topology_candidate_preview(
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

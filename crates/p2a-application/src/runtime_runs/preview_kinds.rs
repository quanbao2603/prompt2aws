//! Discriminated proposal preview builders for topology, restore, delete, and drift proposals (`WLP-3`).

use p2a_ai::NormalizationReport;
use p2a_layout::{layout_document, ApproxTextMeasurer, LayoutOptions, LayoutResult};
use p2a_ports::{
    CancellationCheck, DocumentReadPort, NeverCancelled, ProposalRecord, VersionSnapshotPort,
};
use p2a_schema::patch::{apply_topology_patch, PatchApplyOutcome, TopologyPatch};
use p2a_schema::{ArchitectureDocument, ValidationReport};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde_json::Value;

use super::proposal_dtos::{
    DeleteImpactPreviewInfo, DriftSyncPreviewInfo, McpProposalPreviewBundle,
    RestoreSnapshotPreviewInfo,
};
use crate::catalog_service::CatalogService;
use crate::ApplicationError;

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

pub(crate) fn build_restore_preview(
    run: ProposalRecord,
    status: String,
    actor: Option<String>,
    diff: Value,
    doc_reads: &dyn DocumentReadPort,
    versions: &dyn VersionSnapshotPort,
    catalog: &CatalogService,
) -> Result<McpProposalPreviewBundle, ApplicationError> {
    let version_id = run
        .artifact
        .get("version_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| ApplicationError::InvalidInput {
            code: "CORRUPT_PROPOSAL",
            message: "missing version_id in restore request proposal".to_string(),
        })?
        .to_string();
    let Some(snapshot) = versions
        .get_version_snapshot(&run.target_document_id, &version_id)
        .map_err(ApplicationError::Port)?
    else {
        return Err(ApplicationError::NotFound {
            code: "VERSION_NOT_FOUND",
            message: format!(
                "version '{version_id}' not found for document '{}'",
                run.target_document_id
            ),
        });
    };
    let live_revision = doc_reads
        .get_document(&run.target_document_id)
        .map_err(ApplicationError::Port)?
        .map(|d| d.document_revision)
        .unwrap_or(run.document_revision);
    let (validation, page_layouts) = layout_and_validate_doc(catalog, &snapshot.document)?;
    let snapshot_summary = run
        .artifact
        .get("snapshot_summary")
        .cloned()
        .unwrap_or(Value::Null);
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
        proposed_document: Some(snapshot.document),
        page_layouts,
        validation,
        preview_kind: "restore_snapshot".to_string(),
        kind: run.kind,
        proposal_subtype: None,
        state_revision: run.state_revision,
        is_pre_document_draft: false,
        restore_info: Some(RestoreSnapshotPreviewInfo {
            version_id,
            target_version_revision: snapshot.meta.document_revision,
            live_revision,
            snapshot_summary,
        }),
        delete_impact: None,
        drift_info: None,
        normalization_report: None,
    })
}

pub(crate) fn build_delete_preview(
    run: ProposalRecord,
    status: String,
    actor: Option<String>,
    diff: Value,
) -> McpProposalPreviewBundle {
    let counts = run.artifact.get("element_counts");
    let delete_impact = DeleteImpactPreviewInfo {
        document_id: run.target_document_id.clone(),
        document_title: run
            .artifact
            .get("document_title")
            .and_then(|v| v.as_str())
            .unwrap_or(&run.target_document_id)
            .to_string(),
        expected_revision: run
            .artifact
            .get("expected_revision")
            .and_then(|v| v.as_u64())
            .unwrap_or(run.document_revision),
        page_count: run
            .artifact
            .get("page_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize,
        node_count: counts
            .and_then(|c| c.get("node_count"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize,
        container_count: counts
            .and_then(|c| c.get("container_count"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize,
        edge_count: counts
            .and_then(|c| c.get("edge_count"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize,
    };
    McpProposalPreviewBundle {
        proposal_id: run.run_id,
        document_id: run.target_document_id,
        base_revision: run.document_revision,
        fingerprint: run.fingerprint,
        actor,
        status,
        created_at_epoch_secs: run.created_at_epoch_secs,
        expires_at_epoch_secs: run.expires_at_epoch_secs,
        diff,
        proposed_document: None,
        page_layouts: Vec::new(),
        validation: ValidationReport { issues: Vec::new() },
        preview_kind: "delete_impact".to_string(),
        kind: run.kind,
        proposal_subtype: None,
        state_revision: run.state_revision,
        is_pre_document_draft: false,
        restore_info: None,
        delete_impact: Some(delete_impact),
        drift_info: None,
        normalization_report: None,
    }
}

pub(crate) fn build_drift_preview(
    run: ProposalRecord,
    status: String,
    actor: Option<String>,
    diff: Value,
    doc_reads: &dyn DocumentReadPort,
    catalog: &CatalogService,
) -> Result<McpProposalPreviewBundle, ApplicationError> {
    let direction = run
        .artifact
        .get("direction")
        .and_then(|v| v.as_str())
        .unwrap_or("both")
        .to_string();
    let source_rel_path = run
        .artifact
        .get("source_rel_path")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let source_kind = run
        .artifact
        .get("source_kind")
        .and_then(|v| v.as_str())
        .unwrap_or("terraform")
        .to_string();
    let source_fingerprint = run
        .artifact
        .get("source_fingerprint")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let target_rel_path = run
        .artifact
        .get("target_rel_path")
        .and_then(|v| v.as_str())
        .unwrap_or(&source_rel_path)
        .to_string();
    let hcl_preview = run
        .artifact
        .get("diagram_to_iac_hcl")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let patch_summary = run
        .artifact
        .get("topology_patch")
        .and_then(|p| p.get("summary"))
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let mut proposed_document = None;
    let mut page_layouts = Vec::new();
    let mut validation = ValidationReport { issues: Vec::new() };
    if direction == "iac_to_diagram" {
        if let (Some(raw_patch), Ok(Some(live_doc))) = (
            run.artifact.get("topology_patch").cloned(),
            doc_reads.get_document(&run.target_document_id),
        ) {
            if let Ok(patch) = serde_json::from_value::<TopologyPatch>(raw_patch) {
                if let Ok(PatchApplyOutcome::Applied { document, .. }) =
                    apply_topology_patch(&live_doc, &patch)
                {
                    let (v, layouts) = layout_and_validate_doc(catalog, &document)?;
                    validation = v;
                    page_layouts = layouts;
                    proposed_document = Some(*document);
                }
            }
        }
    }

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
        proposed_document,
        page_layouts,
        validation,
        preview_kind: "drift_sync".to_string(),
        kind: run.kind,
        proposal_subtype: None,
        state_revision: run.state_revision,
        is_pre_document_draft: false,
        restore_info: None,
        delete_impact: None,
        drift_info: Some(DriftSyncPreviewInfo {
            direction,
            source_rel_path,
            source_kind,
            source_fingerprint,
            target_rel_path,
            hcl_preview,
            topology_patch_summary: patch_summary,
        }),
        normalization_report: None,
    })
}

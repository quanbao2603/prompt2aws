//! Atomic single-revision duplicate & cross-page paste command (`F-R17-05`).
//!
//! Clones 100% of canonical `Container`, `Node`, and `Edge` fields (`iac`, `pricing`,
//! `simulation`, `aws_ref`, `custom_data`, `metadata`, `icon_ref`, `catalog_ref`,
//! `border_style`, `edge.description`, `edge.style`, `edge.iac_dependency`,
//! `edge.simulation_action`), remaps parent hierarchy & internal edges, offsets pinned
//! `layout_overrides`, validates via `DocumentLimits` + `ArchitectureValidator`, computes
//! fresh Rust layout, and commits in ONE single atomic transaction.

use std::collections::BTreeMap;

use p2a_catalog::CatalogRegistry;
use p2a_layout::LayoutResult;
use p2a_ports::{ApprovalActor, CancellationCheck, DocumentSummary, DocumentVersionSummary};
use p2a_schema::{
    canonicalize_document, check_document_limits, fingerprint_full, fingerprint_topology,
    ArchitectureDocument, Container, DocumentLimits, Edge, Node, ValidationReport,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};

use super::duplicate_plan::{apply_duplicate_plan, extract_duplicate_source};
use super::{AtomicCommitSpec, CanvasEditService};
use crate::render_export::{LayoutService, RenderArchitectureRequest};
use crate::ApplicationError;

fn default_offset() -> f64 {
    40.0
}

fn default_paste_count() -> u32 {
    1
}

/// Optional pin position & size for a copied element (`F-R17-05`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DuplicatePinRect {
    pub x: f64,
    pub y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<f64>,
}

/// Full canonical clipboard snapshot carrying unstripped Rust `Container`, `Node`, `Edge`,
/// and optional `pin_positions` for cross-page or in-page paste (`F-R17-05`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DuplicateSnapshotPayload {
    #[serde(default)]
    pub containers: Vec<Container>,
    #[serde(default)]
    pub nodes: Vec<Node>,
    #[serde(default)]
    pub edges: Vec<Edge>,
    #[serde(default)]
    pub pin_positions: BTreeMap<String, DuplicatePinRect>,
}

/// Request DTO for `duplicate_elements_atomic` (`POST /api/v1/documents/{id}/commands/duplicate`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DuplicateElementsRequest {
    pub expected_document_revision: u64,
    #[serde(default)]
    pub source_page_id: Option<String>,
    #[serde(default)]
    pub target_page_id: Option<String>,
    #[serde(default)]
    pub selected_container_ids: Vec<String>,
    #[serde(default)]
    pub selected_node_ids: Vec<String>,
    #[serde(default)]
    pub snapshot: Option<DuplicateSnapshotPayload>,
    #[serde(default = "default_offset")]
    pub offset_x: f64,
    #[serde(default = "default_offset")]
    pub offset_y: f64,
    #[serde(default = "default_paste_count")]
    pub paste_count: u32,
    #[serde(default)]
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DuplicatedElementType {
    Node,
    Container,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicatedElementRef {
    #[serde(rename = "type")]
    pub element_type: DuplicatedElementType,
    pub id: String,
}

/// Result DTO of `duplicate_elements_atomic`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplicateElementsResult {
    pub document: ArchitectureDocument,
    pub summary: DocumentSummary,
    pub version: DocumentVersionSummary,
    pub validation: ValidationReport,
    pub topology_fingerprint: String,
    pub full_fingerprint: String,
    pub layouts: Vec<LayoutResult>,
    pub duplicated_ids: Vec<DuplicatedElementRef>,
    pub duplicated_edge_ids: Vec<String>,
    pub id_map: BTreeMap<String, String>,
    pub fidelity_warnings: Vec<String>,
}

impl<'a> CanvasEditService<'a> {
    /// Atomically duplicates selected elements (or pastes a canonical clipboard snapshot)
    /// onto `target_page_id`, preserving 100% of canonical fields and pinned coordinates in
    /// ONE single revision, version snapshot, and audit event (`F-R17-05`).
    pub fn duplicate_elements_atomic(
        &self,
        document_id: &str,
        req: &DuplicateElementsRequest,
        catalog: &CatalogRegistry,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<DuplicateElementsResult, ApplicationError> {
        let _lease = self
            .lifecycle
            .acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        if !req.offset_x.is_finite() || !req.offset_y.is_finite() {
            return Err(ApplicationError::InvalidInput {
                code: "APP_INVALID_PIN_POSITION",
                message: "duplicate offset coordinates must be finite numbers".to_string(),
            });
        }

        let (current, target_page_idx, target_page_id) = self.lifecycle.load_for_cas(
            document_id,
            req.expected_document_revision,
            req.target_page_id.as_deref(),
        )?;
        let extracted = extract_duplicate_source(&current, target_page_idx, &target_page_id, req)?;

        let step = f64::from(req.paste_count.max(1));
        let dx = (req.offset_x * step).round();
        let dy = (req.offset_y * step).round();

        let mut next_doc = current.clone();
        let outcome = apply_duplicate_plan(
            &mut next_doc,
            target_page_idx,
            &target_page_id,
            &extracted,
            dx,
            dy,
        );

        check_document_limits(&next_doc, DocumentLimits::default())?;
        let validation =
            ArchitectureValidator::new(catalog).validate(&next_doc, ValidatorOptions::default());
        if validation.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report: validation });
        }

        next_doc.document_revision = current.document_revision.saturating_add(1);
        let next_doc = canonicalize_document(&next_doc);
        let rendered = LayoutService::new(catalog).render_architecture_cancellable(
            &next_doc,
            &RenderArchitectureRequest {
                page_id: Some(target_page_id.clone()),
                ..Default::default()
            },
            cancel,
        )?;
        let topology_fingerprint = fingerprint_topology(&next_doc)?;
        let full_fingerprint = fingerprint_full(&next_doc)?;

        let summary_text = if extracted.is_cross_page {
            format!(
                "Paste {} element(s) to page '{}'",
                outcome.duplicated_ids.len(),
                next_doc.pages[target_page_idx].name
            )
        } else {
            format!("Duplicate {} element(s)", outcome.duplicated_ids.len())
        };
        let parent_ver = self.lifecycle.latest_version_id(&next_doc.meta.id);
        let (summary, version) =
            self.lifecycle
                .commit_document_atomic_with_audit(AtomicCommitSpec {
                    expected_revision: Some(req.expected_document_revision),
                    document: &next_doc,
                    actor,
                    summary: &summary_text,
                    parent_version_id: parent_ver,
                    audit_action: "duplicate_elements",
                    audit_details: serde_json::json!({
                        "request_id": req.request_id,
                        "source_page_id": req.source_page_id,
                        "target_page_id": target_page_id,
                        "duplicated_ids": outcome.duplicated_ids,
                        "duplicated_edge_ids": outcome.duplicated_edge_ids,
                        "fidelity_warnings_count": outcome.fidelity_warnings.len(),
                        "document_revision": next_doc.document_revision,
                        "topology_fingerprint": topology_fingerprint
                    }),
                    run_cas: None,
                    now_epoch_secs,
                })?;

        Ok(DuplicateElementsResult {
            document: next_doc,
            summary,
            version,
            validation,
            topology_fingerprint,
            full_fingerprint,
            layouts: rendered.layouts,
            duplicated_ids: outcome.duplicated_ids,
            duplicated_edge_ids: outcome.duplicated_edge_ids,
            id_map: outcome.id_map,
            fidelity_warnings: outcome.fidelity_warnings,
        })
    }
}

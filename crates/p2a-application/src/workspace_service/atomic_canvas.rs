//! Atomic single-revision canvas commands (`add_element_atomic`, `auto_layout_atomic`) (`P0-8`).
//!
//! Eliminates non-atomic multi-RPC mutations and implicit full-diagram pinning on the frontend:
//! every add-element or auto-layout command validates via `p2a-validator`, lays out via
//! `p2a-layout`, and commits ONE revision + ONE version snapshot in a single atomic transaction.

use p2a_catalog::CatalogRegistry;
use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions, LayoutResult};
use p2a_ports::{
    ApprovalActor, CancellationCheck, DocumentSummary, DocumentVersionSummary, PortError,
};
use p2a_schema::layout::Point2D;
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, ArchitectureDocument,
    ValidationReport,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};

use super::auto_layout::adopt_visual_containment_on_page;
use super::container_builder::add_container_element;
use super::element_builder::{add_node_element, validate_pin_position};
use super::{AtomicCommitSpec, WorkspaceDocumentService};
use crate::render_export_service::{LayoutService, RenderArchitectureRequest};
use crate::ApplicationError;

/// Discriminator for `add_element_atomic`: adds either a service/resource node or an AWS container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AddElementType {
    Node,
    Container,
}

/// Optional quick-connect source node and edge label when branching a new node from an existing one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickConnectFrom {
    pub source_node_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_label: Option<String>,
}

/// Request DTO for `add_element_atomic` (`POST /api/v1/documents/{id}/commands/add-element`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AddElementRequest {
    pub expected_document_revision: u64,
    #[serde(default)]
    pub page_id: Option<String>,
    pub element_type: AddElementType,
    #[serde(default)]
    pub catalog_entry_id: Option<String>,
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub container_kind: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub preferred_parent_id: Option<String>,
    #[serde(default)]
    pub quick_connect_from: Option<QuickConnectFrom>,
    #[serde(default)]
    pub pin_position: Option<Point2D>,
    #[serde(default)]
    pub request_id: Option<String>,
}

/// Result DTO of `add_element_atomic`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddElementResult {
    pub document: ArchitectureDocument,
    pub summary: DocumentSummary,
    pub version: DocumentVersionSummary,
    pub validation: ValidationReport,
    pub topology_fingerprint: String,
    pub full_fingerprint: String,
    pub layouts: Vec<LayoutResult>,
    pub added_id: String,
    pub added_type: AddElementType,
    pub added_edge_id: Option<String>,
}

fn default_true() -> bool {
    true
}

/// Request DTO for `auto_layout_atomic` (`POST /api/v1/documents/{id}/commands/auto-layout`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoLayoutRequest {
    pub expected_document_revision: u64,
    #[serde(default)]
    pub page_id: Option<String>,
    #[serde(default = "default_true")]
    pub adopt_visual_containment: bool,
    #[serde(default)]
    pub request_id: Option<String>,
}

/// Result DTO of `auto_layout_atomic`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoLayoutResult {
    pub document: ArchitectureDocument,
    pub summary: DocumentSummary,
    pub version: DocumentVersionSummary,
    pub validation: ValidationReport,
    pub topology_fingerprint: String,
    pub full_fingerprint: String,
    pub layouts: Vec<LayoutResult>,
    pub adopted_count: usize,
}

impl<'a> WorkspaceDocumentService<'a> {
    /// Atomically adds a catalog service/resource node (with optional quick-connect edge) OR an
    /// AWS container (validated strictly via `p2a-validator::resolve_valid_container_parent`),
    /// optionally pins ONLY the newly added element, and commits in ONE atomic transaction.
    pub fn add_element_atomic(
        &self,
        document_id: &str,
        req: &AddElementRequest,
        catalog: &CatalogRegistry,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<AddElementResult, ApplicationError> {
        let _lease = self.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let (current, page_idx, page_id) = self.load_for_cas(
            document_id,
            req.expected_document_revision,
            req.page_id.as_deref(),
        )?;
        validate_pin_position(req.pin_position)?;

        let mut next_doc = current.clone();
        let outcome = match req.element_type {
            AddElementType::Node => add_node_element(&mut next_doc, page_idx, req, catalog)?,
            AddElementType::Container => {
                add_container_element(&mut next_doc, page_idx, req, catalog)?
            }
        };

        next_doc.document_revision = current.document_revision.saturating_add(1);
        let next_doc = canonicalize_document(&next_doc);
        let rendered = LayoutService::new(catalog).render_architecture_cancellable(
            &next_doc,
            &RenderArchitectureRequest {
                page_id: Some(page_id.clone()),
                ..Default::default()
            },
            cancel,
        )?;
        let topology_fingerprint = fingerprint_topology(&next_doc)?;
        let full_fingerprint = fingerprint_full(&next_doc)?;
        let parent_ver = self.latest_version_id(&next_doc.meta.id);
        let (summary, version) = self.commit_document_atomic_with_audit(AtomicCommitSpec {
            expected_revision: Some(req.expected_document_revision),
            document: &next_doc,
            actor,
            summary: &outcome.summary_text,
            parent_version_id: parent_ver,
            audit_action: "add_element",
            audit_details: serde_json::json!({
                "request_id": req.request_id,
                "page_id": page_id,
                "added_id": outcome.added_id,
                "added_type": req.element_type,
                "added_edge_id": outcome.added_edge_id,
                "pinned": req.pin_position.is_some(),
                "document_revision": next_doc.document_revision,
                "topology_fingerprint": topology_fingerprint
            }),
            run_cas: None,
            now_epoch_secs,
        })?;

        Ok(AddElementResult {
            document: next_doc,
            summary,
            version,
            validation: outcome.validation,
            topology_fingerprint,
            full_fingerprint,
            layouts: rendered.layouts,
            added_id: outcome.added_id,
            added_type: req.element_type,
            added_edge_id: outcome.added_edge_id,
        })
    }

    /// Computes current rendered geometry, adopts visually contained containers & nodes into their
    /// innermost AWS-scope-valid enclosing container, clears `layout_overrides` on the target page,
    /// validates, lays out cleanly, and commits in ONE atomic transaction (+1 revision/version).
    pub fn auto_layout_atomic(
        &self,
        document_id: &str,
        req: &AutoLayoutRequest,
        catalog: &CatalogRegistry,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<AutoLayoutResult, ApplicationError> {
        let _lease = self.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let (current, page_idx, page_id) = self.load_for_cas(
            document_id,
            req.expected_document_revision,
            req.page_id.as_deref(),
        )?;

        let current_layout = layout_page(
            &current,
            &page_id,
            &LayoutOptions::default(),
            &ApproxTextMeasurer,
            &|| cancel.is_cancelled(),
        )?;

        let mut next_doc = current.clone();
        let adopted_count = if req.adopt_visual_containment {
            adopt_visual_containment_on_page(&mut next_doc, page_idx, &current_layout, catalog)
        } else {
            0
        };

        let overrides = &mut next_doc.pages[page_idx].layout_overrides;
        overrides.containers.clear();
        overrides.nodes.clear();
        overrides.edges.clear();
        overrides.annotations.clear();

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
                page_id: Some(page_id.clone()),
                ..Default::default()
            },
            cancel,
        )?;
        let topology_fingerprint = fingerprint_topology(&next_doc)?;
        let full_fingerprint = fingerprint_full(&next_doc)?;
        let summary_text = if adopted_count > 0 {
            format!("Auto-layout diagram (adopted {adopted_count} element(s))")
        } else {
            "Auto-layout diagram via Rust engine".to_string()
        };
        let parent_ver = self.latest_version_id(&next_doc.meta.id);
        let (summary, version) = self.commit_document_atomic_with_audit(AtomicCommitSpec {
            expected_revision: Some(req.expected_document_revision),
            document: &next_doc,
            actor,
            summary: &summary_text,
            parent_version_id: parent_ver,
            audit_action: "auto_layout",
            audit_details: serde_json::json!({
                "request_id": req.request_id,
                "page_id": page_id,
                "adopted_count": adopted_count,
                "document_revision": next_doc.document_revision,
                "topology_fingerprint": topology_fingerprint
            }),
            run_cas: None,
            now_epoch_secs,
        })?;

        Ok(AutoLayoutResult {
            document: next_doc,
            summary,
            version,
            validation,
            topology_fingerprint,
            full_fingerprint,
            layouts: rendered.layouts,
            adopted_count,
        })
    }

    pub(super) fn load_for_cas(
        &self,
        document_id: &str,
        expected_revision: u64,
        requested_page_id: Option<&str>,
    ) -> Result<(ArchitectureDocument, usize, String), ApplicationError> {
        let Some(current) = self
            .docs
            .get_document(document_id)
            .map_err(ApplicationError::Port)?
        else {
            return Err(ApplicationError::Port(PortError::not_found(format!(
                "document '{document_id}' not found"
            ))));
        };
        let current_topo_fp = fingerprint_topology(&current)?;
        if current.document_revision != expected_revision {
            return Err(ApplicationError::EditGateConflict {
                expected_revision,
                actual_revision: current.document_revision,
                expected_fingerprint: current_topo_fp.clone(),
                actual_fingerprint: current_topo_fp,
            });
        }
        let page_idx = match requested_page_id {
            Some(pid) => current
                .pages
                .iter()
                .position(|p| p.id == pid)
                .ok_or_else(|| ApplicationError::PageNotFound {
                    page_id: pid.to_string(),
                })?,
            None => {
                if current.pages.is_empty() {
                    return Err(ApplicationError::PageNotFound {
                        page_id: "<first>".to_string(),
                    });
                }
                0
            }
        };
        let page_id = current.pages[page_idx].id.clone();
        Ok((current, page_idx, page_id))
    }
}

//! Atomic single-revision canvas commands (`add_element_atomic`, `auto_layout_atomic`) (`P0-8`).
//!
//! Eliminates non-atomic multi-RPC mutations and implicit full-diagram pinning on the frontend:
//! every add-element or auto-layout command validates via `p2a-validator`, lays out via
//! `p2a-layout`, and commits ONE revision + ONE version snapshot in a single atomic transaction.

use p2a_catalog::CatalogRegistry;
use p2a_layout::{layout_page, ApproxTextMeasurer, LayoutOptions};
use p2a_ports::{ApprovalActor, CancellationCheck};
use p2a_schema::{canonicalize_document, fingerprint_full, fingerprint_topology};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use super::super::{AtomicCommitSpec, CanvasEditService};
use super::auto_layout::adopt_visual_containment_on_page;
use super::container_builder::add_container_element;
use super::element_builder::{add_node_element, validate_pin_position};
pub use super::element_types::{
    AddElementRequest, AddElementResult, AddElementType, AutoLayoutRequest, AutoLayoutResult,
    QuickConnectFrom,
};
use crate::render_export::{LayoutService, RenderArchitectureRequest};
use crate::ApplicationError;

impl<'a> CanvasEditService<'a> {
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
        let _lease = self
            .lifecycle
            .acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let (current, page_idx, page_id) = self.lifecycle.load_for_cas(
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
        let parent_ver = self.lifecycle.latest_version_id(&next_doc.meta.id);
        let (summary, version) =
            self.lifecycle
                .commit_document_atomic_with_audit(AtomicCommitSpec {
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
        let _lease = self
            .lifecycle
            .acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let (current, page_idx, page_id) = self.lifecycle.load_for_cas(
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
        let parent_ver = self.lifecycle.latest_version_id(&next_doc.meta.id);
        let (summary, version) =
            self.lifecycle
                .commit_document_atomic_with_audit(AtomicCommitSpec {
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
}

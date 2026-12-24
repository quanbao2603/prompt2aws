//! Atomic `MoveNodeParent` + optional single-node `PinNode` command (`WL-5` / 5A).
//!
//! Validates target container existence, cycle freedom, and AWS scope via
//! `ArchitectureValidator`, runs `layout_page`, and commits in ONE atomic transaction.

use std::collections::BTreeSet;

use p2a_catalog::CatalogRegistry;
use p2a_layout::LayoutResult;
use p2a_ports::{ApprovalActor, CancellationCheck, DocumentSummary, DocumentVersionSummary};
use p2a_schema::layout::Point2D;
use p2a_schema::{
    canonicalize_document, fingerprint_full, fingerprint_topology, ArchitectureDocument,
    ArchitecturePage, ValidationReport,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};
use serde::{Deserialize, Serialize};

use super::super::{AtomicCommitSpec, CanvasEditService};
use super::element_builder::validate_pin_position;
use crate::render_export::{LayoutService, RenderArchitectureRequest};
use crate::ApplicationError;

/// Request DTO for `move_node_parent_atomic` (`POST /api/v1/documents/{id}/commands/move-node-parent`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoveNodeParentRequest {
    pub expected_document_revision: u64,
    pub page_id: String,
    pub node_id: String,
    #[serde(default)]
    pub new_parent_id: Option<String>,
    #[serde(default)]
    pub pin_position: Option<Point2D>,
    #[serde(default)]
    pub request_id: Option<String>,
}

/// Result DTO of `move_node_parent_atomic`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MoveNodeParentResult {
    pub document: ArchitectureDocument,
    pub summary: DocumentSummary,
    pub version: DocumentVersionSummary,
    pub validation: ValidationReport,
    pub topology_fingerprint: String,
    pub full_fingerprint: String,
    pub layouts: Vec<LayoutResult>,
    pub node_id: String,
    pub new_parent_id: Option<String>,
}

impl<'a> CanvasEditService<'a> {
    /// Atomically reparents `req.node_id` on `req.page_id` into `req.new_parent_id` (or `None`
    /// for page root), optionally pins ONLY `req.node_id`, validates AWS scope + cycle rules,
    /// computes fresh Rust layout, and commits in ONE atomic revision/version/audit transaction.
    pub fn move_node_parent_atomic(
        &self,
        document_id: &str,
        req: &MoveNodeParentRequest,
        catalog: &CatalogRegistry,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<MoveNodeParentResult, ApplicationError> {
        let _lease = self
            .lifecycle
            .acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let (current, page_idx, page_id) = self.lifecycle.load_for_cas(
            document_id,
            req.expected_document_revision,
            Some(&req.page_id),
        )?;
        validate_pin_position(req.pin_position)?;

        let mut next_doc = current.clone();
        let target_parent = req
            .new_parent_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        validate_target_parent_on_page(
            &next_doc.pages[page_idx],
            &req.node_id,
            target_parent.as_deref(),
        )?;

        {
            let page = &mut next_doc.pages[page_idx];
            let Some(node) = page.topology.nodes.iter_mut().find(|n| n.id == req.node_id) else {
                return Err(ApplicationError::NotFound {
                    code: "APP_NODE_NOT_FOUND",
                    message: format!("node '{}' not found on page '{page_id}'", req.node_id),
                });
            };
            node.parent = target_parent.clone();

            if let Some(pos) = req.pin_position {
                let mut entry = page
                    .layout_overrides
                    .nodes
                    .get(&req.node_id)
                    .cloned()
                    .unwrap_or_default();
                entry.x = Some(pos.x);
                entry.y = Some(pos.y);
                entry.pinned = true;
                page.layout_overrides
                    .nodes
                    .insert(req.node_id.clone(), entry);
            }
        }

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
        let summary_text = match target_parent.as_deref() {
            Some(pid) => format!("Move node '{}' into '{pid}'", req.node_id),
            None => format!("Move node '{}' to page root", req.node_id),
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
                    audit_action: "move_node_parent",
                    audit_details: serde_json::json!({
                        "request_id": req.request_id,
                        "page_id": page_id,
                        "node_id": req.node_id,
                        "new_parent_id": target_parent,
                        "pinned": req.pin_position.is_some(),
                        "document_revision": next_doc.document_revision,
                        "topology_fingerprint": topology_fingerprint
                    }),
                    run_cas: None,
                    now_epoch_secs,
                })?;

        Ok(MoveNodeParentResult {
            document: next_doc,
            summary,
            version,
            validation,
            topology_fingerprint,
            full_fingerprint,
            layouts: rendered.layouts,
            node_id: req.node_id.clone(),
            new_parent_id: target_parent,
        })
    }
}

fn validate_target_parent_on_page(
    page: &ArchitecturePage,
    node_id: &str,
    target_parent: Option<&str>,
) -> Result<(), ApplicationError> {
    if !page.topology.nodes.iter().any(|n| n.id == node_id) {
        return Err(ApplicationError::NotFound {
            code: "APP_NODE_NOT_FOUND",
            message: format!("node '{node_id}' not found on page '{}'", page.id),
        });
    }
    let Some(pid) = target_parent else {
        return Ok(());
    };
    if pid == node_id {
        return Err(ApplicationError::InvalidInput {
            code: "APP_PARENT_CYCLE",
            message: format!("node '{node_id}' cannot be its own parent"),
        });
    }
    if !page.topology.containers.iter().any(|c| c.id == pid) {
        return Err(ApplicationError::InvalidInput {
            code: "APP_PARENT_NOT_FOUND",
            message: format!(
                "target parent container '{pid}' not found on page '{}'",
                page.id
            ),
        });
    }
    // Walk container ancestor chain to ensure the target hierarchy has no cycle.
    let mut visited = BTreeSet::new();
    let mut cur = Some(pid);
    while let Some(cid) = cur {
        if !visited.insert(cid) {
            return Err(ApplicationError::InvalidInput {
                code: "APP_PARENT_CYCLE",
                message: format!("container parent cycle detected at '{cid}'"),
            });
        }
        cur = page
            .topology
            .containers
            .iter()
            .find(|c| c.id == cid)
            .and_then(|c| c.parent.as_deref());
    }
    Ok(())
}

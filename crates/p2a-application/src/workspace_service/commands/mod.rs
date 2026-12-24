//! Layout & semantic topology canvas mutation commands (`CanvasEditService`, `S2-3`).

mod atomic_canvas;
mod atomic_ops;
mod auto_layout;
mod container_builder;
mod element_builder;
pub(crate) mod element_types;
mod move_parent;
mod patch_ops;

pub use atomic_canvas::{
    AddElementRequest, AddElementResult, AddElementType, AutoLayoutRequest, AutoLayoutResult,
    QuickConnectFrom,
};
pub use move_parent::{MoveNodeParentRequest, MoveNodeParentResult};

use p2a_ports::{ApprovalActor, PortError};
use p2a_schema::{
    apply_layout_patch, canonicalize_document, fingerprint_full, fingerprint_topology, LayoutPatch,
    PatchApplyOutcome,
};

use super::{ApplyLayoutCommandResult, DocumentLifecycleService};
use crate::ApplicationError;

/// Narrow single-responsibility application service owning manual canvas edits, atomic
/// additions/reparenting/duplication, auto-layout, and topology/layout commands (`S2-3`).
#[derive(Clone)]
pub struct CanvasEditService<'a> {
    pub(super) lifecycle: DocumentLifecycleService<'a>,
}

impl std::fmt::Debug for CanvasEditService<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CanvasEditService").finish()
    }
}

impl<'a> CanvasEditService<'a> {
    pub fn new(lifecycle: DocumentLifecycleService<'a>) -> Self {
        Self { lifecycle }
    }

    /// Applies a `LayoutPatch` to a stored document using optimistic concurrency.
    /// Guarantees `topology_fingerprint` never changes (`AGENTS.md` §5.2).
    pub fn apply_layout_command(
        &self,
        document_id: &str,
        expected_revision: u64,
        patch: &LayoutPatch,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<ApplyLayoutCommandResult, ApplicationError> {
        let _lease = self
            .lifecycle
            .acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let Some(current) = self
            .lifecycle
            .doc_reads
            .get_document(document_id)
            .map_err(ApplicationError::Port)?
        else {
            return Err(ApplicationError::Port(PortError::not_found(format!(
                "document '{document_id}' not found"
            ))));
        };

        let before_topo_fp = fingerprint_topology(&current)?;
        if current.document_revision != expected_revision {
            return Err(ApplicationError::EditGateConflict {
                expected_revision,
                actual_revision: current.document_revision,
                expected_fingerprint: before_topo_fp.clone(),
                actual_fingerprint: before_topo_fp,
            });
        }

        let mut next_doc = match apply_layout_patch(&current, patch) {
            Ok(PatchApplyOutcome::Applied { document, .. }) => *document,
            Ok(PatchApplyOutcome::Conflict { conflict }) => {
                let actual_full = fingerprint_full(&current).unwrap_or_default();
                return Err(ApplicationError::EditGateConflict {
                    expected_revision,
                    actual_revision: current.document_revision,
                    expected_fingerprint: patch.base_full_fingerprint.clone(),
                    actual_fingerprint: format!("{actual_full} ({})", conflict.message),
                });
            }
            Err(err) => {
                return Err(ApplicationError::Schema(err));
            }
        };

        // Invariant check: layout command MUST NOT mutate topology_fingerprint.
        let after_topo_fp = fingerprint_topology(&next_doc)?;
        if after_topo_fp != before_topo_fp {
            return Err(ApplicationError::ApprovalRejected {
                reason: "layout command unexpectedly altered topology_fingerprint".to_string(),
            });
        }

        next_doc.document_revision = current.document_revision.saturating_add(1);
        let next_doc = canonicalize_document(&next_doc);
        let (summary, version) = self.lifecycle.commit_validated_document_internal(
            crate::workspace_service::ValidatedDocumentCommitRequest {
                expected_revision: Some(expected_revision),
                doc: &next_doc,
                actor,
                summary: "Layout override update",
                audit_action: "save_document",
                audit_details: None,
                now_epoch_secs,
            },
        )?;
        Ok(ApplyLayoutCommandResult {
            document: next_doc,
            summary,
            version,
        })
    }
}

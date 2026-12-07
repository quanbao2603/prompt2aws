//! Validated create/replace document import use case for `WorkspaceDocumentService` (`CLI-2` / `MCP-1`).

use p2a_ports::{ApprovalActor, DocumentSummary, DocumentVersionSummary, PortError};
use p2a_schema::{
    canonicalize_document, fingerprint_topology, ArchitectureDocument, ValidationReport,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use super::{AtomicCommitSpec, WorkspaceDocumentService};
use crate::catalog_service::CatalogService;
use crate::ApplicationError;

impl<'a> WorkspaceDocumentService<'a> {
    /// Validates `doc` against `catalog`, enforces human-only overwrite policy and CAS revision
    /// rules (never trusting `doc.document_revision` from external YAML/JSON and never renaming
    /// `doc.meta.id` on collision), and commits atomically with version snapshot + audit.
    pub fn import_or_replace_document(
        &self,
        catalog: &CatalogService,
        mut doc: ArchitectureDocument,
        expected_revision: Option<u64>,
        actor: &ApprovalActor,
        summary: &str,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary, ValidationReport), ApplicationError> {
        if expected_revision.is_some()
            && matches!(
                actor,
                ApprovalActor::McpAgent { .. } | ApprovalActor::AiAssistant
            )
        {
            return Err(ApplicationError::ApprovalRejected {
                reason: "agent actors cannot overwrite an existing document without human approval"
                    .to_string(),
            });
        }

        let snap = catalog.snapshot();
        let pre_canonical = canonicalize_document(&doc);
        let validation =
            ArchitectureValidator::new(&snap).validate(&pre_canonical, ValidatorOptions::default());
        if validation.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report: validation });
        }

        let doc_id = pre_canonical.meta.id.clone();
        match expected_revision {
            None => {
                doc.document_revision = 0;
            }
            Some(exp_rev) => {
                let Some(existing) = self
                    .docs
                    .get_document(&doc_id)
                    .map_err(ApplicationError::Port)?
                else {
                    return Err(ApplicationError::Port(PortError::not_found(format!(
                        "document '{doc_id}' not found"
                    ))));
                };
                if existing.document_revision != exp_rev {
                    let actual_fp = fingerprint_topology(&existing).unwrap_or_default();
                    let expected_fp = fingerprint_topology(&pre_canonical).unwrap_or_default();
                    return Err(ApplicationError::EditGateConflict {
                        expected_revision: exp_rev,
                        actual_revision: existing.document_revision,
                        expected_fingerprint: expected_fp,
                        actual_fingerprint: actual_fp,
                    });
                }
                doc.document_revision = exp_rev.saturating_add(1);
            }
        }

        let canonical = canonicalize_document(&doc);
        let topo_fp = fingerprint_topology(&canonical)?;
        let parent_ver = self.latest_version_id(&canonical.meta.id);
        let summary_text = if summary.trim().is_empty() {
            if expected_revision.is_some() {
                "Replaced architecture document from import"
            } else {
                "Imported new architecture document"
            }
        } else {
            summary.trim()
        };

        let (doc_summary, version) = self.commit_document_atomic_with_audit(AtomicCommitSpec {
            expected_revision,
            document: &canonical,
            actor,
            summary: summary_text,
            parent_version_id: parent_ver,
            audit_action: "import_replace_document",
            audit_details: serde_json::json!({
                "document_revision": canonical.document_revision,
                "topology_fingerprint": topo_fp,
                "replaced_existing": expected_revision.is_some(),
                "summary": summary_text
            }),
            run_cas: None,
            now_epoch_secs,
        })?;
        Ok((doc_summary, version, validation))
    }
}

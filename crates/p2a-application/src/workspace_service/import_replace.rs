//! Validated create/replace document import use case for [`DocumentLifecycleService`] (`CLI-2` / `MCP-1`).

use p2a_ports::{ApprovalActor, DocumentSummary, DocumentVersionSummary, PortError};
use p2a_schema::{
    canonicalize_document, check_document_limits, fingerprint_topology, DocumentLimits,
    ValidationReport,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use super::destructive_diff::compute_destructive_diff;
use super::save_replace::DestructiveSavePolicyRequest;
use super::{AtomicCommitSpec, DocumentLifecycleService, ImportOrReplaceDocumentRequest};
use crate::ApplicationError;

impl<'a> DocumentLifecycleService<'a> {
    /// Validates `doc` against `catalog` and `DocumentLimits`, enforces human-only overwrite
    /// policy, CAS revision rules, and destructive `ApprovalToken` + `PolicyPort` enforcement
    /// when replacing an existing document destructively.
    pub fn import_or_replace_document(
        &self,
        req: ImportOrReplaceDocumentRequest<'_>,
    ) -> Result<(DocumentSummary, DocumentVersionSummary, ValidationReport), ApplicationError> {
        let ImportOrReplaceDocumentRequest {
            catalog,
            mut doc,
            expected_revision,
            actor,
            summary,
            approval_token,
            verifier,
            now_epoch_secs,
        } = req;
        let _lease = self.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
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
        check_document_limits(&pre_canonical, DocumentLimits::default())?;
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
                    .doc_reads
                    .get_document(&doc_id)
                    .map_err(ApplicationError::Port)?
                else {
                    return Err(ApplicationError::Port(PortError::not_found(format!(
                        "document '{doc_id}' not found"
                    ))));
                };
                let cur_canonical = canonicalize_document(&existing);
                let actual_fp = fingerprint_topology(&cur_canonical).unwrap_or_default();
                if cur_canonical.document_revision != exp_rev {
                    let expected_fp = fingerprint_topology(&pre_canonical).unwrap_or_default();
                    return Err(ApplicationError::EditGateConflict {
                        expected_revision: exp_rev,
                        actual_revision: cur_canonical.document_revision,
                        expected_fingerprint: expected_fp,
                        actual_fingerprint: actual_fp,
                    });
                }
                let (diff, actions) = compute_destructive_diff(&cur_canonical, &pre_canonical);
                if diff.is_destructive {
                    self.enforce_destructive_save_policy(DestructiveSavePolicyRequest {
                        document_id: &doc_id,
                        expected_revision: exp_rev,
                        current_topo_fp: &actual_fp,
                        actions: &actions,
                        diff: &diff,
                        actor,
                        approval_token,
                        verifier,
                        now_epoch_secs,
                    })?;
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

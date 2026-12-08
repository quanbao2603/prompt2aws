//! Whole-document save validation, `DocumentLimits`, CAS, semantic destructive diff, and
//! replace preview/commit workflow for `WorkspaceDocumentService` (`F-R17-01`).

use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalDecision, ApprovalToken, ApprovalTokenVerifierPort,
    DocumentSummary, DocumentVersionSummary, PortError, ProposedAction,
};
use p2a_schema::{
    canonicalize_document, check_document_limits, fingerprint_topology, ArchitectureDocument,
    DocumentLimits,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use super::destructive_diff::{
    compute_destructive_diff, new_doc_diff_summary, replace_document_proposal_id,
    DestructiveDiffSummary, ReplaceDocumentPreview,
};
use super::{AtomicCommitSpec, WorkspaceDocumentService};
use crate::ApplicationError;

impl<'a> WorkspaceDocumentService<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn save_document_validated(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        catalog: &CatalogRegistry,
        actor: &ApprovalActor,
        summary: &str,
        approval_token: Option<&ApprovalToken>,
        verifier: &dyn ApprovalTokenVerifierPort,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        let _lease = self.acquire_write_lease(&actor.audit_label(), now_epoch_secs)?;
        let canonical = canonicalize_document(doc);
        check_document_limits(&canonical, DocumentLimits::default())?;
        let validation =
            ArchitectureValidator::new(catalog).validate(&canonical, ValidatorOptions::default());
        if validation.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report: validation });
        }

        let existing = self
            .docs
            .get_document(&canonical.meta.id)
            .map_err(ApplicationError::Port)?;
        let topo_fp = fingerprint_topology(&canonical)?;

        let mut token_nonce: Option<String> = None;
        let mut is_destructive = false;
        match (expected_revision, existing.as_ref()) {
            (None, Some(cur)) => {
                return Err(ApplicationError::Port(PortError::conflict(format!(
                    "document '{}' already exists at revision {}",
                    canonical.meta.id, cur.document_revision
                ))));
            }
            (Some(exp), None) => {
                return Err(ApplicationError::Port(PortError::not_found(format!(
                    "document '{}' not found (expected revision {exp})",
                    canonical.meta.id
                ))));
            }
            (Some(exp), Some(cur)) => {
                let cur_canonical = canonicalize_document(cur);
                let cur_fp = fingerprint_topology(&cur_canonical)?;
                if cur_canonical.document_revision != exp
                    || canonical.document_revision != exp.saturating_add(1)
                {
                    return Err(ApplicationError::EditGateConflict {
                        expected_revision: exp,
                        actual_revision: cur_canonical.document_revision,
                        expected_fingerprint: topo_fp,
                        actual_fingerprint: cur_fp,
                    });
                }
                let (diff, actions) = compute_destructive_diff(&cur_canonical, &canonical);
                if diff.is_destructive {
                    is_destructive = true;
                    token_nonce = self.enforce_destructive_save_policy(
                        &canonical.meta.id,
                        exp,
                        &cur_fp,
                        &actions,
                        &diff,
                        actor,
                        approval_token,
                        verifier,
                        now_epoch_secs,
                    )?;
                }
            }
            (None, None) => {}
        }

        let mut details = serde_json::json!({
            "document_revision": canonical.document_revision,
            "topology_fingerprint": topo_fp,
            "summary": summary,
            "destructive_replace": is_destructive,
        });
        if let Some(nonce) = token_nonce {
            if let Some(obj) = details.as_object_mut() {
                obj.insert("token_nonce".to_string(), serde_json::json!(nonce));
            }
        }
        self.commit_validated_document_internal(
            expected_revision,
            &canonical,
            actor,
            summary,
            if is_destructive {
                "replace_document"
            } else {
                "save_document"
            },
            Some(details),
            now_epoch_secs,
        )
    }

    /// Non-mutating preview of a whole-document save/replacement (`F-R17-01`).
    ///
    /// Runs `check_document_limits`, `ArchitectureValidator`, CAS revision check, and semantic
    /// destructive diff, optionally minting a one-time HMAC `ApprovalToken` challenge for human actors.
    #[allow(clippy::too_many_arguments)]
    pub fn preview_replace_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        catalog: &CatalogRegistry,
        actor: &ApprovalActor,
        nonce: Option<String>,
        verifier: &dyn ApprovalTokenVerifierPort,
        now_epoch_secs: u64,
    ) -> Result<ReplaceDocumentPreview, ApplicationError> {
        let canonical = canonicalize_document(doc);
        check_document_limits(&canonical, DocumentLimits::default())?;
        let validation =
            ArchitectureValidator::new(catalog).validate(&canonical, ValidatorOptions::default());
        if validation.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report: validation });
        }

        let existing = self
            .docs
            .get_document(&canonical.meta.id)
            .map_err(ApplicationError::Port)?;
        let proposed_fp = fingerprint_topology(&canonical)?;

        match (expected_revision, existing.as_ref()) {
            (None, Some(cur)) => Err(ApplicationError::Port(PortError::conflict(format!(
                "document '{}' already exists at revision {}",
                canonical.meta.id, cur.document_revision
            )))),
            (Some(exp), None) => Err(ApplicationError::Port(PortError::not_found(format!(
                "document '{}' not found (expected revision {exp})",
                canonical.meta.id
            )))),
            (Some(exp), Some(cur)) => {
                let cur_canonical = canonicalize_document(cur);
                let cur_fp = fingerprint_topology(&cur_canonical)?;
                if cur_canonical.document_revision != exp {
                    return Err(ApplicationError::EditGateConflict {
                        expected_revision: exp,
                        actual_revision: cur_canonical.document_revision,
                        expected_fingerprint: proposed_fp,
                        actual_fingerprint: cur_fp,
                    });
                }
                let (diff, actions) = compute_destructive_diff(&cur_canonical, &canonical);
                let mut requires_approval = false;
                let mut approval_denied_reason = None;
                let mut proposal_id = None;
                let mut approval_token = None;

                if diff.is_destructive {
                    for action in &actions {
                        match self.policy.evaluate_approval(actor, action) {
                            ApprovalDecision::Denied { reason } => {
                                requires_approval = true;
                                approval_denied_reason = Some(reason);
                                break;
                            }
                            ApprovalDecision::RequiresApproval { .. } => {
                                requires_approval = true;
                            }
                            ApprovalDecision::Allowed => {}
                        }
                    }
                    if requires_approval && approval_denied_reason.is_none() {
                        let pid = replace_document_proposal_id(&canonical.meta.id, exp);
                        if let Some(n) = nonce {
                            if !matches!(
                                actor,
                                ApprovalActor::McpAgent { .. } | ApprovalActor::AiAssistant
                            ) {
                                approval_token = Some(Self::issue_signed_action_token(
                                    &pid,
                                    ApprovalAction::ImportOverwrite,
                                    actor.clone(),
                                    &canonical.meta.id,
                                    exp,
                                    &cur_fp,
                                    now_epoch_secs,
                                    300,
                                    n,
                                    verifier,
                                )?);
                            }
                        }
                        proposal_id = Some(pid);
                    }
                }

                Ok(ReplaceDocumentPreview {
                    document_id: canonical.meta.id,
                    expected_revision: Some(exp),
                    existing_revision: Some(cur_canonical.document_revision),
                    current_topology_fingerprint: Some(cur_fp),
                    proposed_topology_fingerprint: proposed_fp,
                    diff,
                    validation,
                    requires_approval,
                    approval_denied_reason,
                    proposal_id,
                    approval_token,
                })
            }
            (None, None) => Ok(ReplaceDocumentPreview {
                document_id: canonical.meta.id.clone(),
                expected_revision: None,
                existing_revision: None,
                current_topology_fingerprint: None,
                proposed_topology_fingerprint: proposed_fp,
                diff: new_doc_diff_summary(&canonical),
                validation,
                requires_approval: false,
                approval_denied_reason: None,
                proposal_id: None,
                approval_token: None,
            }),
        }
    }

    /// Commits a whole-document replacement after running limits, validation, CAS, and destructive
    /// `PolicyPort` + `ApprovalTokenVerifierPort` enforcement.
    #[allow(clippy::too_many_arguments)]
    pub fn commit_replace_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        catalog: &CatalogRegistry,
        actor: &ApprovalActor,
        summary: &str,
        approval_token: Option<&ApprovalToken>,
        verifier: &dyn ApprovalTokenVerifierPort,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        self.save_document_validated(
            expected_revision,
            doc,
            catalog,
            actor,
            summary,
            approval_token,
            verifier,
            now_epoch_secs,
        )
    }

    /// Internal commit helper for pre-validated / layout-only / discovery / sample use cases
    /// that already enforce their own domain validation and approval policies.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn commit_validated_document_internal(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        actor: &ApprovalActor,
        summary: &str,
        audit_action: &str,
        audit_details: Option<serde_json::Value>,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        let canonical = canonicalize_document(doc);
        check_document_limits(&canonical, DocumentLimits::default())?;
        let parent_ver = self.latest_version_id(&canonical.meta.id);
        let topo_fp = fingerprint_topology(&canonical)?;
        let details = audit_details.unwrap_or_else(|| {
            serde_json::json!({
                "document_revision": canonical.document_revision,
                "topology_fingerprint": topo_fp,
                "summary": summary
            })
        });
        self.commit_document_atomic_with_audit(AtomicCommitSpec {
            expected_revision,
            document: &canonical,
            actor,
            summary,
            parent_version_id: parent_ver,
            audit_action,
            audit_details: details,
            run_cas: None,
            now_epoch_secs,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn enforce_destructive_save_policy(
        &self,
        document_id: &str,
        expected_revision: u64,
        current_topo_fp: &str,
        actions: &[ProposedAction],
        diff: &DestructiveDiffSummary,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        verifier: &dyn ApprovalTokenVerifierPort,
        now_epoch_secs: u64,
    ) -> Result<Option<String>, ApplicationError> {
        let proposal_id = replace_document_proposal_id(document_id, expected_revision);
        let mut requires_approval = false;
        let mut summaries = Vec::new();
        for proposed in actions {
            match self.policy.evaluate_approval(actor, proposed) {
                ApprovalDecision::Denied { reason } => {
                    self.record_audit(
                        Some(document_id),
                        actor,
                        "replace_document",
                        "denied",
                        serde_json::json!({
                            "expected_revision": expected_revision,
                            "proposal_id": proposal_id,
                            "reason": reason
                        }),
                        now_epoch_secs,
                    )?;
                    return Err(ApplicationError::ApprovalRejected { reason });
                }
                ApprovalDecision::RequiresApproval { summary, .. } => {
                    requires_approval = true;
                    summaries.push(summary);
                }
                ApprovalDecision::Allowed => {}
            }
        }

        if !requires_approval {
            return Ok(None);
        }

        let Some(token) = approval_token else {
            let reason = format!(
                "destructive document replacement requires explicit approval (removed {} page(s), {} container(s), {} node(s); {})",
                diff.removed_pages,
                diff.removed_containers,
                diff.removed_nodes,
                summaries.join("; ")
            );
            self.record_audit(
                Some(document_id),
                actor,
                "replace_document",
                "requires_approval",
                serde_json::json!({
                    "expected_revision": expected_revision,
                    "proposal_id": proposal_id,
                    "removed_pages": diff.removed_pages,
                    "removed_containers": diff.removed_containers,
                    "removed_nodes": diff.removed_nodes
                }),
                now_epoch_secs,
            )?;
            return Err(ApplicationError::ApprovalRejected { reason });
        };

        if let Err(err) = verifier.verify_and_consume(
            token,
            &proposal_id,
            ApprovalAction::ImportOverwrite,
            actor,
            document_id,
            expected_revision,
            current_topo_fp,
            now_epoch_secs,
        ) {
            self.record_audit(
                Some(document_id),
                actor,
                "replace_document",
                "approval_rejected",
                serde_json::json!({
                    "expected_revision": expected_revision,
                    "proposal_id": proposal_id,
                    "reason": err.message
                }),
                now_epoch_secs,
            )?;
            return Err(ApplicationError::ApprovalRejected {
                reason: err.message,
            });
        }

        Ok(Some(token.nonce.clone()))
    }
}

//! Whole-document save validation, `DocumentLimits`, CAS, semantic destructive diff, and
//! replace preview/commit workflow for [`DocumentLifecycleService`] (`F-R17-01`).

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalDecision, ApprovalToken, ApprovalTokenVerifierPort,
    DocumentSummary, DocumentVersionSummary, PortError, ProposedAction, VerifyApprovalTokenRequest,
};
use p2a_schema::{
    canonicalize_document, check_document_limits, fingerprint_topology, DocumentLimits,
};
use p2a_validator::{ArchitectureValidator, ValidatorOptions};

use super::destructive_diff::{
    compute_destructive_diff, new_doc_diff_summary, replace_document_proposal_id,
    DestructiveDiffSummary, ReplaceDocumentPreview,
};
use super::{
    AtomicCommitSpec, DocumentLifecycleService, PreviewReplaceDocumentRequest, SaveDocumentRequest,
    ValidatedDocumentCommitRequest,
};
use crate::ai_service::approval_tokens::{ApprovalTokenService, IssueActionTokenRequest};
use crate::ApplicationError;

pub(crate) struct DestructiveSavePolicyRequest<'a> {
    pub document_id: &'a str,
    pub expected_revision: u64,
    pub current_topo_fp: &'a str,
    pub actions: &'a [ProposedAction],
    pub diff: &'a DestructiveDiffSummary,
    pub actor: &'a ApprovalActor,
    pub approval_token: Option<&'a ApprovalToken>,
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub now_epoch_secs: u64,
}

impl<'a> DocumentLifecycleService<'a> {
    pub fn save_document_validated(
        &self,
        req: SaveDocumentRequest<'_>,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        let _lease = self.acquire_write_lease(&req.actor.audit_label(), req.now_epoch_secs)?;
        let mut canonical = canonicalize_document(req.doc);
        check_document_limits(&canonical, DocumentLimits::default())?;
        let validation = ArchitectureValidator::new(req.catalog)
            .validate(&canonical, ValidatorOptions::default());
        if validation.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report: validation });
        }

        let existing = self
            .doc_reads
            .get_document(&canonical.meta.id)
            .map_err(ApplicationError::Port)?;
        let topo_fp = fingerprint_topology(&canonical)?;

        let mut token_id: Option<String> = None;
        let mut is_destructive = false;
        match (req.expected_revision, existing.as_ref()) {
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
                if cur_canonical.document_revision != exp {
                    return Err(ApplicationError::EditGateConflict {
                        expected_revision: exp,
                        actual_revision: cur_canonical.document_revision,
                        expected_fingerprint: topo_fp,
                        actual_fingerprint: cur_fp,
                    });
                }
                canonical.document_revision = exp.checked_add(1).ok_or_else(|| {
                    ApplicationError::Port(PortError::conflict("document revision overflow"))
                })?;
                let (diff, actions) = compute_destructive_diff(&cur_canonical, &canonical);
                if diff.is_destructive {
                    is_destructive = true;
                    token_id =
                        self.enforce_destructive_save_policy(DestructiveSavePolicyRequest {
                            document_id: &canonical.meta.id,
                            expected_revision: exp,
                            current_topo_fp: &cur_fp,
                            actions: &actions,
                            diff: &diff,
                            actor: req.actor,
                            approval_token: req.approval_token,
                            verifier: req.verifier,
                            now_epoch_secs: req.now_epoch_secs,
                        })?;
                }
            }
            (None, None) => {
                canonical.document_revision = 0;
            }
        }

        let mut details = serde_json::json!({
            "document_revision": canonical.document_revision,
            "topology_fingerprint": topo_fp,
            "summary": req.summary,
            "destructive_replace": is_destructive,
        });
        if let Some(tid) = token_id {
            if let Some(obj) = details.as_object_mut() {
                obj.insert("token_id".to_string(), serde_json::json!(tid));
            }
        }
        self.commit_validated_document_internal(ValidatedDocumentCommitRequest {
            expected_revision: req.expected_revision,
            doc: &canonical,
            actor: req.actor,
            summary: req.summary,
            audit_action: if is_destructive {
                "replace_document"
            } else {
                "save_document"
            },
            audit_details: Some(details),
            now_epoch_secs: req.now_epoch_secs,
        })
    }

    /// Non-mutating preview of a whole-document save/replacement (`F-R17-01`).
    ///
    /// Runs `check_document_limits`, `ArchitectureValidator`, CAS revision check, and semantic
    /// destructive diff, optionally minting a one-time HMAC `ApprovalToken` challenge for human actors.
    pub fn preview_replace_document(
        &self,
        req: PreviewReplaceDocumentRequest<'_>,
    ) -> Result<ReplaceDocumentPreview, ApplicationError> {
        let canonical = canonicalize_document(req.doc);
        check_document_limits(&canonical, DocumentLimits::default())?;
        let validation = ArchitectureValidator::new(req.catalog)
            .validate(&canonical, ValidatorOptions::default());
        if validation.has_errors() {
            return Err(ApplicationError::ValidationBlocked { report: validation });
        }

        let existing = self
            .doc_reads
            .get_document(&canonical.meta.id)
            .map_err(ApplicationError::Port)?;
        let proposed_fp = fingerprint_topology(&canonical)?;

        match (req.expected_revision, existing.as_ref()) {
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
                        match self.policy.evaluate_approval(req.actor, action) {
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
                        if let Some(n) = req.nonce {
                            if !matches!(
                                req.actor,
                                ApprovalActor::McpAgent { .. } | ApprovalActor::AiAssistant
                            ) {
                                approval_token =
                                    Some(ApprovalTokenService::issue_signed_action_token_req(
                                        IssueActionTokenRequest {
                                            proposal_id: &pid,
                                            action: ApprovalAction::ImportOverwrite,
                                            actor: req.actor.clone(),
                                            document_id: &canonical.meta.id,
                                            expected_revision: exp,
                                            topology_fingerprint: &cur_fp,
                                            now_epoch_secs: req.now_epoch_secs,
                                            ttl_secs: 300,
                                            nonce: n,
                                        },
                                        req.verifier,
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
    pub fn commit_replace_document(
        &self,
        req: SaveDocumentRequest<'_>,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        self.save_document_validated(req)
    }

    /// Internal commit helper for pre-validated / layout-only / discovery / sample use cases
    /// that already enforce their own domain validation and approval policies.
    pub(crate) fn commit_validated_document_internal(
        &self,
        req: ValidatedDocumentCommitRequest<'_>,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        let canonical = canonicalize_document(req.doc);
        check_document_limits(&canonical, DocumentLimits::default())?;
        let parent_ver = self.latest_version_id(&canonical.meta.id);
        let topo_fp = fingerprint_topology(&canonical)?;
        let details = req.audit_details.unwrap_or_else(|| {
            serde_json::json!({
                "document_revision": canonical.document_revision,
                "topology_fingerprint": topo_fp,
                "summary": req.summary
            })
        });
        self.commit_document_atomic_with_audit(AtomicCommitSpec {
            expected_revision: req.expected_revision,
            document: &canonical,
            actor: req.actor,
            summary: req.summary,
            parent_version_id: parent_ver,
            audit_action: req.audit_action,
            audit_details: details,
            run_cas: None,
            now_epoch_secs: req.now_epoch_secs,
        })
    }

    pub(super) fn enforce_destructive_save_policy(
        &self,
        req: DestructiveSavePolicyRequest<'_>,
    ) -> Result<Option<String>, ApplicationError> {
        let DestructiveSavePolicyRequest {
            document_id,
            expected_revision,
            current_topo_fp,
            actions,
            diff,
            actor,
            approval_token,
            verifier,
            now_epoch_secs,
        } = req;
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

        if let Err(err) = verifier.verify_and_consume(&VerifyApprovalTokenRequest {
            token,
            expected_proposal_id: &proposal_id,
            expected_action: ApprovalAction::ImportOverwrite,
            expected_actor: actor,
            expected_doc_id: document_id,
            expected_revision,
            expected_fingerprint: current_topo_fp,
            now_epoch_secs,
        }) {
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

        Ok(Some(token.token_id.clone()))
    }
}

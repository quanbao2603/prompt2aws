//! Durable `runtime_runs` persistence & atomic commit for multi-page `long_spec_preview` (`B7-C07`, `ADR-013`).

use p2a_ports::{
    ApprovalActor, DocumentVersionSummary, PortErrorCategory, ProposalRecord, RuntimeRunRecord,
};
use p2a_security_core::ApprovalTokenGuard;

use super::types::{
    AiProposalPreview, CommitProposalRequest, CommitProposalResult, LONG_SPEC_PREVIEW_RUN_KIND,
};
use super::AiArchitectureService;
use crate::runtime_run_service::RuntimeRunService;
use crate::ApplicationError;

impl RuntimeRunService {
    /// Persists a multi-page preview into `runtime_runs` (`kind = "long_spec_preview"`, 15m TTL).
    pub fn save_long_spec_preview(
        &self,
        preview: &AiProposalPreview,
    ) -> Result<(), ApplicationError> {
        self.save_long_spec_preview_with_actor(preview, None)
    }

    /// Persists a multi-page preview with explicit proposer actor attribution (`MCP-1` / `ADR-013`).
    pub fn save_long_spec_preview_with_actor(
        &self,
        preview: &AiProposalPreview,
        proposer_actor: Option<&ApprovalActor>,
    ) -> Result<(), ApplicationError> {
        let lease_owner = proposer_actor
            .map(ApprovalActor::audit_label)
            .unwrap_or_else(|| "long_spec_preview".to_string());
        let _lease =
            self.acquire_write_lease(&lease_owner, preview.provenance.created_at_epoch_secs)?;
        let mut artifact = serde_json::json!({ "preview": preview });
        if let (Some(actor), Some(obj)) = (proposer_actor, artifact.as_object_mut()) {
            obj.insert(
                "proposer_actor".to_string(),
                serde_json::Value::String(actor.audit_label()),
            );
        }
        let doc_exists = self
            .docs
            .get_document(&preview.provenance.document_id)
            .ok()
            .flatten()
            .is_some();
        let is_pre_document_draft = !doc_exists && preview.provenance.base_document_revision == 0;
        let engine_version = preview
            .long_spec_provenance
            .as_ref()
            .map(|p| p.prompt_contract_version.clone())
            .unwrap_or_else(|| "p2a-long-spec/1".to_string());

        let record = ProposalRecord {
            run_id: preview.provenance.proposal_id.clone(),
            target_document_id: preview.provenance.document_id.clone(),
            document_id: if is_pre_document_draft {
                None
            } else {
                Some(preview.provenance.document_id.clone())
            },
            is_pre_document_draft,
            kind: LONG_SPEC_PREVIEW_RUN_KIND.to_string(),
            document_revision: preview.provenance.base_document_revision,
            fingerprint: preview.provenance.base_topology_fingerprint.clone(),
            engine_version: engine_version.clone(),
            status: "pending_approval".to_string(),
            state_revision: 0,
            artifact: artifact.clone(),
            created_at_epoch_secs: preview.provenance.created_at_epoch_secs,
            expires_at_epoch_secs: Some(preview.provenance.expires_at_epoch_secs),
            updated_at_epoch_secs: None,
        };
        match self.runs.save_proposal(&record) {
            Ok(()) => Ok(()),
            Err(err) if err.category == PortErrorCategory::NotSupported => self
                .runs
                .save_run(&RuntimeRunRecord {
                    run_id: preview.provenance.proposal_id.clone(),
                    document_id: preview.provenance.document_id.clone(),
                    kind: LONG_SPEC_PREVIEW_RUN_KIND.to_string(),
                    document_revision: preview.provenance.base_document_revision,
                    fingerprint: preview.provenance.base_topology_fingerprint.clone(),
                    engine_version,
                    status: "pending_approval".to_string(),
                    artifact,
                    created_at_epoch_secs: preview.provenance.created_at_epoch_secs,
                    expires_at_epoch_secs: Some(preview.provenance.expires_at_epoch_secs),
                })
                .map_err(ApplicationError::Port),
            Err(err) => Err(ApplicationError::Port(err)),
        }
    }

    /// Reloads a pending `long_spec_preview` from `runtime_runs`, rejecting expired/finalized runs.
    pub fn load_long_spec_preview(
        &self,
        proposal_id: &str,
        document_id: &str,
        now_epoch_secs: u64,
    ) -> Result<AiProposalPreview, ApplicationError> {
        let (preview, _is_draft) =
            self.load_long_spec_preview_with_meta(proposal_id, document_id, now_epoch_secs)?;
        Ok(preview)
    }

    fn load_long_spec_preview_with_meta(
        &self,
        proposal_id: &str,
        document_id: &str,
        now_epoch_secs: u64,
    ) -> Result<(AiProposalPreview, bool), ApplicationError> {
        let (kind, target_doc_id, status, expires_at, artifact, is_draft) =
            match self.runs.get_proposal(proposal_id) {
                Ok(Some(rec)) => (
                    rec.kind,
                    rec.target_document_id,
                    rec.status,
                    rec.expires_at_epoch_secs,
                    rec.artifact,
                    rec.is_pre_document_draft,
                ),
                Ok(None) => {
                    return Err(ApplicationError::NotFound {
                        code: "PROPOSAL_NOT_FOUND",
                        message: format!("long-spec proposal '{proposal_id}' not found"),
                    });
                }
                Err(err) if err.category == PortErrorCategory::NotSupported => {
                    let run = self.runs.get_run(proposal_id)?.ok_or_else(|| {
                        ApplicationError::NotFound {
                            code: "PROPOSAL_NOT_FOUND",
                            message: format!("long-spec proposal '{proposal_id}' not found"),
                        }
                    })?;
                    (
                        run.kind,
                        run.document_id,
                        run.status,
                        run.expires_at_epoch_secs,
                        run.artifact,
                        false,
                    )
                }
                Err(err) => return Err(ApplicationError::Port(err)),
            };

        if kind != LONG_SPEC_PREVIEW_RUN_KIND || target_doc_id != document_id {
            return Err(ApplicationError::NotFound {
                code: "PROPOSAL_NOT_FOUND",
                message: format!("long-spec proposal '{proposal_id}' does not belong to document"),
            });
        }
        if status != "pending_approval" {
            return Err(ApplicationError::Conflict {
                code: "PROPOSAL_ALREADY_DECIDED",
                message: format!("long-spec proposal already finalized (status='{status}')"),
            });
        }
        if expires_at.is_some_and(|exp| now_epoch_secs >= exp) {
            return Err(ApplicationError::InvalidInput {
                code: "PROPOSAL_EXPIRED",
                message: "long-spec proposal expired".to_string(),
            });
        }
        let raw_preview =
            artifact
                .get("preview")
                .cloned()
                .ok_or_else(|| ApplicationError::InvalidInput {
                    code: "CORRUPT_PROPOSAL",
                    message: "missing preview payload in persisted long_spec_preview run"
                        .to_string(),
                })?;
        let preview =
            serde_json::from_value(raw_preview).map_err(|e| ApplicationError::InvalidInput {
                code: "CORRUPT_PROPOSAL",
                message: format!("corrupt persisted long_spec_preview payload: {e}"),
            })?;
        Ok((preview, is_draft))
    }

    /// Atomically commits a persisted `long_spec_preview` (`pending_approval -> committed`) via CAS.
    pub fn commit_long_spec_preview(
        &self,
        document_id: &str,
        proposal_id: &str,
        req: &CommitProposalRequest,
    ) -> Result<(CommitProposalResult, DocumentVersionSummary), ApplicationError> {
        let lease = self.acquire_write_lease(&req.actor.audit_label(), req.now_epoch_secs)?;
        let (preview, is_draft) =
            self.load_long_spec_preview_with_meta(proposal_id, document_id, req.now_epoch_secs)?;
        if is_draft && self.docs.get_document(document_id)?.is_some() {
            return Err(ApplicationError::Conflict {
                code: "DOC_ALREADY_EXISTS",
                message: format!(
                    "cannot commit pre-document starter proposal '{proposal_id}': document '{document_id}' already exists"
                ),
            });
        }
        let snap = self.catalog.snapshot();
        let ai_svc = AiArchitectureService::new(&snap, self.policy.as_ref());
        let ws = self.workspace();
        ws.commit_approved_proposal_with_run_cas_inner(
            &ai_svc,
            document_id,
            &preview,
            req.expected_document_revision,
            req.expected_topology_fingerprint.clone(),
            req.actor.clone(),
            req.approval_token.clone(),
            self.verifier.as_ref(),
            req.now_epoch_secs,
            Some((
                proposal_id,
                "pending_approval",
                "committed",
                req.now_epoch_secs,
            )),
            lease.as_ref(),
        )
    }
}

#[allow(dead_code)]
fn _assert_verifier_trait_object_safe(_g: &ApprovalTokenGuard) {}

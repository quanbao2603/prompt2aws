//! Durable `runtime_runs` persistence & atomic commit for multi-page `long_spec_preview` (`B7-C07`).

use p2a_ports::{DocumentVersionSummary, RuntimeRunRecord};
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
        let artifact = serde_json::json!({ "preview": preview });
        self.runs
            .save_run(&RuntimeRunRecord {
                run_id: preview.provenance.proposal_id.clone(),
                document_id: preview.provenance.document_id.clone(),
                kind: LONG_SPEC_PREVIEW_RUN_KIND.to_string(),
                document_revision: preview.provenance.base_document_revision,
                fingerprint: preview.provenance.base_topology_fingerprint.clone(),
                engine_version: preview
                    .long_spec_provenance
                    .as_ref()
                    .map(|p| p.prompt_contract_version.clone())
                    .unwrap_or_else(|| "p2a-long-spec/1".to_string()),
                status: "pending_approval".to_string(),
                artifact,
                created_at_epoch_secs: preview.provenance.created_at_epoch_secs,
                expires_at_epoch_secs: Some(preview.provenance.expires_at_epoch_secs),
            })
            .map_err(ApplicationError::Port)
    }

    /// Reloads a pending `long_spec_preview` from `runtime_runs`, rejecting expired/finalized runs.
    pub fn load_long_spec_preview(
        &self,
        proposal_id: &str,
        document_id: &str,
        now_epoch_secs: u64,
    ) -> Result<AiProposalPreview, ApplicationError> {
        let run = self
            .runs
            .get_run(proposal_id)?
            .ok_or_else(|| ApplicationError::NotFound {
                code: "PROPOSAL_NOT_FOUND",
                message: format!("long-spec proposal '{proposal_id}' not found"),
            })?;
        if run.kind != LONG_SPEC_PREVIEW_RUN_KIND || run.document_id != document_id {
            return Err(ApplicationError::NotFound {
                code: "PROPOSAL_NOT_FOUND",
                message: format!("long-spec proposal '{proposal_id}' does not belong to document"),
            });
        }
        if run.status != "pending_approval" {
            return Err(ApplicationError::Conflict {
                code: "PROPOSAL_ALREADY_DECIDED",
                message: format!(
                    "long-spec proposal already finalized (status='{}')",
                    run.status
                ),
            });
        }
        if run
            .expires_at_epoch_secs
            .is_some_and(|exp| now_epoch_secs >= exp)
        {
            return Err(ApplicationError::InvalidInput {
                code: "PROPOSAL_EXPIRED",
                message: "long-spec proposal expired".to_string(),
            });
        }
        let raw_preview =
            run.artifact
                .get("preview")
                .cloned()
                .ok_or_else(|| ApplicationError::InvalidInput {
                    code: "CORRUPT_PROPOSAL",
                    message: "missing preview payload in persisted long_spec_preview run"
                        .to_string(),
                })?;
        serde_json::from_value(raw_preview).map_err(|e| ApplicationError::InvalidInput {
            code: "CORRUPT_PROPOSAL",
            message: format!("corrupt persisted long_spec_preview payload: {e}"),
        })
    }

    /// Atomically commits a persisted `long_spec_preview` (`pending_approval -> committed`) via CAS.
    pub fn commit_long_spec_preview(
        &self,
        document_id: &str,
        proposal_id: &str,
        req: &CommitProposalRequest,
    ) -> Result<(CommitProposalResult, DocumentVersionSummary), ApplicationError> {
        let preview = self.load_long_spec_preview(proposal_id, document_id, req.now_epoch_secs)?;
        let snap = self.catalog.snapshot();
        let ai_svc = AiArchitectureService::new(&snap, self.policy.as_ref());
        let ws = self.workspace();
        ws.commit_approved_proposal_with_run_cas(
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
        )
    }
}

#[allow(dead_code)]
fn _assert_verifier_trait_object_safe(_g: &ApprovalTokenGuard) {}

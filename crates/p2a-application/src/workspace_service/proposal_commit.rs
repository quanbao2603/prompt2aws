//! Approved AI proposal commit orchestration (`ProposalCommitService`, `S2-3`).

use p2a_ports::WorkspaceLeaseGuard;
use p2a_schema::{canonicalize_document, fingerprint_topology};

use super::proposal_base_doc::ProposalBaseDocService;
use super::{AtomicCommitSpec, CommitApprovedProposalRequest, DocumentLifecycleService};
use crate::{ApplicationError, CommitProposalRequest, CommitProposalResult};

/// Narrow application service committing approved AI semantic proposals into versioned documents (`S2-3`).
#[derive(Clone)]
pub struct ProposalCommitService<'a> {
    lifecycle: DocumentLifecycleService<'a>,
}

impl std::fmt::Debug for ProposalCommitService<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProposalCommitService").finish()
    }
}

impl<'a> ProposalCommitService<'a> {
    pub fn new(lifecycle: DocumentLifecycleService<'a>) -> Self {
        Self { lifecycle }
    }

    /// Commits a validated AI proposal into `DocumentWritePort` + `HistoryCursorPort` + `AuditLogPort`
    /// with mandatory cryptographic `ApprovalTokenVerifierPort` enforcement (`P0-2`).
    pub fn commit_approved_proposal(
        &self,
        req: CommitApprovedProposalRequest<'_>,
    ) -> Result<(CommitProposalResult, p2a_ports::DocumentVersionSummary), ApplicationError> {
        self.commit_approved_proposal_with_run_cas(req, None)
    }

    pub(crate) fn commit_approved_proposal_with_run_cas(
        &self,
        req: CommitApprovedProposalRequest<'_>,
        run_cas: Option<p2a_ports::RunCasSpec<'_>>,
    ) -> Result<(CommitProposalResult, p2a_ports::DocumentVersionSummary), ApplicationError> {
        let lease = self
            .lifecycle
            .acquire_write_lease(&req.actor.audit_label(), req.now_epoch_secs)?;
        self.commit_approved_proposal_with_run_cas_inner(req, run_cas, lease.as_ref())
    }

    pub(crate) fn commit_approved_proposal_with_run_cas_inner(
        &self,
        req: CommitApprovedProposalRequest<'_>,
        run_cas: Option<p2a_ports::RunCasSpec<'_>>,
        _lease: Option<&WorkspaceLeaseGuard>,
    ) -> Result<(CommitProposalResult, p2a_ports::DocumentVersionSummary), ApplicationError> {
        let (live_doc, is_new_doc) = ProposalBaseDocService::load_or_build_base_doc(
            self.lifecycle.doc_reads,
            req.document_id,
            req.preview,
            req.expected_revision,
        )?;

        let committed = req.ai_service.commit_proposal(
            &live_doc,
            req.preview,
            &CommitProposalRequest {
                expected_document_revision: req.expected_revision,
                expected_topology_fingerprint: req.expected_topology_fingerprint,
                actor: req.actor.clone(),
                approval_token: req.approval_token,
                now_epoch_secs: req.now_epoch_secs,
            },
            req.verifier,
        )?;

        let summary_text = req
            .preview
            .diff
            .as_ref()
            .map(|d| d.patch_summary.as_str())
            .unwrap_or("Committed AI proposal");
        let cas_expected = if is_new_doc {
            None
        } else {
            Some(req.expected_revision)
        };
        let canonical = canonicalize_document(&committed.document);
        let parent_ver = self.lifecycle.latest_version_id(&canonical.meta.id);
        let topo_fp = fingerprint_topology(&canonical)?;
        let (_doc_sum, ver) =
            self.lifecycle
                .commit_document_atomic_with_audit(AtomicCommitSpec {
                    expected_revision: cas_expected,
                    document: &canonical,
                    actor: &req.actor,
                    summary: summary_text,
                    parent_version_id: parent_ver,
                    audit_action: "commit_ai_proposal",
                    audit_details: serde_json::json!({
                        "proposal_id": req.preview.provenance.proposal_id,
                        "provider_id": req.preview.provenance.provider_id,
                        "model_id": req.preview.provenance.model_id,
                        "document_revision": canonical.document_revision,
                        "topology_fingerprint": topo_fp,
                        "summary": summary_text
                    }),
                    run_cas,
                    now_epoch_secs: req.now_epoch_secs,
                })?;
        Ok((committed, ver))
    }
}

//! Approved AI proposal commit orchestration (`ProposalCommitService`, `S2-3`).

use p2a_ports::{DocumentReadPort, PortError, WorkspaceLeaseGuard};
use p2a_schema::{canonicalize_document, fingerprint_topology, ArchitectureDocument};

use crate::ai_service::AiProposalPreview;
use crate::workspace_service::{
    AtomicCommitSpec, CommitApprovedProposalRequest, DocumentLifecycleService,
};
use crate::{ApplicationError, CommitProposalRequest, CommitProposalResult};

/// Shared single-owner service resolving or synthesizing canonical AI starter/base documents.
#[derive(Debug, Default, Clone, Copy)]
pub struct ProposalBaseDocService;

impl ProposalBaseDocService {
    /// Constructs and canonicalizes a clean revision-0 starter document for AI generation/proposals.
    pub fn build_starter_document(
        document_id: &str,
        document_title: &str,
        page_id: &str,
        page_name: &str,
    ) -> ArchitectureDocument {
        crate::ai_service::build_starter_document(document_id, document_title, page_id, page_name)
    }

    /// Loads an existing workspace document by `document_id`, or synthesizes a clean starter
    /// base document when committing an initial `expected_revision == 0` AI creation proposal.
    pub fn load_or_build_base_doc(
        doc_reads: &dyn DocumentReadPort,
        document_id: &str,
        preview: &AiProposalPreview,
        expected_revision: u64,
    ) -> Result<(ArchitectureDocument, bool), ApplicationError> {
        match doc_reads
            .get_document(document_id)
            .map_err(ApplicationError::Port)?
        {
            Some(existing) => Ok((existing, false)),
            None if expected_revision == 0
                && preview.provenance.base_document_revision == 0
                && preview.provenance.document_id == document_id =>
            {
                let title = preview
                    .proposed_document
                    .as_ref()
                    .map(|d| d.meta.title.as_str())
                    .unwrap_or("AI Generated Architecture");
                let starter = Self::build_starter_document(
                    document_id,
                    title,
                    &preview.provenance.page_id,
                    "Main Architecture",
                );
                Ok((starter, true))
            }
            None => Err(ApplicationError::Port(PortError::not_found(format!(
                "document '{document_id}' not found"
            )))),
        }
    }
}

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

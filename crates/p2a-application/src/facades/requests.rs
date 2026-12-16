//! Cohesive request bundles for `p2a-application` narrow domain facades (`S5`).

use p2a_ports::{ApprovalActor, ApprovalToken, RunCasSpec};
use p2a_schema::{ArchitectureDocument, TopologyPatch};

use crate::ai_service::AiProposalPreview;

/// Request bundle for [`super::AiArchitectFacade::commit_approved_proposal`].
#[derive(Clone)]
pub struct CommitApprovedProposalInput<'a> {
    pub document_id: &'a str,
    pub preview: &'a AiProposalPreview,
    pub expected_revision: u64,
    pub expected_topology_fingerprint: String,
    pub actor: ApprovalActor,
    pub approval_token: Option<ApprovalToken>,
    pub now_epoch_secs: u64,
}

impl std::fmt::Debug for CommitApprovedProposalInput<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommitApprovedProposalInput")
            .field("document_id", &self.document_id)
            .field("expected_revision", &self.expected_revision)
            .field("now_epoch_secs", &self.now_epoch_secs)
            .finish()
    }
}

/// Request bundle for [`super::DocumentCommands::apply_topology_patch_with_approval`].
#[derive(Clone, Copy)]
pub struct ApplyTopologyPatchWithApprovalRequest<'a> {
    pub document_id: &'a str,
    pub expected_revision: u64,
    pub patch: &'a TopologyPatch,
    pub actor: &'a ApprovalActor,
    pub approve_destructive: bool,
    pub approval_token: Option<&'a ApprovalToken>,
    pub now_epoch_secs: u64,
}

impl std::fmt::Debug for ApplyTopologyPatchWithApprovalRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApplyTopologyPatchWithApprovalRequest")
            .field("document_id", &self.document_id)
            .field("expected_revision", &self.expected_revision)
            .field("approve_destructive", &self.approve_destructive)
            .field("now_epoch_secs", &self.now_epoch_secs)
            .finish()
    }
}

/// Request bundle for [`super::DocumentCommandPort::save_document_with_approval`] and
/// [`super::DocumentCommands::save_document_with_approval`].
#[derive(Clone, Copy)]
pub struct SaveDocumentWithApprovalRequest<'a> {
    pub expected_revision: Option<u64>,
    pub doc: &'a ArchitectureDocument,
    pub actor: &'a ApprovalActor,
    pub summary: &'a str,
    pub approve_destructive: bool,
    pub approval_token: Option<&'a ApprovalToken>,
    pub now_epoch_secs: u64,
}

impl std::fmt::Debug for SaveDocumentWithApprovalRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SaveDocumentWithApprovalRequest")
            .field("expected_revision", &self.expected_revision)
            .field("document_id", &self.doc.meta.id)
            .field("approve_destructive", &self.approve_destructive)
            .field("now_epoch_secs", &self.now_epoch_secs)
            .finish()
    }
}

/// Request bundle for [`super::PageCommandPort::delete_page_with_approval`] and
/// [`super::PageCommands::delete_page_with_approval`].
#[derive(Clone, Copy)]
pub struct DeletePageWithApprovalRequest<'a> {
    pub document_id: &'a str,
    pub expected_revision: u64,
    pub page_id: &'a str,
    pub actor: &'a ApprovalActor,
    pub approve_non_empty: bool,
    pub approval_token: Option<&'a ApprovalToken>,
    pub now_epoch_secs: u64,
}

impl std::fmt::Debug for DeletePageWithApprovalRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeletePageWithApprovalRequest")
            .field("document_id", &self.document_id)
            .field("expected_revision", &self.expected_revision)
            .field("page_id", &self.page_id)
            .field("approve_non_empty", &self.approve_non_empty)
            .field("now_epoch_secs", &self.now_epoch_secs)
            .finish()
    }
}

/// Request bundle for [`super::VersionHistoryPort::restore_version_with_approval`] and
/// [`super::VersionHistoryFacade::restore_version_with_approval`].
#[derive(Clone, Copy)]
pub struct RestoreVersionWithApprovalRequest<'a> {
    pub document_id: &'a str,
    pub version_id: &'a str,
    pub expected_revision: u64,
    pub actor: &'a ApprovalActor,
    pub approved: bool,
    pub approval_token: Option<&'a ApprovalToken>,
    pub now_epoch_secs: u64,
}

impl std::fmt::Debug for RestoreVersionWithApprovalRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestoreVersionWithApprovalRequest")
            .field("document_id", &self.document_id)
            .field("version_id", &self.version_id)
            .field("expected_revision", &self.expected_revision)
            .field("approved", &self.approved)
            .field("now_epoch_secs", &self.now_epoch_secs)
            .finish()
    }
}

/// Request bundle for [`super::VersionHistoryFacade::restore_version_with_v6_cas`].
#[derive(Clone)]
pub struct RestoreVersionWithV6CasInput<'a> {
    pub document_id: &'a str,
    pub version_id: &'a str,
    pub expected_revision: u64,
    pub actor: &'a ApprovalActor,
    pub approval_token: &'a ApprovalToken,
    pub now_epoch_secs: u64,
    pub run_cas: Option<RunCasSpec<'a>>,
    pub proposal_id: Option<&'a str>,
}

impl std::fmt::Debug for RestoreVersionWithV6CasInput<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestoreVersionWithV6CasInput")
            .field("document_id", &self.document_id)
            .field("version_id", &self.version_id)
            .field("expected_revision", &self.expected_revision)
            .field("proposal_id", &self.proposal_id)
            .field("now_epoch_secs", &self.now_epoch_secs)
            .finish()
    }
}

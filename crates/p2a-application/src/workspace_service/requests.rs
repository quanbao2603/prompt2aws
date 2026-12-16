//! Cohesive request DTOs for `workspace_service` single-responsibility services (`S2-C2`).

use p2a_catalog::CatalogRegistry;
use p2a_ports::{
    ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, ProposalTerminalReceipt, RunCasSpec,
};
use p2a_schema::{ArchitectureDocument, TopologyPatch};

use crate::catalog_service::CatalogService;
use crate::{AiArchitectureService, AiProposalPreview};

/// Request bundle for [`super::DocumentLifecycleService::save_document`] and
/// [`super::DocumentLifecycleService::commit_replace_document`].
pub struct SaveDocumentRequest<'a> {
    pub expected_revision: Option<u64>,
    pub doc: &'a ArchitectureDocument,
    pub catalog: &'a CatalogRegistry,
    pub actor: &'a ApprovalActor,
    pub summary: &'a str,
    pub approval_token: Option<&'a ApprovalToken>,
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub now_epoch_secs: u64,
}

impl std::fmt::Debug for SaveDocumentRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SaveDocumentRequest")
            .field("expected_revision", &self.expected_revision)
            .field("document_id", &self.doc.meta.id)
            .field("now_epoch_secs", &self.now_epoch_secs)
            .finish()
    }
}

/// Request bundle for [`super::DocumentLifecycleService::preview_replace_document`].
pub struct PreviewReplaceDocumentRequest<'a> {
    pub expected_revision: Option<u64>,
    pub doc: &'a ArchitectureDocument,
    pub catalog: &'a CatalogRegistry,
    pub actor: &'a ApprovalActor,
    pub nonce: Option<String>,
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub now_epoch_secs: u64,
}

impl std::fmt::Debug for PreviewReplaceDocumentRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewReplaceDocumentRequest")
            .field("expected_revision", &self.expected_revision)
            .field("document_id", &self.doc.meta.id)
            .field("now_epoch_secs", &self.now_epoch_secs)
            .finish()
    }
}

/// Internal commit bundle for [`super::DocumentLifecycleService::commit_validated_document_internal`].
pub(crate) struct ValidatedDocumentCommitRequest<'a> {
    pub expected_revision: Option<u64>,
    pub doc: &'a ArchitectureDocument,
    pub actor: &'a ApprovalActor,
    pub summary: &'a str,
    pub audit_action: &'a str,
    pub audit_details: Option<serde_json::Value>,
    pub now_epoch_secs: u64,
}

/// Request bundle for [`super::DocumentLifecycleService::import_or_replace_document`].
pub struct ImportOrReplaceDocumentRequest<'a> {
    pub catalog: &'a CatalogService,
    pub doc: ArchitectureDocument,
    pub expected_revision: Option<u64>,
    pub actor: &'a ApprovalActor,
    pub summary: &'a str,
    pub approval_token: Option<&'a ApprovalToken>,
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub now_epoch_secs: u64,
}

impl std::fmt::Debug for ImportOrReplaceDocumentRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportOrReplaceDocumentRequest")
            .field("expected_revision", &self.expected_revision)
            .field("document_id", &self.doc.meta.id)
            .field("now_epoch_secs", &self.now_epoch_secs)
            .finish()
    }
}

/// Request bundle for [`super::DocumentLifecycleService::request_delete_document_approval`].
pub struct RequestDeleteDocumentApprovalRequest<'a> {
    pub document_id: &'a str,
    pub expected_revision: u64,
    pub actor: ApprovalActor,
    pub nonce: String,
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub now_epoch_secs: u64,
}

impl std::fmt::Debug for RequestDeleteDocumentApprovalRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RequestDeleteDocumentApprovalRequest")
            .field("document_id", &self.document_id)
            .field("expected_revision", &self.expected_revision)
            .field("now_epoch_secs", &self.now_epoch_secs)
            .finish()
    }
}

/// Request bundle for [`super::DocumentLifecycleService::delete_document_approved`].
pub struct DeleteDocumentApprovedRequest<'a> {
    pub expected_revision: u64,
    pub document_id: &'a str,
    pub actor: &'a ApprovalActor,
    pub approval_token: Option<&'a ApprovalToken>,
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub now_epoch_secs: u64,
}

impl std::fmt::Debug for DeleteDocumentApprovedRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeleteDocumentApprovedRequest")
            .field("document_id", &self.document_id)
            .field("expected_revision", &self.expected_revision)
            .field("now_epoch_secs", &self.now_epoch_secs)
            .finish()
    }
}

/// Request bundle for [`super::DocumentLifecycleService::delete_document_with_receipt_atomic`].
pub struct DeleteDocumentWithReceiptRequest<'a> {
    pub expected_revision: u64,
    pub document_id: &'a str,
    pub actor: &'a ApprovalActor,
    pub approval_token: &'a ApprovalToken,
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub run_cas: RunCasSpec<'a>,
    pub receipt: &'a ProposalTerminalReceipt,
    pub now_epoch_secs: u64,
}

impl std::fmt::Debug for DeleteDocumentWithReceiptRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeleteDocumentWithReceiptRequest")
            .field("document_id", &self.document_id)
            .field("expected_revision", &self.expected_revision)
            .field("now_epoch_secs", &self.now_epoch_secs)
            .finish()
    }
}

/// Request bundle for [`super::CanvasEditService::apply_topology_command`].
pub struct ApplyTopologyCommandRequest<'a> {
    pub document_id: &'a str,
    pub expected_revision: u64,
    pub patch: &'a TopologyPatch,
    pub catalog: &'a CatalogRegistry,
    pub actor: &'a ApprovalActor,
    pub approval_token: Option<&'a ApprovalToken>,
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub now_epoch_secs: u64,
}

impl std::fmt::Debug for ApplyTopologyCommandRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApplyTopologyCommandRequest")
            .field("document_id", &self.document_id)
            .field("expected_revision", &self.expected_revision)
            .field("now_epoch_secs", &self.now_epoch_secs)
            .finish()
    }
}

/// Request bundle for [`super::VersionHistoryService::restore_version`] and
/// [`super::VersionHistoryService::restore_version_with_run_cas`].
pub struct RestoreVersionRequest<'a> {
    pub document_id: &'a str,
    pub version_id: &'a str,
    pub expected_revision: u64,
    pub actor: &'a ApprovalActor,
    pub approval_token: &'a ApprovalToken,
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub now_epoch_secs: u64,
}

impl std::fmt::Debug for RestoreVersionRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestoreVersionRequest")
            .field("document_id", &self.document_id)
            .field("version_id", &self.version_id)
            .field("expected_revision", &self.expected_revision)
            .finish()
    }
}

/// Request bundle for [`super::VersionHistoryService::restore_version_with_v6_cas`].
pub struct RestoreVersionV6CasRequest<'a> {
    pub document_id: &'a str,
    pub version_id: &'a str,
    pub expected_revision: u64,
    pub actor: &'a ApprovalActor,
    pub approval_token: &'a ApprovalToken,
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub now_epoch_secs: u64,
    pub run_cas: Option<RunCasSpec<'a>>,
    pub proposal_run_id: Option<&'a str>,
}

impl std::fmt::Debug for RestoreVersionV6CasRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestoreVersionV6CasRequest")
            .field("document_id", &self.document_id)
            .field("version_id", &self.version_id)
            .field("expected_revision", &self.expected_revision)
            .finish()
    }
}

/// Request bundle for [`super::PageService::delete_page`].
pub struct DeletePageRequest<'a> {
    pub document_id: &'a str,
    pub expected_revision: u64,
    pub page_id: &'a str,
    pub actor: &'a ApprovalActor,
    pub approval_token: Option<&'a ApprovalToken>,
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub now_epoch_secs: u64,
}

impl std::fmt::Debug for DeletePageRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeletePageRequest")
            .field("document_id", &self.document_id)
            .field("page_id", &self.page_id)
            .field("expected_revision", &self.expected_revision)
            .finish()
    }
}

/// Request bundle for [`super::ProposalCommitService::commit_approved_proposal`].
pub struct CommitApprovedProposalRequest<'a> {
    pub ai_service: &'a AiArchitectureService<'a>,
    pub document_id: &'a str,
    pub preview: &'a AiProposalPreview,
    pub expected_revision: u64,
    pub expected_topology_fingerprint: String,
    pub actor: ApprovalActor,
    pub approval_token: Option<ApprovalToken>,
    pub verifier: &'a dyn ApprovalTokenVerifierPort,
    pub now_epoch_secs: u64,
}

impl std::fmt::Debug for CommitApprovedProposalRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommitApprovedProposalRequest")
            .field("document_id", &self.document_id)
            .field("expected_revision", &self.expected_revision)
            .field("now_epoch_secs", &self.now_epoch_secs)
            .finish()
    }
}

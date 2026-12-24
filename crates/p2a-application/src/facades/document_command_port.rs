//! Cohesive request bundles and narrow inbound port trait & impl for mutating document commands (`S2-2`).

use p2a_ports::{ApprovalActor, ApprovalToken, DocumentSummary, DocumentVersionSummary};
use p2a_schema::{ArchitectureDocument, TopologyPatch, ValidationReport};

use super::document_commands::{DocumentCommands, SaveDocumentWithApprovalRequest};
use crate::ai_service::AiProposalPreview;
use crate::workspace_service::proposals::document_import::{
    ImportYamlOrJsonOutcome, ImportYamlOrJsonRequest,
};
use crate::workspace_service::sample_service::{CreateFromSampleRequest, SampleDocumentOutcome};
use crate::workspace_service::{DeleteDocumentApprovalChallenge, ReplaceDocumentPreview};
use crate::ApplicationError;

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

/// Narrow inbound port for mutating document saves, imports, samples, and deletion (`S2-2`).
pub trait DocumentCommandPort {
    fn save_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        actor: &ApprovalActor,
        summary: &str,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError>;

    fn save_document_with_approval(
        &self,
        req: SaveDocumentWithApprovalRequest<'_>,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError>;

    fn import_or_replace_document(
        &self,
        doc: ArchitectureDocument,
        expected_revision: Option<u64>,
        actor: &ApprovalActor,
        summary: &str,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary, ValidationReport), ApplicationError>;

    fn import_or_replace_document_with_approval(
        &self,
        doc: ArchitectureDocument,
        expected_revision: Option<u64>,
        actor: &ApprovalActor,
        summary: &str,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary, ValidationReport), ApplicationError>;

    fn preview_replace_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        actor: &ApprovalActor,
        issue_approval_token: bool,
        now_epoch_secs: u64,
    ) -> Result<ReplaceDocumentPreview, ApplicationError>;

    fn request_delete_document_approval(
        &self,
        document_id: &str,
        expected_revision: u64,
        actor: ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<DeleteDocumentApprovalChallenge, ApplicationError>;

    fn delete_document_approved(
        &self,
        expected_revision: u64,
        document_id: &str,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<DocumentSummary, ApplicationError>;

    fn create_from_sample_create_only(
        &self,
        req: CreateFromSampleRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<SampleDocumentOutcome, ApplicationError>;

    fn import_yaml_or_json(
        &self,
        req: ImportYamlOrJsonRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<ImportYamlOrJsonOutcome, ApplicationError>;
}

impl DocumentCommandPort for DocumentCommands<'_> {
    fn save_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        actor: &ApprovalActor,
        summary: &str,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        Self::save_document(
            self,
            expected_revision,
            doc,
            actor,
            summary,
            approval_token,
            now_epoch_secs,
        )
    }

    fn save_document_with_approval(
        &self,
        req: SaveDocumentWithApprovalRequest<'_>,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        Self::save_document_with_approval(self, req)
    }

    fn import_or_replace_document(
        &self,
        doc: ArchitectureDocument,
        expected_revision: Option<u64>,
        actor: &ApprovalActor,
        summary: &str,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary, ValidationReport), ApplicationError> {
        Self::import_or_replace_document(
            self,
            doc,
            expected_revision,
            actor,
            summary,
            now_epoch_secs,
        )
    }

    fn import_or_replace_document_with_approval(
        &self,
        doc: ArchitectureDocument,
        expected_revision: Option<u64>,
        actor: &ApprovalActor,
        summary: &str,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary, ValidationReport), ApplicationError> {
        Self::import_or_replace_document_with_approval(
            self,
            doc,
            expected_revision,
            actor,
            summary,
            approval_token,
            now_epoch_secs,
        )
    }

    fn preview_replace_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        actor: &ApprovalActor,
        issue_approval_token: bool,
        now_epoch_secs: u64,
    ) -> Result<ReplaceDocumentPreview, ApplicationError> {
        Self::preview_replace_document(
            self,
            expected_revision,
            doc,
            actor,
            issue_approval_token,
            now_epoch_secs,
        )
    }

    fn request_delete_document_approval(
        &self,
        document_id: &str,
        expected_revision: u64,
        actor: ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<DeleteDocumentApprovalChallenge, ApplicationError> {
        Self::request_delete_document_approval(
            self,
            document_id,
            expected_revision,
            actor,
            now_epoch_secs,
        )
    }

    fn delete_document_approved(
        &self,
        expected_revision: u64,
        document_id: &str,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<DocumentSummary, ApplicationError> {
        Self::delete_document_approved(
            self,
            expected_revision,
            document_id,
            actor,
            approval_token,
            now_epoch_secs,
        )
    }

    fn create_from_sample_create_only(
        &self,
        req: CreateFromSampleRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<SampleDocumentOutcome, ApplicationError> {
        Self::create_from_sample_create_only(self, req, actor, now_epoch_secs)
    }

    fn import_yaml_or_json(
        &self,
        req: ImportYamlOrJsonRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<ImportYamlOrJsonOutcome, ApplicationError> {
        Self::import_yaml_or_json(self, req, actor, now_epoch_secs)
    }
}

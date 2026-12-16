//! Narrow inbound port trait & impl for mutating document commands (`S2-2`).

use p2a_ports::{ApprovalActor, ApprovalToken, DocumentSummary, DocumentVersionSummary};
use p2a_schema::{ArchitectureDocument, ValidationReport};

use super::document_commands::DocumentCommands;
use super::requests::SaveDocumentWithApprovalRequest;
use crate::document_import::{ImportYamlOrJsonOutcome, ImportYamlOrJsonRequest};
use crate::sample_service::{CreateFromSampleRequest, SampleDocumentOutcome};
use crate::workspace_service::{DeleteDocumentApprovalChallenge, ReplaceDocumentPreview};
use crate::ApplicationError;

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

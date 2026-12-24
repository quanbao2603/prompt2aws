//! Narrow document command domain facade & inbound port trait (`S2-2`).

use std::sync::Arc;

use p2a_ports::{
    ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, AuditLogPort, DocumentReadPort,
    DocumentSummary, DocumentVersionSummary, DocumentWritePort, EntropySourcePort,
    HistoryCursorPort, PolicyPort, VersionSnapshotPort, WorkspaceLeaseGuard, WorkspaceLeasePort,
};
use p2a_schema::{ArchitectureDocument, ValidationReport};

use super::versions::{build_document_lifecycle, LifecyclePorts};
use crate::catalog_service::CatalogService;
use crate::workspace_policy::audit_trail::AuditSequenceCounter;
use crate::workspace_service::proposals::document_import::{
    DocumentImportService, ImportYamlOrJsonOutcome, ImportYamlOrJsonRequest,
};
use crate::workspace_service::sample_service::{
    CreateFromSampleRequest, SampleDocumentOutcome, SampleDocumentService,
};
use crate::workspace_service::{
    DeleteDocumentApprovalChallenge, DeleteDocumentApprovedRequest, DocumentLifecycleService,
    ImportOrReplaceDocumentRequest, PreviewReplaceDocumentRequest, ReplaceDocumentPreview,
    RequestDeleteDocumentApprovalRequest, SaveDocumentRequest,
};
use crate::ApplicationError;

/// Request bundle for [`DocumentCommandPort::save_document_with_approval`] and
/// [`DocumentCommands::save_document_with_approval`].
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

/// Cohesive facade for mutating document saves, imports, samples, deletion, and canvas commands (`S2-2`).
#[derive(Clone)]
pub struct DocumentCommands<'a> {
    pub(crate) catalog: &'a Arc<CatalogService>,
    pub(crate) samples: &'a SampleDocumentService,
    pub(crate) doc_reads: &'a dyn DocumentReadPort,
    pub(crate) doc_writes: &'a dyn DocumentWritePort,
    pub(crate) history_cursor: &'a dyn HistoryCursorPort,
    pub(crate) versions: &'a dyn VersionSnapshotPort,
    pub(crate) audit: &'a dyn AuditLogPort,
    pub(crate) policy: &'a dyn PolicyPort,
    pub(crate) approval_verifier: &'a dyn ApprovalTokenVerifierPort,
    pub(crate) workspace_lease: &'a dyn WorkspaceLeasePort,
    pub(crate) entropy: &'a dyn EntropySourcePort,
    pub(crate) audit_seq: &'a Arc<AuditSequenceCounter>,
}

impl std::fmt::Debug for DocumentCommands<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocumentCommands").finish()
    }
}

impl<'a> DocumentCommands<'a> {
    pub(crate) fn lifecycle(&self) -> DocumentLifecycleService<'a> {
        build_document_lifecycle(LifecyclePorts {
            doc_reads: self.doc_reads,
            doc_writes: self.doc_writes,
            history_cursor: self.history_cursor,
            versions: self.versions,
            audit: self.audit,
            policy: self.policy,
            workspace_lease: self.workspace_lease,
            entropy: self.entropy,
            audit_seq: self.audit_seq,
        })
    }

    /// Acquires the exclusive workspace write lease (`ADR-017`).
    pub fn acquire_workspace_write_lease(
        &self,
        owner: &str,
        now_epoch_secs: u64,
        ttl_secs: u64,
    ) -> Result<WorkspaceLeaseGuard, ApplicationError> {
        self.workspace_lease
            .try_acquire_write_lease(owner, now_epoch_secs, ttl_secs)
            .map_err(ApplicationError::Port)
    }

    pub fn save_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        actor: &ApprovalActor,
        summary: &str,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        let snap = self.catalog.snapshot();
        self.lifecycle()
            .save_document_validated(SaveDocumentRequest {
                expected_revision,
                doc,
                catalog: &snap,
                actor,
                summary,
                approval_token,
                verifier: self.approval_verifier,
                now_epoch_secs,
            })
    }

    pub fn save_document_with_approval(
        &self,
        req: SaveDocumentWithApprovalRequest<'_>,
    ) -> Result<(DocumentSummary, DocumentVersionSummary), ApplicationError> {
        let snap = self.catalog.snapshot();
        let lifecycle = self.lifecycle();
        let resolved_token = if let Some(tok) = req.approval_token {
            Some(tok.clone())
        } else if req.approve_destructive && req.expected_revision.is_some() {
            let nonce = hex::encode(self.entropy.random_nonce_128()?);
            let preview = lifecycle.preview_replace_document(PreviewReplaceDocumentRequest {
                expected_revision: req.expected_revision,
                doc: req.doc,
                catalog: &snap,
                actor: req.actor,
                nonce: Some(nonce),
                verifier: self.approval_verifier,
                now_epoch_secs: req.now_epoch_secs,
            })?;
            if let Some(reason) = preview.approval_denied_reason {
                return Err(ApplicationError::ApprovalRejected { reason });
            }
            preview.approval_token
        } else {
            None
        };
        lifecycle.save_document_validated(SaveDocumentRequest {
            expected_revision: req.expected_revision,
            doc: req.doc,
            catalog: &snap,
            actor: req.actor,
            summary: req.summary,
            approval_token: resolved_token.as_ref(),
            verifier: self.approval_verifier,
            now_epoch_secs: req.now_epoch_secs,
        })
    }

    pub fn import_or_replace_document(
        &self,
        doc: ArchitectureDocument,
        expected_revision: Option<u64>,
        actor: &ApprovalActor,
        summary: &str,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary, ValidationReport), ApplicationError> {
        self.import_or_replace_document_with_approval(
            doc,
            expected_revision,
            actor,
            summary,
            None,
            now_epoch_secs,
        )
    }

    pub fn import_or_replace_document_with_approval(
        &self,
        doc: ArchitectureDocument,
        expected_revision: Option<u64>,
        actor: &ApprovalActor,
        summary: &str,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<(DocumentSummary, DocumentVersionSummary, ValidationReport), ApplicationError> {
        self.lifecycle()
            .import_or_replace_document(ImportOrReplaceDocumentRequest {
                catalog: self.catalog,
                doc,
                expected_revision,
                actor,
                summary,
                approval_token,
                verifier: self.approval_verifier,
                now_epoch_secs,
            })
    }

    pub fn preview_replace_document(
        &self,
        expected_revision: Option<u64>,
        doc: &ArchitectureDocument,
        actor: &ApprovalActor,
        issue_approval_token: bool,
        now_epoch_secs: u64,
    ) -> Result<ReplaceDocumentPreview, ApplicationError> {
        let nonce = if issue_approval_token {
            Some(hex::encode(self.entropy.random_nonce_128()?))
        } else {
            None
        };
        let snap = self.catalog.snapshot();
        self.lifecycle()
            .preview_replace_document(PreviewReplaceDocumentRequest {
                expected_revision,
                doc,
                catalog: &snap,
                actor,
                nonce,
                verifier: self.approval_verifier,
                now_epoch_secs,
            })
    }

    pub fn request_delete_document_approval(
        &self,
        document_id: &str,
        expected_revision: u64,
        actor: ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<DeleteDocumentApprovalChallenge, ApplicationError> {
        let nonce = hex::encode(self.entropy.random_nonce_128()?);
        self.lifecycle()
            .request_delete_document_approval(RequestDeleteDocumentApprovalRequest {
                document_id,
                expected_revision,
                actor,
                nonce,
                verifier: self.approval_verifier,
                now_epoch_secs,
            })
    }

    pub fn delete_document_approved(
        &self,
        expected_revision: u64,
        document_id: &str,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<DocumentSummary, ApplicationError> {
        self.lifecycle()
            .delete_document_approved(DeleteDocumentApprovedRequest {
                expected_revision,
                document_id,
                actor,
                approval_token,
                verifier: self.approval_verifier,
                now_epoch_secs,
            })
    }

    pub fn create_from_sample(
        &self,
        req: CreateFromSampleRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<SampleDocumentOutcome, ApplicationError> {
        self.samples
            .create_from_sample(&self.lifecycle(), req, actor, now_epoch_secs)
    }

    pub fn create_from_sample_create_only(
        &self,
        req: CreateFromSampleRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<SampleDocumentOutcome, ApplicationError> {
        self.samples
            .create_from_sample_create_only(&self.lifecycle(), req, actor, now_epoch_secs)
    }

    pub fn reset_example_document(
        &self,
        document_id: &str,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<SampleDocumentOutcome, ApplicationError> {
        self.samples
            .reset_example_document(&self.lifecycle(), document_id, actor, now_epoch_secs)
    }

    pub fn save_document_copy(
        &self,
        document_id: &str,
        title: Option<&str>,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<SampleDocumentOutcome, ApplicationError> {
        self.samples.save_document_copy(
            &self.lifecycle(),
            document_id,
            title,
            actor,
            now_epoch_secs,
        )
    }

    pub fn import_yaml_or_json(
        &self,
        req: ImportYamlOrJsonRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<ImportYamlOrJsonOutcome, ApplicationError> {
        DocumentImportService::new(Arc::clone(self.catalog)).import_yaml_or_json(
            Some(&self.lifecycle()),
            req,
            actor,
            now_epoch_secs,
        )
    }
}

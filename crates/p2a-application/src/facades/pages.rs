//! Narrow multi-page CRUD domain facade & inbound port trait (`S2-2`, `S2-7`).

use std::sync::Arc;

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalToken, ApprovalTokenVerifierPort, AuditLogPort,
    DocumentReadPort, DocumentWritePort, EntropySourcePort, HistoryCursorPort, PolicyPort,
    VersionSnapshotPort, WorkspaceLeasePort,
};
use p2a_schema::{fingerprint_topology, ArchitectureDocument, FlowDirection};

use super::document_command_port::DeletePageWithApprovalRequest;
use crate::ai_service::approval_tokens::{ApprovalTokenService, IssueActionTokenRequest};
use crate::catalog_service::CatalogService;
use crate::catalog_service::ValidationService;
use crate::workspace_policy::audit_trail::AuditSequenceCounter;
use crate::workspace_service::{
    build_validated_page_change_preview, delete_page_proposal_id, DeletePageRequest,
    DocumentLifecycleService, PageMutationResult, PageService,
};
pub use crate::workspace_service::{
    PageChangePreviewOutcome, PageChangePreviewRequest, PagePreviewAction,
};
use crate::ApplicationError;

/// Narrow inbound port for page CRUD commands (`S2-2`).
pub trait PageCommandPort {
    fn add_page(
        &self,
        document_id: &str,
        expected_revision: u64,
        name: &str,
        direction: Option<FlowDirection>,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<PageMutationResult, ApplicationError>;

    fn rename_page(
        &self,
        document_id: &str,
        expected_revision: u64,
        page_id: &str,
        name: &str,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<PageMutationResult, ApplicationError>;

    fn delete_page_with_approval(
        &self,
        req: DeletePageWithApprovalRequest<'_>,
    ) -> Result<PageMutationResult, ApplicationError>;
}

/// Cohesive facade for multi-page CRUD operations (`S2-2`, `S2-7`).
#[derive(Clone)]
pub struct PageCommands<'a> {
    pub(crate) catalog: &'a Arc<CatalogService>,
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

impl std::fmt::Debug for PageCommands<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PageCommands").finish()
    }
}

impl<'a> PageCommands<'a> {
    fn pages(&self) -> PageService<'a> {
        PageService::new(
            DocumentLifecycleService::new(
                self.doc_reads,
                self.doc_writes,
                self.history_cursor,
                self.versions,
                self.audit,
                self.policy,
                self.entropy,
            )
            .with_workspace_lease(self.workspace_lease)
            .with_audit_counter(Arc::clone(self.audit_seq)),
        )
    }

    pub fn add_page(
        &self,
        document_id: &str,
        expected_revision: u64,
        name: &str,
        direction: Option<FlowDirection>,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<PageMutationResult, ApplicationError> {
        self.pages().add_page(
            document_id,
            expected_revision,
            name,
            direction,
            actor,
            now_epoch_secs,
        )
    }

    pub fn preview_page_change(
        &self,
        doc: &ArchitectureDocument,
        req: &PageChangePreviewRequest<'_>,
    ) -> Result<PageChangePreviewOutcome, ApplicationError> {
        let validator = ValidationService::new(Arc::clone(self.catalog));
        build_validated_page_change_preview(doc, req, &validator)
    }

    pub fn rename_page(
        &self,
        document_id: &str,
        expected_revision: u64,
        page_id: &str,
        name: &str,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<PageMutationResult, ApplicationError> {
        self.pages().rename_page(
            document_id,
            expected_revision,
            page_id,
            name,
            actor,
            now_epoch_secs,
        )
    }

    pub fn delete_page_with_approval(
        &self,
        req: DeletePageWithApprovalRequest<'_>,
    ) -> Result<PageMutationResult, ApplicationError> {
        let is_non_human = matches!(
            req.actor,
            ApprovalActor::McpAgent { .. } | ApprovalActor::AiAssistant
        );
        let resolved_token = match req.approval_token {
            Some(tok) => Some(tok.clone()),
            None if req.approve_non_empty && !is_non_human => self.mint_delete_page_token(
                req.document_id,
                req.expected_revision,
                req.page_id,
                req.actor,
                req.now_epoch_secs,
            )?,
            None => None,
        };
        self.pages().delete_page(DeletePageRequest {
            document_id: req.document_id,
            expected_revision: req.expected_revision,
            page_id: req.page_id,
            actor: req.actor,
            approval_token: resolved_token.as_ref(),
            verifier: self.approval_verifier,
            now_epoch_secs: req.now_epoch_secs,
        })
    }

    fn mint_delete_page_token(
        &self,
        document_id: &str,
        expected_revision: u64,
        page_id: &str,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<Option<ApprovalToken>, ApplicationError> {
        let Some(live_doc) = self.doc_reads.get_document(document_id)? else {
            return Ok(None);
        };
        if live_doc.document_revision != expected_revision || live_doc.pages.len() <= 1 {
            return Ok(None);
        }
        let Some(page) = live_doc.pages.iter().find(|p| p.id == page_id) else {
            return Ok(None);
        };
        let non_empty = !page.topology.containers.is_empty()
            || !page.topology.nodes.is_empty()
            || !page.topology.edges.is_empty();
        if !non_empty {
            return Ok(None);
        }
        let live_fp = fingerprint_topology(&live_doc)?;
        let nonce = hex::encode(self.entropy.random_nonce_128()?);
        ApprovalTokenService::issue_signed_action_token_req(
            IssueActionTokenRequest {
                proposal_id: &delete_page_proposal_id(page_id),
                action: ApprovalAction::DeleteContainerWithChildren,
                actor: actor.clone(),
                document_id,
                expected_revision,
                topology_fingerprint: &live_fp,
                now_epoch_secs,
                ttl_secs: 300,
                nonce,
            },
            self.approval_verifier,
        )
        .map(Some)
    }
}

impl PageCommandPort for PageCommands<'_> {
    fn add_page(
        &self,
        document_id: &str,
        expected_revision: u64,
        name: &str,
        direction: Option<FlowDirection>,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<PageMutationResult, ApplicationError> {
        Self::add_page(
            self,
            document_id,
            expected_revision,
            name,
            direction,
            actor,
            now_epoch_secs,
        )
    }

    fn rename_page(
        &self,
        document_id: &str,
        expected_revision: u64,
        page_id: &str,
        name: &str,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<PageMutationResult, ApplicationError> {
        Self::rename_page(
            self,
            document_id,
            expected_revision,
            page_id,
            name,
            actor,
            now_epoch_secs,
        )
    }

    fn delete_page_with_approval(
        &self,
        req: DeletePageWithApprovalRequest<'_>,
    ) -> Result<PageMutationResult, ApplicationError> {
        Self::delete_page_with_approval(self, req)
    }
}

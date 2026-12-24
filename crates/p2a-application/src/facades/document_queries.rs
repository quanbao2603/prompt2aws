//! Narrow read-only document query facade and canvas atomic edit & topology patch approval
//! methods on [`DocumentCommands`] (`S2-2`).

use std::sync::Arc;

use p2a_ports::{
    ApprovalAction, ApprovalActor, ApprovalToken, CancellationCheck, DocumentReadPort,
    DocumentSummary, PortError, WorkspaceWatermarkPort,
};
use p2a_schema::catalog::CatalogIconEntry;
use p2a_schema::patch::{TopologyOperation, TopologyPatch};
use p2a_schema::{
    fingerprint_topology, ArchitectureDocument, ArchitecturePage, LayoutPatch, ValidationReport,
};
use p2a_validator::ValidatorOptions;

use super::document_command_port::ApplyTopologyPatchWithApprovalRequest;
use super::document_commands::DocumentCommands;
use crate::ai_service::approval_tokens::{ApprovalTokenService, IssueActionTokenRequest};
use crate::catalog_metadata::CatalogMetadataResponse;
use crate::catalog_service::ValidationService;
use crate::catalog_service::{CatalogService, CatalogSummaryInfo};
use crate::workspace_policy::workspace_watch::WorkspaceChangeWatchService;
use crate::workspace_service::sample_service::{SampleDocumentService, SampleTemplateSpec};
use crate::workspace_service::{
    count_container_descendants, AddElementRequest, AddElementResult, ApplyLayoutCommandResult,
    ApplyTopologyCommandRequest, ApplyTopologyCommandResult, AutoLayoutRequest, AutoLayoutResult,
    CanvasEditService, DuplicateElementsRequest, DuplicateElementsResult, MoveNodeParentRequest,
    MoveNodeParentResult,
};
use crate::ApplicationError;

/// Narrow inbound port for read-only document, sample, validation, and catalog queries (`S2-2`).
pub trait DocumentQueryPort {
    fn list_documents(&self) -> Result<Vec<DocumentSummary>, ApplicationError>;
    fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, ApplicationError>;
    fn resolve_sample(&self, key: &str) -> Option<SampleTemplateSpec>;
    fn search_catalog(&self, query: &str, limit: usize) -> Vec<CatalogIconEntry>;
    fn catalog_metadata(&self) -> CatalogMetadataResponse;
    fn validate_document(
        &self,
        doc: &ArchitectureDocument,
        options: ValidatorOptions,
    ) -> ValidationReport;
    fn workspace_change_watermark(&self) -> Result<(u64, u64), ApplicationError>;
}

/// Cohesive read-only facade for documents, samples, catalog queries, validation, and watch watermarks (`S2-2`).
#[derive(Clone)]
pub struct DocumentQueries<'a> {
    pub(crate) catalog: &'a Arc<CatalogService>,
    pub(crate) validator: &'a ValidationService,
    pub(crate) doc_reads: &'a dyn DocumentReadPort,
    pub(crate) watermark: Option<&'a Arc<dyn WorkspaceWatermarkPort>>,
}

impl std::fmt::Debug for DocumentQueries<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocumentQueries").finish()
    }
}

impl DocumentQueries<'_> {
    pub fn list_documents(&self) -> Result<Vec<DocumentSummary>, ApplicationError> {
        self.doc_reads
            .list_documents()
            .map_err(ApplicationError::Port)
    }

    pub fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, ApplicationError> {
        self.doc_reads
            .get_document(id)
            .map_err(ApplicationError::Port)
    }

    pub fn resolve_sample(&self, key: &str) -> Option<SampleTemplateSpec> {
        SampleDocumentService::resolve_sample(key)
    }

    pub fn list_sample_keys(&self) -> &'static [&'static str] {
        crate::sample_templates::CANONICAL_SAMPLE_KEYS
    }

    pub fn list_sample_templates(
        &self,
    ) -> Vec<crate::workspace_service::sample_catalog::SampleTemplateCatalogEntry> {
        let snap = self.catalog.snapshot();
        crate::workspace_service::sample_catalog::list_sample_template_catalog_with_catalog(Some(
            &snap,
        ))
    }

    pub fn search_catalog(&self, query: &str, limit: usize) -> Vec<CatalogIconEntry> {
        self.catalog.search_or_browse(query, limit)
    }

    pub fn catalog_metadata(&self) -> CatalogMetadataResponse {
        self.catalog.metadata()
    }

    pub fn catalog_summary(&self) -> CatalogSummaryInfo {
        self.catalog.summary()
    }

    pub fn validate_document(
        &self,
        doc: &ArchitectureDocument,
        options: ValidatorOptions,
    ) -> ValidationReport {
        self.validator.validate_document(doc, options)
    }

    /// Returns a [`WorkspaceChangeWatchService`] when backed by [`WorkspaceWatermarkPort`].
    pub fn watch_service(&self) -> Option<WorkspaceChangeWatchService> {
        self.watermark
            .map(|w| WorkspaceChangeWatchService::new(Arc::clone(w)))
    }

    pub fn workspace_change_watermark(&self) -> Result<(u64, u64), ApplicationError> {
        let Some(svc) = self.watch_service() else {
            return Err(ApplicationError::Port(PortError::not_supported(
                "workspace change watermark port is not configured",
            )));
        };
        svc.current_watermark()
    }
}

impl DocumentQueryPort for DocumentQueries<'_> {
    fn list_documents(&self) -> Result<Vec<DocumentSummary>, ApplicationError> {
        Self::list_documents(self)
    }

    fn get_document(&self, id: &str) -> Result<Option<ArchitectureDocument>, ApplicationError> {
        Self::get_document(self, id)
    }

    fn resolve_sample(&self, key: &str) -> Option<SampleTemplateSpec> {
        Self::resolve_sample(self, key)
    }

    fn search_catalog(&self, query: &str, limit: usize) -> Vec<CatalogIconEntry> {
        Self::search_catalog(self, query, limit)
    }

    fn catalog_metadata(&self) -> CatalogMetadataResponse {
        Self::catalog_metadata(self)
    }

    fn validate_document(
        &self,
        doc: &ArchitectureDocument,
        options: ValidatorOptions,
    ) -> ValidationReport {
        Self::validate_document(self, doc, options)
    }

    fn workspace_change_watermark(&self) -> Result<(u64, u64), ApplicationError> {
        Self::workspace_change_watermark(self)
    }
}

impl<'a> DocumentCommands<'a> {
    pub fn add_element_atomic(
        &self,
        document_id: &str,
        req: &AddElementRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<AddElementResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        CanvasEditService::new(self.lifecycle()).add_element_atomic(
            document_id,
            req,
            &snap,
            actor,
            now_epoch_secs,
            cancel,
        )
    }

    pub fn auto_layout_atomic(
        &self,
        document_id: &str,
        req: &AutoLayoutRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<AutoLayoutResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        CanvasEditService::new(self.lifecycle()).auto_layout_atomic(
            document_id,
            req,
            &snap,
            actor,
            now_epoch_secs,
            cancel,
        )
    }

    pub fn move_node_parent_atomic(
        &self,
        document_id: &str,
        req: &MoveNodeParentRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<MoveNodeParentResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        CanvasEditService::new(self.lifecycle()).move_node_parent_atomic(
            document_id,
            req,
            &snap,
            actor,
            now_epoch_secs,
            cancel,
        )
    }

    pub fn duplicate_elements_atomic(
        &self,
        document_id: &str,
        req: &DuplicateElementsRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<DuplicateElementsResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        CanvasEditService::new(self.lifecycle()).duplicate_elements_atomic(
            document_id,
            req,
            &snap,
            actor,
            now_epoch_secs,
            cancel,
        )
    }

    pub fn apply_layout_command(
        &self,
        document_id: &str,
        expected_revision: u64,
        patch: &LayoutPatch,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
    ) -> Result<ApplyLayoutCommandResult, ApplicationError> {
        CanvasEditService::new(self.lifecycle()).apply_layout_command(
            document_id,
            expected_revision,
            patch,
            actor,
            now_epoch_secs,
        )
    }

    pub fn apply_topology_command(
        &self,
        document_id: &str,
        expected_revision: u64,
        patch: &TopologyPatch,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<ApplyTopologyCommandResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        CanvasEditService::new(self.lifecycle()).apply_topology_command(
            ApplyTopologyCommandRequest {
                document_id,
                expected_revision,
                patch,
                catalog: &snap,
                actor,
                approval_token,
                verifier: self.approval_verifier,
                now_epoch_secs,
            },
        )
    }

    pub fn apply_topology_patch_with_approval(
        &self,
        req: ApplyTopologyPatchWithApprovalRequest<'_>,
    ) -> Result<ApplyTopologyCommandResult, ApplicationError> {
        let is_non_human = matches!(
            req.actor,
            ApprovalActor::McpAgent { .. } | ApprovalActor::AiAssistant
        );
        let resolved_token = match req.approval_token {
            Some(tok) => Some(tok.clone()),
            None if !is_non_human => self.mint_topology_patch_token(
                req.document_id,
                req.expected_revision,
                req.patch,
                req.actor,
                req.approve_destructive,
                req.now_epoch_secs,
            )?,
            None => None,
        };
        self.apply_topology_command(
            req.document_id,
            req.expected_revision,
            req.patch,
            req.actor,
            resolved_token.as_ref(),
            req.now_epoch_secs,
        )
    }

    fn mint_topology_patch_token(
        &self,
        document_id: &str,
        expected_revision: u64,
        patch: &TopologyPatch,
        actor: &ApprovalActor,
        approve_destructive: bool,
        now_epoch_secs: u64,
    ) -> Result<Option<ApprovalToken>, ApplicationError> {
        let Some(live_doc) = self.doc_reads.get_document(document_id)? else {
            return Ok(None);
        };
        let Some(page) = live_doc.pages.iter().find(|p| p.id == patch.target_page_id) else {
            return Ok(None);
        };
        let Some(action) = confirmed_destructive_delete_action(page, patch, approve_destructive)
        else {
            return Ok(None);
        };
        let live_fp = fingerprint_topology(&live_doc)?;
        let nonce = hex::encode(self.entropy.random_nonce_128()?);
        ApprovalTokenService::issue_signed_action_token_req(
            IssueActionTokenRequest {
                proposal_id: &patch.source.request_id,
                action,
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

fn confirmed_destructive_delete_action(
    page: &ArchitecturePage,
    patch: &TopologyPatch,
    approve_destructive: bool,
) -> Option<ApprovalAction> {
    let (mut need_container, mut need_node, mut all_confirmed) = (false, false, true);
    for op in &patch.operations {
        match op {
            TopologyOperation::DeleteContainer { id, cascade }
                if count_container_descendants(&page.topology, id) > 0 =>
            {
                need_container = true;
                all_confirmed &= *cascade || approve_destructive;
            }
            TopologyOperation::DeleteNode { id, cascade }
                if page
                    .topology
                    .edges
                    .iter()
                    .any(|e| e.from == *id || e.to == *id) =>
            {
                need_node = true;
                all_confirmed &= *cascade || approve_destructive;
            }
            _ => {}
        }
    }
    if !all_confirmed {
        None
    } else if need_container {
        Some(ApprovalAction::DeleteContainerWithChildren)
    } else if need_node {
        Some(ApprovalAction::DeleteNodeWithEdges)
    } else {
        None
    }
}

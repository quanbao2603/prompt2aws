//! Use-case facade methods on `PureAppServices` and `AppServices`.

use p2a_ai::AiProgressSink;
use p2a_export::{DrawioImportOptions, NoIconAssets};
use p2a_ports::{
    AiProviderPort, ApprovalActor, ApprovalToken, CancellationCheck, CloudDiscoveryTargetRequest,
    DiscoveryRequest, DocumentHistoryState, DocumentVersionSummary, WorkspaceIacFileEntry,
    MAX_IAC_DIR_DEPTH, MAX_IAC_LIST_FILES,
};
use p2a_schema::ArchitectureDocument;
use p2a_validator::ValidatorOptions;

use super::{AppServices, PureAppServices};
use crate::ai_service::{
    AiArchitectureService, AiProposalPreview, AskArchitectureRequest, AskArchitectureResponse,
    CommitProposalResult, GenerateTopologyRequest, PatchTopologyRequest,
};
use crate::cloud_service::{CloudDiscoveryService, DiscoveryPreview};
use crate::drift_sync::{
    DriftComparePathOutcome, DriftComparePathRequest, DriftSyncApplyOutcome, DriftSyncApplyRequest,
};
use crate::governance_service::IacImportPreviewBundle;
use crate::workspace_service::{
    AddElementRequest, AddElementResult, AutoLayoutRequest, AutoLayoutResult,
    DuplicateElementsRequest, DuplicateElementsResult, MoveNodeParentRequest, MoveNodeParentResult,
    UndoRedoResult,
};
use crate::{
    ApplicationError, DocumentExportRequest, DocumentExportResult, ExportArchitectureRequest,
    ExportArchitectureResult, ExportArchitectureService, ImportArchitectureResult,
    ImportArchitectureService, LayoutService, RenderArchitectureRequest, RenderArchitectureResult,
};

impl PureAppServices {
    /// Validates and lays out `doc` against the live catalog snapshot with cooperative cancellation.
    pub fn render_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        LayoutService::new(&snap).render_architecture_cancellable(doc, request, cancel)
    }

    /// Validates, lays out, and exports `doc` in pure metadata-only mode (`NoIconAssets`).
    pub fn export_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        ExportArchitectureService::new(&snap).export_cancellable(
            doc,
            request,
            &NoIconAssets,
            cancel,
        )
    }

    /// Exports `doc` as canonical YAML/JSON or multi-page Draw.io XML (`WLP-4`).
    pub fn export_document(
        &self,
        doc: &ArchitectureDocument,
        request: &DocumentExportRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        ExportArchitectureService::new(&snap).export_document(doc, request, cancel)
    }

    /// Imports an IaC payload as a preview with best-effort multi-page layout (`WLP-4`).
    pub fn import_iac_preview_with_layout(
        &self,
        source_kind: &str,
        source_id: &str,
        content: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<IacImportPreviewBundle, ApplicationError> {
        let snap = self.catalog.snapshot();
        self.governance.import_iac_preview_with_layout(
            &snap,
            source_kind,
            source_id,
            content,
            cancel,
        )
    }

    /// Imports a Draw.io XML payload as a non-mutating validated canonical preview.
    pub fn import_drawio_preview(
        &self,
        bytes: &[u8],
        options: &DrawioImportOptions,
        validator_options: ValidatorOptions,
    ) -> Result<ImportArchitectureResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        ImportArchitectureService::new(&snap).import_drawio(bytes, options, validator_options)
    }
}

impl AppServices {
    /// Atomically adds a catalog service/resource node (with optional quick-connect edge) OR an
    /// AWS container, optionally pins ONLY the added element, and commits in 1 revision/version.
    pub fn add_element_atomic(
        &self,
        document_id: &str,
        req: &AddElementRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<AddElementResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        self.workspace()
            .add_element_atomic(document_id, req, &snap, actor, now_epoch_secs, cancel)
    }

    /// Atomically adopts visually contained elements into their innermost AWS-scope-valid
    /// enclosing container, clears `layout_overrides`, and commits fresh layout in 1 revision.
    pub fn auto_layout_atomic(
        &self,
        document_id: &str,
        req: &AutoLayoutRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<AutoLayoutResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        self.workspace()
            .auto_layout_atomic(document_id, req, &snap, actor, now_epoch_secs, cancel)
    }

    /// Atomically reparents a node into `new_parent_id` (or page root) with AWS scope + layout checks.
    pub fn move_node_parent_atomic(
        &self,
        document_id: &str,
        req: &MoveNodeParentRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<MoveNodeParentResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        self.workspace().move_node_parent_atomic(
            document_id,
            req,
            &snap,
            actor,
            now_epoch_secs,
            cancel,
        )
    }

    /// Atomically duplicates selected elements or pastes a canonical clipboard snapshot in 1 revision.
    pub fn duplicate_elements_atomic(
        &self,
        document_id: &str,
        req: &DuplicateElementsRequest,
        actor: &ApprovalActor,
        now_epoch_secs: u64,
        cancel: &dyn CancellationCheck,
    ) -> Result<DuplicateElementsResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        self.workspace().duplicate_elements_atomic(
            document_id,
            req,
            &snap,
            actor,
            now_epoch_secs,
            cancel,
        )
    }

    /// Validates and lays out `doc` against the live `CatalogService` snapshot.
    pub fn render_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &RenderArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<RenderArchitectureResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        LayoutService::new(&snap).render_architecture_cancellable(doc, request, cancel)
    }

    /// Validates, lays out, and exports `doc` using the live catalog snapshot and verified local icons.
    pub fn export_architecture(
        &self,
        doc: &ArchitectureDocument,
        request: &ExportArchitectureRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<ExportArchitectureResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        let assets = self.catalog.icon_asset_provider();
        ExportArchitectureService::new(&snap).export_cancellable(doc, request, &assets, cancel)
    }

    /// Exports `doc` as canonical YAML/JSON or multi-page Draw.io XML (`WLP-4`).
    pub fn export_document(
        &self,
        doc: &ArchitectureDocument,
        request: &DocumentExportRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<DocumentExportResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        ExportArchitectureService::new(&snap).export_document(doc, request, cancel)
    }

    /// Imports an IaC payload as a preview with best-effort multi-page layout (`WLP-4`).
    pub fn import_iac_preview_with_layout(
        &self,
        source_kind: &str,
        source_id: &str,
        content: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<IacImportPreviewBundle, ApplicationError> {
        let snap = self.catalog.snapshot();
        self.governance.import_iac_preview_with_layout(
            &snap,
            source_kind,
            source_id,
            content,
            cancel,
        )
    }

    /// Imports a Draw.io XML payload as a non-mutating validated canonical preview.
    pub fn import_drawio_preview(
        &self,
        bytes: &[u8],
        options: &DrawioImportOptions,
        validator_options: ValidatorOptions,
    ) -> Result<ImportArchitectureResult, ApplicationError> {
        self.samples
            .import_drawio_preview(bytes, options, validator_options)
    }

    /// Generates an AI architecture preview using the live catalog snapshot (never auto-commits).
    pub async fn generate_topology_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        req: &GenerateTopologyRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<AiProposalPreview, ApplicationError> {
        let snap = self.catalog.snapshot();
        AiArchitectureService::new(&snap, self.policy.as_ref())
            .generate_topology_with_progress(provider, req, cancel, progress)
            .await
    }

    /// Generates an AI semantic patch preview against `base_doc` using the live catalog snapshot.
    pub async fn patch_topology_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        base_doc: &ArchitectureDocument,
        req: &PatchTopologyRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<AiProposalPreview, ApplicationError> {
        let snap = self.catalog.snapshot();
        AiArchitectureService::new(&snap, self.policy.as_ref())
            .patch_topology_with_progress(provider, base_doc, req, cancel, progress)
            .await
    }

    /// Answers an architecture question read-only against a loaded `base_doc` (never mutates).
    pub async fn ask_architecture_question_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        base_doc: &ArchitectureDocument,
        req: &AskArchitectureRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<AskArchitectureResponse, ApplicationError> {
        let snap = self.catalog.snapshot();
        AiArchitectureService::new(&snap, self.policy.as_ref())
            .ask_question_with_progress(provider, base_doc, req, cancel, progress)
            .await
    }

    /// Loads `req.document_id` read-only and answers an architecture question (`WL-4`).
    pub async fn ask_architecture_question(
        &self,
        provider: &dyn AiProviderPort,
        req: &AskArchitectureRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<AskArchitectureResponse, ApplicationError> {
        let doc = self
            .workspace()
            .open_document(&req.document_id)?
            .ok_or_else(|| ApplicationError::NotFound {
                code: "NOT_FOUND",
                message: format!("document '{}' not found", req.document_id),
            })?;
        self.ask_architecture_question_with_progress(provider, &doc, req, cancel, progress)
            .await
    }

    /// Signs an `ApprovalToken` for an AI proposal preview using the wired `ApprovalTokenVerifierPort`.
    pub fn issue_signed_ai_token(
        &self,
        preview: &AiProposalPreview,
        actor: ApprovalActor,
    ) -> Result<ApprovalToken, ApplicationError> {
        AiArchitectureService::issue_signed_approval_token(
            preview,
            actor,
            self.approval_verifier.as_ref(),
        )
    }

    /// Commits a human-approved AI proposal using the live catalog, CAS persistence, and HMAC verifier.
    #[allow(clippy::too_many_arguments)]
    pub fn commit_approved_proposal(
        &self,
        document_id: &str,
        preview: &AiProposalPreview,
        expected_revision: u64,
        expected_topology_fingerprint: String,
        actor: ApprovalActor,
        approval_token: Option<ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<(CommitProposalResult, DocumentVersionSummary), ApplicationError> {
        let snap = self.catalog.snapshot();
        let ai_svc = AiArchitectureService::new(&snap, self.policy.as_ref());
        self.workspace().commit_approved_proposal(
            &ai_svc,
            document_id,
            preview,
            expected_revision,
            expected_topology_fingerprint,
            actor,
            approval_token,
            self.approval_verifier.as_ref(),
            now_epoch_secs,
        )
    }

    /// Runs read-only cloud/MiniStack/mock discovery via `CloudDiscoveryFactoryPort` and returns
    /// a validated, non-mutating `DiscoveryPreview` (`requires_approval = true`).
    pub async fn discover_cloud_preview(
        &self,
        target_req: &CloudDiscoveryTargetRequest,
        discovery_req: DiscoveryRequest,
        existing_doc: Option<&ArchitectureDocument>,
        document_id: &str,
        cancel: &dyn CancellationCheck,
    ) -> Result<DiscoveryPreview, ApplicationError> {
        let adapter = self
            .cloud_discovery_factory
            .build_discovery(target_req)
            .map_err(ApplicationError::Port)?;
        let snap = self.catalog.snapshot();
        CloudDiscoveryService::new(&snap)
            .discover_preview(
                adapter.as_ref(),
                discovery_req,
                existing_doc,
                document_id,
                cancel,
            )
            .await
    }

    /// Lists allowlisted workspace IaC files safely (`WL-5` / 5C).
    pub fn list_workspace_iac_files(&self) -> Result<Vec<WorkspaceIacFileEntry>, ApplicationError> {
        self.workspace_iac
            .list_iac_files(MAX_IAC_LIST_FILES, MAX_IAC_DIR_DEPTH)
            .map_err(ApplicationError::Port)
    }

    /// Compares diagram vs a workspace-relative IaC file and records an approval-gated drift proposal.
    pub fn compare_drift_from_workspace_path(
        &self,
        req: &DriftComparePathRequest,
    ) -> Result<DriftComparePathOutcome, ApplicationError> {
        self.runtime_runs
            .compare_drift_from_workspace_path(self.workspace_iac.as_ref(), req)
    }

    /// Applies an approved `drift_sync_proposal` (`iac_to_diagram` or `diagram_to_iac`).
    pub fn apply_drift_sync(
        &self,
        req: &DriftSyncApplyRequest,
    ) -> Result<DriftSyncApplyOutcome, ApplicationError> {
        self.runtime_runs
            .apply_drift_sync(self.workspace_iac.as_ref(), req)
    }

    /// Returns the document's version list combined with its persistent logical undo/redo cursor (`F-R17-06`).
    pub fn get_history_state(
        &self,
        document_id: &str,
    ) -> Result<DocumentHistoryState, ApplicationError> {
        self.workspace().get_history_state(document_id)
    }

    /// Steps one logical version backward along the persistent parent chain (`F-R17-06`).
    pub fn undo_document(
        &self,
        document_id: &str,
        expected_revision: u64,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<UndoRedoResult, ApplicationError> {
        self.workspace().undo_document(
            document_id,
            expected_revision,
            actor,
            approval_token,
            self.approval_verifier.as_ref(),
            now_epoch_secs,
        )
    }

    /// Steps one logical version forward along the persistent redo stack (`F-R17-06`).
    pub fn redo_document(
        &self,
        document_id: &str,
        expected_revision: u64,
        actor: &ApprovalActor,
        approval_token: Option<&ApprovalToken>,
        now_epoch_secs: u64,
    ) -> Result<UndoRedoResult, ApplicationError> {
        self.workspace().redo_document(
            document_id,
            expected_revision,
            actor,
            approval_token,
            self.approval_verifier.as_ref(),
            now_epoch_secs,
        )
    }
}

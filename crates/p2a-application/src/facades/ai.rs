//! Narrow AI architecture, long-spec coordinator, wire patch, autofix preview, and chat facade (`S2-2`).

use std::sync::Arc;

use p2a_ai::AiProgressSink;
use p2a_ports::{
    AiDeltaSink, AiProbeResponse, AiProviderPort, ApprovalActor, ApprovalToken,
    ApprovalTokenVerifierPort, AuditLogPort, BoxFuture, CancellationCheck, ChatHistoryRepository,
    ChatMessageRecord, DocumentReadPort, DocumentVersionSummary, DocumentWritePort,
    EntropySourcePort, HistoryCursorPort, PolicyPort, ProposalLifecyclePort, VersionSnapshotPort,
    WorkspaceLeasePort,
};
use p2a_schema::ArchitectureDocument;

pub use super::ai_port::AiArchitectPort;
use super::requests::CommitApprovedProposalInput;

use crate::ai_service::{
    build_autofix_proposal_preview, prepare_wire_patch_proposal, redact_chat_text,
    AiArchitectureService, AiLongSpecRunConfig, AiLongSpecRunCoordinator, AiProposalPreview,
    AskArchitectureRequest, AskArchitectureResponse, CommitProposalRequest, CommitProposalResult,
    DistillSpecRequest, DistillSpecResponse, GenerateTopologyRequest, PatchTopologyRequest,
    PrepareWirePatchProposalRequest, WirePatchProposalOutcome,
};
use crate::app_services::NewChatTurn;
use crate::audit_trail::AuditSequenceCounter;
use crate::catalog_service::CatalogService;
use crate::governance_service::FindingAutoFixPreview;
use crate::model_profile::{
    ModelProfileService, ProbeModelRequest, ResolveAiProviderRequest, ResolvedAiProvider,
};
use crate::workspace_service::{
    CommitApprovedProposalRequest, DocumentLifecycleService, ProposalCommitService,
};
use crate::ApplicationError;

/// Cohesive facade for AI generation/patch, long-spec coordinator, autofix, wire-patch, and chat (`S2-2`).
#[derive(Clone)]
pub struct AiArchitectFacade<'a> {
    pub(crate) catalog: &'a Arc<CatalogService>,
    pub(crate) models: &'a ModelProfileService,
    pub(crate) proposal_lifecycle: &'a Arc<dyn ProposalLifecyclePort>,
    pub(crate) doc_reads: &'a dyn DocumentReadPort,
    pub(crate) doc_writes: &'a dyn DocumentWritePort,
    pub(crate) history_cursor: &'a dyn HistoryCursorPort,
    pub(crate) versions: &'a dyn VersionSnapshotPort,
    pub(crate) audit: &'a dyn AuditLogPort,
    pub(crate) chat_history: &'a dyn ChatHistoryRepository,
    pub(crate) policy: &'a dyn PolicyPort,
    pub(crate) approval_verifier: &'a dyn ApprovalTokenVerifierPort,
    pub(crate) workspace_lease: &'a dyn WorkspaceLeasePort,
    pub(crate) entropy: &'a dyn EntropySourcePort,
    pub(crate) audit_seq: &'a Arc<AuditSequenceCounter>,
}

impl std::fmt::Debug for AiArchitectFacade<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiArchitectFacade").finish()
    }
}

impl<'a> AiArchitectFacade<'a> {
    fn lifecycle(&self) -> DocumentLifecycleService<'a> {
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
        .with_audit_counter(Arc::clone(self.audit_seq))
    }

    pub fn long_spec_runs(&self) -> AiLongSpecRunCoordinator<'a> {
        AiLongSpecRunCoordinator::from_config(AiLongSpecRunConfig {
            proposal_lifecycle: self.proposal_lifecycle.as_ref(),
            doc_reads: self.doc_reads,
            doc_writes: self.doc_writes,
            history_cursor: self.history_cursor,
            versions: self.versions,
            audit: self.audit,
            policy: self.policy,
            verifier: self.approval_verifier,
            catalog: self.catalog,
            entropy: self.entropy,
            audit_seq: self.audit_seq,
            workspace_lease: Some(self.workspace_lease),
        })
    }

    pub fn resolve_provider(
        &self,
        req: ResolveAiProviderRequest,
    ) -> Result<ResolvedAiProvider, ApplicationError> {
        self.models.resolve_provider_for_request(req)
    }

    pub async fn probe_model(
        &self,
        req: ProbeModelRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<AiProbeResponse, ApplicationError> {
        self.models.probe_provider(req, cancel).await
    }

    pub async fn generate_topology_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        req: &GenerateTopologyRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<AiProposalPreview, ApplicationError> {
        let snap = self.catalog.snapshot();
        AiArchitectureService::new(&snap, self.policy)
            .generate_topology_with_progress(provider, req, cancel, progress)
            .await
    }

    pub async fn patch_topology_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        base_doc: &ArchitectureDocument,
        req: &PatchTopologyRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<AiProposalPreview, ApplicationError> {
        let snap = self.catalog.snapshot();
        AiArchitectureService::new(&snap, self.policy)
            .patch_topology_with_progress(provider, base_doc, req, cancel, progress)
            .await
    }

    pub async fn ask_architecture_question_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        base_doc: &ArchitectureDocument,
        req: &AskArchitectureRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
        delta_sink: Option<Arc<dyn AiDeltaSink>>,
    ) -> Result<AskArchitectureResponse, ApplicationError> {
        let snap = self.catalog.snapshot();
        AiArchitectureService::new(&snap, self.policy)
            .ask_question_with_progress(provider, base_doc, req, cancel, progress, delta_sink)
            .await
    }

    pub async fn ask_architecture_question(
        &self,
        provider: &dyn AiProviderPort,
        req: &AskArchitectureRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<AskArchitectureResponse, ApplicationError> {
        let doc = self
            .doc_reads
            .get_document(&req.document_id)?
            .ok_or_else(|| ApplicationError::NotFound {
                code: "NOT_FOUND",
                message: format!("document '{}' not found", req.document_id),
            })?;
        self.ask_architecture_question_with_progress(provider, &doc, req, cancel, progress, None)
            .await
    }

    pub async fn distill_spec_with_progress(
        &self,
        provider: &dyn AiProviderPort,
        req: &DistillSpecRequest,
        cancel: &dyn CancellationCheck,
        progress: &dyn AiProgressSink,
    ) -> Result<DistillSpecResponse, ApplicationError> {
        let snap = self.catalog.snapshot();
        AiArchitectureService::new(&snap, self.policy)
            .distill_spec_with_progress(provider, req, cancel, progress)
            .await
    }

    pub fn issue_signed_ai_token(
        &self,
        preview: &AiProposalPreview,
        actor: ApprovalActor,
    ) -> Result<ApprovalToken, ApplicationError> {
        AiArchitectureService::issue_signed_approval_token(preview, actor, self.approval_verifier)
    }

    pub fn commit_approved_proposal(
        &self,
        req: CommitApprovedProposalInput<'_>,
    ) -> Result<(CommitProposalResult, DocumentVersionSummary), ApplicationError> {
        let snap = self.catalog.snapshot();
        let ai_svc = AiArchitectureService::new(&snap, self.policy);
        ProposalCommitService::new(self.lifecycle()).commit_approved_proposal(
            CommitApprovedProposalRequest {
                ai_service: &ai_svc,
                document_id: req.document_id,
                preview: req.preview,
                expected_revision: req.expected_revision,
                expected_topology_fingerprint: req.expected_topology_fingerprint,
                actor: req.actor,
                approval_token: req.approval_token,
                verifier: self.approval_verifier,
                now_epoch_secs: req.now_epoch_secs,
            },
        )
    }

    pub fn commit_ai_proposal_stateless(
        &self,
        current_doc: &ArchitectureDocument,
        preview: &AiProposalPreview,
        req: &CommitProposalRequest,
    ) -> Result<CommitProposalResult, ApplicationError> {
        let snap = self.catalog.snapshot();
        AiArchitectureService::new(&snap, self.policy).commit_proposal(
            current_doc,
            preview,
            req,
            self.approval_verifier,
        )
    }

    pub fn save_long_spec_preview(
        &self,
        preview: &AiProposalPreview,
    ) -> Result<(), ApplicationError> {
        self.long_spec_runs().save_long_spec_preview(preview)
    }

    pub fn save_long_spec_preview_with_actor(
        &self,
        preview: &AiProposalPreview,
        proposer_actor: Option<&ApprovalActor>,
    ) -> Result<(), ApplicationError> {
        self.long_spec_runs()
            .save_long_spec_preview_with_actor(preview, proposer_actor)
    }

    pub fn load_long_spec_preview(
        &self,
        proposal_id: &str,
        document_id: &str,
        now_epoch_secs: u64,
    ) -> Result<AiProposalPreview, ApplicationError> {
        self.long_spec_runs()
            .load_long_spec_preview(proposal_id, document_id, now_epoch_secs)
    }

    pub fn commit_long_spec_preview(
        &self,
        document_id: &str,
        proposal_id: &str,
        req: &CommitProposalRequest,
    ) -> Result<(CommitProposalResult, DocumentVersionSummary), ApplicationError> {
        self.long_spec_runs()
            .commit_long_spec_preview(document_id, proposal_id, req)
    }

    pub fn prepare_wire_patch_proposal(
        &self,
        req: &PrepareWirePatchProposalRequest,
    ) -> Result<WirePatchProposalOutcome, ApplicationError> {
        let snap = self.catalog.snapshot();
        prepare_wire_patch_proposal(&snap, req)
    }

    pub fn build_autofix_proposal_preview(
        &self,
        doc: &ArchitectureDocument,
        autofix: &FindingAutoFixPreview,
        proposal_id: String,
        nonce: String,
        now_epoch_secs: u64,
        ttl_secs: u64,
    ) -> Result<AiProposalPreview, ApplicationError> {
        build_autofix_proposal_preview(doc, autofix, proposal_id, nonce, now_epoch_secs, ttl_secs)
    }

    pub fn list_chat_messages(
        &self,
        document_id: &str,
        limit: usize,
    ) -> Result<Vec<ChatMessageRecord>, ApplicationError> {
        self.chat_history
            .list_messages(document_id, limit.clamp(1, 500))
            .map_err(ApplicationError::Port)
    }

    pub fn append_chat_turns(
        &self,
        document_id: &str,
        proposal_id: Option<&str>,
        model_id: Option<&str>,
        turns: &[NewChatTurn],
    ) -> Result<(), ApplicationError> {
        for turn in turns {
            let nonce = self.entropy.random_nonce_128()?;
            let message_id = format!("chat_{}", hex::encode(nonce));
            self.chat_history
                .append_message(&ChatMessageRecord {
                    message_id,
                    document_id: document_id.to_string(),
                    role: turn.role.clone(),
                    content_redacted: redact_chat_text(&turn.content),
                    proposal_id: proposal_id.map(str::to_string),
                    model_id: model_id.map(str::to_string),
                    created_at: turn.created_at,
                })
                .map_err(ApplicationError::Port)?;
        }
        Ok(())
    }

    pub fn clear_chat_messages(&self, document_id: &str) -> Result<usize, ApplicationError> {
        self.chat_history
            .clear_messages(document_id)
            .map_err(ApplicationError::Port)
    }
}

impl AiArchitectPort for AiArchitectFacade<'_> {
    fn resolve_provider(
        &self,
        req: ResolveAiProviderRequest,
    ) -> Result<ResolvedAiProvider, ApplicationError> {
        Self::resolve_provider(self, req)
    }

    fn probe_model<'a>(
        &'a self,
        req: ProbeModelRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiProbeResponse, ApplicationError>> {
        Box::pin(Self::probe_model(self, req, cancel))
    }

    fn generate_topology_with_progress<'a>(
        &'a self,
        provider: &'a dyn AiProviderPort,
        req: &'a GenerateTopologyRequest,
        cancel: &'a dyn CancellationCheck,
        progress: &'a dyn AiProgressSink,
    ) -> BoxFuture<'a, Result<AiProposalPreview, ApplicationError>> {
        Box::pin(Self::generate_topology_with_progress(
            self, provider, req, cancel, progress,
        ))
    }

    fn patch_topology_with_progress<'a>(
        &'a self,
        provider: &'a dyn AiProviderPort,
        base_doc: &'a ArchitectureDocument,
        req: &'a PatchTopologyRequest,
        cancel: &'a dyn CancellationCheck,
        progress: &'a dyn AiProgressSink,
    ) -> BoxFuture<'a, Result<AiProposalPreview, ApplicationError>> {
        Box::pin(Self::patch_topology_with_progress(
            self, provider, base_doc, req, cancel, progress,
        ))
    }

    fn ask_architecture_question<'a>(
        &'a self,
        provider: &'a dyn AiProviderPort,
        req: &'a AskArchitectureRequest,
        cancel: &'a dyn CancellationCheck,
        progress: &'a dyn AiProgressSink,
    ) -> BoxFuture<'a, Result<AskArchitectureResponse, ApplicationError>> {
        Box::pin(Self::ask_architecture_question(
            self, provider, req, cancel, progress,
        ))
    }

    fn distill_spec_with_progress<'a>(
        &'a self,
        provider: &'a dyn AiProviderPort,
        req: &'a DistillSpecRequest,
        cancel: &'a dyn CancellationCheck,
        progress: &'a dyn AiProgressSink,
    ) -> BoxFuture<'a, Result<DistillSpecResponse, ApplicationError>> {
        Box::pin(Self::distill_spec_with_progress(
            self, provider, req, cancel, progress,
        ))
    }

    fn list_chat_messages(
        &self,
        document_id: &str,
        limit: usize,
    ) -> Result<Vec<ChatMessageRecord>, ApplicationError> {
        Self::list_chat_messages(self, document_id, limit)
    }

    fn append_chat_turns(
        &self,
        document_id: &str,
        proposal_id: Option<&str>,
        model_id: Option<&str>,
        turns: &[NewChatTurn],
    ) -> Result<(), ApplicationError> {
        Self::append_chat_turns(self, document_id, proposal_id, model_id, turns)
    }

    fn clear_chat_messages(&self, document_id: &str) -> Result<usize, ApplicationError> {
        Self::clear_chat_messages(self, document_id)
    }
}

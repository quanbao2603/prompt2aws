//! Narrow inbound port trait for AI architecture generation, patching, QA, and chat (`S2-2`).

use p2a_ai::AiProgressSink;
use p2a_ports::{AiProbeResponse, AiProviderPort, BoxFuture, CancellationCheck, ChatMessageRecord};
use p2a_schema::ArchitectureDocument;

use crate::ai_service::{
    AiProposalPreview, AskArchitectureRequest, AskArchitectureResponse, DistillSpecRequest,
    DistillSpecResponse, GenerateTopologyRequest, PatchTopologyRequest,
};
use crate::app_services::NewChatTurn;
use crate::model_profile::{ResolveAiProviderRequest, ResolvedAiProvider};
use crate::ApplicationError;

/// Narrow inbound port for AI generation, patching, distillation, QA, and chat (`S2-2`).
pub trait AiArchitectPort {
    fn resolve_provider(
        &self,
        req: ResolveAiProviderRequest,
    ) -> Result<ResolvedAiProvider, ApplicationError>;

    fn probe_model<'a>(
        &'a self,
        req: crate::model_profile::ProbeModelRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiProbeResponse, ApplicationError>>;

    fn generate_topology_with_progress<'a>(
        &'a self,
        provider: &'a dyn AiProviderPort,
        req: &'a GenerateTopologyRequest,
        cancel: &'a dyn CancellationCheck,
        progress: &'a dyn AiProgressSink,
    ) -> BoxFuture<'a, Result<AiProposalPreview, ApplicationError>>;

    fn patch_topology_with_progress<'a>(
        &'a self,
        provider: &'a dyn AiProviderPort,
        base_doc: &'a ArchitectureDocument,
        req: &'a PatchTopologyRequest,
        cancel: &'a dyn CancellationCheck,
        progress: &'a dyn AiProgressSink,
    ) -> BoxFuture<'a, Result<AiProposalPreview, ApplicationError>>;

    fn ask_architecture_question<'a>(
        &'a self,
        provider: &'a dyn AiProviderPort,
        req: &'a AskArchitectureRequest,
        cancel: &'a dyn CancellationCheck,
        progress: &'a dyn AiProgressSink,
    ) -> BoxFuture<'a, Result<AskArchitectureResponse, ApplicationError>>;

    fn distill_spec_with_progress<'a>(
        &'a self,
        provider: &'a dyn AiProviderPort,
        req: &'a DistillSpecRequest,
        cancel: &'a dyn CancellationCheck,
        progress: &'a dyn AiProgressSink,
    ) -> BoxFuture<'a, Result<DistillSpecResponse, ApplicationError>>;

    fn list_chat_messages(
        &self,
        document_id: &str,
        limit: usize,
    ) -> Result<Vec<ChatMessageRecord>, ApplicationError>;

    fn append_chat_turns(
        &self,
        document_id: &str,
        proposal_id: Option<&str>,
        model_id: Option<&str>,
        turns: &[NewChatTurn],
    ) -> Result<(), ApplicationError>;

    fn clear_chat_messages(&self, document_id: &str) -> Result<usize, ApplicationError>;
}

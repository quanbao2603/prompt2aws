//! Narrow AI architecture port trait and authentication, BYOK secret, and custom model-profile facade (`S2-2`).

use p2a_ai::AiProgressSink;
use p2a_ports::{
    AiProbeResponse, AiProviderPort, BoxFuture, CancellationCheck, ChatMessageRecord,
    EntropySourcePort, SecretReader, SecretString, SecretWriter, SessionModelProfile,
    BUILTIN_AI_PROVIDERS,
};
use p2a_schema::ArchitectureDocument;
use p2a_security_core::ApprovalTokenGuard;

use crate::ai_service::model_profile::{
    byok_provider_secret_key, AuthDeleteOutcome, ByokStatus, ModelProfileService,
    ProbeModelRequest, ResolveAiProviderRequest, ResolvedAiProvider, SaveModelProfileRequest,
};
use crate::ai_service::{
    AiProposalPreview, AskArchitectureRequest, AskArchitectureResponse, BuildIntentResolution,
    DistillSpecRequest, DistillSpecResponse, GenerateTopologyRequest, PatchTopologyRequest,
    ResolveBuildIntentRequest,
};
use crate::app_services::NewChatTurn;
use crate::ApplicationError;

/// Narrow inbound port for AI generation, patching, distillation, QA, and chat (`S2-2`).
pub trait AiArchitectPort {
    fn resolve_provider(
        &self,
        req: ResolveAiProviderRequest,
    ) -> Result<ResolvedAiProvider, ApplicationError>;

    fn probe_model<'a>(
        &'a self,
        req: ProbeModelRequest,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<AiProbeResponse, ApplicationError>>;

    fn resolve_build_intent<'a>(
        &'a self,
        provider: &'a dyn AiProviderPort,
        req: &'a ResolveBuildIntentRequest<'a>,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<BuildIntentResolution, ApplicationError>>;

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

impl AiArchitectPort for super::ai::AiArchitectFacade<'_> {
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

    fn resolve_build_intent<'a>(
        &'a self,
        provider: &'a dyn AiProviderPort,
        req: &'a ResolveBuildIntentRequest<'a>,
        cancel: &'a dyn CancellationCheck,
    ) -> BoxFuture<'a, Result<BuildIntentResolution, ApplicationError>> {
        Box::pin(Self::resolve_build_intent(self, provider, req, cancel))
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

/// Narrow inbound port for BYOK/auth secrets, model profiles, and CSPRNG tokens (`S2-2`).
pub trait AuthModelPort {
    fn list_profiles(&self) -> Result<Vec<SessionModelProfile>, ApplicationError>;

    fn save_profile(
        &self,
        req: SaveModelProfileRequest,
        now_epoch_millis: u64,
    ) -> Result<(SessionModelProfile, Vec<SessionModelProfile>), ApplicationError>;

    fn delete_profile(
        &self,
        profile_id: &str,
    ) -> Result<Vec<SessionModelProfile>, ApplicationError>;
    fn byok_status(&self) -> ByokStatus;
    fn auth_set_secret(
        &self,
        provider: &str,
        secret: &SecretString,
    ) -> Result<(), ApplicationError>;
    fn auth_status(&self) -> Vec<(&'static str, bool)>;
    fn auth_delete_secret(&self, provider: &str) -> Result<AuthDeleteOutcome, ApplicationError>;
    fn random_nonce_hex(&self) -> Result<String, ApplicationError>;
}

/// Cohesive facade managing custom model profiles, BYOK secrets, and CSPRNG approval guards (`S2-2`).
#[derive(Clone)]
pub struct AuthModelFacade<'a> {
    pub(crate) models: &'a ModelProfileService,
    pub(crate) secret_reader: &'a dyn SecretReader,
    pub(crate) secret_writer: &'a dyn SecretWriter,
    pub(crate) entropy: &'a dyn EntropySourcePort,
}

impl std::fmt::Debug for AuthModelFacade<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthModelFacade").finish()
    }
}

impl AuthModelFacade<'_> {
    pub fn list_profiles(&self) -> Result<Vec<SessionModelProfile>, ApplicationError> {
        self.models.list_profiles()
    }

    pub fn get_profile(
        &self,
        profile_id: &str,
    ) -> Result<Option<SessionModelProfile>, ApplicationError> {
        self.models.get_profile(profile_id)
    }

    pub fn save_profile(
        &self,
        req: SaveModelProfileRequest,
        now_epoch_millis: u64,
    ) -> Result<(SessionModelProfile, Vec<SessionModelProfile>), ApplicationError> {
        self.models.save_profile(req, now_epoch_millis)
    }

    pub fn delete_profile(
        &self,
        profile_id: &str,
    ) -> Result<Vec<SessionModelProfile>, ApplicationError> {
        self.models.delete_profile(profile_id)
    }

    pub fn byok_status(&self) -> ByokStatus {
        self.models.byok_status()
    }

    pub fn upsert_byok_key(
        &self,
        provider: &str,
        api_key: Option<&str>,
        base_url: Option<Option<&str>>,
    ) -> Result<ByokStatus, ApplicationError> {
        self.models.upsert_byok_key(provider, api_key, base_url)
    }

    pub fn delete_byok_key(&self, provider: &str) -> Result<ByokStatus, ApplicationError> {
        self.models.delete_byok_key(provider)
    }

    pub fn auth_set_secret(
        &self,
        provider: &str,
        secret: &SecretString,
    ) -> Result<(), ApplicationError> {
        let normalized = provider.trim().to_ascii_lowercase();
        let Some(key) = byok_provider_secret_key(&normalized) else {
            return Err(ApplicationError::InvalidInput {
                code: "AUTH_INVALID_PROVIDER",
                message: format!("unsupported auth provider '{normalized}'"),
            });
        };
        self.secret_writer
            .set_secret(&key, secret)
            .map_err(ApplicationError::Port)
    }

    pub fn auth_status(&self) -> Vec<(&'static str, bool)> {
        BUILTIN_AI_PROVIDERS
            .iter()
            .filter(|spec| spec.api_key_secret_name.is_some())
            .map(|spec| {
                let configured = byok_provider_secret_key(spec.id)
                    .and_then(|key| self.secret_reader.get_secret(&key).ok().flatten())
                    .is_some();
                (spec.id, configured)
            })
            .collect()
    }

    pub fn auth_delete_secret(
        &self,
        provider: &str,
    ) -> Result<AuthDeleteOutcome, ApplicationError> {
        let normalized = provider.trim().to_ascii_lowercase();
        let Some(key) = byok_provider_secret_key(&normalized) else {
            return Err(ApplicationError::InvalidInput {
                code: "AUTH_INVALID_PROVIDER",
                message: format!("unsupported auth provider '{normalized}'"),
            });
        };
        self.secret_writer
            .delete_secret(&key)
            .map_err(ApplicationError::Port)?;
        let still_present_in_store = self.secret_reader.get_secret(&key).ok().flatten().is_some();
        Ok(AuthDeleteOutcome {
            provider: normalized,
            still_present_in_store,
        })
    }

    pub fn random_nonce_hex(&self) -> Result<String, ApplicationError> {
        let bytes = self.entropy.random_nonce_128()?;
        Ok(hex::encode(bytes))
    }

    pub fn entropy_port(&self) -> &dyn EntropySourcePort {
        self.entropy
    }

    pub fn create_ephemeral_approval_guard(&self) -> Result<ApprovalTokenGuard, ApplicationError> {
        ApprovalTokenGuard::from_entropy(self.entropy).map_err(ApplicationError::Security)
    }

    pub fn resolve_provider_for_request(
        &self,
        req: ResolveAiProviderRequest,
    ) -> Result<ResolvedAiProvider, ApplicationError> {
        self.models.resolve_provider_for_request(req)
    }

    pub async fn probe_provider(
        &self,
        req: ProbeModelRequest,
        cancel: &dyn CancellationCheck,
    ) -> Result<AiProbeResponse, ApplicationError> {
        self.models.probe_provider(req, cancel).await
    }
}

impl AuthModelPort for AuthModelFacade<'_> {
    fn list_profiles(&self) -> Result<Vec<SessionModelProfile>, ApplicationError> {
        Self::list_profiles(self)
    }

    fn save_profile(
        &self,
        req: SaveModelProfileRequest,
        now_epoch_millis: u64,
    ) -> Result<(SessionModelProfile, Vec<SessionModelProfile>), ApplicationError> {
        Self::save_profile(self, req, now_epoch_millis)
    }

    fn delete_profile(
        &self,
        profile_id: &str,
    ) -> Result<Vec<SessionModelProfile>, ApplicationError> {
        Self::delete_profile(self, profile_id)
    }

    fn byok_status(&self) -> ByokStatus {
        Self::byok_status(self)
    }

    fn auth_set_secret(
        &self,
        provider: &str,
        secret: &SecretString,
    ) -> Result<(), ApplicationError> {
        Self::auth_set_secret(self, provider, secret)
    }

    fn auth_status(&self) -> Vec<(&'static str, bool)> {
        Self::auth_status(self)
    }

    fn auth_delete_secret(&self, provider: &str) -> Result<AuthDeleteOutcome, ApplicationError> {
        Self::auth_delete_secret(self, provider)
    }

    fn random_nonce_hex(&self) -> Result<String, ApplicationError> {
        Self::random_nonce_hex(self)
    }
}

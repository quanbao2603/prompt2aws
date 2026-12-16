//! Narrow authentication, BYOK secret, and custom model-profile facade (`S2-2`).

use p2a_ports::{
    AiProbeResponse, CancellationCheck, EntropySourcePort, SecretReader, SecretString,
    SecretWriter, SessionModelProfile, BUILTIN_AI_PROVIDERS,
};
use p2a_security_core::ApprovalTokenGuard;

use crate::model_profile::{
    byok_provider_secret_key, AuthDeleteOutcome, ByokStatus, ModelProfileService,
    ProbeModelRequest, ResolveAiProviderRequest, ResolvedAiProvider, SaveModelProfileRequest,
};
use crate::ApplicationError;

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

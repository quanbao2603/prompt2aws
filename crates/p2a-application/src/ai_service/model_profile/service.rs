//! Session custom AI model profile & BYOK lifecycle use-case service (`P0-6`, `P1-3`).
//!
//! Encapsulates ALL BYOK / session custom model business rules strictly through `p2a-ports`
//! traits — zero Tokio, HTTP, or OS dependencies (pure core).

#[path = "profile_crud.rs"]
mod profile_crud;
#[path = "provider_resolution.rs"]
mod provider_resolution;

use std::sync::atomic::AtomicU64;
use std::sync::Arc;

use p2a_ports::{
    AiProviderFactoryPort, AiProviderProbePort, ClockPort, EndpointUrlValidatorPort, FixedClock,
    ModelProfileRepository, SecretReader, SessionByokStore, SessionModelProfile,
    WorkspaceLeaseGuard, WorkspaceLeasePort, DEFAULT_WORKSPACE_LEASE_TTL_SECS,
};

pub use super::types::{
    is_supported_model_protocol, ProbeModelRequest, ResolveAiProviderRequest, ResolvedAiProvider,
    SaveModelProfileRequest, MAX_MODEL_MAX_OUTPUT_TOKENS, MIN_MODEL_MAX_OUTPUT_TOKENS,
};
use crate::ApplicationError;

/// Pure application service orchestrating custom model profiles, volatile BYOK keys,
/// bounded provider probing, and AI provider construction through hexagonal ports.
pub struct ModelProfileService {
    pub(crate) profiles: Arc<dyn ModelProfileRepository>,
    pub(crate) session_byok: Arc<dyn SessionByokStore>,
    pub(crate) factory: Arc<dyn AiProviderFactoryPort>,
    pub(crate) endpoint_validator: Arc<dyn EndpointUrlValidatorPort>,
    pub(crate) probe: Arc<dyn AiProviderProbePort>,
    pub(crate) default_secrets: Arc<dyn SecretReader>,
    pub(crate) persistent_only_secrets: Option<Arc<dyn SecretReader>>,
    pub(crate) env_secrets: Option<Arc<dyn SecretReader>>,
    workspace_lease: Option<Arc<dyn WorkspaceLeasePort>>,
    pub(crate) clock: Arc<dyn ClockPort>,
    pub(crate) id_counter: AtomicU64,
}

impl std::fmt::Debug for ModelProfileService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelProfileService").finish()
    }
}

impl ModelProfileService {
    pub fn new(
        profiles: Arc<dyn ModelProfileRepository>,
        session_byok: Arc<dyn SessionByokStore>,
        factory: Arc<dyn AiProviderFactoryPort>,
        endpoint_validator: Arc<dyn EndpointUrlValidatorPort>,
        probe: Arc<dyn AiProviderProbePort>,
        default_secrets: Arc<dyn SecretReader>,
    ) -> Self {
        Self {
            profiles,
            session_byok,
            factory,
            endpoint_validator,
            probe,
            default_secrets,
            persistent_only_secrets: None,
            env_secrets: None,
            workspace_lease: None,
            clock: Arc::new(FixedClock::zero()),
            id_counter: AtomicU64::new(0),
        }
    }

    pub fn with_workspace_lease(mut self, lease: Arc<dyn WorkspaceLeasePort>) -> Self {
        self.workspace_lease = Some(lease);
        self
    }

    pub fn with_clock(mut self, clock: Arc<dyn ClockPort>) -> Self {
        self.clock = clock;
        self
    }

    pub(crate) fn acquire_write_lease(
        &self,
        owner: &str,
        now_epoch_secs: u64,
    ) -> Result<Option<WorkspaceLeaseGuard>, ApplicationError> {
        match self.workspace_lease.as_deref() {
            Some(lease) => lease
                .try_acquire_write_lease(owner, now_epoch_secs, DEFAULT_WORKSPACE_LEASE_TTL_SECS)
                .map(Some)
                .map_err(ApplicationError::Port),
            None => Ok(None),
        }
    }

    pub fn with_byok_source_stores(
        mut self,
        persistent_only_secrets: Arc<dyn SecretReader>,
        env_secrets: Arc<dyn SecretReader>,
    ) -> Self {
        self.persistent_only_secrets = Some(persistent_only_secrets);
        self.env_secrets = Some(env_secrets);
        self
    }

    pub fn list_profiles(&self) -> Result<Vec<SessionModelProfile>, ApplicationError> {
        self.profiles
            .list_profiles()
            .map_err(ApplicationError::Port)
    }

    pub fn get_profile(
        &self,
        profile_id: &str,
    ) -> Result<Option<SessionModelProfile>, ApplicationError> {
        let found = self
            .profiles
            .get_profile_with_secret(profile_id.trim())
            .map_err(ApplicationError::Port)?;
        Ok(found.map(|(profile, _)| profile))
    }
}

pub(crate) fn trim_opt(val: Option<&str>) -> Option<&str> {
    val.map(str::trim).filter(|s| !s.is_empty())
}

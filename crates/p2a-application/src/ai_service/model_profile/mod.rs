//! Session custom AI model profile, volatile BYOK, and profile-tuned provider wrapper (`S2-1`, `S2-3`).

mod byok;
pub mod service;
pub mod tuned_provider;
pub mod types;

pub use service::ModelProfileService;
pub use tuned_provider::{wrap_profile_tuned_provider, ProfileTunedAiProvider};
pub use types::{
    byok_provider_secret_key, is_supported_model_protocol, AuthDeleteOutcome,
    ByokProviderReadiness, ByokProviderSources, ByokStatus, ProbeModelRequest,
    ResolveAiProviderRequest, ResolvedAiProvider, SaveModelProfileRequest,
    MAX_MODEL_MAX_OUTPUT_TOKENS, MIN_MODEL_MAX_OUTPUT_TOKENS,
};

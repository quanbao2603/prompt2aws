//! Outer OS and network security adapters for `prompt2aws`: BYOK secret stores
//! (environment, in-memory, layered, OS keyring), workspace HMAC key file persistence,
//! and DNS-aware SSRF outbound URL policies (`AGENTS.md` §7.3 & §15).
//!
//! Pure WASM-compatible security primitives live in `p2a-security-core` and are re-exported
//! here for outer adapters and composition roots.

pub mod net_policy;
pub mod store_env;
#[cfg(feature = "os-keyring")]
pub mod store_keyring;
#[cfg(not(target_arch = "wasm32"))]
pub mod workspace_key;

pub use net_policy::{
    NetPolicyError, OutboundNetPolicy, ValidatedEndpoint, ValidatedOutboundUrl,
    DEFAULT_MINISTACK_PORT, DEFAULT_OLLAMA_PORT,
};
pub use p2a_security_core::*;
pub use store_env::{EnvSecretStore, InMemorySecretStore, LayeredSecretStore};
#[cfg(feature = "os-keyring")]
pub use store_keyring::KeyringSecretStore;
#[cfg(not(target_arch = "wasm32"))]
pub use workspace_key::load_or_create_workspace_approval_guard;

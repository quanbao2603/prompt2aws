//! Security boundaries for `prompt2aws`: zeroizing secrets, ReDoS-free redaction,
//! BYOK secret stores, and SSRF-hardened outbound URL policies (`AGENTS.md` §7.3 & §15).

pub mod approval_token;
pub mod net_policy;
pub mod redactor;
pub mod secret;
pub mod store_env;
#[cfg(feature = "os-keyring")]
pub mod store_keyring;

pub use approval_token::{constant_time_eq, sanitize_untrusted_context, ApprovalTokenGuard};
pub use net_policy::{OutboundNetPolicy, ValidatedEndpoint};
pub use redactor::{RedactionReport, Redactor};
pub use secret::{security_error_codes, SecretKey, SecretStore, SecretString, SecurityError};
pub use store_env::{EnvSecretStore, InMemorySecretStore, LayeredSecretStore};
#[cfg(feature = "os-keyring")]
pub use store_keyring::KeyringSecretStore;

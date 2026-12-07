//! Pure WASM-compatible security primitives for `prompt2aws`: deterministic ReDoS-free
//! redaction, untrusted-context prompt-injection sanitization, HMAC-SHA256 approval token
//! signing/verification, and security error types (`AGENTS.md` §7.3, §15, §16.0).
//!
//! Architectural invariant: ZERO `std::fs`, ZERO `std::env`, ZERO `std::net`, ZERO `keyring`,
//! and ZERO async runtime dependencies — 100% `wasm32-unknown-unknown` clean.

pub mod approval_token;
pub mod redactor;
pub mod secret;

pub use approval_token::{
    constant_time_eq, hmac_sha256, random_nonce_128, ApprovalTokenGuard, APPROVAL_SIGNING_KEY_BYTES,
};
pub use redactor::{sanitize_untrusted_context, RedactionReport, Redactor};
pub use secret::{security_error_codes, SecretKey, SecretStore, SecretString, SecurityError};

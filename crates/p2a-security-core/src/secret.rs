//! Security error classification and re-exports of zeroizing secret types (`p2a-security-core`).

use thiserror::Error;

pub use p2a_ports::{SecretKey, SecretStore, SecretString};

pub mod security_error_codes {
    pub const SSRF_BLOCKED: &str = "SECURITY_SSRF_BLOCKED";
    pub const INVALID_URL: &str = "SECURITY_INVALID_URL";
    pub const SECRET_STORE_FAILED: &str = "SECURITY_SECRET_STORE_FAILED";
    pub const SECRET_LEAK_DETECTED: &str = "SECURITY_SECRET_LEAK_DETECTED";
    pub const ORIGIN_REJECTED: &str = "SECURITY_ORIGIN_REJECTED";
    pub const AUTH_TOKEN_INVALID: &str = "SECURITY_AUTH_TOKEN_INVALID";
    pub const APPROVAL_TOKEN_INVALID: &str = "SECURITY_APPROVAL_TOKEN_INVALID";
    pub const APPROVAL_TOKEN_REPLAY: &str = "SECURITY_APPROVAL_TOKEN_REPLAY";
    pub const CSPRNG_UNAVAILABLE: &str = "SECURITY_CSPRNG_UNAVAILABLE";
    pub const INTERNAL: &str = "SECURITY_INTERNAL";
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("[{code}] {message}")]
pub struct SecurityError {
    pub code: &'static str,
    pub message: String,
}

impl SecurityError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub const fn code(&self) -> &'static str {
        self.code
    }

    pub const fn is_retryable(&self) -> bool {
        false
    }
}

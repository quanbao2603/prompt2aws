//! Typed port errors with stable codes and retryability classification (`AGENTS.md` §11).

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub mod port_error_codes {
    pub const AUTH_FAILED: &str = "PORT_AUTH_FAILED";
    pub const RATE_LIMITED: &str = "PORT_RATE_LIMITED";
    pub const TIMEOUT: &str = "PORT_TIMEOUT";
    pub const CANCELLED: &str = "PORT_CANCELLED";
    pub const INVALID_RESPONSE: &str = "PORT_INVALID_RESPONSE";
    pub const NETWORK_ERROR: &str = "PORT_NETWORK_ERROR";
    pub const SIZE_LIMIT: &str = "PORT_SIZE_LIMIT";
    pub const POLICY_DENIED: &str = "PORT_POLICY_DENIED";
    pub const NOT_CONFIGURED: &str = "PORT_NOT_CONFIGURED";
    pub const MIGRATION_REQUIRED: &str = "PORT_MIGRATION_REQUIRED";
    pub const NOT_SUPPORTED: &str = "PORT_NOT_SUPPORTED";
    pub const CAPABILITY_DISABLED: &str = "PORT_CAPABILITY_DISABLED";
    pub const CONFLICT: &str = "PORT_CONFLICT";
    pub const LOCK_BUSY: &str = "PORT_LOCK_BUSY";
    pub const NOT_FOUND: &str = "PORT_NOT_FOUND";
    pub const INVALID_INPUT: &str = "PORT_INVALID_INPUT";
    pub const CSPRNG_UNAVAILABLE: &str = "PORT_CSPRNG_UNAVAILABLE";
    pub const INTERNAL: &str = "PORT_INTERNAL";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortErrorCategory {
    Auth,
    RateLimited,
    Timeout,
    Cancelled,
    InvalidResponse,
    Network,
    SizeLimit,
    PolicyDenied,
    NotConfigured,
    NotSupported,
    CapabilityDisabled,
    Conflict,
    NotFound,
    InvalidInput,
    Internal,
}

/// Safe, secret-free error returned across hexagonal port boundaries.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("[{code}] {message}")]
pub struct PortError {
    pub code: &'static str,
    pub category: PortErrorCategory,
    pub message: String,
    pub retryable: bool,
    pub status_code: Option<u16>,
}

impl PortError {
    pub fn new(
        code: &'static str,
        category: PortErrorCategory,
        message: impl Into<String>,
        retryable: bool,
    ) -> Self {
        Self {
            code,
            category,
            message: message.into(),
            retryable,
            status_code: None,
        }
    }

    pub fn with_status(mut self, status_code: u16) -> Self {
        self.status_code = Some(status_code);
        self
    }

    pub fn cancelled() -> Self {
        Self::new(
            port_error_codes::CANCELLED,
            PortErrorCategory::Cancelled,
            "operation cancelled by caller",
            false,
        )
    }

    pub fn not_configured(message: impl Into<String>) -> Self {
        Self::new(
            port_error_codes::NOT_CONFIGURED,
            PortErrorCategory::NotConfigured,
            message,
            false,
        )
    }

    pub fn migration_required(message: impl Into<String>) -> Self {
        Self::new(
            port_error_codes::MIGRATION_REQUIRED,
            PortErrorCategory::NotConfigured,
            message,
            false,
        )
    }

    pub fn not_supported(message: impl Into<String>) -> Self {
        Self::new(
            port_error_codes::NOT_SUPPORTED,
            PortErrorCategory::NotSupported,
            message,
            false,
        )
    }

    pub fn capability_disabled(message: impl Into<String>) -> Self {
        Self::new(
            port_error_codes::CAPABILITY_DISABLED,
            PortErrorCategory::CapabilityDisabled,
            message,
            false,
        )
    }

    pub fn policy_denied(message: impl Into<String>) -> Self {
        Self::new(
            port_error_codes::POLICY_DENIED,
            PortErrorCategory::PolicyDenied,
            message,
            false,
        )
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(
            port_error_codes::CONFLICT,
            PortErrorCategory::Conflict,
            message,
            false,
        )
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(
            port_error_codes::NOT_FOUND,
            PortErrorCategory::NotFound,
            message,
            false,
        )
    }

    pub fn invalid_input(message: impl Into<String>) -> Self {
        Self::new(
            port_error_codes::INVALID_INPUT,
            PortErrorCategory::InvalidInput,
            message,
            false,
        )
    }

    pub fn csprng_unavailable(message: impl Into<String>) -> Self {
        Self::new(
            port_error_codes::CSPRNG_UNAVAILABLE,
            PortErrorCategory::Internal,
            message,
            false,
        )
    }

    pub const fn code(&self) -> &'static str {
        self.code
    }

    pub const fn is_retryable(&self) -> bool {
        self.retryable
    }
}

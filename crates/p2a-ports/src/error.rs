//! Typed port errors with stable codes and retryability classification (`AGENTS.md` §11).

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use crate::port_error_codes;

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

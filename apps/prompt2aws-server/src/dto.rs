//! Versioned `/api/v1` HTTP DTOs and stable error envelope (`phase-5` §0.1).

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use p2a_ai::ai_error_codes;
use p2a_application::ApplicationError;
use p2a_ports::PortErrorCategory;
use serde::{Deserialize, Serialize};

pub use crate::dto_docs::*;
pub use crate::dto_workbench::*;

pub const API_CONTRACT_VERSION: &str = "v1";

/// Additive server capabilities advertised by `GET /api/v1/health` (Q2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthCapabilitiesDto {
    #[serde(default)]
    pub edge_description: bool,
    #[serde(default)]
    pub max_edge_description_bytes: usize,
}

/// Typed `GET /api/v1/health` response envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthResponseDto {
    pub api_version: String,
    pub status: String,
    pub network_state: p2a_ports::NetworkState,
    pub catalog_asset_mode: String,
    pub catalog_total_icons: usize,
    #[serde(default)]
    pub catalog_release_date: Option<String>,
    #[serde(default)]
    pub capabilities: HealthCapabilitiesDto,
}

/// Stable machine-readable error envelope returned by all `/api/v1/*` routes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiErrorEnvelope {
    pub api_version: String,
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub envelope: ApiErrorEnvelope,
}

impl ApiError {
    pub fn new(
        status: StatusCode,
        code: impl Into<String>,
        message: impl Into<String>,
        retryable: bool,
    ) -> Self {
        Self {
            status,
            envelope: ApiErrorEnvelope {
                api_version: API_CONTRACT_VERSION.to_string(),
                code: code.into(),
                message: message.into(),
                retryable,
            },
        }
    }

    pub fn from_app(err: ApplicationError) -> Self {
        let status = match &err {
            ApplicationError::ValidationBlocked { .. }
            | ApplicationError::Schema(_)
            | ApplicationError::Iac(_)
            | ApplicationError::Drift(_)
            | ApplicationError::WellArchitected(_) => StatusCode::UNPROCESSABLE_ENTITY,
            ApplicationError::Security(_) => StatusCode::FORBIDDEN,
            ApplicationError::PageNotFound { .. } | ApplicationError::NotFound { .. } => {
                StatusCode::NOT_FOUND
            }
            ApplicationError::EditGateConflict { .. } | ApplicationError::Conflict { .. } => {
                StatusCode::CONFLICT
            }
            ApplicationError::InvalidInput { code, .. } => match *code {
                "PROPOSAL_EXPIRED" => StatusCode::GONE,
                "PREVIEW_SIZE_LIMIT_EXCEEDED" | "EXPORT_LIMIT_EXCEEDED" => {
                    StatusCode::PAYLOAD_TOO_LARGE
                }
                "VALIDATOR_INVALID_CONTAINER_HIERARCHY" | "VERSION_SNAPSHOT_UNSUPPORTED" => {
                    StatusCode::UNPROCESSABLE_ENTITY
                }
                "CORRUPT_PROPOSAL" | "SERIALIZE_ERROR" => StatusCode::INTERNAL_SERVER_ERROR,
                _ => StatusCode::BAD_REQUEST,
            },
            ApplicationError::ApprovalRejected { reason } => {
                let lower = reason.to_ascii_lowercase();
                if lower.contains("replay") || lower.contains("already been consumed") {
                    StatusCode::CONFLICT
                } else if lower.contains("signature")
                    || lower.contains("mismatch")
                    || lower.contains("expired")
                    || lower.contains("nonce")
                    || lower.contains("policy denied")
                    || lower.contains("invalid approval token")
                {
                    StatusCode::FORBIDDEN
                } else {
                    StatusCode::PRECONDITION_REQUIRED
                }
            }
            ApplicationError::Ai(ai_err) if ai_err.code() == ai_error_codes::INVALID_IMAGE => {
                StatusCode::UNPROCESSABLE_ENTITY
            }
            ApplicationError::Port(pe) => match pe.category {
                PortErrorCategory::NotFound => StatusCode::NOT_FOUND,
                PortErrorCategory::Conflict => StatusCode::CONFLICT,
                PortErrorCategory::PolicyDenied => StatusCode::FORBIDDEN,
                PortErrorCategory::Auth => StatusCode::UNAUTHORIZED,
                PortErrorCategory::RateLimited => StatusCode::TOO_MANY_REQUESTS,
                PortErrorCategory::Network => StatusCode::BAD_GATEWAY,
                PortErrorCategory::SizeLimit => StatusCode::PAYLOAD_TOO_LARGE,
                PortErrorCategory::InvalidInput
                    if pe.message.contains("PERSISTENCE_INVALID_INPUT") =>
                {
                    StatusCode::UNPROCESSABLE_ENTITY
                }
                PortErrorCategory::NotConfigured
                | PortErrorCategory::NotSupported
                | PortErrorCategory::InvalidInput => StatusCode::BAD_REQUEST,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            },
            _ => StatusCode::BAD_REQUEST,
        };
        let code = if status == StatusCode::PRECONDITION_REQUIRED
            && matches!(err, ApplicationError::ApprovalRejected { .. })
        {
            "APP_APPROVAL_REQUIRED"
        } else {
            err.error_code()
        };
        Self::new(status, code, err.to_string(), err.is_retryable())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(self.envelope)).into_response()
    }
}

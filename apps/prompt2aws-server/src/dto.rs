//! Versioned `/api/v1` HTTP DTOs and stable error envelope (`phase-5` §0.1).

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use p2a_application::ApplicationError;
use p2a_ports::PortErrorCategory;
use p2a_schema::{AiSelection, ArchitectureDocument, LayoutPatch};
use serde::{Deserialize, Serialize};

pub const API_CONTRACT_VERSION: &str = "v1";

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
            ApplicationError::ValidationBlocked { .. } => StatusCode::UNPROCESSABLE_ENTITY,
            ApplicationError::PageNotFound { .. } => StatusCode::NOT_FOUND,
            ApplicationError::EditGateConflict { .. } => StatusCode::CONFLICT,
            ApplicationError::ApprovalRejected { .. } => StatusCode::PRECONDITION_REQUIRED,
            ApplicationError::Port(pe) => match pe.category {
                PortErrorCategory::NotFound => StatusCode::NOT_FOUND,
                PortErrorCategory::Conflict => StatusCode::CONFLICT,
                PortErrorCategory::PolicyDenied => StatusCode::FORBIDDEN,
                PortErrorCategory::Auth => StatusCode::UNAUTHORIZED,
                PortErrorCategory::RateLimited => StatusCode::TOO_MANY_REQUESTS,
                PortErrorCategory::NotConfigured | PortErrorCategory::NotSupported => {
                    StatusCode::BAD_REQUEST
                }
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            },
            _ => StatusCode::BAD_REQUEST,
        };
        Self::new(
            status,
            err.error_code(),
            err.to_string(),
            err.is_retryable(),
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(self.envelope)).into_response()
    }
}

#[derive(Debug, Deserialize)]
pub struct SaveDocumentRequestDto {
    pub expected_document_revision: Option<u64>,
    pub summary: Option<String>,
    pub document: ArchitectureDocument,
}

#[derive(Debug, Deserialize)]
pub struct ApplyLayoutPatchRequestDto {
    pub expected_document_revision: u64,
    pub patch: LayoutPatch,
}

#[derive(Debug, Deserialize)]
pub struct RestoreVersionRequestDto {
    pub expected_document_revision: u64,
    pub approved: bool,
}

#[derive(Debug, Deserialize)]
pub struct AiProposeRequestDto {
    pub page_id: Option<String>,
    pub prompt: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    pub selection: AiSelection,
    pub max_heal_rounds: Option<u8>,
}

#[derive(Debug, Deserialize)]
pub struct AiCommitRequestDto {
    pub proposal_id: String,
    pub expected_document_revision: u64,
    pub expected_topology_fingerprint: String,
    pub approved: bool,
}

#[derive(Debug, Deserialize)]
pub struct ExportRequestDto {
    pub format: String,
    pub page_id: Option<String>,
    pub theme: Option<String>,
    pub scale: Option<f32>,
    #[serde(default)]
    pub strict_aws: bool,
}

#[derive(Debug, Deserialize)]
pub struct ImportDrawioRequestDto {
    pub xml: String,
    pub document_id: Option<String>,
    pub page_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CatalogSearchQuery {
    pub q: String,
    pub limit: Option<usize>,
}

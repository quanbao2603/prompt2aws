//! Versioned `/api/v1` HTTP DTOs and stable error envelope (`phase-5` §0.1).

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use p2a_application::ApplicationError;
use p2a_ports::PortErrorCategory;
use p2a_schema::{AiSelection, ArchitectureDocument, LayoutPatch, TopologyPatch};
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

#[derive(Debug, Deserialize)]
pub struct ApplyTopologyPatchRequestDto {
    pub expected_document_revision: u64,
    pub patch: TopologyPatch,
}

#[derive(Debug, Deserialize)]
pub struct AiGenerateRequestDto {
    pub prompt: String,
    pub document_id: Option<String>,
    pub document_title: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub max_heal_rounds: Option<u8>,
}

#[derive(Debug, Deserialize)]
pub struct ImportYamlRequestDto {
    pub content: String,
    /// `"yaml"` (default) or `"json"`.
    pub format: Option<String>,
    pub document_id_override: Option<String>,
    #[serde(default)]
    pub save: bool,
}

#[derive(Debug, Deserialize)]
pub struct CreateFromSampleRequestDto {
    /// `"aws_workload_discovery"` | `"logical_architecture"` | `"shorthand_single_page"`
    pub sample_id: String,
    pub document_id: Option<String>,
    pub title: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SimulateRequestDto {
    pub page_id: Option<String>,
    pub seed: Option<u64>,
    pub initial_requests: Option<u32>,
    pub max_events: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct DiscoveryPreviewRequestDto {
    /// `"mock"` | `"ministack"` | `"ministack-live"`
    pub target: Option<String>,
    pub region: Option<String>,
    pub document_id: Option<String>,
    pub merge_into_document_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SessionByokRequestDto {
    pub provider: String,
    /// When omitted or empty, clears the volatile session key for `provider`.
    pub api_key: Option<String>,
}

/// Request body for `POST /api/v1/documents/{id}/mcp-proposals/{pid}/decide` (`T3.2`).
#[derive(Debug, Deserialize)]
pub struct DecideMcpProposalRequestDto {
    /// `"approve"` or `"reject"`.
    pub decision: String,
    #[serde(default)]
    pub expected_document_revision: Option<u64>,
}

/// Query parameters for `GET /api/v1/documents/{id}/review` (ECA-7).
#[derive(Debug, Default, Deserialize)]
pub struct ReviewQuery {
    pub budget: Option<f64>,
    #[serde(default)]
    pub strict: bool,
    #[serde(default)]
    pub include_not_applicable: bool,
}

/// Request body for `POST /api/v1/documents/{id}/iac/validate` (ECA-7).
#[derive(Debug, Default, Deserialize)]
pub struct IacValidateRequestDto {
    #[serde(default)]
    pub files: Option<std::collections::BTreeMap<String, String>>,
    pub page_id: Option<String>,
}

/// Request body for `POST /api/v1/documents/{id}/drift/compare` (ECA-7).
#[derive(Debug, Deserialize)]
pub struct DriftCompareRequestDto {
    /// `"terraform"` | `"tfjson"` | `"cloudformation"`
    pub source_kind: String,
    pub source_id: Option<String>,
    pub content: String,
    /// `"manual_approval_merge"` | `"diagram_primary"` | `"iac_primary"` | `"live_readonly_audit"`
    pub policy: Option<String>,
}

/// Request body for `POST /api/v1/import/iac-preview` (ECA-7).
#[derive(Debug, Deserialize)]
pub struct IacImportPreviewRequestDto {
    pub source_kind: String,
    pub source_id: Option<String>,
    pub content: String,
}
